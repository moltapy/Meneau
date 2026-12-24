"""Adversarial source and budget checks for domain purity and prelude exports."""
import json
import tempfile
import unittest
from pathlib import Path

import layer_guard as guard
import prelude_guard as prelude


ROOT = Path(__file__).resolve().parents[1]


class EventPurity(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.source = self.root / "crates/meneau-widgets/src/runtime/surface/input.rs"
        self.source.parent.mkdir(parents=True)
        self.baseline = json.loads((ROOT / "docs/baselines/0.3.0/domain-purity.json").read_bytes())
        self.baseline["public_event_methods"] = {
            "meneau-widgets::runtime::HitRegion": ["accessibility", "cursor", "focus", "new", "on_input"],
            "meneau-widgets::runtime::KeyDownEvent": [],
            "meneau-widgets::runtime::SurfaceEvent": [],
        }
        self.fixture = """pub enum SurfaceEvent {}
pub struct HitRegion;
impl HitRegion {
    pub fn accessibility() {}
    pub fn cursor() {}
    pub fn focus() {}
    pub fn new() {}
    pub fn on_input() {}
}
pub struct KeyDownEvent;
"""

    def violations(self, code):
        self.source.write_text(code, encoding="utf-8")
        return [v.code for v in guard.check_domain_purity(self.root, self.baseline)]

    def test_exact_surface(self):
        self.assertEqual(self.violations(self.fixture), [])
        for addition, issue in [
            ("pub enum OtherEvent {}", "event"),
            ("impl HitRegion { pub fn extra() {} }", "event"),
            ("impl HitRegion { pub fn is_terminal_cut() {} }", "policy"),
            ("pub struct Other;", "event"),
            ("impl KeyDownEvent { pub fn revised() {} }", "event"),
        ]:
            with self.subTest(addition=addition):
                self.assertIn(issue, self.violations(self.fixture + addition))
        self.assertIn("event", self.violations(self.fixture.replace("pub enum SurfaceEvent {}", "")))

    def test_baseline_cannot_grant_shortcuts(self):
        self.baseline["legacy_product_helpers"] = {"meneau-widgets::runtime::HitRegion": ["is_terminal_cut"]}
        self.assertIn("budget", self.violations(self.fixture))


class Prelude(unittest.TestCase):
    def test_drift(self):
        source = prelude.FACADE.read_text(encoding="utf-8")
        groups = json.loads(prelude.ALLOWLIST.read_bytes())
        self.assertGreater(prelude.verify(source, groups), 0)
        for addition in [
            "pub use meneau_ui::prelude::*;",
            "pub use meneau_ui::{App};",
            "pub use meneau_ui::{Executor};",
            "pub use meneau_ui::{Dock};",
            "pub use meneau_ui::{Dock as Secret};",
        ]:
            with self.subTest(addition=addition), self.assertRaises(ValueError):
                prelude.verify(source.replace("pub mod prelude {", "pub mod prelude {\n" + addition), groups)
        with self.assertRaises(ValueError):
            prelude.verify(source.replace('feature = "window"', 'feature = "devtools"'), groups)
        with self.assertRaises(ValueError):
            prelude.verify(source.replace("pub use meneau_core::{", "pub use meneau_ui::{"), groups)
        with self.assertRaises(ValueError):
            prelude.verify("pub use runtime::*;\n" + source, groups)
        with self.assertRaises(ValueError):
            prelude.verify(source + "\npub use runtime::*;\n", groups)
        with self.assertRaises(ValueError):
            root_part, rest = source.split("pub mod prelude {")
            prelude.verify(root_part.replace("Point, ", "") + "pub mod prelude {" + rest, groups)
        with self.assertRaises(ValueError):
            root_part, rest = source.split("pub mod prelude {")
            spoofed = root_part.replace("Point, ", "") + "\n// pub use meneau_core::{Point};\n"
            prelude.verify(spoofed + "pub mod prelude {" + rest, groups)

    def test_root_literals_and_false_cfg(self):
        source = prelude.FACADE.read_text(encoding="utf-8")
        groups = json.loads(prelude.ALLOWLIST.read_bytes())
        root, body = source.split("pub mod prelude {")
        missing = root.replace("Point, ", "") + "pub mod prelude {" + body
        for fake in ['const _: &str = "pub use meneau_core::{Point};";',
                     'const _: &str = r#"pub use meneau_core::{Point};"#;',
                     '#[cfg(any())] pub use meneau_core::{Point};',
                     '#[cfg(any())] #[cfg(feature = "devtools")] pub use meneau_core::{Point};',
                     'mod hidden { pub use meneau_core::{Point}; }']:
            with self.subTest(fake=fake), self.assertRaises(ValueError):
                prelude.verify(fake + "\n" + missing, groups)
        with self.assertRaises(ValueError):
            prelude.verify(source.replace("pub mod prelude {", "#[cfg(any())]\npub mod prelude {"), groups)
        with self.assertRaises(ValueError):
            prelude.verify("pub use meneau_ui::runtime::View as App;\n" + source, groups)
        prelude.verify('const _: &str = "pub use foo::*;";\n' + source, groups)
