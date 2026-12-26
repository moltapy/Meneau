"""Build the bilingual 0.4 portal with the local Rust toolchain."""

import argparse
import json
import os
import re
import shutil
import subprocess
import tomllib
import zipfile
from html import escape as esc
from html import unescape
from html.parser import HTMLParser
from pathlib import Path
from textwrap import dedent
from urllib.parse import unquote

from api_compat import LEVELS, level
from build_docs import highlight, table

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "docs/portal"
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
OUT = ROOT / "target/portal-0.4"
EXAMPLES = ROOT / "crates/meneau/examples"
PROGRAMS = {p.stem: p for p in sorted((SRC / "programs").glob("*.rs"))}
MANIFEST = (SRC / "programs/Cargo.toml").read_text(encoding="utf-8")
REPO = "https://github.com/moltapy/Meneau"
STABLE = "https://moltapy.github.io/Meneau/0.3.1/"
EXAMPLES_MAP = {
    "controls": "controls.rs",
    "gallery": "gallery.rs",
    "workbench": "workbench.rs",
    "editor": "editor/main.rs",
    "gpu_studio": "gpu_studio/main.rs",
    "mesh": "gpu_studio/mesh.rs",
}
LOCALES = ("zh", "en")


def read(path):
    return path.read_text(encoding="utf-8")


def write(path, text):
    path.parent.mkdir(exist_ok=True, parents=True)
    path.write_text(text, encoding="utf-8", newline="\n")


def cargo(*args):
    subprocess.run(
        ["cargo", *args],
        cwd=ROOT,
        check=True,
        env=dict(os.environ, CARGO_TARGET_DIR=str(TARGET)),
    )


