"""Render the bilingual Markdown subset into portable, fully static HTML."""

import argparse
import json
import posixpath
import re
import sys
import tomllib
import unicodedata
from html import escape
from pathlib import Path
from urllib.parse import unquote, urlsplit

SCRIPTS = Path(__file__).resolve().parent
ROOT = SCRIPTS.parent
DOCS = ROOT / "docs"
OUT = ROOT / "site/docs"
REPO = "https://github.com/moltapy/Meneau"
CSP = "default-src 'none'; img-src 'self'; style-src 'self'; script-src 'self'; base-uri 'none'; form-action 'none'"
GROUPS = {
    "home": ("Docs", "文档"),
    "guide": ("Guide", "指南"),
    "components": ("Components", "控件"),
    "advanced": ("Advanced", "进阶"),
    "api": ("API", "API"),
    "cookbook": ("Cookbook", "实战"),
}


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def translate(lang):
    return lambda en, zh: zh if lang == "zh-CN" else en


def rewrite(raw, source):
    """Resolve inside the checkout first, then map into the Pages subtree."""
    if (not raw or re.search(r"[\x00-\x20\\]", unquote(raw))
            or raw.startswith("/") or "%" in raw):
        raise ValueError(f"invalid URL {raw!r}")
    url = urlsplit(raw)
    if url.scheme == "https" and url.hostname and url.username is None:
        _ = url.port  # Also reject malformed ports during a standalone build.
        return raw
    if url.scheme or url.netloc or url.query or ":" in url.path:
        raise ValueError(f"expected relative or HTTPS link {raw!r}")
    if not url.path:
        return raw
    base = posixpath.dirname(source)
    target = posixpath.normpath(posixpath.join(base, url.path))
    if target.startswith("../") or target == "..":
        raise ValueError(f"link escapes checkout {raw!r}")
    if target.startswith(("docs/en/", "docs/zh-CN/")) and target.endswith(".md"):
        output = "site/" + target[:-3] + ".html"
    elif target.startswith("site/"):
        output = target
    else:
        kind = "tree" if (ROOT / target).is_dir() else "blob"
        output = f"{REPO}/{kind}/main/{target}"
    if output.startswith("site/"):
        output = posixpath.relpath(output, "site/" + base)
    return output + ("#" + url.fragment if url.fragment else "")


INLINE = re.compile(r"`([^`]+)`|\*\*(.+?)\*\*|\[([^\]]+)\]\(([^)]+)\)")


def inline(line, source):
    out = []
    pos = 0
    for match in INLINE.finditer(line):
        out.append(escape(line[pos:match.start()]))
        code, bold, label, url = match.groups()
        if code:
            out.append(f"<code>{escape(code)}</code>")
        elif bold:
            out.append(f"<strong>{inline(bold, source)}</strong>")
        else:
            out.append(f'<a href="{escape(rewrite(url, source))}">{inline(label, source)}</a>')
        pos = match.end()
    return "".join(out) + escape(line[pos:])


# Preserve whitespace and punctuation, including unmatched tokens. Never emit
# source bytes as markup, even for code in the trusted repository.
STRING = r'"(?:\\.|[^"\\])*"'
NUMBER = r"\b(?:0x[\da-fA-F_]+|\d[\d_]*(?:\.[\d_]+)?(?:[eE][+-]?\d+)?(?:[iuf]\d+)?)\b"
LEXERS = {
    "rust": re.compile(
        r"(?P<comment>//[^\n]*|/\*[\s\S]*?\*/)|"
        rf"(?P<string>r(?P<hashes>#*)\"[\s\S]*?\"(?P=hashes)|{STRING}|'(?:\\.|[^'\\])')|"
        rf"(?P<number>{NUMBER})|"
        r"(?P<keyword>\b(?:as|async|await|break|const|continue|crate|dyn|else|enum|"
        r"false|fn|for|if|impl|in|let|loop|match|mod|move|mut|pub|ref|return|self|"
        r"static|struct|super|trait|true|type|unsafe|use|where|while)\b)|"
        r"(?P<type>\b(?:[A-Z]\w*|str|bool|usize|isize|[uif]\d+)\b)|"
        r"(?P<call>\b[a-z_]\w*!?(?=\())"
    ),
    "json": re.compile(
        rf"(?P<key>{STRING}(?=\s*:))|(?P<string>{STRING})|"
        rf"(?P<number>{NUMBER})|(?P<keyword>\b(?:true|false|null)\b)"
    ),
    "toml": re.compile(
        rf"(?P<comment>#[^\n]*)|(?P<string>{STRING}|'[^'\n]*')|"
        r"(?P<key>^\[.+?\]|[\w.-]+(?=\s*=))|"
        rf"(?P<number>{NUMBER})|(?P<keyword>\b(?:true|false)\b)", re.M
    ),
}


