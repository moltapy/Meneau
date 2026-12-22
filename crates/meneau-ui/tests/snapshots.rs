//! Deterministic widget rendering and accessibility integration tests.
//!
//! Every reactive widget family is rendered headlessly across two frames
//! through `WindowContext::render_root` with `MonospaceEstimateMeasurer`,
//! verifying non-empty scenes, frame-to-frame determinism, expected text runs,
//! and clean accessibility trees.

use meneau_core::{AccessibilityRole, Color, Scene, Size};
use meneau_ui::runtime::*;

const VIEWPORT: Size = Size::new(640.0, 480.0);

struct Sample(Box<dyn Fn() -> Node>);

impl View for Sample {
    fn view(&self, _: &Ui<Self>) -> Node {
        (self.0)()
    }
}

fn render_deterministic(
    cx: &mut AppContext,
    window: &mut WindowContext,
    build: impl Fn() -> Node + 'static,
) -> (Scene, meneau_core::A11yTree) {
    let view = AnyView::from_view(cx.new_entity(|_| Sample(Box::new(build))));
    let first = window.render_root(&view, cx, &mut MonospaceEstimateMeasurer);
    let first_a11y = window
        .accessibility()
        .expect("accessibility tree on first frame")
        .clone();
    let second = window.render_root(&view, cx, &mut MonospaceEstimateMeasurer);
    let second_a11y = window
        .accessibility()
        .expect("accessibility tree on second frame")
        .clone();

    assert!(!first.is_empty(), "rendered scene must not be empty");
    assert_eq!(
        first.commands().len(),
        second.commands().len(),
        "scene command count must be deterministic"
    );
    assert_eq!(
        first
            .texts()
            .iter()
            .map(|r| r.text.as_ref())
            .collect::<Vec<_>>(),
        second
            .texts()
            .iter()
            .map(|r| r.text.as_ref())
            .collect::<Vec<_>>(),
        "scene text runs must be deterministic"
    );
    assert_eq!(
        first_a11y.root.iter().count(),
        second_a11y.root.iter().count(),
        "accessibility tree size must be deterministic"
    );
    (first, first_a11y)
}

fn window() -> WindowContext {
    WindowContext::new(VIEWPORT, 1.0)
}

fn assert_scene_contains_labels(scene: &Scene, labels: &[&str]) {
    let joined: String = scene.texts().iter().map(|run| run.text.as_ref()).collect();
    for label in labels {
        assert!(
            joined.contains(label),
            "expected label {label:?} in scene texts {joined:?}"
        );
    }
}

#[test]
fn primitive_controls_render_deterministically() {
    let mut cx = AppContext::new();
    let mut w = window();
    let (scene, a11y) = render_deterministic(&mut cx, &mut w, || {
        let theme = meneau_theme::Theme::dark();
        div()
            .flex_col()
            .gap(6.0)
            .p(8.0)
            .child(button("Save", theme))
            .child(checkbox("Auto-save", true, theme))
            .child(list_row("Item Alpha", true, theme))
            .child(tab("Editor", true, theme))
            .into_node()
    });

    assert_scene_contains_labels(&scene, &["Save", "Auto-save", "Item Alpha", "Editor"]);
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::Button)
    );
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::CheckBox)
    );
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::ListItem)
    );
    assert!(a11y.root.iter().any(|n| n.role == AccessibilityRole::Tab));
}

#[test]
fn radio_switch_slider_spin_box_and_progress_render_deterministically() {
    let mut cx = AppContext::new();
    let radio_model = cx.new_entity(|cx| RadioGroupModel::new(Some(0), cx));
    let slider_model =
        cx.new_entity(|cx| SliderModel::new(60.0, 0.0, 100.0, cx).with_step(10.0, cx));
    let spin_model = cx.new_entity(|cx| SpinBoxModel::new(16.0, 8.0, 64.0, cx).with_step(2.0, cx));
    let mut w = window();

    let (scene, a11y) = render_deterministic(&mut cx, &mut w, move || {
        div()
            .flex_col()
            .gap(10.0)
            .p(12.0)
            .child(radio("Compact", true))
            .child(
                radio_group(&radio_model)
                    .label("Density")
                    .options(["Comfortable", "Cozy"]),
            )
            .child(switch("Dark mode", true))
            .child(slider(&slider_model).label("Opacity").w(200.0))
            .child(spin_box(&spin_model).label("Font size").w(150.0))
            .child(progress(0.75).label("Sync").w(200.0))
            .child(progress_indeterminate().label("Indexing").w(200.0))
            .into_node()
    });

    assert_scene_contains_labels(
        &scene,
        &[
            "Compact",
            "Comfortable",
            "Cozy",
            "Dark mode",
            "Opacity",
            "Font size",
            "Sync",
            "75%",
            "Indexing",
        ],
    );
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::RadioGroup)
    );
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::RadioButton)
    );
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::Switch)
    );
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::Slider)
    );
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::SpinButton)
    );
    assert!(
        a11y.root
            .iter()
            .filter(|n| n.role == AccessibilityRole::ProgressIndicator)
            .count()
            == 2
    );
}

