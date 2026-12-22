//! Accessibility integration tests for public reactive controls.
//!
//! These tests use the public runtime API (`View`, `WindowContext`,
//! `AppContext`, `MonospaceEstimateMeasurer`, and `window.accessibility()`),
//! verifying that every widget family exposes its expected accessibility roles,
//! labels, values, value ranges, and interactive states.

use meneau_core::{A11yValueRange, AccessibilityLive, AccessibilityRole, Size};
use meneau_ui::runtime::*;

struct Simple<F>(F);

impl<F: Fn(meneau_theme::Theme) -> Node + 'static> View for Simple<F> {
    fn view(&self, ui: &Ui<Self>) -> Node {
        (self.0)(ui.theme())
    }
}

fn render_simple(
    cx: &mut AppContext,
    build: impl Fn(meneau_theme::Theme) -> Node + 'static,
) -> meneau_core::A11yTree {
    let mut window = WindowContext::new(Size::new(640.0, 480.0), 1.0);
    let root = AnyView::from_view(cx.new_entity(|_| Simple(build)));
    let scene = window.render_root(&root, cx, &mut MonospaceEstimateMeasurer);
    assert!(!scene.is_empty(), "rendered scene should not be empty");
    window
        .accessibility()
        .expect("accessibility tree should be available")
        .clone()
}

#[test]
fn button_and_checkbox_expose_roles_and_checked_state() {
    let mut cx = AppContext::new();
    let tree = render_simple(&mut cx, |theme| {
        div()
            .flex_col()
            .gap(8.0)
            .child(button("Save", theme).track_focus(FocusId::new()))
            .child(checkbox("Auto-save", true, theme).track_focus(FocusId::new()))
            .child(checkbox("Read only", false, theme).track_focus(FocusId::new()))
            .into_node()
    });

    let button = tree
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::Button)
        .expect("button node");
    assert!(button.focusable);

    let checkboxes: Vec<_> = tree
        .root
        .iter()
        .filter(|n| n.role == AccessibilityRole::CheckBox)
        .collect();
    assert_eq!(checkboxes.len(), 2);
    assert_eq!(checkboxes[0].checked, Some(true));
    assert!(checkboxes[0].focusable);
    assert_eq!(checkboxes[1].checked, Some(false));
}

#[test]
fn radio_and_radio_group_expose_roles_and_selection() {
    let mut cx = AppContext::new();
    let group_model = cx.new_entity(|cx| RadioGroupModel::new(Some(1), cx));
    let tree = render_simple(&mut cx, move |_| {
        div()
            .flex_col()
            .gap(8.0)
            .child(radio("Standalone", true))
            .child(radio("Locked", false).disabled(true))
            .child(
                radio_group(&group_model)
                    .label("Theme")
                    .options(["Light", "Dark"]),
            )
            .into_node()
    });

    let standalone = tree
        .root
        .iter()
        .find(|n| {
            n.role == AccessibilityRole::RadioButton && n.label.as_deref() == Some("Standalone")
        })
        .expect("standalone radio");
    assert_eq!(standalone.checked, Some(true));
    assert!(!standalone.disabled);
    assert!(standalone.focusable);

    let locked = tree
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::RadioButton && n.label.as_deref() == Some("Locked"))
        .expect("disabled radio");
    assert_eq!(locked.checked, Some(false));
    assert!(locked.disabled);
    assert!(!locked.focusable);

    let group = tree
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::RadioGroup)
        .expect("radio group");
    assert_eq!(group.label.as_deref(), Some("Theme"));

    let light = group
        .iter()
        .find(|n| n.role == AccessibilityRole::RadioButton && n.label.as_deref() == Some("Light"))
        .expect("Light radio");
    let dark = group
        .iter()
        .find(|n| n.role == AccessibilityRole::RadioButton && n.label.as_deref() == Some("Dark"))
        .expect("Dark radio");
    assert_eq!(light.checked, Some(false));
    assert_eq!(dark.checked, Some(true));
}

#[test]
fn switch_exposes_checked_and_disabled_semantics() {
    let mut cx = AppContext::new();
    let tree = render_simple(&mut cx, |_| {
        div()
            .flex_col()
            .gap(8.0)
            .child(switch("Notifications", true))
            .child(switch("Offline mode", false).disabled(true))
            .into_node()
    });

    let active = tree
        .root
        .iter()
        .find(|n| {
            n.role == AccessibilityRole::Switch && n.label.as_deref() == Some("Notifications")
        })
        .expect("active switch");
    assert_eq!(active.checked, Some(true));
    assert!(!active.disabled);
    assert!(active.focusable);

    let disabled = tree
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::Switch && n.label.as_deref() == Some("Offline mode"))
        .expect("disabled switch");
    assert_eq!(disabled.checked, Some(false));
    assert!(disabled.disabled);
    assert!(!disabled.focusable);
}