def highlight(code, language):
    out, pos = [], 0
    if language in LEXERS:
        for match in LEXERS[language].finditer(code):
            out.append(escape(code[pos:match.start()]))
            out.append(f'<span class="tok-{match.lastgroup}">{escape(match[0])}</span>')
            pos = match.end()
    return "".join(out) + escape(code[pos:])


def table(headers, rows):
    header = "".join(f'<th scope="col">{cell}</th>' for cell in headers)
    body = "".join("<tr>" + "".join(f"<td>{c}</td>" for c in row) + "</tr>" for row in rows)
    return (f'<div class="table-wrap" tabindex="0"><table><thead><tr>{header}</tr></thead>'
            f'<tbody>{body}</tbody></table></div>')


def _prelude_allowlist_for_version(doc_version):
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    ws_version = manifest["workspace"]["package"]["version"]
    baseline = DOCS / "baselines" / doc_version / "prelude_allowlist.json"
    if doc_version != ws_version and baseline.is_file():
        return load(baseline)
    return load(SCRIPTS / "prelude_allowlist.json")


def render_page_source(page, lang, doc_version=None):
    tr = translate(lang)
    pid, title = page["id"], page["title"][lang]
    source = f"docs/{lang}/{pid}.md"
    lines = (ROOT / source).read_text(encoding="utf-8").splitlines()
    html, headings, records = [], [], []

    def section(level, key, name):
        if key:
            if any(h[1] == key for h in headings):
                raise ValueError(f"duplicate anchor {key}")
            headings.append((level, key, name))
            html.append(f'<h{level} id="{key}">{inline(name, source)}'
                        f'<a class="permalink" href="#{key}" aria-label="{tr("Link", "链接")} · {escape(name)}">#</a></h{level}>')
        records.append(dict(lang=lang, id=pid, anchor=key, title=title, heading=name.strip("`"),
                            keywords=page["keywords"], excerpt=""))

    def record(text):
        plain = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", text)
        records[-1]["excerpt"] += plain.replace("**", "") + " "

    if not lines or lines[0] != "# " + title:
        raise ValueError(f"{source}:1: expected # {title}")
    html.append(f"<h1>{escape(title)}</h1>")
    section(1, "", title)

    def cells(row):
        return re.split(r"(?<!\\)\|", row.strip()[1:-1])

    def formatted(cells):
        return [inline(c.strip().replace(r"\|", "|"), source) for c in cells]

    i = 1
    while i < len(lines):
        line = lines[i]
        start = i + 1
        i += 1
        if not line.strip():
            continue
        try:
            if anchor := re.fullmatch(r"<!-- anchor: ([a-z][a-z0-9-]*) -->", line):
                heading = re.fullmatch(r"(##|###) (.+)", lines[i])
                if not heading:
                    raise ValueError("expected H2 or H3")
                section(len(heading[1]), anchor[1], heading[2])
                i += 1
            elif re.fullmatch(r"<!-- example: [a-z][a-z0-9-]*; profile: [a-z]+ -->", line):
                if lines[i] != "```rust":
                    raise ValueError("expected Rust fence")
            elif line.startswith("```"):
                language = line[3:]
                if language not in (*LEXERS, "bash", "text"):
                    raise ValueError(f"unsupported fence {language}")
                end = lines.index("```", i)
                code = "\n".join(lines[i:end])
                record(code)
                html.append(f'<figure><figcaption>{language}'
                            f'<button class="copy" aria-live="polite">{tr("Copy", "复制")}</button>'
                            f'</figcaption><pre tabindex="0"><code>{highlight(code, language)}</code></pre></figure>')
                i = end + 1
            elif line.startswith("|") and line.endswith("|"):
                head = cells(line)
                dividers = cells(lines[i])
                if len(dividers) != len(head) or not all(re.fullmatch(r"\s*:?-+:?\s*", c) for c in dividers):
                    raise ValueError("expected table divider")
                i += 1
                rows = []
                while i < len(lines) and lines[i].startswith("|"):
                    row = cells(lines[i])
                    if len(row) != len(head) or not lines[i].endswith("|"):
                        raise ValueError(f"table columns do not match on line {i + 1}")
                    record(lines[i])
                    rows.append(formatted(row))
                    i += 1
                if not rows:
                    raise ValueError("empty table")
                html.append(table(formatted(head), rows))
            elif alert := re.fullmatch(r"> \[!(NOTE|TIP|WARNING)\]", line):
                kind = alert[1]
                label = tr(kind.title(), {"NOTE": "说明", "TIP": "提示", "WARNING": "注意"}[kind])
                content = []
                while i < len(lines) and lines[i].startswith("> "):
                    content.append(lines[i][2:])
                    i += 1
                if not content:
                    raise ValueError("empty alert")
                record(" ".join(content))
                html.append(f'<aside class="alert {kind.lower()}"><strong>{label}</strong>'
                            f'<p>{inline(" ".join(content), source)}</p></aside>')
            elif marker := re.match(r"(-|\d+\.) ", line):
                tag, pattern = ("ul", r"- ") if marker[1] == "-" else ("ol", r"\d+\. ")
                html.append(f"<{tag}>")
                i -= 1
                while i < len(lines) and (item := re.match(pattern, lines[i])):
                    record(lines[i])
                    html.append(f"<li>{inline(lines[i][item.end():], source)}</li>")
                    i += 1
                html.append(f"</{tag}>")
            elif re.match(r"^(?:\s|#|>|[|]|~~~|``|<!--|---|[*+] |!\[|\[[^]]+\]:)", line):
                raise ValueError(f"unsupported Markdown block {line[:50]!r}")
            else:
                paragraph = [line]
                while i < len(lines) and lines[i].strip() and not re.match(
                        r"^(?:\s|#|>|[|]|~~~|``|<!--|---|[*+-] |!\[|\d+\. |\[[^]]+\]:)", lines[i]):
                    paragraph.append(lines[i])
                    i += 1
                record(" ".join(paragraph))
                label = ' class="feature"' if line.startswith(("Features · ", "依赖 · ")) else ""
                html.append(f'<p{label}>{inline(" ".join(paragraph), source)}</p>')
        except (ValueError, IndexError) as error:
            raise ValueError(f"{source}:{start}: {error}") from error

    if pid == "api/prelude":
        section(2, "exports", tr("All prelude exports", "Prelude 全部导出"))
        rows = []
        allowlist = (
            _prelude_allowlist_for_version(doc_version)
            if doc_version
            else load(SCRIPTS / "prelude_allowlist.json")
        )
        for entry in allowlist:
            record(" ".join(entry["names"]))
            names = " ".join(f"<code>{escape(name)}</code>" for name in entry["names"])
            rows.append([escape(entry["group"]), escape(entry["source"]), escape(entry["feature"] or "—"), names])
        html.append(table([tr("Group", "分组"), tr("Source", "来源"), "Feature", tr("Exports", "导出")], rows))
    if pid == "api/rustdoc":
        section(2, "packages", tr("Crate sources and API", "各 crate 源码与 API"))
        from workspace_common import ARCHIVE_CRATES, workspace_version
        members = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["members"]
        source_ref = "main"
        if doc_version and doc_version != workspace_version():
            source_ref = "v" + doc_version
            members = [f"crates/{name}" for name in sorted(ARCHIVE_CRATES)]
        rows = []
        for member in members:
            crate = escape(posixpath.basename(member))
            record(crate)
            rows.append([f"<code>{crate}</code>",
                         f'<a href="{REPO}/blob/{escape(source_ref)}/{escape(member)}/src/lib.rs">src/lib.rs</a>'
                         f'<a data-crate="{crate.replace("-", "_")}" hidden>rustdoc ↗</a>'])
        html.append(table(["Crate", tr("Reference", "参考")], rows))

    for entry in records:
        entry["excerpt"] = unicodedata.normalize("NFKC", " ".join(entry["excerpt"].replace("`", "").split()))
    return "\n".join(html), headings, records