#[test]
fn dialog_and_toast_render_deterministically() {
    let mut cx = AppContext::new();
    let mut w = window();
    let (toast_scene, toast_a11y) = render_deterministic(&mut cx, &mut w, || {
        div()
            .size_full()
            .flex_col()
            .gap(8.0)
            .child(
                toast("Build succeeded")
                    .kind(ToastKind::Success)
                    .title("Cargo"),
            )
            .into_node()
    });
    assert_scene_contains_labels(&toast_scene, &["Cargo", "Build succeeded"]);
    assert!(
        toast_a11y
            .root
            .iter()
            .any(|n| n.role == AccessibilityRole::Status)
    );

    let (scene, a11y) = render_deterministic(&mut cx, &mut w, || {
        div()
            .size_full()
            .child(
                dialog("Confirm Export")
                    .max_width(360.0)
                    .body(text("Write bundle to disk?")),
            )
            .into_node()
    });

    assert_scene_contains_labels(&scene, &["Confirm Export", "Write bundle to disk?"]);
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::Dialog && n.modal)
    );
}

#[test]
fn data_grid_tree_and_inspector_render_deterministically() {
    let mut cx = AppContext::new();
    let grid_model = cx.new_entity(|cx| {
        DataGridModel::new(
            vec![
                DataGridColumn::new("File").width(120.0),
                DataGridColumn::new("Lines").width(80.0),
            ],
            vec![
                DataGridRow::new("r1", vec!["app.rs".into(), "240".into()]),
                DataGridRow::new("r2", vec!["view.rs".into(), "180".into()]),
            ],
            cx,
        )
    });
    let tree_model = cx.new_entity(|cx| {
        TreeModel::new(
            vec![
                TreeItem::new("crates", "crates")
                    .expandable(true)
                    .expanded(true),
                TreeItem::new("ui", "meneau-ui").depth(1),
            ],
            cx,
        )
    });
    let mut w = window();

    let (scene, a11y) = render_deterministic(&mut cx, &mut w, move || {
        div()
            .flex_col()
            .gap(8.0)
            .p(8.0)
            .child(data_grid(&grid_model).label("Workspace").w(260.0))
            .child(tree(&tree_model).label("Project").w(260.0))
            .child(
                inspector()
                    .title("Properties")
                    .section("Layout")
                    .row("Width", "640 px")
                    .w(260.0),
            )
            .into_node()
    });

    assert_scene_contains_labels(
        &scene,
        &[
            "File",
            "Lines",
            "app.rs",
            "crates",
            "meneau-ui",
            "Layout",
            "Width",
            "640 px",
        ],
    );
    assert!(a11y.root.iter().any(|n| n.role == AccessibilityRole::Grid));
    assert!(a11y.root.iter().any(|n| n.role == AccessibilityRole::Tree));
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::Heading)
    );
}