#[test]
fn slider_and_spin_box_expose_value_ranges() {
    let mut cx = AppContext::new();
    let slider_model =
        cx.new_entity(|cx| SliderModel::new(40.0, 0.0, 100.0, cx).with_step(5.0, cx));
    let spin_model = cx.new_entity(|cx| SpinBoxModel::new(14.0, 8.0, 72.0, cx).with_step(2.0, cx));

    let tree = render_simple(&mut cx, move |_| {
        div()
            .flex_col()
            .gap(8.0)
            .child(slider(&slider_model).label("Volume").w(200.0))
            .child(spin_box(&spin_model).label("Font size").w(150.0))
            .into_node()
    });

    let slider_node = tree
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::Slider)
        .expect("slider node");
    assert_eq!(slider_node.label.as_deref(), Some("Volume"));
    assert_eq!(slider_node.value.as_deref(), Some("40"));
    assert_eq!(slider_node.numeric_value, Some(40.0));
    assert_eq!(
        slider_node.value_range,
        Some(A11yValueRange::stepped(0.0, 100.0, 5.0))
    );
    assert!(slider_node.focusable);

    let spin_node = tree
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::SpinButton)
        .expect("spin button node");
    assert_eq!(spin_node.label.as_deref(), Some("Font size"));
    assert_eq!(spin_node.value.as_deref(), Some("14"));
    assert_eq!(spin_node.numeric_value, Some(14.0));
    assert_eq!(
        spin_node.value_range,
        Some(A11yValueRange::stepped(8.0, 72.0, 2.0))
    );
    assert!(spin_node.focusable);
}

#[test]
fn slider_and_spin_box_handle_a11y_increment_decrement_and_set_numeric() {
    use meneau_core::{A11yAction, A11yActionKind};

    let mut cx = AppContext::new();
    let slider_model =
        cx.new_entity(|cx| SliderModel::new(40.0, 0.0, 100.0, cx).with_step(5.0, cx));
    let spin_model = cx.new_entity(|cx| SpinBoxModel::new(14.0, 8.0, 72.0, cx).with_step(2.0, cx));
    let s_view = slider_model.clone();
    let sp_view = spin_model.clone();

    let mut window = WindowContext::new(Size::new(640.0, 480.0), 1.0);
    let root = AnyView::from_view(cx.new_entity(|_| {
        Simple(move |_| {
            div()
                .flex_col()
                .gap(8.0)
                .child(slider(&s_view).label("Volume").w(200.0))
                .child(spin_box(&sp_view).label("Font size").w(150.0))
                .into_node()
        })
    }));
    let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

    let a11y = window.accessibility().expect("a11y").clone();
    let slider_id = a11y
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::Slider)
        .expect("slider")
        .id;
    let spin_id = a11y
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::SpinButton)
        .expect("spin")
        .id;

    assert!(window.accessibility_action(
        A11yAction {
            target: slider_id,
            kind: A11yActionKind::Increment,
        },
        &mut cx,
    ));
    assert_eq!(slider_model.read(&cx).map(SliderModel::value), Some(45.0));

    assert!(window.accessibility_action(
        A11yAction {
            target: slider_id,
            kind: A11yActionKind::Decrement,
        },
        &mut cx,
    ));
    assert_eq!(slider_model.read(&cx).map(SliderModel::value), Some(40.0));

    assert!(window.accessibility_action(
        A11yAction {
            target: slider_id,
            kind: A11yActionKind::SetNumericValue { value: 75.0 },
        },
        &mut cx,
    ));
    assert_eq!(slider_model.read(&cx).map(SliderModel::value), Some(75.0));

    assert!(window.accessibility_action(
        A11yAction {
            target: spin_id,
            kind: A11yActionKind::Increment,
        },
        &mut cx,
    ));
    assert_eq!(spin_model.read(&cx).map(SpinBoxModel::value), Some(16.0));

    assert!(window.accessibility_action(
        A11yAction {
            target: spin_id,
            kind: A11yActionKind::Decrement,
        },
        &mut cx,
    ));
    assert_eq!(spin_model.read(&cx).map(SpinBoxModel::value), Some(14.0));

    assert!(window.accessibility_action(
        A11yAction {
            target: spin_id,
            kind: A11yActionKind::SetNumericValue { value: 24.0 },
        },
        &mut cx,
    ));
    assert_eq!(spin_model.read(&cx).map(SpinBoxModel::value), Some(24.0));

    // String SetValue must also work on both Slider and SpinBox, while invalid/non-finite
    // strings are ignored safely without mutating the current value.
    assert!(window.accessibility_action(
        A11yAction {
            target: slider_id,
            kind: A11yActionKind::SetValue(" 65 ".into()),
        },
        &mut cx,
    ));
    assert_eq!(slider_model.read(&cx).map(SliderModel::value), Some(65.0));

    for bad in ["not-a-number", "NaN", "inf", ""] {
        assert!(
            !window.accessibility_action(
                A11yAction {
                    target: slider_id,
                    kind: A11yActionKind::SetValue(bad.into()),
                },
                &mut cx,
            ),
            "Slider must reject invalid SetValue {bad:?}"
        );
    }
    assert_eq!(slider_model.read(&cx).map(SliderModel::value), Some(65.0));

    assert!(window.accessibility_action(
        A11yAction {
            target: spin_id,
            kind: A11yActionKind::SetValue(" 30.0 ".into()),
        },
        &mut cx,
    ));
    assert_eq!(spin_model.read(&cx).map(SpinBoxModel::value), Some(30.0));

    for bad in ["abc", "NaN", "-inf", ""] {
        assert!(
            !window.accessibility_action(
                A11yAction {
                    target: spin_id,
                    kind: A11yActionKind::SetValue(bad.into()),
                },
                &mut cx,
            ),
            "SpinBox must reject invalid SetValue {bad:?}"
        );
    }
    assert_eq!(spin_model.read(&cx).map(SpinBoxModel::value), Some(30.0));
}