def starter(test):
    folder = ROOT / "target/portal-consumer"
    files = {"Cargo.toml": MANIFEST, "README.md": read(SRC / "programs/README.md")}
    files.update({f"src/bin/{name}.rs": read(src) for name, src in PROGRAMS.items()})
    files["examples/cards.rs"] = CARDS
    if test:
        for name, code in files.items():
            if name == "Cargo.toml":
                code = code.replace('version = "0.4.0"', 'path = "../../crates/meneau"')
            write(folder / name, code)
        shutil.copyfile(ROOT / "Cargo.lock", folder / "Cargo.lock")
        cargo(
            "test", "--offline", "--manifest-path", str(folder / "Cargo.toml"), "--bins"
        )
        cargo(
            "run",
            "--locked",
            "--offline",
            "--manifest-path",
            str(folder / "Cargo.toml"),
            "--example",
            "cards",
            "--",
            str(OUT),
            *LABELS,
        )
        cargo(
            "run", "--locked", "--offline", "--manifest-path", str(folder / "Cargo.toml"),
            "--bin", "rich", "--", "--preview", str(OUT / "rich.png"),
        )
    # The local check uses path dependencies. Registry users resolve their own lockfile.
    with zipfile.ZipFile(OUT / "meneau-lab.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        for name, code in files.items():
            archive.writestr("meneau-lab/" + name, code)


def render_examples():
    cargo(
        "build",
        "--locked",
        "-p",
        "meneau",
        "--no-default-features",
        "--features",
        "window,software,ui-testing",
        "--example",
        "gallery",
        "--example",
        "workbench",
        "--example",
        "controls",
    )
    for page, exe, flags in [
        ("gallery", "gallery", []),
        ("collections", "gallery", ["--collections"]),
        ("menus", "gallery", ["--menu"]),
        ("dock", "workbench", []),
        ("timer", "controls", []),
    ]:
        binary = TARGET / "debug/examples" / (exe + (".exe" if os.name == "nt" else ""))
        subprocess.run(
            [str(binary), *flags, f"--preview={OUT / (page + '.png')}"],
            check=True,
            cwd=ROOT,
        )


GROUPS = [
    ("开始学习", "Start here", "intro install first checklist thinking"),
    (
        "构建界面",
        "Build a UI",
        "composition controls-guide layout style rich locale actions forms menus keyboard",
    ),
    ("应用数据", "Manage data", "state effects lists tables editing"),
    ("进阶指南", "Go deeper", "regions workspace windows graphics performance"),
    (
        "测试与交付",
        "Test and ship",
        "testing inspector features stability migration troubleshooting status",
    ),
]
NAMES = " ".join(g[2] for g in GROUPS).split()
MODULES = {
    "widgets": ("界面控件", "Widgets", "composition"),
    "view": ("应用投影", "Projection", "state"),
    "desktop": ("原生宿主", "Desktop", "windows"),
    "kernel": ("内核", "Kernel", "regions"),
    "editor": ("编辑器", "Editor", "editing"),
    "test": ("无头测试", "Testing", "testing"),
    "devtools": ("诊断", "Diagnostics", "inspector"),
    "theme": ("主题", "Theme", "style"),
    "core": ("基础类型", "Core types", "thinking"),
    "window": ("窗口", "Windowing", "windows"),
    "render": ("渲染器", "Rendering", "graphics"),
    "text": ("文字排版", "Typography", "editing"),
    "config": ("配置", "Configuration", "features"),
    "i18n": ("本地化", "Localization", "locale"),
}
DEMOS = {
    "hello": ("计数器", "Counter"),
    "rich": ("富文本与 Markdown", "Rich text and Markdown"),
    "checklist": ("任务清单", "Checklist"),
    "settings": ("偏好设置", "Preferences"),
    "rows": ("百万行列表", "One million rows"),
    "locale": ("语言与复数", "Languages and plurals"),
    "edit": ("组合输入", "Text composition"),
    "regions": ("跳过重复投影", "Skip unchanged views"),
    "panes": ("原子拆分", "Split a pane"),
    "snapshot": ("键盘与快照", "Keyboard and snapshots"),
    "controls": ("计时器", "Timer"),
    "gallery": ("控件库", "Gallery"),
    "workbench": ("工作台", "Workbench"),
    "editor": ("双窗编辑器", "Two editors"),
    "gpu_studio": ("GPU 视口", "GPU viewport"),
    "mesh": ("网格插件", "Mesh plugin"),
}
SEARCH = []
PAGES = {}
API = {}
CONTROL_NOTES = tomllib.loads(read(SRC / "controls.toml"))
LANG = "zh"


def tr(zh, en):
    return zh if LANG == "zh" else en


def url(key, lang=None):
    lang = lang or LANG
    page, anchor, fragment = key.partition("#")
    prefix = "" if lang == "zh" else "en-"
    return prefix + ("index" if page == "home" else page) + ".html" + anchor + fragment


def link(key, label, cls=""):
    return f'<a class="{cls}" href="{url(key)}">{esc(label)}</a>'


def code(text, kind="rust", title=None):
    text = text.strip("\n")
    return (
        f'<div class="code"><div><span>{esc(title or kind.upper())}</span>'
        f'<button type="button" data-copy>{tr("复制", "Copy")}</button></div>'
        f'<pre tabindex="0"><code>{highlight(text, kind)}</code></pre></div>'
    )


def plain(raw):
    return " ".join(unescape(re.sub("<[^>]+>", "", raw)).split())


def declaration(raw):
    # Preserve Rust layout and exclude the expandable rustdoc UI from copied code.
    raw = re.sub(r"<summary\b[^>]*>.*?</summary>", "", raw, flags=re.DOTALL)
    return unescape(re.sub("<[^>]+>", "", raw.replace("</div>", "\n"))).strip()


def rustdoc():
    # Read the public declarations of this workspace only, excluding dependency impls.
    catalog = {}
    for module in MODULES:
        root = (
            TARGET / "doc" / ("meneau" if module == "desktop" else "meneau_" + module)
        )
        if module == "desktop":
            root /= "desktop"
        for p in sorted(root.rglob("*.html")):
            parts = p.stem.split(".")
            if len(parts) != 2 or parts[0] not in (
                "struct",
                "trait",
                "enum",
                "fn",
                "type",
                "constant",
                "macro",
            ):
                continue
            raw = read(p)
            decl = re.search(
                r'<pre class="rust item-decl"><code>(.*?)</code></pre>', raw, re.DOTALL
            )
            if not decl:
                continue
            path = "::".join((module, *p.relative_to(root).parts[:-1], parts[1]))
            key = "ref-" + path.replace("::", "-")
            intro = re.search(
                r'class="toggle top-doc".*?class="docblock"><p>(.*?)</p>',
                raw,
                re.DOTALL,
            )
            methods = {}
            for m in re.finditer(
                r'<section id="(?:ty)?method\.([\w_]+)" class="method">.*?<h4 class="code-header">(.*?)</h4></section>(?:</summary><div class="docblock"><p>(.*?)</p>)?',
                raw,
                re.DOTALL,
            ):
                name, sig, note = m.groups()
                sig = plain(sig)
                if not sig.startswith("pub ") and parts[0] != "trait":
                    continue
                if (
                    'class="src ' in m[0]
                    and "/src/" in m[0]
                    and "/src/meneau" not in m[0]
                ):
                    continue
                methods.setdefault(name, (sig, plain(note or "")))
            catalog[key] = (
                path,
                parts[0],
                declaration(decl[1]),
                plain(intro[1]) if intro else "",
                methods,
            )
    for module in MODULES:
        if not any(k.startswith("ref-" + module + "-") for k in catalog):
            raise ValueError("No rustdoc declarations for " + module)
    if "on_value_change" not in catalog["ref-widgets-Slider"][4]:
        raise ValueError("Stale rustdoc output. Run the full build.")
    return catalog


def inline(line):
    def sub(m):
        text, strong, title, target = m.groups()
        if text:
            return "<code>" + esc(text) + "</code>"
        if strong:
            return "<strong>" + esc(strong) + "</strong>"
        if target == "starter":
            return f'<a download href="meneau-lab.zip">{esc(title)} ↓</a>'
        if target == "stable":
            return f'<a href="{STABLE}">{esc(title)} ↗</a>'
        if not re.fullmatch(r"[\w#-]+", target):
            raise ValueError(target)
        return link(target, title)

    out, i = "", 0
    for m in re.finditer(r"`([^`]+)`|\*\*(.+?)\*\*|\[([^\]]+)\]\(([^)]+)\)", line):
        out += esc(line[i : m.start()]) + sub(m)
        i = m.end()
    return out + esc(line[i:])


def load_pages(lang):
    pages = {}
    for chunk in re.split(r"(?m)^# ", read(SRC / (lang + ".guide")))[1:]:
        header, desc, body = chunk.strip().split("\n", 2)
        slug, title = header.split(" ", 1)
        if slug in pages or not desc or body.count("## ") < 2:
            raise ValueError("Invalid chapter " + header)
        pages[slug] = title, desc, body
    if list(pages) != NAMES:
        raise ValueError(f"{lang}: expected {NAMES}, found {list(pages)}")
    controls = re.findall(r"(?m)^@controls (.+)$", pages["controls-guide"][2])
    if sorted(" ".join(controls).split()) != sorted(CONTROL_NOTES["WidgetExt"]):
        raise ValueError("The control finder must cover every builder exactly once")
    return pages


def add_search(key, title, group, keywords=""):
    SEARCH.append([url(key), title, group, keywords])


def cmd(name):
    if name in PROGRAMS:
        return "cargo run --bin " + name
    if name == "mesh":
        name = "gpu_studio"
    flags = " --features ui-testing" if name == "gallery" else ""
    return "cargo run --locked -p meneau" + flags + " --example " + name


def example(name):
    return link(
        "example-" + name,
        tr("查看完整示例", "Open example") + " · " + tr(*DEMOS[name]) + " →",
        "more",
    )


def listing(name):
    return read(PROGRAMS[name] if name in PROGRAMS else EXAMPLES / EXAMPLES_MAP[name])


def illustration(name, alt):
    return (
        f'<figure><a href="{name}.png"><img loading="lazy" src="{name}.png" alt="{esc(alt)}"></a>'
        f"<figcaption>{esc(alt)} · {tr('Meneau 原生渲染', 'Rendered by Meneau')}</figcaption></figure>"
    )


def exercise(line):
    question, *answers, why = line.split("|")
    if len(answers) < 2 or sum(a.startswith("*") for a in answers) != 1:
        raise ValueError(line)
    opts = "".join(
        f'<button data-answer="{int(a.startswith("*"))}">{esc(a.lstrip("*"))}</button>'
        for a in answers
    )
    return (
        f'<section class="quiz"><small>{tr("检查理解", "Check your understanding")}</small>'
        f'<h3>{esc(question)}</h3>{opts}<p role="status" data-why="{esc(why)}"></p></section>'
    )


def excerpt(name, first, last, marker=""):
    snippet = listing(name).splitlines()[first - 1 : last]
    text = dedent("\n".join(snippet))
    if (
        first < 1
        or last < first
        or len(snippet) != last - first + 1
        or marker not in text
    ):
        raise ValueError(f"Review {name} lines {first}–{last} for {marker}")
    return code(text, "rust", f"{name}.rs · L{first}–{last}") + example(name)


def playground():
    source = listing("hello")
    start = source.index('ui.button("Add")')
    end = source.index(",", source.index(".on_click(Action::Add)", start))
    template = source[:start] + "__BUTTON__" + source[end:]
    fields = ""
    for name, label, values, initial in [
        ("variant", tr("变体", "Variant"), ["primary", "standard", "ghost"], "primary"),
        ("height", tr("高度", "Height"), ["32", "40", "48"], "40"),
        ("padding", tr("水平内边距", "Padding X"), ["12", "20", "28"], "20"),
    ]:
        opts = "".join(
            f"<option {'selected' if x == initial else ''}>{x}</option>" for x in values
        )
        fields += f'<label>{label}<select name="{name}" data-start="{initial}">{opts}</select></label>'
    toggles = "".join(
        f'<label><input type="checkbox" name="{name}" {checked}>{label}</label>'
        for name, label, checked in [
            ("icon", tr("图标", "Icon"), "checked"),
            ("pill", tr("全圆角", "Pill"), "checked"),
            ("disabled", tr("禁用", "Disabled"), ""),
            ("full", tr("完整程序", "Full program"), ""),
        ]
    )
    return f"""<div data-lab><div class="lab-panel"><div class="lab-stage">
<button class="try-button primary">＋ Add</button><output aria-live="polite">0</output></div>
<div class="lab-grid">{fields}</div><div class="lab-fields">{toggles}</div>
<div class="lab-foot"><small>{tr("网页模拟 · 真实外观以原生程序为准", "Browser simulation · run natively to check appearance")}</small>
<button class="restore">↺ {tr("还原", "Restore")}</button></div></div>
<template>{esc(template)}</template>{code(source[start:end], "rust")}</div>"""


def chapter(slug, page):
    title, summary, raw = page
    lines = iter(raw.splitlines())
    toc, blocks = [], []
    sections = re.split(r"(?m)^## ", raw)
    add_search(
        slug,
        title,
        tr("指南", "Guide"),
        summary + " " + " ".join(re.findall(r"`([^`]+)`", raw)),
    )
    for line in lines:
        if not line.strip():
            continue
        if line.startswith("## "):
            title2, ident = line[3:], "s" + str(len(toc) + 1)
            toc.append((ident, title2))
            section = sections[len(toc)]
            keywords = " ".join(
                row for row in section.splitlines()[1:] if not row.startswith("@")
            )
            add_search(slug + "#" + ident, title2, title, keywords)
            blocks.append(heading(ident, title2))
        elif line.startswith("```"):
            text = []
            for row in lines:
                if row == "```":
                    break
                text.append(row)
            else:
                raise ValueError(slug)
            if line[3:] == "rust":
                raise ValueError("Embed Rust from a tested source file")
            blocks.append(code("\n".join(text), line[3:]))
        elif line.startswith("|"):
            rows = [line]
            for row in lines:
                if not row:
                    break
                if not row.startswith("|"):
                    raise ValueError(row)
                rows.append(row)
            cells = [[inline(v.strip()) for v in r.strip("|").split("|")] for r in rows]
            blocks.append(table(cells[0], cells[2:]))
        elif line.startswith("@"):
            op, _, value = line.partition(" ")
            if op == "@program":
                blocks.append(
                    code(listing(value), "rust", value + ".rs") + example(value)
                )
            elif op == "@slice":
                name, first, last = value.split()
                blocks.append(excerpt(name, int(first), int(last)))
            elif op == "@image":
                blocks.append(illustration(*value.split(" ", 1)))
            elif op == "@manifest":
                blocks.append(code(MANIFEST, "toml", "Cargo.toml"))
            elif op == "@demo":
                blocks.append(demo(value))
            elif op == "@quiz":
                blocks.append(exercise(value))
            elif op == "@api":
                chips = "".join(
                    link("ref-" + key, key.replace("-", "::")) for key in value.split()
                )
                blocks.append('<div class="chips">' + chips + "</div>")
            elif op == "@playground":
                blocks.append(playground())
            elif op == "@controls":
                key = "ref-widgets-WidgetExt"
                rows = [
                    [
                        link(key + "#method-" + m, "ui." + m),
                        esc(tr(CONTROL_NOTES["WidgetExt"][m], API[key][4][m][1])),
                    ]
                    for m in value.split()
                ]
                blocks.append(table([tr("方法", "Method"), tr("用途", "Use")], rows))
            elif op == "@example":
                blocks.append(example(value))
            else:
                raise ValueError(line)
        elif line.startswith("> "):
            blocks.append('<aside class="note">' + inline(line[2:]) + "</aside>")
        else:
            blocks.append("<p>" + inline(line) + "</p>")
    i = NAMES.index(slug)
    nav = ""
    if i:
        nav += link(NAMES[i - 1], "← " + PAGES[NAMES[i - 1]][0])
    if i + 1 < len(NAMES):
        nav += link(NAMES[i + 1], PAGES[NAMES[i + 1]][0] + " →")
    return article(
        slug,
        title,
        summary,
        "".join(blocks) + '<nav class="turn">' + nav + "</nav>",
        toc,
        "learn",
    )


def heading(key, title):
    return f'<h2 id="{key}"><a href="#{key}">{esc(title)}<span aria-hidden="true"> #</span></a></h2>'


def demo(kind):
    reset = tr("重置", "Reset")
    if kind == "checklist":
        tasks = tr(
            ["设计界面布局", "连接控件动作", "测试键盘操作"],
            ["Design the layout", "Connect actions", "Test keyboard input"],
        )
        rows = "".join(
            f'<label><input type="checkbox" {"checked" if i == 0 else ""}><span>{s}</span></label>'
            for i, s in enumerate(tasks)
        )
        content = (
            f'<div class="tasks">{rows}</div><progress value="1" max="3"></progress>'
        )
    elif kind == "settings":
        content = f'<label>{tr("不透明度", "Opacity")} <input type="range" min="0" max="100" step="5" value="0"></label>'
    elif kind == "hello":
        content = '<button class="add">＋ Add</button>'
    else:
        raise ValueError(kind)
    return f"""<div class="demo" data-demo="{kind}">
<div class="demohead"><strong>{tr(*DEMOS[kind])}</strong><output aria-live="polite"></output></div>
{content}<div class="demofoot"><small>{tr("网页交互演示", "Browser simulation")}</small><button class="reset">↺ {reset}</button></div></div>"""


def brand():
    return f'<a class="brand" href="{url("home")}"><img src="logo.svg" alt="" width="32" height="32">Meneau</a>'


def topbar(key, active):
    tabs = [
        (tr("指南", "Learn"), "intro", "learn"),
        (tr("示例", "Examples"), "examples", "examples"),
        (tr("控件", "Controls"), "catalog", "catalog"),
        ("API", "api", "api"),
        (tr("迁移", "Migration"), "migration", "migration"),
    ]
    nav = "".join(
        link(slug, label, "current" if tab == active else "")
        for label, slug, tab in tabs
    )
    switch = url(key, tr("en", "zh"))
    return f"""<a href="#main" class="skip">{tr("跳到正文", "Skip to content")}</a>
<header><div class="bar">{brand()}<details class="versions"><summary>0.4 <b>STABLE</b>⌄</summary>
<div>{link("status", tr("0.4.0 · 稳定版", "0.4.0 · Stable"))}<a href="{STABLE}">{tr("0.3.1 · 历史文档", "0.3.1 · Archive")} ↗</a></div></details>
<nav>{nav}</nav>
<button class="find" data-search aria-label="{tr("搜索", "Search")}"><svg viewBox="0 0 24 24"><circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/></svg><span>{tr("搜索文档", "Search docs")}</span><kbd>Ctrl K</kbd></button>
<a data-lang href="{switch}" hreflang="{tr("en", "zh-CN")}">{tr("EN", "中文")}</a>
<button data-theme aria-label="{tr("切换配色", "Change theme")}">◐</button>
<a class="repo" href="{REPO}" aria-label="GitHub"><svg viewBox="0 0 24 24"><path d="M7 21v-3c-3 1-4-2-5-2m15 5v-3c0-1-1-2-1-2 4-1 6-3 6-7 0-2-1-3-2-4 0-1 0-2-.5-3-1 0-3 1-4 2a14 14 0 0 0-7 0C7 3 5 2 4 2c-.5 1-.5 2 0 3-1 1-2 2-2 4 0 4 2 6 6 7 0 0-1 1-1 2"/></svg></a>
<button class="hamb" data-menu aria-expanded="false" aria-label="{tr("导航", "Navigation")}">☰</button>
</div></header><nav class="mobile" hidden>{nav}{link("status", tr("版本状态", "Release status"))}</nav>"""


def shell(key, title, summary, content, active):
    html = f"""<!doctype html>
<html lang="{tr("zh-CN", "en")}"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="robots" content="noindex,nofollow">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self'; img-src 'self'; style-src 'self'; base-uri 'none'; form-action 'none'">
<title>{esc(title)} · Meneau 0.4</title><meta name="description" content="{esc(summary)}">
<link rel="icon" href="logo.svg"><link rel="alternate" hreflang="{tr("en", "zh-CN")}" href="{url(key, tr("en", "zh"))}">
<script src="theme.js"></script><link rel="stylesheet" href="site.css">
<script src="{LANG}-index.js" defer></script><script src="site.js" defer></script></head>
<body>{topbar(key, active)}{content}
<dialog aria-label="{tr("搜索文档", "Search docs")}"><div class="search-head">
<input type="search" id="query" autocomplete="off" aria-label="{tr("搜索词", "Search term")}" placeholder="{tr("输入主题、控件或方法名…", "Find topics, types or methods…")}"><button data-close>Esc</button></div>
<div role="status" id="count"></div><div id="results"></div><div class="hints">↑ ↓ {tr("选择", "Move")}　 ↵ {tr("打开", "Open")}　 Esc {tr("关闭", "Close")}</div></dialog>
<div class="notice" role="status"></div></body></html>"""
    write(OUT / url(key), html)


def sidebar(key, active):
    parts = []
    if active == "learn":
        for zh, en, names in GROUPS:
            items = [(n, PAGES[n][0]) for n in names.split()]
            parts.append((tr(zh, en), items))
    if active == "api":
        parts.append(
            (tr("参考手册", "Reference"), [("api", tr("API 索引", "API index"))])
        )
        parts.append((tr("模块", "Modules"), [("api-" + m, m) for m in MODULES]))
    if active == "examples":
        parts = [
            (
                tr("代码示例", "Examples"),
                [("examples", tr("全部示例", "All examples"))],
            ),
            (
                tr("入门工程", "Starter project"),
                [("example-" + k, tr(*v)) for k, v in DEMOS.items() if k in PROGRAMS],
            ),
            (
                tr("仓库示例", "In the repo"),
                [
                    ("example-" + k, tr(*v))
                    for k, v in DEMOS.items()
                    if k not in PROGRAMS
                ],
            ),
        ]
    out = ""
    for label, items in parts:
        out += "<h3>" + label + "</h3>"
        for item, name in items:
            selected = key == item or (
                item.startswith("api-") and key.startswith("ref-" + item[4:] + "-")
            )
            out += link(item, name, "selected" if selected else "")
    return f'<nav class="sidebar" id="chapters" aria-label="{tr("章节", "Chapters")}">{out}</nav>'


def article(key, title, desc, body, toc, active):
    group = {
        "learn": tr("开发指南", "Guide"),
        "api": "API",
        "examples": tr("示例", "Examples"),
    }[active]
    parent = {"learn": "intro", "api": "api", "examples": "examples"}[active]
    jump = "".join(f'<a href="#{anchor}">{esc(label)}</a>' for anchor, label in toc)
    more = '<a href="#main">↑ ' + tr("回到顶部", "Top") + "</a>"
    breadcrumb = link(parent, group)
    if key.startswith("ref-"):
        mod = key.split("-")[1]
        breadcrumb += " / " + link("api-" + mod, mod)
    source = f"{LANG}-guide.txt"
    foot = (
        f'<a href="{source}">{tr("查看文档源码", "View guide source")} ↗</a>'
        if active == "learn"
        else ""
    )
    content = f"""<div class="layout"><button class="chapters" aria-controls="chapters" aria-expanded="false">☷　{tr("目录", "Chapters")}　⌄</button>
{sidebar(key, active)}
<main id="main" class="doc"><div class="crumb">{breadcrumb} <span>/</span> 0.4.0 · {tr("稳定版", "Stable")}</div>
<h1>{esc(title)}</h1><p class="lede">{esc(desc)}</p>
{body}<footer>{foot}{more}</footer></main>
<aside class="toc"><strong>{tr("本页内容", "On this page")}</strong>{jump}{more}</aside></div>"""
    shell(key, title, desc, content, key if key in ("migration", "catalog") else active)


# Keep practical examples close to the declaration. Markers catch shifted ranges.
USAGE = {
    "widgets::Button": ("controls", 24, 31, ".button("),
    "widgets::Icon": ("controls", 24, 31, "Icon::Play"),
    "widgets::WidgetExt": ("hello", 14, 29, "ui.button("),
    "widgets::Slider": ("controls", 49, 54, "on_value_change"),
    "widgets::Stack": ("controls", 39, 48, ".row("),
    "widgets::Text": ("rich", 10, 13, ".accent("),
    "widgets::rich": ("rich", 15, 17, "rich!("),
    "widgets::RichText": ("rich", 15, 17, "rich!("),
    "widgets::SpanStyle": ("rich", 23, 29, ".styled("),
    "widgets::DataGrid": ("gallery", 159, 175, "ui.table("),
    "widgets::VirtualListSource": ("rows", 16, 34, "VirtualListSource"),
    "widgets::GridAction": ("gallery", 357, 370, "GridAction::Sort"),
    "widgets::PopupAnchor": ("gallery", 303, 315, "PopupAnchor"),
    "view::ViewBuilder": ("hello", 14, 29, "ViewBuilder"),
    "view::AppProjection": ("hello", 10, 37, "impl AppProjection"),
    "view::Subscription": ("controls", 135, 138, "Subscription::every"),
    "view::Region": ("regions", 4, 19, "Region::<"),
    "view::Command": ("settings", 59, 66, "Command::Clipboard"),
    "view::CommandQueueExt": ("settings", 38, 44, "q.copy_text"),
    "view::PaneGraph": ("panes", 6, 20, "PaneGraph::single"),
    "view::DockOp": ("panes", 6, 20, "DockOp"),
    "desktop::SingleWindow": ("hello", 39, 41, "SingleWindow"),
    "desktop::DesktopProgram": ("workbench", 465, 493, "fn observe"),
    "desktop::Graphics": ("gpu_studio", 245, 265, "Graphics::new"),
    "editor::TextBuffer": ("edit", 3, 19, "TextBuffer"),
    "theme::Theme": ("settings", 47, 57, "Theme::light"),
    "render::GpuRenderer": ("gpu_studio", 374, 393, "draw_viewport"),
    "test::Session": ("snapshot", 3, 23, "Session::new"),
    "i18n::Localizer": ("locale", 3, 21, "Localizer"),
}


CARDS = read(SRC / "cards.rs")
LABELS = CONTROL_NOTES.pop("Labels")
CATALOG_GROUPS = [
    ("commands", "按钮与命令", "Actions"),
    ("forms", "表单与导航", "Forms & navigation"),
    ("layout", "布局与间距", "Layout"),
    ("content", "内容与反馈", "Content & feedback"),
    ("collections", "数据展示", "Data display"),
    ("overlays", "菜单与浮层", "Menus & overlays"),
]


def card_snippets():
    # Keep snippets tied to the compiled branches in the preview executable.
    result = {}
    for name, raw in re.findall(
        r'^        "(\w+)" => (.*?)(?=^        (?:"\w+"|_) =>)',
        CARDS,
        re.MULTILINE | re.DOTALL,
    ):
        snippet = dedent("        " + raw.rstrip().removesuffix(",")).replace(
            "ui\n    .", "ui.", 1
        )
        if not re.search(r"\." + name + r"\(", snippet):
            raise ValueError("Incorrect card example for " + name)
        if re.search(r"\bt\.", snippet):
            snippet = "let t = ui.theme();\n" + snippet
        result[name] = snippet
    if (
        result.keys() != LABELS.keys()
        or LABELS.keys() != CONTROL_NOTES["WidgetExt"].keys()
    ):
        raise ValueError(
            "Each WidgetExt method needs a bilingual label and native preview"
        )
    return result


def card_image(name):
    return "".join(
        f'<img class="preview-{mode}" src="control-{name}-{mode}.png" width="288" height="154" alt="">'
        for mode in ("light", "dark")
    )


def control_detail(name, title, group, label, snippet, siblings):
    key = "control-" + name
    signature, english = API["ref-widgets-WidgetExt"][4][name]
    desc = tr(CONTROL_NOTES["WidgetExt"][name], english)
    add_search(
        key, title, tr("控件", "Controls"), " ".join([name, *LABELS[name], label, desc])
    )
    back = link("catalog#" + group, "← " + label, "more")
    links = link(
        "ref-widgets-WidgetExt#method-" + name, "WidgetExt::" + name + " →", "more"
    )
    if name == "button":
        links += link(
            "controls-guide#s2", tr("按钮实验室", "Button lab") + " →", "more"
        )
    if name in ("text", "rich_text", "markdown"):
        links += link("rich", tr("四种富文本写法", "Four ways to style text") + " →", "more")
    helpers = ""
    if name == "image":
        helpers = code(
            CARDS[CARDS.index("fn landscape") : CARDS.index("// Each match")].strip()
        )
    if name == "virtual_list":
        helpers = code(
            CARDS[CARDS.index("struct Entries") : CARDS.index("fn landscape")].strip()
        )
    usage = code(snippet, "rust", "ui." + name)
    if name == "rich_text":
        title_line = listing("rich").splitlines()[10].strip()
        if not title_line.startswith("let title = ui.text("):
            raise ValueError("Update the title excerpt for rich_text")
        usage = (
            code(title_line.removeprefix("let title = ").removesuffix(";"), "rust", "ui.text")
            + "<p>"
            + inline(tr(
                "如果要从空白开始，可以用 `ui.rich_text()`。已有分词结果时，直接调用 `ui.rich_text().spans(tokens).build()`。",
                "Use `ui.rich_text()` to start empty. For existing tokens use `ui.rich_text().spans(tokens).build()`.",
            ))
            + "</p>"
            + usage
        )
    related = "".join(
        link("control-" + m, tr(*LABELS[m])) for m in siblings if m != name
    )
    note = tr(
        "在入门工程中运行以下命令，在当前目录生成两张主题预览图。示例以 () 作为动作类型，接入应用时请绑定自己的动作。",
        "Run this command in the starter to generate both theme previews in the current directory. Replace the unit actions with application actions when integrating the control.",
    )
    body = f"""<main id="main" class="doc control-detail">
<nav>{back}{link("catalog", tr("全部控件", "All controls"), "more")}</nav>
<h1>{esc(title)}</h1><p class="lede">{esc(desc)}</p>
{level_link("widgets::WidgetExt")}
<div class="card-art">{card_image(name)}</div>
<h2>{tr("用法", "Usage")}</h2>{usage}{helpers}
<nav>{links}</nav>
<h2>{tr("方法签名", "Signature")}</h2>{code(signature)}
<h2>{tr("生成预览图", "Render the preview")}</h2>
<p>{note}</p>{code("cargo run --example cards -- . " + name, "shell")}
<p>{inline(tr("[下载入门工程](starter) · [配置依赖](install)", "[Download starter](starter) · [Configure dependencies](install)"))}</p>
<h2>{tr("同类控件", "Related controls")}</h2>
<div class="chips">{related}</div></main>"""
    shell(key, title, desc, body, "catalog")


def control_gallery():
    title = tr("控件图鉴", "Control gallery")
    desc = tr(
        "浏览原生控件，点击卡片查看用法和 Rust 代码。",
        "Browse native controls. Choose a card for usage and Rust code.",
    )
    add_search("catalog", title, tr("控件", "Controls"), desc)
    snippets = card_snippets()
    groups = re.findall(r"(?m)^@controls (.+)$", PAGES["controls-guide"][2])
    filters = [
        f'<button data-group="all" aria-pressed="true">{tr("全部", "All")} <span>{len(snippets)}</span></button>'
    ]
    sections = []
    for (group, zh, en), methods in zip(CATALOG_GROUPS, groups, strict=True):
        label = tr(zh, en)
        filters.append(
            f'<button data-group="{group}" aria-pressed="false">{label}</button>'
        )
        cards = []
        for name in methods.split():
            caption = tr(*LABELS[name])
            control_detail(name, caption, group, label, snippets[name], methods.split())
            terms = esc(" ".join([*LABELS[name], name, zh, en]))
            cards.append(f"""<a class="control-card" data-terms="{terms}" href="{url("control-" + name)}">
<div class="card-art">{card_image(name)}</div>
<div class="card-info"><h3>{caption}</h3><code>ui.{name}</code><span aria-hidden="true">↗</span></div></a>""")
        sections.append(f"""<section id="{group}" class="control-group"><h2>{label}<small>{len(cards)}</small></h2>
<div class="control-grid">{"".join(cards)}</div></section>""")
    placeholder = tr("搜索控件名称或方法", "Find a control or method")
    body = f"""<main class="control-gallery" id="main">
<div class="gallery-intro"><div><h1>{title}</h1><p>{desc}</p></div>
<label class="control-search"><svg aria-hidden="true" viewBox="0 0 24 24"><circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/></svg>
<input type="search" id="control-query" autocomplete="off" aria-label="{placeholder}" placeholder="{placeholder}"></label></div>
<nav class="control-filters" aria-label="{tr("按类别筛选", "Filter by category")}">{"".join(filters)}</nav>
<div class="control-empty" hidden role="status">{tr("没有找到匹配的控件。", "No matching controls.")}<button>{tr("清除筛选", "Clear filters")}</button></div>
{"".join(sections)}
<footer>{link("controls-guide", tr("控件速查表", "Control reference"), "more")}{link("controls-guide#s2", tr("按钮实验室", "Button lab"), "more")}{link("api-widgets", "meneau::widgets →", "more")}</footer></main>"""
    shell("catalog", title, desc, body, "catalog")


def level_label(tier):
    return {
        "stable": tr("稳定", "Stable"),
        "advanced": tr("高级", "Advanced"),
        "experimental": tr("实验", "Experimental"),
    }[tier]


def level_badge(path):
    tier = level(path)
    return f'<small class="api-level {tier}">{level_label(tier)}</small>'


def level_link(path):
    return f'<a class="api-policy" href="{url("stability")}">{level_badge(path)}{tr("兼容约定", "Compatibility policy")} →</a>'


def api_pages():
    title = tr("API 参考", "API reference")
    desc = tr(
        "按模块查找类型、函数和方法。签名和英文说明来自当前工作区的 Rustdoc，使用全部功能构建。",
        "Find types, functions and methods by module. Signatures and descriptions come from this workspace’s Rustdoc with all features enabled.",
    )
    top = [
        "widgets-WidgetExt",
        "widgets-Button",
        "view-AppProjection",
        "view-ViewBuilder",
        "view-Region",
        "desktop-SingleWindow",
        "editor-TextBuffer",
        "kernel-Kernel",
    ]
    freq = "".join(link("ref-" + k, k.split("-")[-1]) for k in top)
    intro = (
        heading("common", tr("常用入口", "Common entry points"))
        + f'<div class="chips">{freq}</div>'
    )
    intro += link("stability", PAGES["stability"][0] + " →", "more")
    intro += link("catalog", tr("控件图鉴", "Control gallery") + " →", "more")
    intro += heading("modules", tr("全部模块", "Modules")) + '<div class="cards two">'
    backlinks = {}
    for slug, (page_title, _, raw) in PAGES.items():
        for refs in re.findall(r"(?m)^@api (.+)$", raw):
            for ref in refs.split():
                backlinks.setdefault("ref-" + ref, {})[slug] = page_title
    for module, (zh, en, related) in MODULES.items():
        group = "api-" + module
        entries = sorted(
            ((k, v) for k, v in API.items() if k.startswith("ref-" + module + "-")),
            key=lambda item: item[1][0].lower(),
        )
        title2 = tr(zh, en)
        intro += f'<a href="{url(group)}"><b>{module}</b><span>{title2} · {len(entries)}</span></a>'
        topic = link(related, PAGES[related][0] + " →", "more")
        add_search(group, module, "API", title2)
        body = topic
        sections = []
        for kind in ("trait", "struct", "enum", "fn", "type", "constant", "macro"):
            subset = [(k, v) for k, v in entries if v[1] == kind]
            if not subset:
                continue
            sections.append((kind, kind))
            body += heading(kind, kind) + '<div class="entries">'
            for k, (path, _, signature, about, methods) in subset:
                label = "meneau::" + path
                body += f'<a href="{url(k)}"><b>{esc(path.split("::", 1)[1])} {level_badge(path)}</b><span>{esc(about)}</span></a>'
                add_search(k, path, "API", about + " " + level_label(level(path)))
                guides = backlinks.get(k, {related: PAGES[related][0]}).copy()
                if k in ("ref-widgets-WidgetExt", "ref-widgets-Button"):
                    guides = {
                        "catalog": tr("控件图鉴", "Control gallery"),
                        "controls-guide#s2": tr("按钮实验室", "Button lab"),
                        **guides,
                    }
                detail = (
                    level_link(path)
                    + '<div class="chips">'
                    + "".join(link(slug, name) for slug, name in guides.items())
                    + "</div>"
                )
                toc = []
                if path in USAGE:
                    toc.append(("usage", tr("用法", "Usage")))
                    detail += heading(*toc[-1]) + excerpt(*USAGE[path])
                declaration_code = code(signature, "rust", kind)
                if len(signature.splitlines()) > 16:
                    detail += (
                        '<details class="signature"><summary>'
                        + tr("展开完整声明", "Show declaration")
                        + "</summary>"
                        + declaration_code
                        + "</details>"
                    )
                else:
                    detail += declaration_code
                if methods:
                    toc.append(("methods", tr("方法", "Methods")))
                    detail += heading(*toc[-1])
                    for name, (sig, doc) in methods.items():
                        if (
                            module == "widgets"
                            and path.split("::")[-1] in CONTROL_NOTES
                        ):
                            doc = tr(CONTROL_NOTES[path.split("::")[-1]][name], doc)
                        aid = "method-" + name
                        add_search(
                            k + "#" + aid,
                            path.split("::")[-1] + "::" + name,
                            module,
                            path + " " + doc,
                        )
                        toc.append((aid, name))
                        preview = (
                            link(
                                "control-" + name,
                                tr("查看控件示例 →", "View control →"),
                                "more",
                            )
                            if path == "widgets::WidgetExt"
                            else ""
                        )
                        detail += f'<section class="method"><h3 id="{aid}"><a href="#{aid}">{esc(name)}</a></h3><p>{esc(doc)}</p>{code(sig)}{preview}</section>'
                article(k, label, about or title2, detail, toc, "api")
            body += "</div>"
        article(group, "meneau::" + module, title2, body, sections, "api")
    article(
        "api",
        title,
        desc,
        intro
        + "</div>"
        + heading("flags", tr("功能开关", "Feature flags"))
        + link("features", PAGES["features"][0] + " →", "more")
        + code(
            "cargo doc --locked --workspace --all-features --no-deps --open", "shell"
        ),
        [
            ("common", tr("常用入口", "Common entry points")),
            ("modules", tr("模块", "Modules")),
            ("flags", tr("功能开关", "Features")),
        ],
        "api",
    )


def example_pages():
    starter_link = (
        '<a class="btn" href="meneau-lab.zip" download>'
        + tr("下载入门工程", "Download starter")
        + " ↓</a>"
    )
    top = (
        link("controls-guide#s2", tr("按钮实验室 →", "Button lab →"), "btn secondary")
        + " "
        + starter_link
        + link("install", tr("配置本地依赖 →", "Set up the path dependency →"), "more")
    )
    images = {"rich": "rich", "controls": "timer", "gallery": "gallery", "workbench": "dock"}
    toc = []
    for ident, names, head in [
        ("starter", PROGRAMS, tr("入门工程", "Starter project")),
        ("repo", EXAMPLES_MAP, tr("仓库示例", "Repository examples")),
    ]:
        toc.append((ident, head))
        top += heading(ident, head) + '<div class="cards two">'
        for name, titles in DEMOS.items():
            if name not in names:
                continue
            key = "example-" + name
            title = tr(*titles)
            file = (
                "src/bin/" + name + ".rs"
                if name in PROGRAMS
                else "crates/meneau/examples/" + EXAMPLES_MAP[name]
            )
            add_search(key, title, tr("示例", "Example"), file)
            top += f'<a href="{url(key)}"><b>{title} ↗</b><span>{name}.rs</span></a>'
            inner = heading("run", tr("运行", "Run"))
            inner += (
                starter_link
                + " "
                + link("install", tr("先配置依赖", "Configure dependencies"), "more")
                if name in PROGRAMS
                else link(
                    "features",
                    tr("在仓库根目录运行", "Run from the repository root"),
                    "more",
                )
            )
            inner += code(cmd(name), "shell")
            if name in ("hello", "settings", "checklist"):
                inner += demo(name)
            if name in images:
                inner += illustration(images[name], title)
            if name in (
                "mesh",
                "gpu_studio",
                "editor",
                "workbench",
                "gallery",
                "controls",
            ):
                inner += (
                    '<p class="note">'
                    + tr(
                        "工作区示例依赖仓库配置，部分文件还引用同目录模块。请在完整仓库中运行。",
                        "Use a complete checkout. Examples use workspace features and may import sibling source files.",
                    )
                    + "</p>"
                )
            if name == "gpu_studio":
                inner += example("mesh")
            inner += heading("source", tr("源码", "Source")) + code(
                listing(name), "rust", file
            )
            article(
                key,
                title,
                head,
                inner,
                [("run", tr("运行", "Run")), ("source", tr("源码", "Source"))],
                "examples",
            )
        top += "</div>"
    article(
        "examples",
        tr("示例库", "Examples"),
        tr(
            "从小程序学一个概念，或打开完整桌面示例追踪输入、布局和渲染。",
            "Explore a single concept in a small program or follow a desktop example from input through rendering.",
        ),
        top,
        toc,
        "examples",
    )


def home():
    headline = tr(
        "用 Rust 构建<br><em>原生桌面应用</em>",
        "Build native UIs<br><em>with Rust.</em>",
    )
    desc = tr(
        "用普通 Rust 数据描述状态，用控件组合界面。从一个按钮，到多窗口编辑器和 GPU 工作台。",
        "Keep state in plain Rust. Compose a button, a multi-window editor or an entire GPU workspace from the same building blocks.",
    )
    tabs = [
        ("checklist", tr("任务清单", "Checklist")),
        ("settings", tr("偏好设置", "Preferences")),
        ("hello", tr("计数器", "Counter")),
    ]
    samples = "".join(
        f'<button data-show="{k}" aria-pressed="{str(i == 0).lower()}">{v}</button>'
        for i, (k, v) in enumerate(tabs)
    )
    panes = ""
    for name, excerpt in (
        (
            "checklist",
            "ui.checkbox(task.title, task.done)\n    .key(task.id)\n    .on_click(Action::Toggle(task.id))",
        ),
        (
            "settings",
            'ui.slider(s.level).name("Opacity")\n    .step(0.05).full_width()\n    .on_value_change(Action::Level)',
        ),
        (
            "hello",
            'ui.button("Add").icon(Icon::Add)\n    .primary()\n    .on_click(Action::Add)',
        ),
    ):
        if "".join(excerpt.split()) not in "".join(listing(name).split()):
            raise ValueError("Homepage code drift: " + name)
        hide = "" if name == "checklist" else " hidden"
        panes += (
            f'<div class="pane" data-pane="{name}"{hide}>{demo(name)}'
            + code(excerpt, "rust", name + ".rs")
            + "</div>"
        )
    flow = [
        (
            "first",
            tr("写出第一个窗口", "Your first window"),
            tr(
                "在原生窗口中处理点击，让应用状态驱动画面。",
                "Handle a click and render the next application state.",
            ),
            "M3 5h18v14H3zM3 9h18M6 7h1",
        ),
        (
            "composition",
            tr("组合你的控件", "Compose controls"),
            tr(
                "用布局、主题和类型化动作，做一个能复用的组件。",
                "Combine layout, theme and typed actions into a reusable control.",
            ),
            "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM17 14v7m-3-3.5h7",
        ),
        (
            "testing",
            tr("验证每次交互", "Verify interactions"),
            tr(
                "无窗口测试焦点与像素，用独立检查器追踪每一帧。",
                "Check keyboard focus and pixels headlessly, then inspect live frames.",
            ),
            "M2 12h5l3-8 4 16 3-8h5",
        ),
    ]
    paths = "".join(
        f'<a href="{url(k)}"><svg viewBox="0 0 24 24"><path d="{path}"/></svg><h3>{title} <span>↗</span></h3><p>{body}</p></a>'
        for k, title, body, path in flow
    )
    features = ""
    for img, key, title, text in [
        (
            "collections",
            "tables",
            tr("从一行到一百万行", "One row to a million"),
            tr(
                "应用拥有排序和选区。只投影当前页，用稳定键让焦点跟着数据走。",
                "Own sort order and selection. Project one page and preserve focus with stable keys.",
            ),
        ),
        (
            "dock",
            "workspace",
            tr("让每个面板各司其职", "A workspace in motion"),
            tr(
                "拆分面板、移动标签、拖出独立窗口。把一次操作变成可验证、可撤销的数据变更。",
                "Split panels, move tabs and detach windows. Model a drop as a change that you can validate and undo.",
            ),
        ),
    ]:
        features += f'<section class="feature"><img loading="lazy" src="{img}.png" alt="{title}"><div><small>MENEAU / {img.upper()}</small><h2>{title}</h2><p>{text}</p>{link(key, PAGES[key][0] + " →", "more")}</div></section>'
    body = f"""<main id="main" class="home"><div class="sky"><section class="hero">
<div class="pitch"><a class="eyebrow" href="{url("status")}"><i></i>0.4.0　{tr("稳定版", "Stable")}　→</a>
<h1>{headline}</h1><p>{desc}</p>
<div class="cta">{link("install", tr("快速开始", "Get started") + "　→", "btn")}{link("examples", tr("浏览示例", "See examples"), "btn secondary")}</div>
<div class="hint">Rust 1.92+　 ·　 {tr("已有项目？", "Existing project?")} {link("migration", tr("迁移指南", "Migration guide") + " ↗")}</div></div>
<div class="scene"><div class="window"><div class="tabs">{samples}</div>{panes}</div></div></section></div>
<section class="paths">{paths}</section><div class="showcase">{features}</div>
<footer>{brand()}<span>MIT / Apache-2.0</span>{link("status", tr("版本与平台", "Release status"))}<a href="{STABLE}">0.3.1 ↗</a></footer></main>"""
    shell(
        "home",
        tr("用 Rust 构建原生桌面应用", "Native desktop UI in Rust"),
        desc,
        body,
        "",
    )


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids = set()
        self.links = []

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if "id" in a:
            if a["id"] in self.ids:
                raise ValueError("duplicate id " + a["id"])
            self.ids.add(a["id"])
        for key in ("src", "href"):
            if key in a:
                self.links.append(a[key])


def verify(paths):
    pages = {}
    for path in paths:
        if path.suffix == ".html":
            tree = Links()
            tree.feed(read(path))
            pages[path.name] = tree
    for lang in LOCALES:
        data = (
            read(OUT / f"{lang}-index.js")
            .removeprefix("window.portalIndex=")
            .rstrip(";\n")
        )
        pages[url("home", lang)].links.extend(entry[0] for entry in json.loads(data))
    known = {f.name for f in paths}
    for page, tree in pages.items():
        for target in tree.links:
            if target.startswith("https://"):
                continue
            file, _, fragment = unquote(target).partition("#")
            file = file or page
            if file not in known or (fragment and fragment not in pages[file].ids):
                raise ValueError(f"Broken link {page} -> {target}")
    print(
        f"{len(pages)} HTML pages, {sum(len(p.links) for p in pages.values())} references checked"
    )


def main():
    global LANG, PAGES, API
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--reuse",
        action="store_true",
        help="Reuse local rustdoc and native images while editing prose",
    )
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    if (
        tomllib.loads(read(ROOT / "Cargo.toml"))["workspace"]["package"]["version"]
        != "0.4.0"
    ):
        raise ValueError("Update the documentation version for this workspace")
    starter(not args.reuse)
    if not args.reuse:
        cargo("doc", "--locked", "--workspace", "--lib", "--no-deps", "--all-features")
        render_examples()
    for name in ("site.js", "theme.js", "site.css"):
        shutil.copyfile(SRC / name, OUT / name)
    shutil.copyfile(ROOT / "site/assets/logo.svg", OUT / "logo.svg")
    API = rustdoc()
    if os.name == "nt":
        if unknown := LEVELS.keys() - {entry[0] for entry in API.values()}:
            raise ValueError(f"Unknown stability classifications {sorted(unknown)}")
    if missing := USAGE.keys() - {item[0] for item in API.values()}:
        raise ValueError(f"Unresolved API usage examples {missing}")
    for name, notes in CONTROL_NOTES.items():
        if notes.keys() != API["ref-widgets-" + name][4].keys():
            raise ValueError("Update control notes for " + name)
    names = set()
    outlines = {}
    for LANG in LOCALES:
        SEARCH.clear()
        PAGES = load_pages(LANG)
        write(OUT / f"{LANG}-guide.txt", read(SRC / f"{LANG}.guide"))
        names.add(f"{LANG}-guide.txt")
        for slug, page in PAGES.items():
            outline = [
                s.split("|")[0] if s.startswith("@quiz") else s
                for s in page[2].splitlines()
                if s.startswith(
                    (
                        "@program",
                        "@api",
                        "@slice",
                        "@demo",
                        "@example",
                        "@manifest",
                        "@controls",
                        "@playground",
                        "@quiz",
                        "## ",
                    )
                )
            ]
            shape = [
                x.split()[0] if x.startswith(("##", "@quiz")) else x for x in outline
            ]
            if outlines.setdefault(slug, shape) != shape:
                raise ValueError("Locale examples or headings differ in " + slug)
            chapter(slug, page)
        home()
        control_gallery()
        example_pages()
        api_pages()
        write(
            OUT / f"{LANG}-index.js",
            "window.portalIndex=" + json.dumps(SEARCH, ensure_ascii=False) + ";\n",
        )
        names.update(
            url(n)
            for n in [
                "home",
                "api",
                "examples",
                "catalog",
                *("control-" + m for m in LABELS),
                *NAMES,
                *API,
                *("api-" + m for m in MODULES),
                *("example-" + m for m in DEMOS),
            ]
        )
    previews = [f"control-{m}-{mode}.png" for m in LABELS for mode in ("light", "dark")]
    images = [(OUT / file).read_bytes() for file in previews]
    if len(set(images)) != len(images) or any(
        data[16:24] != bytes.fromhex("000001200000009a") for data in images
    ):
        raise ValueError("Missing, duplicate or incorrectly sized widget previews")
    names.update(previews)
    paths = sorted(
        OUT / n
        for n in names
        | {
            "site.js",
            "theme.js",
            "site.css",
            "logo.svg",
            "zh-index.js",
            "en-index.js",
            "meneau-lab.zip",
            "timer.png",
            "rich.png",
            "gallery.png",
            "collections.png",
            "menus.png",
            "dock.png",
        }
    )
    verify(paths)
    expected = tomllib.loads(read(ROOT / "Cargo.toml"))["workspace"]["package"]
    for lang in LOCALES:
        for key in ("home", "status", "install"):
            page = read(OUT / url(key, lang))
            if expected["version"] not in page or any(
                s in page for s in ("NO-GO", "../Meneau/crates/", "开发预览", "Developer preview")
            ):
                raise ValueError(f"Incorrect release copy on {lang}/{key}")
    with zipfile.ZipFile(OUT / "meneau-lab.zip") as z:
        manifest = tomllib.loads(z.read("meneau-lab/Cargo.toml").decode())
        dependency = manifest["dependencies"]["meneau"]
        if (dependency.get("version") != expected["version"]
                or manifest["package"]["rust-version"] != expected["rust-version"]
                or {"path", "registry", "git"} & dependency.keys()):
            raise ValueError("Starter must install this release from crates.io")
    bundle = OUT.parent / (OUT.name + ".zip")
    with zipfile.ZipFile(bundle, "w", zipfile.ZIP_DEFLATED) as z:
        for p in paths:
            z.write(p, "Meneau/" + p.name)
    print(
        f"{len(API)} declarations, {sum(len(v[4]) for v in API.values())} methods. Open {OUT / 'index.html'}"
    )


if __name__ == "__main__":
    main()