#[test]
fn menu_bar_toolbar_and_command_palette_render_deterministically() {
    let mut cx = AppContext::new();
    let menu_bar_model = cx.new_entity(|cx| {
        MenuBarModel::new(
            vec![MenuBarItem::new(
                "file",
                "File",
                vec![MenuItemSpec::item("New"), MenuItemSpec::item("Open")],
            )],
            cx,
        )
    });
    menu_bar_model.update(&mut cx, |m, cx| {
        m.open(0, cx);
    });
    let toolbar_model = cx.new_entity(|cx| {
        ToolbarModel::new(
            vec![
                ToolbarItem::new("run", "Run").active(true),
                ToolbarItem::new("stop", "Stop"),
            ],
            cx,
        )
    });
    let palette_model = CommandPaletteModel::new(vec![
        CommandPaletteEntry::new("app.open", "Open File").with_shortcut("Ctrl+O"),
        CommandPaletteEntry::new("app.save", "Save File").with_shortcut("Ctrl+S"),
    ]);
    let mut w = window();

    let (chrome_scene, chrome_a11y) = render_deterministic(&mut cx, &mut w, move || {
        div()
            .size_full()
            .flex_col()
            .gap(8.0)
            .child(menu_bar(&menu_bar_model).label("Top Menu"))
            .child(toolbar(&toolbar_model).label("Actions"))
            .into_node()
    });

    assert_scene_contains_labels(&chrome_scene, &["File", "New", "Run", "Stop"]);
    assert!(
        chrome_a11y
            .root
            .iter()
            .any(|n| n.role == AccessibilityRole::MenuBar)
    );
    assert!(
        chrome_a11y
            .root
            .iter()
            .any(|n| n.role == AccessibilityRole::Toolbar)
    );

    let (palette_scene, palette_a11y) = render_deterministic(&mut cx, &mut w, move || {
        div()
            .size_full()
            .child(command_palette(&palette_model).title("Commands"))
            .into_node()
    });
    assert_scene_contains_labels(&palette_scene, &["Open File", "Save File"]);
    assert!(
        palette_a11y
            .root
            .iter()
            .any(|n| n.role == AccessibilityRole::Dialog)
    );
}

#[test]
fn container_and_text_widgets_render_deterministically() {
    let mut cx = AppContext::new();
    let tab_model = cx.new_entity(|cx| TabBarModel::new(1, cx));
    let select_model = cx.new_entity(|cx| SelectModel::new(Some(0), cx));
    let scroll_model = cx.new_entity(ScrollViewModel::new);
    let split_model = cx.new_entity(|cx| SplitterModel::new(0.5, cx));
    let dock_tree = DockNode::split(
        SplitDirection::Horizontal,
        0.5,
        DockNode::pane(DockPaneId::new(1), ["Files"]),
        DockNode::pane(DockPaneId::new(2), ["Editor"]),
    );
    let dock_model = cx.new_entity(|cx| DockModel::new(dock_tree, cx));
    let mut w = window();

    let (scene, a11y) = render_deterministic(&mut cx, &mut w, move || {
        div()
            .size_full()
            .flex_col()
            .gap(6.0)
            .child(tab_bar(&tab_model).tabs([TabSpec::new("Editor"), TabSpec::new("Logs")]))
            .child(
                select(&select_model)
                    .w(160.0)
                    .h(28.0)
                    .options([SelectOption::label("Dark"), SelectOption::label("Light")]),
            )
            .child(tooltip(
                "Helpful hint",
                popover(
                    false,
                    div().child(text("Trigger")),
                    div().child(text("Popup")),
                ),
            ))
            .child(
                scroll_view(&scroll_model).w(240.0).h(48.0).child(
                    rich_text()
                        .push_str("Rich ")
                        .span(RichSpan::new("bold").bold()),
                ),
            )
            .child(markdown("# Heading\n\nBody paragraph"))
            .child(
                splitter(
                    &split_model,
                    div().size_full().bg(Color::rgb(30, 34, 42)),
                    div().size_full().bg(Color::rgb(42, 46, 56)),
                )
                .w(240.0)
                .h(40.0),
            )
            .child(
                div()
                    .w(240.0)
                    .h(80.0)
                    .child(dock(dock_model.clone(), |_, _, label, _, _| {
                        div().size_full().child(text(label)).into_any_element()
                    })),
            )
            .into_node()
    });

    assert_scene_contains_labels(
        &scene,
        &["Editor", "Logs", "Dark", "Trigger", "Heading", "Files"],
    );
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::TabList)
    );
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::ScrollView)
    );
}

#[cfg(feature = "editing")]
#[test]
fn editing_widgets_render_deterministically() {
    let mut cx = AppContext::new();
    let field = cx.new_entity(|cx| TextFieldModel::new("hello", cx));
    let area = cx.new_entity(|cx| TextAreaModel::new("line one\nline two", cx));
    let mut w = window();

    let (scene, a11y) = render_deterministic(&mut cx, &mut w, move || {
        div()
            .flex_col()
            .gap(8.0)
            .p(8.0)
            .child(text_field(&field).w(240.0))
            .child(text_area(&area).w(240.0).h(120.0))
            .into_node()
    });

    assert_scene_contains_labels(&scene, &["hello", "line one", "line two"]);
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::TextInput)
    );
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::MultilineTextInput)
    );
}
