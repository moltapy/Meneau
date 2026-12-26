// Archived 0.3.1 site. The current portal is checked by build_portal.py.
// Dependency-free smoke test with a minimal simulated DOM and blocked storage.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const { execFileSync } = require("node:child_process");
const vm = require("node:vm");
const { createHash } = require("node:crypto");
const { inflateSync } = require("node:zlib");
const flag = process.argv[2];
const structure = flag === "--structure";
const publicMode = flag === undefined || flag === "--public" || flag === "--release";
assert.ok(
  process.argv.length === 2 || (process.argv.length === 3 && (structure || publicMode)),
  "expected [--public | --release | --structure]"
);
const read = file => fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n");
const publicRelease = JSON.parse(read("scripts/archive_031.json"));
assert.equal(publicRelease.schema_version, 1, "public_release.json schema_version");
assert.match(publicRelease.version, /^\d+\.\d+\.\d+$/, "public_release.json version");
assert.equal(publicRelease.tag, "v" + publicRelease.version, "public_release.json tag");
assert.match(publicRelease.rust_version, /^\d+\.\d+$/, "public_release.json rust_version");
const pubVer = publicRelease.version;
const escapedPubVer = pubVer.replaceAll(".", "\\.");
const workspaceVersion = read("Cargo.toml").match(/^\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m)?.[1];
assert.ok(workspaceVersion, "missing workspace.package.version in Cargo.toml");
assert.ok(
  /^[0-9a-f]{40}$/.test(publicRelease.commit) || (publicRelease.commit === "HEAD" && pubVer === workspaceVersion),
  "public_release.json commit"
);
const html = read("site/index.html");
const css = read("site/styles.css");
const app = read("site/app.js");
const root = "https://moltapy.github.io/Meneau/";
const plain = text => text.replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&amp;", "&");
const manifestPath = "site/assets/demo-evidence.json";
const captures = {
  "inspector-10k.png": [1152, 680],
  "controlled-document-100k.png": [1080, 640],
  "automation.png": [640, 480],
  "diff-baseline.png": [44, 28],
  "diff-actual.png": [44, 28],
  "diff-heatmap.png": [44, 28],
  "reports/pixel-only.html": [44, 28],
  "reports/semantic-only.html": [44, 28],
};
const gallery = {"dark.png": [1152, 600], "light.png": [1152, 600], "og-card.png": [1200, 630]};
const expected = {...gallery, ...captures};
const pending = [manifestPath, ...Object.keys(captures).map(k => "site/assets/" + k)]
  .filter(file => !fs.existsSync(file));
if (structure) console.log("STRUCTURE ONLY. Missing archives:", pending.join(", ") || "none. Full validation pending.");
else assert.deepEqual(pending, [], "missing capture archives: " + pending.join(", "));

function digest(file) {
  return createHash("sha256").update(file.endsWith(".png") ? fs.readFileSync(file) : read(file)).digest("hex");
}

function checkPng(png, size) {
  assert.equal(png.subarray(0,8).toString("hex"), "89504e470d0a1a0a");
  assert.equal(png.toString("ascii", 12, 16), "IHDR");
  assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], size);
  const parts = [];
  let last = "";
  for (let i = 8; i < png.length;) {
    const n = png.readUInt32BE(i);
    last = png.toString("ascii", i + 4, i + 8);
    assert.ok(i + 12 + n <= png.length, "truncated PNG");
    if (last === "IDAT") parts.push(png.subarray(i + 8, i + 8 + n));
    i += n + 12;
  }
  assert.equal(last, "IEND");
  assert.ok(inflateSync(Buffer.concat(parts), {maxOutputLength: 8_000_000}).length >= size[0] * size[1]);
}

