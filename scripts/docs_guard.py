"""Audit the bilingual Markdown contract and its generated links (Python 3.11+)."""
from dataclasses import dataclass
from functools import cache
from html.parser import HTMLParser
import json
from pathlib import Path
import re
import tomllib
from urllib.parse import unquote, urlsplit

from workspace_common import ARCHIVE_CRATES as CRATES, archive_features, DOC_PAGES, ROOT, archive_release, require, workspace_version
import prelude_guard

DOCS = ROOT / "docs"
SITE = ROOT / "site"
LANGS = ("en", "zh-CN")
PROFILES = {
    "desktop": (True, []),
    "minimal": (False, []),
    "editing": (False, ["ui-editing"]),
    "software": (False, ["software"]),
    "testing": (False, ["ui-testing"]),
    "devtools": (True, ["devtools"]),
    "automation": (False, ["automation", "ui-testing", "ui-editing"]),
    "reload": (True, ["asset-reload"]),
}
COMPONENTS = {
    "basic": "button checkbox list-row radio switch slider spin-box progress",
    "text": "text rich-text markdown text-field text-area controlled-text-area",
    "containers": "div scroll-view splitter dock variable-height-virtual-list tree data-grid inspector",
    "navigation": "tab tab-bar select menu menu-bar toolbar command-palette tooltip popover modal dialog toast",
}
STALE = re.compile(r"\b(RenderView|Executor|TestApp|ViewContext|pilot)\b|Application\s*::\s*run\b|"
                   r"Application\s*::\s*new\s*\(\s*\)\s*\.\s*run\s*\(")
ANCHOR = re.compile(r"<!-- anchor: ([a-z][a-z0-9-]*) -->")
EXAMPLE = re.compile(r"<!-- example: ([a-z][a-z0-9-]*); profile: ([a-z]+) -->")
FENCE = re.compile(r"`{3}(rust|toml|json|bash|text)")


@dataclass(frozen=True)
class Example:
    name: str
    profile: str
    code: str
    path: Path
    line: int
    anchor: str


@dataclass
class Page:
    headings: list
    examples: list
    links: list
    dependencies: list

    def contract(self):
        return self.headings, [(x.anchor, x.name, x.profile) for x in self.examples], self.dependencies


def manifest(path):
    return tomllib.loads(path.read_text(encoding="utf8"))


def validate_block(kind, code, features, *, require_version=False):
    if kind == "json":
        def invalid(value):
            raise ValueError(f"invalid JSON constant {value}")
        json.loads(code, parse_constant=invalid)
    elif kind == "toml":
        deps = tomllib.loads(code).get("dependencies", {})
        expected_version = None
        for pkg_name, raw_spec in deps.items():
            spec = {"version": raw_spec} if isinstance(raw_spec, str) else raw_spec
            require(isinstance(spec, dict), f"expected a {pkg_name} dependency specification")
            target_pkg = spec.get("package", pkg_name)
            if target_pkg in CRATES:
                require(not ({"path", "git", "registry", "registry-index", "workspace"} & spec.keys()),
                        f"non-registry {target_pkg} dependency")
                if "version" in spec or require_version:
                    if expected_version is None:
                        expected_version = archive_release()["version"]
                    require(spec.get("version") == expected_version,
                            f"expected {target_pkg} version {expected_version}")
        dep = deps.get("meneau")
        if dep is not None:
            if isinstance(dep, str):
                dep = {"version": dep}
            require(isinstance(dep, dict), "expected a meneau dependency specification")
            default, flags = dep.get("default-features", True), dep.get("features", [])
            require(isinstance(default, bool) and isinstance(flags, list) and
                    all(isinstance(flag, str) and flag in features for flag in flags),
                    "unknown meneau feature or invalid flags")
            return default, sorted(flags)
    elif kind == "rust":
        require(re.search(r"\bfn\s+main\s*\(\s*\)", code), "expected a complete Rust program")


