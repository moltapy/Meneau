"""Enforce the workspace layer graph, unsafe boundary, and 0.3.0 event purity."""
from collections import defaultdict
from dataclasses import dataclass
from graphlib import CycleError, TopologicalSorter
import json
from pathlib import Path
import re
import subprocess
import sys


@dataclass(frozen=True)
class Violation:
    code: str
    package: str
    dependency: str | None
    detail: str


CONFIG, CORE, I18N, TEXT, THEME, UI, RENDER, WINDOW = (
    "meneau-" + name for name in "config core i18n text theme ui render window".split()
)
# SPEC §3.2. Each layer is a set of direct normal/build edges.
ALLOWED = {
    CONFIG: set(),
    CORE: set(),
    I18N: {CORE}, TEXT: {CORE, CONFIG}, THEME: {CORE}, RENDER: {CORE, TEXT},
    UI: {CORE, TEXT, THEME}, WINDOW: {CORE, I18N, TEXT, RENDER},
    "meneau": {CONFIG, CORE, I18N, TEXT, THEME, UI, RENDER, WINDOW},
}
DEV = {
    ("meneau", RENDER): {"software"},
    (RENDER, THEME): set(),
    (RENDER, UI): {"editing"},
    (UI, UI): {"editing", "testing"},
    (WINDOW, CONFIG): set(),
}
GPU = {"wgpu", "winit", "rfd", "raw-window-handle", WINDOW}
UI_FORBIDDEN = frozenset({
    "wgpu",
    "winit",
    "rfd",
    "raw-window-handle",
    WINDOW,
    RENDER,
})


def check_layers(metadata: dict) -> list[Violation]:
    errors = []
    packages = {p["id"]: p for p in metadata["packages"]}
    members = metadata["workspace_members"]
    ids = {packages[i]["name"]: i for i in members if i in packages}
    if len(members) != len(ALLOWED) or ids.keys() != ALLOWED.keys():
        return [Violation("members", "workspace", None, f"expected nine libraries, got {sorted(ids)}")]
    root = Path(metadata["workspace_root"])
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    graph = {name: set() for name in ids}
    declared_dev = set()

    for name, identifier in ids.items():
        package = packages[identifier]
        manifest = root / "crates" / name / "Cargo.toml"
        if (Path(package["manifest_path"]).resolve() != manifest.resolve()
                or package["source"] is not None
                or sum("lib" in t["kind"] for t in package["targets"]) != 1):
            errors.append(Violation("source", name, None, f"expected a local library at {manifest}"))
        declared, resolved = set(), set()
        for dep in package["dependencies"]:
            target, kind = dep["name"], dep["kind"]
            # Inspect the canonical declaration before filtering by platform,
            # dependency kind, alias or membership in the resolved graph.
            if name == UI and target in UI_FORBIDDEN:
                errors.append(Violation("layer", name, target,
                                        "UI cannot depend on GPU/window/render/native-dialog/handle"))
            if target in ids:
                if (dep["source"] is not None or not dep.get("path")
                        or Path(dep["path"]).resolve() != (root / "crates" / target).resolve()):
                    errors.append(Violation("source", name, target, "expected local workspace path"))
                if kind == "dev":
                    edge = (name, target)
                    if (set(dep["features"]) != DEV.get(edge) or dep["optional"] or dep["rename"]
                            or dep["target"] or dep["uses_default_features"] != (edge == (UI, UI))):
                        errors.append(Violation("dev", name, target, "unreviewed dev declaration"))
                    declared_dev.add(edge)
                else:
                    graph[name].add(target)
                    if target not in ALLOWED[name] and not (name == UI and target in UI_FORBIDDEN):
                        errors.append(Violation("layer", name, target, "forbidden production edge"))
                    if name == WINDOW and target == RENDER and (
                        "gpu" not in dep["features"] or dep["optional"] or dep["target"]
                    ):
                        errors.append(Violation("gpu", name, target, "requires unconditional render/gpu"))
            elif kind != "dev" and name == CORE and target not in {"taffy", "thiserror", "tracing"}:
                errors.append(Violation("core", name, target, "external dependency outside kernel budget"))
            alias = (dep["rename"] or target).replace("-", "_")
            declared.add((target, alias, kind, dep["target"]))

        # A single resolved edge can carry both normal and dev declarations.
        # Compare their identities individually, including the target predicate.
        for target, dep, alias, kind, predicate in _edges(nodes[identifier], packages):
            if target in ids and dep != ids[target]:
                errors.append(Violation("source", name, target, "wrong resolved package ID"))
            resolved.add((target, alias, kind, predicate))
        for edge in declared ^ resolved:
            errors.append(Violation("resolve", name, edge[0], f"declaration/resolve mismatch {edge}"))
        if name == WINDOW and ("gpu" not in nodes[ids[RENDER]]["features"]
                               or not any(t == RENDER and k is None for t, _, k, _ in declared)):
            errors.append(Violation("gpu", WINDOW, RENDER, "missing normal render/gpu edge"))
    for name, target in DEV.keys() - declared_dev:
        errors.append(Violation("dev", name, target, "stale dev allowance"))
    try:
        TopologicalSorter(graph).prepare()
    except CycleError as error:
        errors.append(Violation("cycle", "workspace", None, " -> ".join(error.args[1])))

    # Follow normal and build edges even through external libraries. Do not
    # follow dev edges: those enable renderer fixtures and self-dev features.
    seen, todo = set(), [ids[UI]]
    while todo:
        identifier = todo.pop()
        if identifier in seen:
            continue
        seen.add(identifier)
        for name, dep, _, kind, _ in _edges(nodes[identifier], packages):
            if kind == "dev":
                continue
            if name in UI_FORBIDDEN:
                errors.append(Violation("ui-closure", UI, name, "reachable via production dependencies"))
            todo.append(dep)
    return errors