#[test]
fn progress_bar_supports_determinate_and_indeterminate_semantics() {
    let mut cx = AppContext::new();
    let tree = render_simple(&mut cx, |_| {
        div()
            .flex_col()
            .gap(8.0)
            .child(progress(0.5).label("Download"))
            .child(progress_indeterminate().label("Indexing"))
            .into_node()
    });

    let det = tree
        .root
        .iter()
        .find(|n| {
            n.role == AccessibilityRole::ProgressIndicator && n.label.as_deref() == Some("Download")
        })
        .expect("determinate progress");
    assert_eq!(det.value.as_deref(), Some("50%"));
    assert_eq!(det.numeric_value, Some(0.5));
    assert_eq!(det.value_range, Some(A11yValueRange::new(0.0, 1.0)));

    let ind = tree
        .root
        .iter()
        .find(|n| {
            n.role == AccessibilityRole::ProgressIndicator && n.label.as_deref() == Some("Indexing")
        })
        .expect("indeterminate progress");
    assert_eq!(ind.value, None);
    assert_eq!(ind.numeric_value, None);
    assert_eq!(ind.value_range, None);
}

#[test]
fn dialog_and_toast_expose_modal_and_live_region_roles() {
    let mut cx = AppContext::new();
    let toast_tree = render_simple(&mut cx, |_| {
        div()
            .size_full()
            .flex_col()
            .gap(8.0)
            .child(toast("Saved changes").kind(ToastKind::Success))
            .child(
                toast("Disk almost full")
                    .kind(ToastKind::Warning)
                    .title("Storage"),
            )
            .into_node()
    });

    let status = toast_tree
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::Status)
        .expect("status toast");
    assert_eq!(status.label.as_deref(), Some("Saved changes"));
    assert_eq!(status.live, Some(AccessibilityLive::Polite));

    let alert = toast_tree
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::Alert)
        .expect("alert toast");
    assert_eq!(alert.label.as_deref(), Some("Storage"));
    assert_eq!(alert.description.as_deref(), Some("Disk almost full"));
    assert_eq!(alert.live, Some(AccessibilityLive::Assertive));

    let tree = render_simple(&mut cx, |_| {
        div()
            .size_full()
            .child(dialog("Confirm Delete").body(text("Remove this item?")))
            .into_node()
    });

    let dlg = tree
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::Dialog)
        .expect("dialog node");
    assert_eq!(dlg.label.as_deref(), Some("Confirm Delete"));
    assert!(dlg.modal);
}