def scan(path, title, features, *, require_version=False):
    source = path.read_text(encoding="utf8")
    if stale := STALE.search(source):
        line = source.count("\n", 0, stale.start()) + 1
        raise ValueError(f"{path}:{line}: stale API {stale[0]}")
    lines = source.splitlines()
    require(lines and lines[0] == "# " + title, f"{path}: H1 does not match navigation")
    page = Page([], [], [], [])
    anchors = set()
    current = ""
    content = True
    i = 1
    while i < len(lines):
        line = lines[i]
        where = f"{path}:{i + 1}"
        require(not re.search(r"\b(?:TBD|TODO|FIXME|lorem ipsum|coming soon)\b|待补充|占位符待填", line, re.I),
                f"{where}: unfinished section")
        if anchor := ANCHOR.fullmatch(line):
            heading = re.fullmatch(r"(#{2,3})\s+(\S.*)", lines[i + 1] if i + 1 < len(lines) else "")
            require(heading and content, f"{where}: missing heading or empty previous section")
            current = anchor[1]
            require(current not in anchors, f"{where}: duplicate anchor {current}")
            anchors.add(current)
            page.headings.append((len(heading[1]), current))
            content = False
            i += 1
        elif example := EXAMPLE.fullmatch(line):
            require(i + 1 < len(lines) and lines[i + 1] == "```rust",
                    f"{where}: orphan example")
            require(example[2] in PROFILES, f"{where}: unknown profile {example[2]}")
        elif line.lstrip().startswith("```"):
            fence = FENCE.fullmatch(line)
            require(fence, f"{where}: invalid code fence")
            start = i + 1
            i = start
            while i < len(lines) and lines[i] != "```":
                i += 1
            require(i < len(lines) and i > start, f"{where}: unclosed or empty code block")
            code = "\n".join(lines[start:i]) + "\n"
            require(code.strip(), f"{where}: empty code")
            try:
                dependency = validate_block(fence[1], code, features, require_version=require_version)
                if dependency is not None:
                    page.dependencies.append((current, dependency))
            except ValueError as error:
                raise ValueError(f"{where}: {error}") from error
            if fence[1] == "rust":
                meta = EXAMPLE.fullmatch(lines[start - 2])
                require(meta, f"{where}: Rust without example metadata")
                page.examples.append(Example(meta[1], meta[2], code, path, start + 1, current))
            content = True
        elif line.strip():
            require(not line.lstrip().startswith(("#", "<!--")), f"{where}: missing or malformed metadata")
            page.links.extend(re.findall(r"\]\(([^)]*)\)", re.sub(r"`[^`]*`", "", line)))
            content = True
        i += 1
    require(page.headings and content, f"{path}: empty final section or missing headings")
    return page


def navigation():
    nav = json.loads((DOCS / "nav.json").read_bytes())
    version = archive_release()["version"]
    require(nav["version"] == version and nav["locales"] == list(LANGS), "public docs version or locale drift")
    require([p["id"] for p in nav["pages"]] == DOC_PAGES, "page inventory or order drift")
    for item in nav["pages"]:
        key = item["id"]
        require(item["group"] == ("home" if key == "index" else key.split("/")[0]), key)
        require(set(item["title"]) == set(LANGS) and isinstance(item["keywords"], list)
                and item["keywords"] and all(isinstance(x, str) and x.strip()
                                             for x in [*item["title"].values(), *item["keywords"]]), key)
    return nav["pages"]


def check_feature_table(path, lang, flags):
    yes, no = ("Yes", "No") if lang == "en" else ("是", "否")
    expected = [(name, yes if name in flags["default"] else no) for name in flags if name != "default"]
    rows = re.findall(r"(?m)^\| `([\w-]+)` \| ([^|]+?) \|", path.read_text(encoding="utf8"))
    require(sorted(rows) == sorted(expected), f"{path}: feature list or defaults differ from Cargo")


def sources():
    pages = {}
    facade = archive_features("meneau")
    features = set(facade)
    for _, flags in PROFILES.values():
        require(set(flags) <= features, f"feature drift: {flags}")
    items = navigation()
    for lang in LANGS:
        folder = DOCS / lang
        actual = {p.relative_to(folder).as_posix() for p in folder.rglob("*") if p.is_file()}
        expected = {key + ".md" for key in DOC_PAGES}
        require(actual == expected, f"{lang}: orphan or missing pages {actual ^ expected}")
        names = set()
        for item in items:
            key = item["id"]
            path = folder / (key + ".md")
            page = pages[path] = scan(path, item["title"][lang], features, require_version=True)
            if key == "guide/getting-started":
                check_feature_table(path, lang, facade)
            require(page.examples, f"{path}: no Rust example")
            for example in page.examples:
                require(example.name not in names, f"{path}: duplicate example {example.name}")
                names.add(example.name)
            if key.startswith("components/"):
                for anchor in COMPONENTS[key.split("/")[1]].split():
                    require(any(x.name == "component-" + anchor and x.anchor == anchor for x in page.examples),
                            f"{path}: missing example under {anchor}")
            other = pages[DOCS / "en" / (key + ".md")]
            require(page.contract() == other.contract(), f"{path}: bilingual headings or examples differ")
    return pages