def _edges(node, packages):
    for dep in node["deps"]:
        for item in dep["dep_kinds"]:
            yield packages[dep["pkg"]]["name"], dep["pkg"], dep["name"], item["kind"], item["target"]


def check_headless_features(workspace_root: Path) -> list[Violation]:
    errors = []
    for name, flags in [
        ("meneau", ["--no-default-features"]),
        ("meneau", ["--no-default-features", "--features", "software"]),
        ("meneau", ["--no-default-features", "--features", "devtools"]),
        ("meneau", ["--no-default-features", "--features", "software,devtools"]),
        *(("meneau", ["--no-default-features", "--features", features])
          for features in ("ui-testing", "automation", "asset-reload", "ui-testing,ui-editing",
                           "software,ui-testing,devtools,automation,asset-reload")),
        (UI, ["--all-features"]),
    ]:
        output = subprocess.check_output([
            "cargo", "tree", "--locked", "--offline", "-p", name, *flags,
            "-e", "normal", "--prefix", "none", "--color", "never",
        ], cwd=workspace_root, encoding="utf-8")
        names = {line.split()[0] for line in output.splitlines() if line.strip()}
        forbidden = UI_FORBIDDEN if name == UI else (GPU | {RENDER} if flags[-1] == "asset-reload" else GPU)
        for target in sorted(names & forbidden):
            errors.append(Violation("headless", name, target, " ".join(flags)))
        if name not in names or ({"software","automation","ui-testing"}.intersection(flags[-1].split(",")) and RENDER not in names):
            errors.append(Violation("headless", name, None, f"incomplete tree {flags}"))
    return errors


# Keep newlines, identifiers and delimiters. Skip nested block comments and
# literals (including raw strings), without consuming lifetimes as characters.
NONCODE = re.compile(
    r'//[^\n]*|/\*|(?:[bc]?r)(#*)".*?"\1|"(?:\\.|[^"\\])*"|'
    r"'(?:\\(?:x\w\w|u\{[\w_]+\}|.)|[^\\'\n])'", re.S
)
BLOCK = re.compile(r"/\*|\*/")