def layout(nav, page, lang, content):
    tr = translate(lang)
    root = "../" * (1 + page["id"].count("/")) if page else "./"
    title = escape(page["title"][lang]) if page else "Documentation · 开发者文档"
    version = escape(nav["version"])
    search = tr("Search docs", "搜索文档") if page else "Search / 搜索"
    other = "en" if lang == "zh-CN" else "zh-CN"
    switch = menu = drawers = top = ""
    if page:
        menu = (f'<button id="menu-toggle" aria-controls="drawer" aria-expanded="false" '
                f'aria-label="{tr("Menu", "目录")}">☰</button>')
        drawers = (f'<dialog id="drawer" aria-label="{tr("Menu", "目录")}">'
                   f'<button id="drawer-close">{tr("Close", "关闭")} ×</button></dialog>')
        switch = (f'<a id="lang-toggle" href="{root}{other}/{page["id"]}.html" '
                  f'hreflang="{other}" lang="{other}">{tr("中文", "EN")}</a>')
        for group, names in GROUPS.items():
            if group == "home":
                continue
            first = next(p for p in nav["pages"] if p["group"] == group)
            active = ' aria-current="true"' if group == page["group"] else ""
            top += f'<a href="{root}{lang}/{first["id"]}.html"{active}>{tr(*names)}</a>'
    return f"""<!doctype html>
<html lang="{lang}" data-root="{root}">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="{CSP}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} · Meneau {version}</title>
<link rel="icon" type="image/svg+xml" href="{root}../assets/logo.svg">
<link rel="stylesheet" href="{root}assets/docs.css">
<script src="{root}assets/docs.js"></script>
<script defer src="{root}assets/search-index.js"></script>
</head>
<body>
<a class="skip" href="#main">{tr("Skip to content", "跳到正文")}</a>
<header><div class="bar">
{menu}
<a class="brand" href="{root}../index.html"><img src="{root}../assets/logo.svg" width="32" height="32" alt="">Meneau</a>
<a class="version" href="{root}index.html">{version}</a>
<nav class="sections" aria-label="{tr("Sections", "分类")}">{top}</nav>
<button id="search-toggle" aria-label="{search}" aria-haspopup="dialog"><span>{search}</span><kbd>Ctrl K</kbd></button>
{switch}
<button id="theme-toggle" aria-label="{tr("Change theme", "切换主题")}"></button>
</div></header>
{content}
{drawers}
<dialog id="search" aria-label="{search}">
<div class="search-box">
<input type="search" id="query" autocomplete="off" placeholder="{search}" aria-label="{search}" role="combobox" aria-expanded="true" aria-controls="results" aria-autocomplete="list">
<button id="search-close" aria-label="{tr("Close", "关闭")}">Esc</button>
</div>
<div id="results" role="listbox" aria-label="{search}"></div>
<footer>↑ ↓ {tr("Navigate", "选择")}　↵ {tr("Open", "打开")}　Esc {tr("Close", "关闭")}</footer>
</dialog>
</body>
</html>
"""