class Markup(HTMLParser):
    def __init__(self, path):
        super().__init__()
        self.ids = set()
        self.links = []
        self.path = path
        self.feed(path.read_text(encoding="utf8"))
        self.close()

    def handle_starttag(self, tag, attrs):
        for name, value in attrs:
            if name == "id":
                require(value and value not in self.ids, f"{self.path}: repeated id {value}")
                self.ids.add(value)
            if name in ("href", "src"):
                self.links.append(value)


def destination(source, target, root):
    detail = f"{source}: invalid link {target!r}"
    require(target and not re.search(r"[\s\\\x00-\x1f]|%(?![\da-fA-F]{2})", target), detail)
    url = urlsplit(target)
    if url.scheme:
        require(url.scheme == "https" and url.hostname and not url.username, detail)
        _ = url.port
        return None, ""
    path = unquote(url.path, errors="strict")
    require(not url.netloc and not path.startswith("/") and not re.search(r"[:\\\x00-\x1f]", path), detail)
    dest = source if not path else source.parent
    for part in Path(path).parts:
        if part == "..":
            require(dest != root, detail)
            dest = dest.parent
        else:
            require(part in children(dest), detail)
            dest = dest / part
    require(dest.is_file() and dest.resolve().is_relative_to(root.resolve()), detail)
    return dest, unquote(url.fragment)


@cache
def children(folder):
    return {p.name for p in folder.iterdir()}


def check():
    children.cache_clear()
    pages = sources()
    workspace_groups = json.loads(prelude_guard.ALLOWLIST.read_bytes())
    prelude_guard.verify(prelude_guard.FACADE.read_text(encoding="utf8"), workspace_groups)
    pub_ver, ws_ver = archive_release()["version"], workspace_version()
    if pub_ver != ws_ver:
        pub_allowlist = DOCS / "baselines" / pub_ver / "prelude_allowlist.json"
        require(pub_allowlist.is_file(), f"missing public prelude baseline {pub_allowlist}")
        public_groups = json.loads(pub_allowlist.read_bytes())
        if pub_ver.split(".")[:2] == ws_ver.split(".")[:2]:
            prelude_guard.verify_subset(public_groups, workspace_groups)
    else:
        public_groups = workspace_groups
    site = SITE / "docs"
    output = {path: Markup(path) for path in site.rglob("*.html")}
    expected = {site / path.relative_to(DOCS).with_suffix(".html") for path in pages} | {site / "index.html"}
    require({p.as_posix() for p in output} == {p.as_posix() for p in expected}, "generated HTML inventory drift")
    for path, page in pages.items():
        doc = output[site / path.relative_to(DOCS).with_suffix(".html")]
        require(all(key in doc.ids for _, key in page.headings), f"{path}: missing HTML headings")
    expected_exports = [name for group in public_groups for name in group["names"]]
    for lang in LANGS:
        path = site / lang / "api/prelude.html"
        table = path.read_text(encoding="utf8").partition('id="exports"')[2].partition("</table>")[0]
        require(re.findall(r"<code>(\w+)</code>", table) == expected_exports, f"{path}: prelude index drift")
    for path, page in (pages | output).items():
        for target in page.links:
            dest, fragment = destination(path, target, SITE if path in output else ROOT)
            if fragment:
                if dest in pages:
                    ids = {key for _, key in pages[dest].headings}
                elif dest in output:
                    ids = output[dest].ids
                elif dest.suffix == ".html":
                    ids = Markup(dest).ids
                else:
                    ids = set()
                require(fragment in ids, f"{path}: missing anchor in {target}")
    print(f"Docs: {len(pages)} sources, {len(output)} HTML pages, "
          f"{sum(len(p.examples) for p in pages.values())} Rust examples, "
          f"{sum(len(p.links) for p in (pages | output).values())} links")


if __name__ == "__main__":
    check()