def _code(text):
    cursor = 0
    pieces = []
    while match := NONCODE.search(text, cursor):
        pieces.append(text[cursor:match.start()])
        cursor = match.end()
        if match[0] == "/*":
            depth = 1
            for token in BLOCK.finditer(text, cursor):
                depth += 1 if token[0] == "/*" else -1
                if not depth:
                    cursor = token.end()
                    break
            else:
                raise ValueError("unterminated block comment")
        pieces.append(" " + "\n" * text.count("\n", match.start(), cursor))
    pieces.append(text[cursor:])
    return "".join(pieces)


def _forbids_unsafe(code):
    # Only leading inner attributes count. Consume each bracketed attribute
    # whole so cfg_attr and nested declarations cannot impersonate the lint.
    tokens = re.findall(r"\w+|\S", code)
    cursor = 0
    while tokens[cursor:cursor + 3] == ["#", "!", "["]:
        start = cursor + 3
        cursor, depth = start, 1
        while depth and cursor < len(tokens):
            depth += (tokens[cursor] == "[") - (tokens[cursor] == "]")
            cursor += 1
        if tokens[start:cursor] == ["forbid", "(", "unsafe_code", ")", "]"]:
            return True
    return False


def check_unsafe(metadata: dict, workspace_root: Path) -> list[Violation]:
    errors = []
    for package in metadata["packages"]:
        if package["id"] not in metadata["workspace_members"]:
            continue
        name = package["name"]
        source = workspace_root / "crates" / name / "src"
        roots = [Path(t["src_path"]) for t in package["targets"] if "lib" in t["kind"]]
        if len(roots) != 1 or roots[0].resolve() != (source / "lib.rs").resolve():
            errors.append(Violation("root", name, None, "missing or unexpected library root"))
            continue
        # The window integration test audits the SAFETY contract of each use.
        try:
            root_code = _code(roots[0].read_text(encoding="utf-8"))
            if name == WINDOW:
                continue
            if not _forbids_unsafe(root_code):
                errors.append(Violation("forbid", name, None, "missing #![forbid(unsafe_code)]"))
            for path in source.rglob("*.rs"):
                code = root_code if path == roots[0] else _code(path.read_text(encoding="utf-8"))
                if re.search(r"\bunsafe\b", code):
                    errors.append(Violation("unsafe", name, None, str(path)))
        except (OSError, ValueError) as error:
            errors.append(Violation("read", name, None, str(error)))
    return errors


INPUT_TYPES = {
    "WindowInput", "ImeUpdate", "TextInputClient", "EventControl", "EventPhase",
    "KeyChord", "KeySequence", "CaptureEndReason", "InteractKey",
}
PRODUCT = re.compile(r"(?:^|_)(?:terminal|code_history|navigate_back|navigate_forward|ide|agent|lsp|rope|crdt)(?:_|$)")
FUNCTION = re.compile(r"\bpub\s+(?:(?:async|const|unsafe|extern)\s+)*fn\s+(?:r#)?(\w+)")
IMPL = re.compile(r"\bimpl\s*(?:<[^{};]*?>\s*)?(?:(?:r#)?\w+\s*::\s*)*(?:r#)?(\w+)\s*(?:<[^{};]*?>\s*)?(?:where\b[^{};]*)?\{")


def _methods(code):
    for header in IMPL.finditer(code):
        depth = 1
        for token in re.finditer(r"[{}]|\bpub\b", code[header.end():]):
            depth += (token[0] == "{") - (token[0] == "}")
            if not depth:
                break
            if depth == 1 and (method := FUNCTION.match(code, header.end() + token.start())):
                yield header[1], method[1]


