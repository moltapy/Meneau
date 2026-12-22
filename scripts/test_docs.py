"""Regression fixtures for docs generation, bilingual metadata and consumer isolation."""
import contextlib
import io
from pathlib import Path
import re
import tempfile
import unittest
from unittest.mock import patch
from html import unescape

import build_docs as build
import docs_guard as guard
import docs_consumer as consumer

SAMPLE = """# Heading

<!-- anchor: first -->
## Start

A [link](second.md).

<!-- example: demo-one; profile: minimal -->
```rust
fn main() {}
```
"""


class Documentation(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.path = self.root / "first.md"

    def scan(self, text):
        self.path.write_text(text, encoding="utf8")
        return guard.scan(self.path, "Heading", {"software"})

    def test_fence_locations_and_metadata(self):
        page = self.scan(SAMPLE)
        self.assertEqual(page.links, ["second.md"])
        self.assertEqual(page.examples[0].line, 10)
        self.assertEqual(page.contract(), ([(2, "first")], [("first", "demo-one", "minimal")], []))
        for old, new in (("first", "second"), ("demo-one", "demo-two"), ("minimal", "desktop")):
            self.assertNotEqual(self.scan(SAMPLE.replace(old, new)).contract(), page.contract())

    def test_reject_incomplete_or_ambiguous_examples(self):
        for text in [
            SAMPLE.rstrip()[:-3], SAMPLE.replace("rust", "rs"), SAMPLE.replace("minimal", "everything"),
            SAMPLE.replace("fn main", "fn demo"), SAMPLE.replace("## Start", "###"),
            SAMPLE.replace("<!-- example: demo-one; profile: minimal -->", ""),
            SAMPLE + "<!-- anchor: first -->\n## Second\nText\n",
            SAMPLE + "<!-- anchor: second -->\n## Second\n",
            SAMPLE + "## Heading without ID\n", SAMPLE + "TODO\n",
            SAMPLE + "Application::new()\n    .run()",
        ]:
            with self.subTest(text=text), self.assertRaises(ValueError):
                self.scan(text)

    def test_legacy_api(self):
        for term in ["RenderView", "TestApp", "Executor", "ViewContext", "Application::run",
                     "Application::new().run(", "Application::new() .run ("]:
            with self.subTest(term=term), self.assertRaisesRegex(ValueError, "stale API"):
                self.scan(SAMPLE + term)
        self.scan(SAMPLE + "Application::run_view")

    def test_structured_examples(self):
        guard.validate_block("toml", '[dependencies.meneau]\nfeatures=["software"]', {"software"})
        guard.validate_block("json", '{"jsonrpc":"2.0"}', set())
        for kind, text in [("toml", "[features"), ("json", "NaN"), ("json", "{}{}"),
                           ("toml", '[dependencies.meneau]\nfeatures=["ghost"]')]:
            with self.assertRaises(ValueError):
                guard.validate_block(kind, text, {"software"})

    def test_feature_contract(self):
        text = SAMPLE + '```toml\n[dependencies.meneau]\nfeatures=["software"]\n```\n'
        self.assertNotEqual(self.scan(text).contract(), self.scan(text.replace('"software"', '')).contract())
        self.path.write_text('| `software` | Yes | CPU |\n')
        with self.assertRaisesRegex(ValueError, "defaults"):
            guard.check_feature_table(self.path, "en", {"default": [], "software": []})

    def test_path_case_and_escape(self):
        self.scan(SAMPLE)
        guard.children.cache_clear()
        for url in ["First.md", "missing.md", "/first.md", "../first.md", "file:///a", "//host/path",
                    "%2froot", "jAvAsCript:alert(1)", "x\\file", "https://", "https://a:invalid"]:
            with self.subTest(url=url), self.assertRaises(ValueError):
                guard.destination(self.path, url, self.root)
        self.assertEqual(guard.destination(self.path, "first.md#first", self.root), (self.path, "first"))

    def test_safe_rendering(self):
        source = "docs/en/guide/start.md"
        self.assertEqual(build.rewrite("../api/crates.md#ui", source), "../api/crates.html#ui")
        self.assertEqual(build.rewrite("../../../site/assets/report.html", source), "../../../assets/report.html")
        for url in ["/root", "../%2e%2e/", "../../../../bad", "data:text/html,x", "javascript:foo"]:
            with self.assertRaises(ValueError):
                build.rewrite(url, source)
        self.assertNotIn("<img", build.inline("<img src=x>", source))
        raw = 'r##"border = "#6983b7""##'
        self.assertEqual(build.highlight(raw, "rust").count('class="tok-string"'), 1)
        for lang, sample in [("rust", 'let n = r#"<i>"#;'), ("toml", 'text = "<tag>"'),
                             ("json", '{"text":"</script>"}')]:
            output = build.highlight(sample, lang)
            self.assertIn('class="tok-', output)
            self.assertEqual(unescape(re.sub(r"<[^>]+>", "", output)), sample)

    def test_build_rejects_unknown_blocks_with_location(self):
        page = {"id": "index", "title": {"en": "Heading"}, "keywords": []}
        with patch.object(Path, "read_text", return_value="# Heading\n\n#### Unsupported"):
            with self.assertRaisesRegex(ValueError, "index.md:3"):
                build.render_page_source(page, "en")

    def test_check_detects_hand_edits_missing_and_extra_files(self):
        with patch.object(build, "OUT", self.root), patch.object(build, "build", return_value={"index.html": "ok"}), \
                patch("sys.argv", ["build_docs.py", "--check"]), contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaises(SystemExit):
                build.main()
            output = self.root / "index.html"
            output.write_text("changed")
            with self.assertRaises(SystemExit):
                build.main()
            self.assertEqual(output.read_text(), "changed")
            output.write_text("ok")
            build.main()
            self.path.write_text("unknown")
            with self.assertRaises(SystemExit):
                build.main()
            self.assertTrue(self.path.is_file())

    def test_consumers_are_isolated_by_profile_and_content(self):
        ex = self.scan(SAMPLE).examples[0]
        second = self.scan(SAMPLE.replace("minimal", "desktop")).examples[0]
        groups = consumer.group_examples([ex, ex, second])
        self.assertEqual(len(groups), 2)
        for profile, programs in groups.items():
            path, locations = consumer.prepare(self.root / profile, profile, programs)
            manifest = guard.manifest(path)
            self.assertIn("workspace", manifest)
            self.assertEqual(manifest["dependencies"]["meneau"]["default-features"], profile == "desktop")
            self.assertEqual(len(locations["ex0_demo_one"]), 2 if profile == "minimal" else 1)
            self.assertEqual(path.with_name("Cargo.lock").read_bytes(), (guard.ROOT / "Cargo.lock").read_bytes())

    def test_distinct_translations_compile_separately(self):
        first = self.scan(SAMPLE).examples[0]
        other = self.scan(SAMPLE.replace("{}", "{ println!(\"hello\"); }")).examples[0]
        programs = consumer.group_examples([first, other])["minimal"]
        path, locations = consumer.prepare(self.root / "minimal", "minimal", programs)
        self.assertEqual(len(locations), 2)
        self.assertEqual({p.read_text() for p in (path.parent / "src/bin").glob("*.rs")},
                         {first.code, other.code})

    def test_bilingual_contract_and_export_index(self):
        guard.check()
        original = Path.read_text

        def tamper(path, **kwargs):
            text = original(path, **kwargs)
            if path == build.OUT / "zh-CN/api/prelude.html":
                return text.replace("<code>AppHandle</code>", "<code>Missing</code>")
            return text

        with patch.object(Path, "read_text", tamper), self.assertRaisesRegex(ValueError, "index drift"):
            guard.check()
