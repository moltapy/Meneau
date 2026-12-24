"""Audit explicit facade prelude and crate-root exports. Rust consumers verify actual identities."""
import json
from pathlib import Path
import re


ROOT = Path(__file__).resolve().parents[1]
FACADE = ROOT / "crates/meneau/src/lib.rs"
ALLOWLIST = Path(__file__).with_name("prelude_allowlist.json")
BLOCKED = set("App ViewContext RenderView Executor ExecutorHandle TaskHandle TaskCanceller ForegroundExecutor "
              "JoinAll TestApp TestView TestFrame join_all render_once".split())
CANONICAL = set("Task ScrollView Dock Markdown Menu RichText Select Splitter TabBar "
                "TextArea TextField Entity WeakEntity Popover Tooltip SelectOption View "
                "CommandPalette DataGrid Dialog Inspector MenuBar Progress Radio RadioGroup "
                "Slider SpinBox Switch Toast Toolbar Tree".split())
# Accept only one explicit form. Reject aliases, attributes on individual
# names, nested imports, macros and unsupported cfg expressions.
USE = re.compile(
    r'(?:#\[cfg\(feature\s*=\s*"([\w-]+)"\)\]\s*)?'
    r'pub\s+use\s+([\w:]+)::\{([\w,\s]+)\}\s*;'
)


def record(entries, name, source, feature):
    if name in entries or name in BLOCKED or not name.isidentifier():
        raise ValueError(f"duplicate, forbidden or invalid name {name!r}")
    entries[name] = (source, feature)


COMMENT_OR_STRING = re.compile(
    r'//[^\n]*|/\*|(?:[bc]?r)(#*)".*?"\1|"(?:\\.|[^"\\])*"|'
    r"'(?:\\(?:x\w\w|u\{[\w_]+\}|.)|[^\\'\n])'", re.S
)
BLOCK_COMMENT = re.compile(r"/\*|\*/")


def _strip_comments(text):
    """Strip Rust line and nested block comments and mask literals except exact cfg features."""
    cursor = 0
    pieces = []
    while match := COMMENT_OR_STRING.search(text, cursor):
        pieces.append(text[cursor:match.start()])
        token = match[0]
        cursor = match.end()
        if token.startswith("//"):
            pieces.append(" ")
        elif token == "/*":
            depth = 1
            for inner in BLOCK_COMMENT.finditer(text, cursor):
                depth += 1 if inner[0] == "/*" else -1
                if not depth:
                    cursor = inner.end()
                    break
            else:
                raise ValueError("unterminated block comment")
            pieces.append(" " + "\n" * text.count("\n", match.start(), cursor))
        else:
            feature = (re.fullmatch(r'"[\w-]+"', token)
                       and re.search(r"#\[cfg\(feature\s*=\s*$", pieces[-1])
                       and text.startswith(")]", cursor))
            pieces.append(token if feature else '""')
    pieces.append(text[cursor:])
    return "".join(pieces)


def _split_prelude(code):
    match = re.search(r"\bpub\s+mod\s+prelude\s*\{", code)
    if not match:
        raise ValueError("missing `pub mod prelude { ... }` block")
    if code[:match.start()].rstrip().endswith("]"):
        raise ValueError("prelude module must not be gated by an outer attribute")
    depth = 1
    idx = match.end()
    while idx < len(code) and depth > 0:
        ch = code[idx]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
        idx += 1
    if depth != 0:
        raise ValueError("unterminated `pub mod prelude` block")
    before = code[:match.start()]
    body = code[match.end():idx - 1]
    after = code[idx:]
    return before + "\n" + after, body


def verify(source, groups):
    expected, actual, roots = {}, {}, {}
    for group in groups:
        if not group["group"] or not group["names"]:
            raise ValueError(f"empty prelude group {group}")
        for name in group["names"]:
            record(expected, name, group["source"], group["feature"])

    stripped = _strip_comments(source)
    root, body = _split_prelude(stripped)
    if re.search(r"\bpub\s+use\b[^;]*\*", root):
        raise ValueError("crate root must not contain wildcard re-exports")
    for alias in re.findall(r"\bpub\s+use\b[^;]*\bas\s+(\w+)", root):
        if alias in BLOCKED:
            raise ValueError(f"forbidden blocked alias in crate root: {alias!r}")
    if "*" in body or USE.sub("", body).strip():
        raise ValueError("prelude must contain only explicit grouped imports")
    for feature, origin, names in USE.findall(body):
        for name in names.split(","):
            if name.strip():
                record(actual, name.strip(), origin, feature or None)
    if actual != expected:
        raise ValueError(f"prelude drift: {actual.items() ^ expected.items()}")
    for match in USE.finditer(root):
        prefix = root[:match.start()]
        # Only top-level crate root re-exports (brace depth 0) count as root exports.
        if prefix.count("{") != prefix.count("}"):
            continue
        feature, origin, names = match.groups()
        # An unsupported or stacked outer attribute must never grant a root export.
        if prefix.rstrip().endswith("]") and CANONICAL.intersection(
                name.strip() for name in names.split(",")):
            raise ValueError("unsupported attribute on canonical root export")
        for name in names.split(","):
            if name.strip() in CANONICAL:
                record(roots, name.strip(), origin, feature or None)
    for name in CANONICAL:
        feature = "ui-editing" if name in {"TextArea", "TextField"} else None
        if (actual.get(name) != ("meneau_ui::runtime", feature)
                or roots.get(name) != ("runtime", feature)):
            raise ValueError(f"{name} must resolve to runtime with feature {feature}")
    return len(actual)


def verify_subset(baseline_groups, current_groups):
    """Ensure a newer workspace prelude preserves every published prelude export and its feature gate."""
    baseline, current = {}, {}
    for group in baseline_groups:
        for name in group["names"]:
            record(baseline, name, group["source"], group["feature"])
    for group in current_groups:
        for name in group["names"]:
            record(current, name, group["source"], group["feature"])
    removed_or_changed = {
        name: (spec, current.get(name))
        for name, spec in baseline.items()
        if current.get(name) != spec
    }
    if removed_or_changed:
        raise ValueError(f"published prelude compatibility broken: {removed_or_changed}")


if __name__ == "__main__":
    from workspace_common import public_version, workspace_version
    current_groups = json.loads(ALLOWLIST.read_text(encoding="utf-8"))
    count = verify(FACADE.read_text(encoding="utf-8"), current_groups)
    pub_ver, ws_ver = public_version(), workspace_version()
    if pub_ver != ws_ver:
        pub_path = ROOT / "docs/baselines" / pub_ver / "prelude_allowlist.json"
        if not pub_path.is_file():
            raise ValueError(f"missing public prelude baseline {pub_path}")
        verify_subset(json.loads(pub_path.read_text(encoding="utf-8")), current_groups)
    print(f"{count} explicit prelude exports, {len(CANONICAL)} canonical runtime names")