def _event_api(root):
    events, methods, policies = {}, defaultdict(set), set()
    for crate in (CORE, UI):
        source = root / "crates" / crate / "src"
        for path in source.rglob("*.rs"):
            code = _code(path.read_text(encoding="utf-8"))
            module = crate + ("::runtime" if path.is_relative_to(source / "runtime") else "")
            for owner in re.findall(r"\bpub\s+(?:struct|enum|type)\s+(?:r#)?(\w+)", code):
                if owner.endswith("Event") or owner in INPUT_TYPES or path.name == "input.rs":
                    events[crate, owner] = f"{module}::{owner}"
            for owner, method in _methods(code):
                methods[crate, owner].add(method)
                if PRODUCT.search(method):
                    policies.add((crate, owner, method))
    api = {name: sorted(methods[key]) for key, name in sorted(events.items())}
    flagged = {(events.get((c, t), f"{c}::{t}"), m) for c, t, m in policies}
    return api, flagged


def check_domain_purity(workspace_root: Path, baseline: dict, expected_version: str | None = None) -> list[Violation]:
    errors = []
    ver = baseline.get("version")
    version_ok = isinstance(ver, str) and bool(re.fullmatch(r"\d+\.\d+\.\d+", ver)) and (
        expected_version is None or ver == expected_version
    )
    if (baseline.get("schema_version") != 1 or not version_ok
            or baseline.get("legacy_product_helpers") != {}):
        errors.append(Violation("budget", UI, None, "domain-purity baseline must match version and allow zero product helpers"))
    api, policies = _event_api(workspace_root)
    for owner, method in sorted(policies):
        errors.append(Violation("policy", owner, method, "product-specific helper forbidden"))
    expected = baseline.get("public_event_methods", {})
    for owner in sorted(api.keys() | expected.keys()):
        if api.get(owner) != expected.get(owner):
            detail = f"expected {expected.get(owner)}, found {api.get(owner)}"
            errors.append(Violation("event", owner, None, detail))
    return errors


def check_domain_purity_subset(public_baseline: dict, current_baseline: dict) -> list[Violation]:
    errors = []
    pub_methods = public_baseline.get("public_event_methods", {})
    cur_methods = current_baseline.get("public_event_methods", {})
    for owner, methods in sorted(pub_methods.items()):
        if owner not in cur_methods:
            errors.append(Violation("compat", owner, None, "removed public event type from published baseline"))
            continue
        missing = sorted(set(methods) - set(cur_methods[owner]))
        if missing:
            errors.append(Violation("compat", owner, None, f"removed published event method(s): {missing}"))
    return errors


def verify(metadata: dict, workspace_root: Path) -> None:
    from workspace_common import public_version, workspace_version
    ws_ver = workspace_version(workspace_root)
    pub_ver = public_version(workspace_root / "scripts/public_release.json")
    path = workspace_root / "docs/baselines" / ws_ver / "domain-purity.json"
    baseline = json.loads(path.read_text(encoding="utf-8"))
    compat_errors = []
    if pub_ver != ws_ver:
        pub_path = workspace_root / "docs/baselines" / pub_ver / "domain-purity.json"
        pub_baseline = json.loads(pub_path.read_text(encoding="utf-8"))
        compat_errors = check_domain_purity_subset(pub_baseline, baseline)
    errors = (check_layers(metadata) + check_unsafe(metadata, workspace_root)
              + check_headless_features(workspace_root)
              + check_domain_purity(workspace_root, baseline, expected_version=ws_ver)
              + compat_errors)
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        raise SystemExit(1)
    print("5 layers, 9 libraries, 8 unsafe forbids, 10 headless trees, 0 legacy shortcuts")


if __name__ == "__main__":
    root = Path(__file__).resolve().parents[1]
    verify(json.loads(subprocess.check_output([
        "cargo", "metadata", "--offline", "--locked", "--all-features", "--format-version", "1",
    ], cwd=root)), root)
