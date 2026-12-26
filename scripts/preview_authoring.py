"""Build a portable development guide outside the public documentation tree."""

from html import escape
from pathlib import Path
import re
import subprocess
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "docs/implementation"
OUT = ROOT / "target/authoring"
PAGES = {
    "0.4.0-authoring.md": ("index.html", "开发指南"),
    "0.4.0-migration.md": ("migration.html", "迁移"),
    "0.4.0-authoring.en.md": ("guide.html", "Guide"),
    "0.4.0-migration.en.md": ("migration-en.html", "Migration"),
}


def build():
    OUT.mkdir(parents=True, exist_ok=True)
    nav = '<header><b>Meneau 0.4 · DEV</b>' + "".join(
        f'<a href="{file}">{label}</a>' for file, label in PAGES.values()
    ) + "</header>"
    files = set()
    for source, (name, _) in PAGES.items():
        subprocess.run([
            "rustdoc", "--crate-name", "guide", "--edition", "2024",
            "--markdown-css", "guide.css", "--markdown-no-toc",
            str(SOURCE / source), "-o", str(OUT),
        ], check=True)
        generated = OUT / Path(source).with_suffix(".html")
        html = generated.read_text(encoding="utf-8")
        if ".en." not in source:
            html = html.replace('lang="en"', 'lang="zh-CN"')
        html = re.sub(r'href="([^"#]+)"', rewrite, html)
        html = html.replace('<body class="rustdoc">', '<body class="rustdoc">' + nav)
        (OUT / name).write_text(html, encoding="utf-8")
        generated.unlink()
        files.add(name)
    for file in OUT.glob("source-*.html"):
        files.add(file.name)
    (OUT / "guide.css").write_text(CSS, encoding="utf-8")
    files.add("guide.css")
    for file in files:
        if not file.endswith(".html"):
            continue
        html = (OUT / file).read_text(encoding="utf-8")
        for link in re.findall(r'href="([^"]+)"', html):
            if link.startswith("#"):
                if f'id="{unquote(link[1:])}"' not in html:
                    raise ValueError(f"{file} missing anchor {link}")
            elif link not in files:
                raise ValueError(f"{file} missing link {link}")
    print(f"{len(files)} files in target/authoring")


def rewrite(match):
    link = match[1]
    if link == "guide.css":
        return match[0]
    if link in PAGES:
        return f'href="{PAGES[link][0]}"'
    path = (SOURCE / link).resolve()
    relative = path.relative_to(ROOT).as_posix()
    if path.suffix not in (".rs", ".md"):
        raise ValueError(relative)
    subprocess.run(["git", "ls-files", "--error-unmatch", "--", relative],
                   cwd=ROOT, stdout=subprocess.DEVNULL, check=True)
    file = "source-" + relative.replace("/", "-") + ".html"
    text = escape(path.read_text(encoding="utf-8"))
    content = (f'<!DOCTYPE html><meta charset="utf-8"><title>{escape(relative)}</title>'
               '<link rel="stylesheet" href="guide.css"><header>'
               '<a href="index.html">开发指南</a><a href="guide.html">Guide</a></header>'
               f'<h2>{escape(relative)}</h2><pre>{text}</pre>')
    (OUT / file).write_text(content, encoding="utf-8")
    return f'href="{file}"'


CSS = """
body{margin:auto;padding:28px 5vw 8em;max-width:850px;color:#253b4c;background:#fafcfd;
font:16px/1.75 system-ui,sans-serif;overflow-wrap:anywhere}
header{display:flex;align-items:center;gap:1.3rem;flex-wrap:wrap;border-bottom:1px solid #d4e2e5;padding:1rem 0}
header b{margin-right:auto;color:#136b5e}h1,h2,h3{line-height:1.3;margin-top:1.65em}
a{color:#086858;text-underline-offset:.2em}.anchor{margin-right:.5em;text-decoration:none}
code{font: .92em/1.6 Consolas,monospace;background:#e5efed;border-radius:4px;padding:.12em .3em}
pre{background:#142737;color:#ebf5fe;padding:20px;border-radius:12px;overflow:auto;tab-size:4}
pre code{background:none;padding:0}.kw,.kw-2,.macro{color:#89e2cc}.string,.number{color:#f9c88b}
li{margin:.5em 0}table{border-collapse:collapse}td,th{border:1px solid #c8d9e0;padding:.6em}
"""

if __name__ == "__main__":
    build()
