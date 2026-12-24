"""Adversarial graph and source fixtures. Never edit a real manifest."""
from copy import deepcopy
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import layer_guard as guard
from layer_guard import CONFIG, CORE, I18N, RENDER, TEXT, THEME, UI, WINDOW


ROOT = Path(__file__).resolve().parents[1]


class Graph(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.original = json.loads(subprocess.check_output([
            "cargo", "metadata", "--locked", "--offline", "--all-features", "--format-version", "1",
        ], cwd=ROOT))

    def setUp(self):
        self.data = deepcopy(self.original)
        self.packages = {p["name"]: p for p in self.data["packages"]}
        self.nodes = {n["id"]: n for n in self.data["resolve"]["nodes"]}

    def add(self, name, target, /, kind=None, **attrs):
        package = self.packages[target]
        dep = dict(name=target, source=package["source"], features=[], kind=kind, target=None,
                   path=str(Path(package["manifest_path"]).parent), rename=None,
                   optional=False, uses_default_features=False)
        dep.update(attrs)
        self.packages[name]["dependencies"].append(dep)
        self.nodes[self.packages[name]["id"]]["deps"].append({
            "pkg": package["id"], "name": (dep["rename"] or target).replace("-", "_"),
            "dep_kinds": [{"kind": kind, "target": dep["target"]}],
        })

    def reject(self, code, package=None, dep=None):
        errors = guard.check_layers(self.data)
        self.assertTrue(any(e.code == code and (not package or e.package == package)
                            and (not dep or e.dependency == dep) for e in errors), errors)

    def test_reviewed_graph_including_render_text_and_five_dev_edges(self):
        self.assertEqual(guard.check_layers(self.data), [])
        ids = {self.packages[p]["id"]: p for p in guard.ALLOWED}
        dev = {(name, ids[d["pkg"]]) for key, name in ids.items() for d in self.nodes[key]["deps"]
               if d["pkg"] in ids and any(k["kind"] == "dev" for k in d["dep_kinds"])}
        self.assertEqual(dev, set(guard.DEV))
        self.assertIn(TEXT, [d["name"] for d in self.packages[RENDER]["dependencies"]])

    def test_ui_dev_wgpu_rejected(self):
        self.add(UI, "wgpu", kind="dev")
        self.reject("layer", UI, "wgpu")

    def test_ui_dev_winit_rejected(self):
        self.add(UI, "winit", kind="dev")
        self.reject("layer", UI, "winit")

    def test_ui_dev_render_rejected(self):
        self.add(UI, RENDER, kind="dev")
        self.reject("layer", UI, RENDER)

    def test_ui_dev_window_rejected(self):
        self.add(UI, WINDOW, kind="dev")
        self.reject("layer", UI, WINDOW)

    def test_ui_renamed_dev_gpu_rejected(self):
        self.add(UI, "wgpu", kind="dev", rename="helper")
        self.reject("layer", UI, "wgpu")

    def test_ui_target_specific_dev_gpu_rejected(self):
        self.add(UI, "winit", kind="dev", target="cfg(windows)")
        self.reject("layer", UI, "winit")

    def test_ui_unresolved_dev_gpu_rejected(self):
        self.add(UI, "wgpu", kind="dev", target="cfg(unix)", rename="helper")
        self.nodes[self.packages[UI]["id"]]["deps"].pop()
        self.reject("layer", UI, "wgpu")
        self.reject("resolve", UI, "wgpu")

    def test_existing_self_dev_allowed(self):
        self.assertEqual(guard.DEV[UI, UI], {"editing", "testing"})
        self.assertEqual(guard.check_layers(self.data), [])

    def test_existing_five_dev_edges_allowed(self):
        self.assertEqual(set(guard.DEV), {("meneau", RENDER), (RENDER, THEME),
                                          (RENDER, UI), (UI, UI), (WINDOW, CONFIG)})
        self.assertEqual(guard.check_layers(self.data), [])

    def test_ui_forbidden_exact_set_and_zeno_allowed(self):
        self.assertEqual(
            guard.UI_FORBIDDEN,
            frozenset({"wgpu", "winit", "rfd", "raw-window-handle", WINDOW, RENDER}),
        )
        ui_deps = {d["name"] for d in self.packages[UI]["dependencies"] if d["kind"] is None}
        self.assertIn("zeno", ui_deps)
        self.assertEqual(guard.check_layers(self.data), [])

    def test_ui_forbids_rfd_and_raw_window_handle_across_all_dependency_kinds(self):
        for forbidden_dep in ("rfd", "raw-window-handle"):
            for label, kwargs in [
                ("normal", {}),
                ("renamed", {"rename": "native_bridge"}),
                ("target", {"target": 'cfg(target_os = "windows")'}),
                ("optional", {"optional": True}),
                ("build", {"kind": "build"}),
                ("renamed_optional_target", {"rename": "bridge", "optional": True, "target": "cfg(unix)"}),
            ]:
                with self.subTest(dep=forbidden_dep, case=label):
                    self.setUp()
                    self.add(UI, forbidden_dep, **kwargs)
                    self.reject("layer", UI, forbidden_dep)
                    self.reject("ui-closure", UI, forbidden_dep)
            # Unresolved platform dependency (omitted from active target resolve nodes) must still fail.
            with self.subTest(dep=forbidden_dep, case="unresolved_platform"):
                self.setUp()
                self.add(UI, forbidden_dep, rename="platform_only", target="cfg(target_os = \"macos\")", optional=True)
                self.nodes[self.packages[UI]["id"]]["deps"].pop()
                self.reject("layer", UI, forbidden_dep)
            # Transitive production reachability via an allowed dependency must also fail ui-closure.
            with self.subTest(dep=forbidden_dep, case="transitive_closure"):
                self.setUp()
                self.add(THEME, forbidden_dep)
                self.reject("ui-closure", UI, forbidden_dep)

    def test_core_forbids_native_dependencies(self):
        for native_dep in ("rfd", "raw-window-handle", "winit", "wgpu"):
            for kind in (None, "build"):
                with self.subTest(dep=native_dep, kind=kind):
                    self.setUp()
                    self.add(CORE, native_dep, kind=kind)
                    self.reject("core", CORE, native_dep)

    def test_matrix_and_cycles(self):
        for source, dep in [(CORE, CONFIG), (UI, WINDOW), (UI, RENDER), (WINDOW, UI),
                            (WINDOW, THEME), (TEXT, RENDER), (RENDER, UI)]:
            self.add(source, dep)
            self.reject("layer", source, dep)
        self.reject("cycle")

    def test_renamed_optional_target_and_build_dependencies(self):
        self.add(UI, WINDOW, rename="innocent", optional=True, target="cfg(windows)")
        self.add(WINDOW, THEME, kind="build")
        self.add(CORE, "serde", kind="build")
        self.reject("layer", UI, WINDOW)
        self.reject("layer", WINDOW, THEME)
        self.reject("core", CORE, "serde")

    def test_serialization_cannot_leak_into_core(self):
        for package in ("serde", "serde_json"):
            self.add(CORE, package)
            self.reject("core", CORE, package)

    def test_ui_external_closure(self):
        self.add(UI, "winit", optional=True)
        self.add(UI, "wgpu", kind="build", rename="something")
        self.reject("ui-closure", UI, "winit")
        self.reject("ui-closure", UI, "wgpu")

    def test_unresolved_platform_dependencies(self):
        for target in ("winit", "wgpu"):
            self.add(UI, target, rename="backend", target="cfg(windows)", optional=True)
            self.nodes[self.packages[UI]["id"]]["deps"].pop()
            self.reject("layer", UI, target)

    def test_dev_declarations(self):
        self.add(UI, I18N, kind="dev")
        next(d for d in self.packages[UI]["dependencies"] if d["name"] == UI)["features"] = []
        self.reject("dev", UI, I18N)
        self.reject("dev", UI, UI)

    def test_dev_does_not_mask_normal(self):
        node = self.nodes[self.packages[RENDER]["id"]]
        dep = next(d for d in node["deps"] if d["pkg"] == self.packages[UI]["id"])
        dep["dep_kinds"].append({"kind": None, "target": None})
        self.reject("resolve", RENDER, UI)

    def test_member_and_dependency_identity(self):
        package = deepcopy(self.packages[CORE])
        package["id"] = "registry-copy"
        self.data["packages"].append(package)
        node = self.nodes[self.packages[TEXT]["id"]]
        next(d for d in node["deps"] if d["pkg"] == self.packages[CORE]["id"])["pkg"] = package["id"]
        self.nodes[package["id"]] = {"id": package["id"], "deps": []}
        self.data["resolve"]["nodes"].append(self.nodes[package["id"]])
        self.reject("source", TEXT, CORE)
        self.data["workspace_members"].append(package["id"])
        self.reject("members")

    def test_window_requires_explicit_gpu_even_if_resolver_unified_it(self):
        dep = next(d for d in self.packages[WINDOW]["dependencies"] if d["name"] == RENDER)
        dep["features"] = []
        self.reject("gpu", WINDOW, RENDER)

    def test_headless_requires_real_software_and_exact_package_names(self):
        facade = "meneau v1\nwgpu-lookalike v1\n"
        ui = "meneau-ui v1\n"
        software = facade + "meneau-render v1\n"
        with patch("subprocess.check_output", side_effect=[facade, software, facade, software, software, software, facade, software, software, ui]):
            self.assertEqual(guard.check_headless_features(ROOT), [])
        with patch("subprocess.check_output", side_effect=[
            facade + "wgpu v1", facade, facade + "winit v1", software + "meneau-window v1", software, software, facade, software, software, ui + "winit v1",
        ]):
            errors = guard.check_headless_features(ROOT)
            self.assertEqual([e.dependency for e in errors], ["wgpu", None, "winit", WINDOW, "winit"])
        with patch("subprocess.check_output", side_effect=[
            facade, software, facade, software, software, software, facade, software, software, ui + "meneau-render v1",
        ]):
            errors = guard.check_headless_features(ROOT)
            self.assertEqual([(e.package, e.dependency) for e in errors], [(UI, RENDER)])
        for forbidden_native in ("rfd", "raw-window-handle"):
            with self.subTest(forbidden_native=forbidden_native), patch("subprocess.check_output", side_effect=[
                facade + f"{forbidden_native} v1\n", software, facade, software, software, software,
                facade, software, software, ui + f"{forbidden_native} v1\n",
            ]):
                errors = guard.check_headless_features(ROOT)
                self.assertEqual(
                    [(e.package, e.dependency) for e in errors],
                    [("meneau", forbidden_native), (UI, forbidden_native)],
                )


class Sources(unittest.TestCase):
    def setUp(self):
        target = ROOT / "target"
        target.mkdir(exist_ok=True)
        directory = tempfile.TemporaryDirectory(dir=target)
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.lib = self.root / "crates" / CORE / "src/lib.rs"
        self.lib.parent.mkdir(parents=True)
        self.meta = {"workspace_members": [CORE], "packages": [
            {"id": CORE, "name": CORE, "targets": [{"kind": ["lib"], "src_path": str(self.lib)}]},
        ]}

    def test_unsafe_false_declarations(self):
        for fake in [
            "// #![forbid(unsafe_code)]", "/* /* */ #![forbid(unsafe_code)] */",
            '#![doc = r##"#![forbid(unsafe_code)]"##]', '#![doc = "#![forbid(unsafe_code)]"]',
            "#![cfg_attr(test, forbid(unsafe_code))]", "#![deny(unsafe_code)]",
            "#![warn(unsafe_code)]", "mod inner { #![forbid(unsafe_code)] }",
        ]:
            with self.subTest(fake=fake):
                self.lib.write_text(fake, encoding="utf-8")
                self.assertIn("forbid", [e.code for e in guard.check_unsafe(self.meta, self.root)])

    def test_missing_root_and_unsafe_usage(self):
        self.assertTrue(guard.check_unsafe(self.meta, self.root))
        self.lib.write_text('//! unsafe\n#![forbid(unsafe_code)]\nconst S: &str = r"unsafe {";')
        self.assertEqual(guard.check_unsafe(self.meta, self.root), [])
        self.lib.with_name("extra.rs").write_text("fn f() { unsafe {} }")
        self.assertEqual([e.code for e in guard.check_unsafe(self.meta, self.root)], ["unsafe"])

    def test_ui_forbids_unsafe_native_handle_bridge(self):
        ui_lib = self.root / "crates" / UI / "src/lib.rs"
        ui_lib.parent.mkdir(parents=True)
        ui_lib.write_text("#![forbid(unsafe_code)]\npub mod bridge;\n", encoding="utf-8")
        (ui_lib.parent / "bridge.rs").write_text(
            "pub fn raw_handle_ptr(p: *const ()) { unsafe { let _ = *p; } }\n",
            encoding="utf-8",
        )
        ui_meta = {"workspace_members": [UI], "packages": [
            {"id": UI, "name": UI, "targets": [{"kind": ["lib"], "src_path": str(ui_lib)}]},
        ]}
        self.assertEqual([e.code for e in guard.check_unsafe(ui_meta, self.root)], ["unsafe"])

    def test_domain_policy_and_event_drift(self):
        path = self.root / "crates" / UI / "src/runtime/element.rs"
        path.parent.mkdir(parents=True)
        baseline = json.loads((ROOT / "docs/baselines/0.3.0/domain-purity.json").read_text())
        baseline["public_event_methods"] = {"meneau-ui::runtime::KeyDownEvent": []}
        fixture = ('pub struct KeyDownEvent; impl KeyDownEvent {}\n'
                   '// pub fn is_agent() {}\nconst S: &str = "pub fn is_terminal_copy";\n')
        path.write_text(fixture)
        self.assertEqual(guard.check_domain_purity(self.root, baseline), [])
        for extra, code in [
            ("impl KeyDownEvent { pub fn is_terminal_cut() {} }", "policy"),
            ("impl r#KeyDownEvent { pub fn is_terminal_cut() {} }", "policy"),
            ("impl self::KeyDownEvent { pub fn go_to_last() {} }", "event"),
            ("pub struct OtherEvent;", "event"),
            ("impl Tool { pub fn is_lsp_action() {} }", "policy"),
        ]:
            path.write_text(fixture + extra)
            self.assertIn(code, [e.code for e in guard.check_domain_purity(self.root, baseline)])
        path.write_text(fixture + "impl KeyDownEvent { pub fn is_terminal_copy() {} }")
        self.assertIn("policy", [e.code for e in guard.check_domain_purity(self.root, baseline)])