def localized_page(nav, page, lang):
    tr = translate(lang)
    body, headings, entries = render_page_source(page, lang, nav.get("version"))
    pages, group = nav["pages"], page["group"]
    base = "../" * page["id"].count("/")

    def link(p, label="", attr=""):
        return f'<a href="{base}{p["id"]}.html"{attr}>{label}{escape(p["title"][lang])}</a>'

    links = link(pages[0], attr=' aria-current="page"' if group == "home" else "")
    for key, names in GROUPS.items():
        if key == "home":
            continue
        opened = " open" if key == group or (group == "home" and key == "guide") else ""
        links += f"<details{opened}><summary>{tr(*names)}</summary>"
        for item in pages:
            if item["group"] == key:
                links += link(item, attr=' aria-current="page"' if item == page else "")
        links += "</details>\n"
    position = pages.index(page)
    neighbors = ""
    if position:
        neighbors += link(pages[position - 1], f'<small>← {tr("Previous", "上一篇")}</small>', ' rel="prev"')
    if position + 1 < len(pages):
        neighbors += link(pages[position + 1], f'<small>{tr("Next", "下一篇")} →</small>', ' rel="next"')
    anchors = "".join(
        f'<a href="#{key}" data-level="{level}">{escape(text.replace("`", ""))}</a>'
        for level, key, text in headings
    )
    here = tr("On this page", "本页目录")
    menu = tr("Documentation", "文档目录")
    crumb = tr(*GROUPS[group])
    content = f"""<div class="layout">
<div id="rail">
<nav id="sidebar" aria-label="{menu}">{links}</nav>
</div>
<main id="main">
<details id="compact-toc"><summary>{here}</summary>{anchors}</details>
<div class="crumb"><a href="{base}index.html">Meneau</a> / <b>{crumb}</b></div>
<article>
{body}
</article>
<a class="source" href="{REPO}/blob/main/docs/{lang}/{page["id"]}.md">{tr("View Markdown on GitHub", "在 GitHub 查看 Markdown 源文")} ↗</a>
<nav class="pager" aria-label="{tr("More pages", "继续阅读")}">{neighbors}</nav>
</main>
<nav id="toc" aria-label="{here}"><strong>{here}</strong>{anchors}</nav>
</div>"""
    return layout(nav, page, lang, content), entries