function checkReport(file, size) {
  const body = read(file);
  assert.doesNotMatch(body, /https?:|<script|<iframe|<link|@import|url\s*\(|\son\w+\s*=/i);
  for (const key of ["DPI", "maximum channel error", "SceneCommand diff", "A11yTree diff",
                     "FrameReport", "Pixel diff heatmap", "default-src 'none'"]) {
    assert.ok(body.includes(key), key);
  }
  const sources = [...body.matchAll(/\bsrc="([^"]+)"/g)];
  const semantic = file.endsWith("semantic-only.html");
  assert.equal(sources.length, 3);
  assert.ok(body.includes((semantic ? 0 : 1232) + " changed pixels"));
  assert.ok(body.includes(Number(semantic) + " semantic changes"));
  for (const [i, [, url]] of sources.entries()) {
    assert.match(url, /^data:image\/png;base64,[A-Za-z0-9+/]+=*$/);
    const data = Buffer.from(url.split(",")[1], "base64");
    checkPng(data, size);
    if (!semantic) {
      const name = ["baseline", "actual", "heatmap"][i];
      assert.ok(data.equals(fs.readFileSync("site/assets/diff-" + name + ".png")), "diff extraction");
    }
  }
}

function checkArchive() {
  const archive = JSON.parse(read(manifestPath));
  assert.equal(archive.schema_version, 1);
  assert.equal(archive.smoke, false);
  assert.match(archive.production_fingerprint, /^[0-9a-f]{64}$/);
  assert.equal(archive.assets.length, Object.keys(expected).length);
  for (const [name, size] of Object.entries(expected)) {
    const file = "site/assets/" + name;
    const item = archive.assets.find(entry => entry.asset_path === file);
    assert.ok(item, file);
    assert.deepEqual([item.width, item.height], size);
    assert.match(item.source_fingerprint, /^[0-9a-f]{64}$/);
    assert.equal(item.source_fingerprint, archive.assets[0].source_fingerprint);
    assert.equal(item.sha256, digest(file));
    assert.ok(item.command.includes(item.source_example) && item.command.includes("--offline"));
    assert.ok(item.feature_set.length && item.renderer && Object.keys(item.runtime_metrics).length);
    if (name.endsWith(".html")) checkReport(file, size);
    else checkPng(fs.readFileSync(file), size);
  }
  const metrics = example => archive.assets.find(item => item.source_example === example).runtime_metrics;
  const inspector = metrics("incremental_inspector");
  assert.equal(inspector.layout_nodes, 10000);
  assert.equal(inspector.history_len, 30);
  assert.equal(inspector.fallback, "LayoutChanged");
  assert.equal(inspector.frame_report.paint_slots_changed, 1);
  for (const k of ["nodes_laid_out", "layout_passes", "scene_bytes_copied", "full_scene_clones", "views_rebuilt"]) {
    assert.equal(inspector.frame_report[k], 0, k);
  }
  const doc = metrics("controlled_document");
  assert.deepEqual([doc.lines, doc.views, doc.revision], [100000, 2, 5]);
  assert.ok(doc.ime && doc.crlf && doc.stale_rejected && doc.undo_redo && doc.formatted);
  const rpc = metrics("automation_fixture");
  assert.equal(rpc.transport, "--stdio");
  assert.equal(rpc.bound_by_default, false);
  assert.ok(rpc.methods.includes("assert_frame_report") && rpc.methods.includes("screenshot_png"));
  assert.doesNotMatch(html, /data-src=|data-href=|hidden data-results|<p data-pending/);
  console.log("OK: 11 assets, 2 reports");
}

for (const name of [...Object.keys(captures), "demo-evidence.json"]) {
  const attr = name.endsWith(".png") ? "src" : "href";
  assert.ok(html.includes(attr + '="assets/' + name + '"'), name);
}
assert.doesNotMatch(
  html + "\n" + app,
  /NO-GO|unreleased candidate|未发布候选版|\d+\.\d+\.\d+\s+candidate|\.\.\/Meneau\/crates\//i
);
if (workspaceVersion !== pubVer) {
  assert.ok(!html.includes(workspaceVersion) && !app.includes(workspaceVersion),
    `unreleased workspace version ${workspaceVersion} leaked into public site`);
}
assert.ok(html.includes(`<title>Meneau ${pubVer} · `), "HTML title version");
assert.ok(html.includes(`<span class="version-pill">${publicRelease.tag}</span>`), "version pill");
assert.match(html, /default-src 'none'/);
assert.doesNotMatch(html, /\b(?:srcset|poster|style|on\w+)\s*=|<(?:base|iframe|object|embed|style)\b|badge\.svg/i);
assert.doesNotMatch(app, /\b(?:fetch|import|WebSocket|XMLHttpRequest|sendBeacon|EventSource|Worker)\s*\(/);
assert.doesNotMatch(css, /@import|url\s*\(|@font-face/i);
for (const file of ["logo", "og-card"]) {
  assert.doesNotMatch(read("site/assets/" + file + ".svg"), /v0\.2\.0|<script|\bhref="(?!#)|@import/i);
}
if (!structure) checkArchive();

// These structural hooks inherit their styling from an enclosing component.
const structural = new Set([
  "brand-name",     // brand link
  "hero-copy",      // hero grid and heading rules
  "code-caption",   // code toolbar
  "platform-table", // compare-table
]);
const themes = ["dark", "light", "high-contrast"];

function luminance(hex) {
  assert.match(hex, /^#[0-9a-f]{6}$/i);
  const [r, g, b] = hex.slice(1).match(/../g).map(pair => {
    const c = parseInt(pair, 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function checkStyles(markup, sheet, script, docs = false) {
  const classes = new Set();
  for (const [, names] of markup.matchAll(/\sclass\s*=\s*["']([^"']+)["']/g)) {
    for (const name of names.trim().split(/\s+/)) classes.add(name);
  }
  for (const [, name] of script.matchAll(/\.classList\.(?:add|toggle|remove)\(\s*["']([\w-]+)["']/g)) {
    classes.add(name);
  }
  for (const [, names] of script.matchAll(/\.className\s*=\s*["']([\w -]+)["']/g)) {
    for (const name of names.split(" ")) classes.add(name);
  }

  // Only leaf rules (including those inside @media) contain declarations.
  // Scan selector text separately so values and comments cannot add coverage.
  const styles = new Map();
  const selectors = new Set();
  const clean = sheet.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const [, head, body] of clean.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const fields = [...body.matchAll(/(?:^|;)\s*([\w-]+)\s*:\s*([^;]+)/g)];
    if (!fields.length) continue;
    for (const [, token] of head.replace(/\[[^\]]*\]/g, "").matchAll(/\.([\w-]+)/g)) selectors.add(token);
    for (const key of head.split(",").map(s => s.trim())) {
      if (!styles.has(key)) styles.set(key, new Map());
      for (const [, field, value] of fields) styles.get(key).set(field, value.trim());
    }
  }
  for (const name of classes) {
    assert.ok(selectors.has(name) || (!docs && structural.has(name)), "missing CSS for " + name);
  }
  if (docs) return classes.size + " documentation classes";
  for (const name of structural) {
    assert.ok(classes.has(name) && !selectors.has(name), "stale CSS exception for " + name);
  }
  const badges = new Set(["badge-ok", "badge-warn", "badge-info", ...classes]);
  for (const name of badges) {
    if (!name.startsWith("badge-")) continue;
    const state = name.slice(6);
    const badge = styles.get("." + name);
    assert.equal(badge?.get("display"), "inline-block", name);
    for (const [property, suffix] of [["background", "-bg"], ["color", "-fg"]]) {
      const token = "--" + state + suffix;
      assert.equal(badge.get(property), "var(" + token + ")", name);
      for (const theme of themes) {
        assert.ok(styles.get('[data-theme="' + theme + '"]')?.get(token), theme + " missing " + token);
      }
    }
  }
  const ratios = themes.map(theme => {
    const vars = styles.get('[data-theme="' + theme + '"]');
    const bg = luminance(vars.get("--info-bg"));
    const fg = luminance(vars.get("--info-fg"));
    const contrast = (Math.max(bg, fg) + 0.05) / (Math.min(bg, fg) + 0.05);
    assert.ok(contrast >= 4.5, theme + " badge-info contrast " + contrast);
    return theme + " " + contrast.toFixed(2);
  });
  return classes.size + " HTML/JS classes, badge-info contrast " + ratios.join(", ");
}

console.log("OK:", checkStyles(html, css, app));
const noInfo = css.replace(/\.badge-info\s*\{[^{}]*--info-bg[^{}]*\}/, "");
assert.throws(() => checkStyles(html, noInfo, app), /badge-info/);
const extra = css.replaceAll(".badge-info", ".badge-info-extra");
assert.throws(() => checkStyles(html, extra, app), /missing CSS for badge-info/);
assert.throws(() => checkStyles(html, extra + "/* .badge-info {} */", app), /missing CSS for badge-info/);
for (const theme of themes) {
  const start = css.indexOf('[data-theme="' + theme + '"]');
  for (const token of ["--info-bg", "--info-fg"]) {
    const fixture = css.slice(0, start) + css.slice(start).replace(token, "--absent");
    assert.throws(() => checkStyles(html, fixture, app), new RegExp(theme + " missing " + token));
  }
}
assert.throws(() => checkStyles(html + '<i class="unknown">', css, app), /missing CSS for unknown/);
assert.throws(() => checkStyles(html, css, app + 'el.classList.add("unknown")'), /missing CSS for unknown/);
assert.throws(() => checkStyles(html, css + ".hero-copy { display: flex }", app), /stale CSS exception/);

class Element {
  constructor(tag, attrs = {}) {
    this.tag = tag;
    this.attrs = attrs;
    this.id = attrs.id;
    this.dataset = {};
    this.events = {};
    this.classList = new Set((attrs.class || "").split(" "));
    this.classList.toggle = (key, active) => active ? this.classList.add(key) : this.classList.delete(key);
    for (const [k, v] of Object.entries(attrs)) if (k.startsWith("data-")) this.dataset[k.slice(5)] = v;
  }
  querySelector(tag) { return elements.find(node => node.tag === tag); }
  getAttribute(k) { return this.attrs[k]; }
  setAttribute(k, v) { this.attrs[k] = v; }
  addEventListener(type, handler) { this.events[type] = handler; }
  focus() { document.activeElement = this; }
  replaceChildren(...children) {
    this.inline = children.map(child => child.tag).filter(Boolean);
    this.textContent = children.map(child => child.textContent).join("");
  }
  click() { return this.events.click({ currentTarget: this }); }
}

const elements = [...html.matchAll(/<([a-z][\w-]*)\b([^>]*)>/gi)].map(([, tag, attrs]) =>
  new Element(tag, Object.fromEntries([...attrs.matchAll(/([\w-]+)="([^"]*)"/g)].map(m => m.slice(1)))));
const id = key => elements.find(node => node.id === key);
const attr = key => elements.filter(node => node.attrs[key]);
const document = {
  documentElement: elements[0],
  getElementById: id,
  createTextNode: textContent => ({ textContent }),
  createElement: tag => new Element(tag),
  addEventListener() {},
  querySelectorAll(selector) {
    return elements.filter(el => selector.split(",").some(key => {
      if (key.startsWith(".")) return el.classList.has(key.slice(1));
      const [, tag, field, value] = key.match(/^(\w*)\[([\w-]+)(?:="([^"]+)")?\]$/);
      return (!tag || el.tag === tag) && field in el.attrs && (!value || value === el.attrs[field]);
    }));
  },
};
for (const key of ["install", "code-output", "crate-desc", "crate-snippet"]) {
  id(key).textContent = plain(html.match(new RegExp('id="' + key + '">([^<]+)<'))[1]);
}
assert.match(
  id("install").textContent,
  new RegExp(`^\\[dependencies\\]\\nmeneau = (?:"${escapedPubVer}"|\\{ version = "${escapedPubVer}" \\})$`)
);
assert.match(id("code-output").textContent, /fn main/);
assert.ok(id("crate-desc").textContent.length > 30);
assert.equal(new Set(attr("id").map(el => el.id)).size, attr("id").length);
for (const el of elements) {
  const { href, src, name, property, content, rel } = el.attrs;
  if (src || el.dataset.src) assert.match(src || el.dataset.src, /^(?:app\.js|assets\/[\w.-]+)$/);
  if (el.tag === "link" && rel !== "canonical") assert.ok(["styles.css", "assets/logo.svg"].includes(href));
  if (el.tag === "script") assert.equal(src, "app.js");
  if (rel === "canonical" || property === "og:url") assert.equal(href || content, root);
  if (property === "og:image" || name === "twitter:image") assert.equal(content, root + "assets/og-card.png");
  for (const path of [href, src].filter(Boolean)) {
    if (path.startsWith("#")) assert.ok(id(path.slice(1)), path);
    else if (!path.startsWith("https://")) assert.ok(fs.existsSync("site/" + path), path);
    else {
      const url = new URL(path);
      const file = url.pathname.match(/^\/moltapy\/Meneau\/(?:blob\/main|actions\/workflows)\/(.+?)(?:\/badge.svg)?$/)?.[1];
      // A development checkout can remove examples that still ship on the public branch.
      if (file && url.pathname.includes("/blob/main/") && pubVer !== workspaceVersion) {
        const ref = publicRelease.commit + ":" + file;
        assert.equal(execFileSync("git", ["cat-file", "-t", ref], { encoding: "utf8" }).trim(), "blob", path);
      } else if (file) {
        assert.ok(fs.existsSync(file.endsWith(".yml") ? ".github/workflows/" + file : file), path);
      }
    }
  }
  if (el.attrs["aria-label"]) assert.ok(el.dataset.aria);
}
for (const key of ["og:url", "og:image", "og:title", "og:type", "og:description", "twitter:card", "twitter:image", "description"]) {
  assert.ok(elements.some(el => (el.attrs.property || el.attrs.name) === key && el.attrs.content), key);
}
for (const [name,size] of Object.entries(gallery)) {
  checkPng(fs.readFileSync("site/assets/" + name), size);
}

const timers = [];
const navigator = { language: "en", clipboard: {} };
const context = vm.createContext({
  document, navigator, window: {}, setTimeout: fn => timers.push(fn),
  localStorage: new Proxy({}, { get() { throw Error("blocked"); } }),
});
vm.runInContext(app, context);
const tabs = attr("data-tab");
const snippets = [...execFileSync("git", ["show", publicRelease.commit + ":docs/getting-started.md"], {encoding: "utf8"}).replaceAll("\r\n", "\n").matchAll(/```rust\n([^`]+)```/g)];
assert.equal(tabs.length, 4);
const rich = attr("data-i18n").filter(el => el.inline.length);
assert.ok(rich.length >= 13);
const markup = rich.map(el => el.inline.join());
for (const lang of ["en", "zh-CN"]) {
  assert.equal(document.documentElement.lang, lang);
  for (const link of ["docs-top", "docs-footer", "docs-start"]) {
    const path = "docs/" + lang + "/" + (link === "docs-start" ? "guide/getting-started.html" : "index.html");
    assert.equal(id(link).attrs.href, path);
    assert.ok(fs.existsSync("site/" + path));
  }
  assert.deepEqual(rich.map(el => el.inline.join()), markup);
  for (const el of attr("data-i18n")) assert.ok(el.textContent);
  for (const el of attr("data-alt")) assert.ok(el.alt);
  const content = attr("data-i18n").map(el => el.textContent).join(" ");
  for (const key of ["10,000", "100,000", "F12", "FrameReport", "TestSession", "HTML", "LayoutChanged",
                     "Linux X11", "Linux Wayland", "macOS"]) {
    assert.ok(content.includes(key), key);
  }
  assert.ok(!content.includes("NO-GO"), "NO-GO forbidden in public site copy");
  assert.match(content, lang === "en" ? /experimental/i : /实验性/);
  assert.ok(document.title.startsWith(`Meneau ${pubVer} · `), `${lang} document.title version`);
  for (const el of elements.filter(node => node.attrs.property === "og:title")) {
    assert.ok(el.content.startsWith(`Meneau ${pubVer} · `), `${lang} og:title version`);
  }
  const eyebrow = elements.find(node => node.dataset.i18n === "hero.eyebrow");
  assert.ok(eyebrow?.textContent.startsWith(`${publicRelease.tag} · Rust ${publicRelease.rust_version}+`),
    `${lang} hero.eyebrow version`);
  const releaseLine = elements.find(node => node.dataset.i18n === "release");
  assert.ok(releaseLine?.textContent.startsWith(`${publicRelease.tag} · `) && releaseLine.textContent.includes("GO"),
    `${lang} release footer version`);
  if (lang === "zh-CN") {
    assert.match(document.title, /Rust 原生桌面 UI/);
    for (const el of attr("data-aria")) assert.match(el.attrs["aria-label"], /\p{Script=Han}/u);
  }
  tabs.forEach((tab, index) => {
    tab.click();
    assert.equal(id("code-output").textContent, snippets[index][1].trimEnd());
    assert.equal(id(tab.attrs["aria-controls"]).attrs["aria-labelledby"], tab.id);
    assert.equal(tabs.filter(btn => btn.tabIndex === 0).length, 1);
  });
  for (const [index,key,next] of [[0,"ArrowLeft",3],[3,"ArrowRight",0],[1,"End",3],[2,"Home",0]]) {
    tabs[index].events.keydown({key, preventDefault() {}});
    assert.equal(document.activeElement, tabs[next]);
    assert.equal(tabs[next].attrs["aria-selected"], "true");
  }
  assert.equal(attr("data-crate").length, 9);
  for (const node of attr("data-crate")) {
    node.click();
    assert.equal(node.attrs["aria-pressed"], "true");
    const crateName = node.dataset.crate;
    const snippet = id("crate-snippet").textContent;
    assert.ok(
      snippet === `${crateName} = "${pubVer}"` ||
      (snippet.startsWith(`${crateName} = { version = "${pubVer}"`) && !/\b(?:path|git)\b/.test(snippet)),
      `unexpected crate install snippet for ${crateName}: ${snippet}`
    );
    if (crateName === "meneau") {
      assert.equal(id("crate-deps").textContent.split("?").length, 3);
      assert.match(id("crate-external").textContent, /toml/);
    }
  }
  id("theme-toggle").click();
  id("lang-toggle").click();
}
id("menu-toggle").click();
assert.equal(id("menu-toggle").attrs["aria-expanded"], "true");

(async () => {
  const button = id("copy-install");
  await button.click();
  assert.match(button.textContent, /manually/);
  let copied;
  navigator.clipboard.writeText = async text => { copied = text; };
  await button.click();
  assert.equal(copied, id("install").textContent);
  const late = button.click();
  id("lang-toggle").click();
  await late;
  timers.forEach(fn => fn());
  assert.equal(button.textContent, "复制");
  console.log("OK: 2 languages,", rich.length, "rich nodes, 4 examples, 9 crates, storage, clipboard, keyboard, metadata, links and PNGs");
})().catch(error => { console.error(error); process.exitCode = 1; });

// Every offline page must be useful before the enhancement script runs.
const nav = JSON.parse(read("docs/nav.json"));
assert.equal(nav.version, pubVer, "docs/nav.json version must match publicRelease.version");
const docsScript = read("site/docs/assets/docs.js");
const docsSheet = read("site/docs/assets/docs.css");
const indexScript = read("site/docs/assets/search-index.js");
const docsIndex = JSON.parse(indexScript.match(/^window\.MENEAU_DOCS_INDEX = (.*);\s*$/s)[1]);
const policy = "default-src 'none'; img-src 'self'; style-src 'self'; script-src 'self'; base-uri 'none'; form-action 'none'";
assert.doesNotMatch(docsSheet, /@import|url\s*\(|@font-face/i);
assert.doesNotMatch(docsScript, /\b(?:fetch|import|WebSocket|XMLHttpRequest|sendBeacon|EventSource|Worker|eval|Function)\s*[(.]|\b(?:innerHTML|outerHTML|insertAdjacentHTML|document\.write)\b|\.style\b/);
const allDocs = [];
const records = new Set();
function checkPage(lang, page) {
  const file = page ? lang + "/" + page.id + ".html" : "index.html";
  const body = read("site/docs/" + file);
  allDocs.push(body);
  assert.ok(body.includes('<html lang="' + lang + '"'), file);
  assert.ok(body.includes('<meta http-equiv="Content-Security-Policy" content="' + policy + '">'), file);
  assert.match(body, new RegExp(`<title>[^<]*Meneau ${escapedPubVer}</title>`), file);
  assert.ok(body.includes(`>${pubVer}</a>`), `${file}: docs nav version pill`);
  assert.doesNotMatch(body, /NO-GO|unreleased candidate|未发布候选版|\.\.\/Meneau\/crates\//i, file);
  if (workspaceVersion !== pubVer) {
    assert.ok(!body.includes(`Meneau ${workspaceVersion}`), `${file}: leaked ${workspaceVersion}`);
  }
  assert.match(body, /<main id="main">|<main id="main" /);
  assert.match(body, /<nav\b/);
  assert.doesNotMatch(body, /<(?:base|iframe|object|embed|style)\b|<[^>]*\s(?:style|srcset|poster|on\w+)\s*=/i);
  const scripts = [...body.matchAll(/<script\b[^>]*>[\s\S]*?<\/script>/gi)].map(m => m[0]);
  const assets = ("../".repeat(file.split("/").length - 1) || "./") + "assets/";
  assert.deepEqual(scripts, [
    '<script src="' + assets + 'docs.js"></script>',
    '<script defer src="' + assets + 'search-index.js"></script>',
  ]);
  assert.ok(body.includes('<link rel="stylesheet" href="' + assets + 'docs.css">'));
  for (const [, tag, href] of body.matchAll(/<(\w+)\b[^>]*?\s(?:src|href)="([^"]*)"/g)) {
    if (tag === "a" && href.startsWith("https://")) continue;
    assert.doesNotMatch(href, /^(?:\/|[a-z]+:)|\\/i);
    const dest = new URL(href, root + "docs/" + file);
    assert.ok(dest.href.startsWith(root), href);
    const path = "site/" + dest.href.slice(root.length).split("#")[0];
    assert.ok(fs.existsSync(path), path);
    if (dest.hash) assert.ok(read(path).includes('id="' + dest.hash.slice(1) + '"'), href);
  }
  if (!page) {
    for (const locale of nav.locales) assert.ok(body.includes('href="' + locale + '/index.html"'));
    return;
  }
  assert.ok(body.includes("<h1>" + page.title[lang] + "</h1>"), file);
  const alternate = body.match(/id="lang-toggle" href="([^"]+)"/)[1];
  const other = lang === "en" ? "zh-CN" : "en";
  assert.equal(new URL(alternate, root + "docs/" + file).href, root + "docs/" + other + "/" + page.id + ".html");
  assert.equal(body.match(/aria-current="page"/g).length, 1);
  assert.equal(body.match(/<details\b/g).length, 6);
  assert.match(body, /<article>[\s\S]+<figure>[\s\S]+class="copy"/);
  const toc = body.match(/<nav id="toc"[^>]*>(.*?)<\/nav>/s)[1];
  const anchors = [...body.matchAll(/<h[23] id="([^"]+)"/g)].map(m => m[1]);
  for (const anchor of anchors) assert.ok(toc.includes('href="#' + anchor + '"'));
  for (const anchor of ["", ...anchors]) records.add(file + "#" + anchor);
  if (page.id === "api/rustdoc") assert.equal(body.match(/data-crate="/g).length, 9);
}
checkPage("en", null);
for (const lang of nav.locales) for (const page of nav.pages) checkPage(lang, page);
for (const item of docsIndex) {
  const key = item.lang + "/" + item.id + ".html#" + item.anchor;
  assert.ok(records.delete(key), "invalid/duplicate result " + key);
  assert.ok(item.title && item.heading && item.excerpt && item.keywords.length, key);
}
assert.deepEqual([...records], []);
console.log("OK:", allDocs.length, "static pages,", docsIndex.length, "search results,",
            checkStyles(allDocs.join("\n"), docsSheet, docsScript, true));


async function exerciseDocs(lang, protocol) {
  const events = {};
  const callbacks = {};
  const sample = "let a = 1 < 2;";
  let selected, copied;
  class Control extends Element {
    constructor(tag) { super(tag); this.value = ""; }
    removeAttribute(name) { delete this.attrs[name]; }
    append(...items) { this.children = items; }
    replaceChildren(...items) { this.children = items; }
    showModal() { this.open = true; }
    close() { this.open = false; this.events.close?.(); }
    scrollIntoView() {}
    select() {}
    focus() { doc.activeElement = this; }
  }
  const controls = {};
  for (const key of ["theme-toggle", "lang-toggle", "transaction", "sidebar", "rail", "menu-toggle",
                     "drawer", "drawer-close", "compact-toc", "search-toggle", "search", "search-close",
                     "query", "results", "copy", "crate"]) controls[key] = new Control(key);
  const get = key => controls[key];
  const toc = ["counter", "transaction"].map((anchor, index) => {
    const link = new Control("a");
    link.hash = "#" + anchor;
    controls[anchor] = new Control("h2");
    controls[anchor].getBoundingClientRect = () => ({top: 90 + index * 400 - window.scrollY});
    return link;
  });
  controls.toc = new Control("nav");
  get("lang-toggle").setAttribute("href", "alternate.html");
  get("sidebar").querySelector = () => get("transaction");
  get("copy").closest = () => ({querySelector: () => ({textContent: sample})});
  get("crate").dataset.crate = "meneau_ui";
  get("crate").hidden = true;
  const doc = {
    documentElement: {lang, dataset: {root: "../../"}},
    addEventListener(type, fn) { events[type] = fn; },
    createElement: tag => new Control(tag),
    getElementById: get,
    querySelectorAll: key => ({"#toc a": toc, ".copy": [get("copy")], "[data-crate]": [get("crate")]}[key] || []),
  };
  const clipboard = {};
  const window = {
    scrollY: 0,
    addEventListener(type, fn) { callbacks[type] = fn; },
    getSelection: () => ({selectAllChildren(code) { selected = code.textContent; }}),
  };
  const sandbox = vm.createContext({
    document: doc, navigator: {clipboard}, window, location: {protocol, hash: "#transaction"},
    localStorage: new Proxy({}, { get() { throw Error("blocked"); } }), setTimeout() {},
  });
  vm.runInContext(docsScript, sandbox);
  vm.runInContext(indexScript, sandbox);
  events.DOMContentLoaded();
  assert.equal(toc[0].attrs["aria-current"], "location");
  window.scrollY = 400;
  callbacks.scroll();
  assert.equal(toc[0].attrs["aria-current"], undefined);
  assert.equal(toc[1].attrs["aria-current"], "location");
  assert.equal(get("lang-toggle").attrs.href, "alternate.html#transaction");
  if (protocol === "file:") assert.ok(get("crate").hidden && !get("crate").href);
  else assert.equal(get("crate").href, "../../../api/meneau_ui/index.html");
  for (const theme of themes) {
    assert.equal(doc.documentElement.dataset.theme, theme);
    get("theme-toggle").click();
  }
  callbacks.storage({key: "meneau-theme", newValue: "light"});
  assert.equal(doc.documentElement.dataset.theme, "light");
  get("menu-toggle").click();
  assert.equal(get("drawer").open, true);
  get("drawer-close").click();
  assert.equal(doc.activeElement, get("menu-toggle"));
  const key = (key, mods = {}) => ({key, ...mods, preventDefault() {}});
  events.keydown(key("k", {ctrlKey: true}));
  const query = get("query");
  assert.equal(doc.activeElement, query);
  for (const term of ["tx.notify", "TextSnapshot", "surface", lang === "en" ? "transaction" : "事务"]) {
    query.value = term;
    query.events.input();
    const links = get("results").children;
    assert.ok(links.length >= 2, term);
    assert.equal(links[0].lang, lang);
    assert.ok(links[0].href.startsWith("../../" + lang + "/"));
    query.events.keydown(key("ArrowDown"));
    assert.equal(links[1].attrs["aria-selected"], "true");
    query.events.keydown(key("ArrowUp"));
    assert.equal(links[0].attrs["aria-selected"], "true");
  }
  query.events.keydown(key("Enter", {isComposing: true}));
  assert.ok(get("search").open);
  query.events.keydown(key("Enter"));
  assert.equal(get("search").open, false);
  events.keydown(key("K", {metaKey: true}));
  assert.ok(get("search").open);
  events.keydown(key("Escape"));
  assert.equal(get("search").open, false);
  await get("copy").click();
  assert.equal(selected, sample);
  clipboard.writeText = async value => { copied = value; };
  await get("copy").click();
  assert.equal(copied, sample);
}
Promise.all(nav.locales.flatMap(lang => ["file:", "https:"].map(protocol => exerciseDocs(lang, protocol))))
  .then(() => console.log("OK: docs themes, keyboard search, drawer, storage denial, copy and rustdoc links"))
  .catch(error => { console.error(error); process.exitCode = 1; });