#[test]
fn data_grid_tree_menu_bar_and_toolbar_expose_composite_semantics() {
    let mut cx = AppContext::new();

    let grid_model = cx.new_entity(|cx| {
        DataGridModel::new(
            vec![
                DataGridColumn::new("Name").width(120.0),
                DataGridColumn::new("Size").width(80.0),
            ],
            vec![
                DataGridRow::new("row-1", vec!["main.rs".into(), "4 KB".into()]),
                DataGridRow::new("row-2", vec!["lib.rs".into(), "2 KB".into()]),
            ],
            cx,
        )
    });
    grid_model.update(&mut cx, |m, cx| {
        m.select(1, cx);
    });

    let tree_model = cx.new_entity(|cx| {
        TreeModel::new(
            vec![
                TreeItem::new("src", "src").expandable(true).expanded(true),
                TreeItem::new("main", "main.rs").depth(1),
            ],
            cx,
        )
    });
    tree_model.update(&mut cx, |m, cx| {
        m.select(0, cx);
    });

    let menu_bar_model = cx.new_entity(|cx| {
        MenuBarModel::new(
            vec![MenuBarItem::new(
                "file",
                "File",
                vec![MenuItemSpec::item("Open"), MenuItemSpec::item("Save")],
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
                ToolbarItem::new("bold", "Bold").active(true),
                ToolbarItem::separator(),
                ToolbarItem::new("italic", "Italic").disabled(true),
            ],
            cx,
        )
    });

    let a11y = render_simple(&mut cx, move |_| {
        div()
            .size_full()
            .flex_col()
            .gap(8.0)
            .child(menu_bar(&menu_bar_model).label("Main menu"))
            .child(toolbar(&toolbar_model).label("Formatting"))
            .child(data_grid(&grid_model).label("Files").w(240.0))
            .child(tree(&tree_model).label("Explorer").w(240.0))
            .into_node()
    });

    let bar = a11y
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::MenuBar)
        .expect("menu bar");
    assert_eq!(bar.label.as_deref(), Some("Main menu"));
    let file_item = bar
        .iter()
        .find(|n| n.role == AccessibilityRole::MenuItem && n.label.as_deref() == Some("File"))
        .expect("File menu bar item");
    assert_eq!(file_item.expanded, Some(true));
    assert!(a11y.root.iter().any(|n| n.role == AccessibilityRole::Menu));

    let tb = a11y
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::Toolbar)
        .expect("toolbar");
    assert_eq!(tb.label.as_deref(), Some("Formatting"));
    let bold_btn = tb
        .iter()
        .find(|n| n.role == AccessibilityRole::Button && n.label.as_deref() == Some("Bold"))
        .expect("Bold button");
    assert!(bold_btn.selected);
    let italic_btn = tb
        .iter()
        .find(|n| n.role == AccessibilityRole::Button && n.label.as_deref() == Some("Italic"))
        .expect("Italic button");
    assert!(italic_btn.disabled);

    let grid_node = a11y
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::Grid)
        .expect("data grid");
    assert_eq!(grid_node.label.as_deref(), Some("Files"));
    assert!(
        grid_node.iter().any(
            |n| n.role == AccessibilityRole::ColumnHeader && n.label.as_deref() == Some("Name")
        )
    );
    assert!(
        grid_node
            .iter()
            .any(|n| n.role == AccessibilityRole::Row && n.selected)
    );
    assert!(
        grid_node
            .iter()
            .any(|n| n.role == AccessibilityRole::GridCell && n.label.as_deref() == Some("lib.rs"))
    );

    let tree_node = a11y
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::Tree)
        .expect("tree");
    assert_eq!(tree_node.label.as_deref(), Some("Explorer"));
    let src_item = tree_node
        .iter()
        .find(|n| n.role == AccessibilityRole::TreeItem && n.label.as_deref() == Some("src"))
        .expect("src tree item");
    assert_eq!(src_item.expanded, Some(true));
    assert!(src_item.selected);
}

#[cfg(feature = "editing")]
#[test]
fn a_text_field_exposes_text_input_and_undoes_and_redoes_its_text() {
    use meneau_core::{InputEvent, InputKey, KeyState, Modifiers};

    struct Field(Entity<TextFieldModel>);
    impl View for Field {
        fn view(&self, _: &Ui<Self>) -> Node {
            text_field(&self.0).w(200.0).into_node()
        }
    }

    let mut cx = AppContext::new();
    let field = cx.new_entity(|cx| TextFieldModel::new("a", cx));
    let root = AnyView::from_view(cx.new_entity(|_| Field(field.clone())));
    let mut window = WindowContext::new(Size::new(240.0, 60.0), 1.0);
    window.focus(field.read(&cx).unwrap().focus_id());
    let _ = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

    let a11y = window.accessibility().expect("a11y tree");
    assert!(
        a11y.root
            .iter()
            .any(|n| n.role == AccessibilityRole::TextInput)
    );

    let key = |key, modifiers| InputEvent::Key {
        key,
        state: KeyState::Pressed,
        modifiers,
        repeat: false,
    };
    window.dispatch_input(key(InputKey::End, Modifiers::NONE), &mut cx);
    window.dispatch_input(InputEvent::Text("bc".into()), &mut cx);
    assert_eq!(field.read(&cx).unwrap().text(), "abc");
    window.dispatch_input(key(InputKey::Character('z'), Modifiers::PRIMARY), &mut cx);
    assert_eq!(field.read(&cx).unwrap().text(), "a");
    window.dispatch_input(
        key(InputKey::Character('z'), Modifiers::PRIMARY_SHIFT),
        &mut cx,
    );
    assert_eq!(field.read(&cx).unwrap().text(), "abc");
}