def landing(nav):
    cards = []
    for lang in nav["locales"]:
        tr = translate(lang)
        text = tr("Build your first window, compose views and trace an edit from input to paint.",
                  "从创建窗口和组合视图开始，追踪一次编辑从输入到绘制的全过程。")
        cards.append(f"""<section lang="{lang}">
<h2><a href="{lang}/index.html">{tr("English", "简体中文")} <span>→</span></a></h2>
<p>{text}</p>
<nav aria-label="{tr("Quick links", "快速链接")}">
<a href="{lang}/guide/getting-started.html">{tr("Get started", "快速开始")}</a>
<a href="{lang}/components/basic.html">{tr("Controls", "控件手册")}</a>
<a href="{lang}/api/crates.html">{tr("Crate map", "模块地图")}</a>
</nav>
</section>""")
    content = f"""<main id="main" class="landing">
<div class="eyebrow">Rust · Meneau {escape(nav["version"])}</div>
<h1>Developer docs <span lang="zh-CN">开发者文档</span></h1>
<div class="languages">{"".join(cards)}</div>
</main>"""
    return layout(nav, None, "en", content)


def build():
    nav = load(DOCS / "nav.json")
    if nav["locales"] != ["en", "zh-CN"]:
        raise ValueError("unexpected locales")
    ids = [p["id"] for p in nav["pages"]]
    if len(ids) != len(set(ids)) or not ids or ids[0] != "index":
        raise ValueError("invalid navigation")
    for page in nav["pages"]:
        pid = page["id"]
        if (not re.fullmatch(r"index|[a-z]+/[a-z][a-z0-9-]*", pid)
                or page["group"] != ("home" if pid == "index" else pid.split("/")[0])):
            raise ValueError(f"invalid page {pid!r}")

    files = {"index.html": landing(nav)}
    entries = []
    for lang in nav["locales"]:
        for page in nav["pages"]:
            html, records = localized_page(nav, page, lang)
            files[f'{lang}/{page["id"]}.html'] = html
            entries.extend(records)
    for name in ("docs.css", "docs.js"):
        files["assets/" + name] = (SCRIPTS / "docs_assets" / name).read_text(encoding="utf-8")
    index = json.dumps(entries, ensure_ascii=False, separators=(",", ":"))
    files["assets/search-index.js"] = "window.MENEAU_DOCS_INDEX = " + index.replace("<", r"\u003c") + ";\n"
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail on missing, stale or extra files")
    args = parser.parse_args()
    files = build()
    existing = {p.relative_to(OUT).as_posix() for p in OUT.rglob("*") if p.is_file()}
    problems = ["unexpected " + path for path in sorted(existing - files.keys())]
    for name, content in files.items():
        path = OUT / name
        # Git checkouts on Windows can normalize text files to CRLF.
        if name in existing and path.read_text(encoding="utf-8") == content:
            continue
        if args.check:
            problems.append("missing or stale " + name)
        else:
            path.parent.mkdir(exist_ok=True, parents=True)
            path.write_text(content, encoding="utf-8", newline="\n")
    if problems:
        sys.exit("\n".join(problems))
    print(f"{'Checked' if args.check else 'Built'} {len(files)} files in site/docs")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as exc:
        sys.exit(str(exc))
