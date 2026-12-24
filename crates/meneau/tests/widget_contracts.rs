use super::*;
use accesskit::{Action, ActionData, Role};
use meneau::{
    core::InputKey as Key,
    widgets::{Icon, WidgetExt},
};

fn request(
    k: &Kernel,
    id: NodeId,
    action: Action,
    data: Option<ActionData>,
) -> accesskit::ActionRequest {
    accesskit::ActionRequest {
        target_tree: accesskit::TreeId::ROOT,
        target_node: accesskit::NodeId(k.node(id).unwrap().semantic.0.get()),
        action,
        data,
    }
}

#[test]
fn controlled_slider_routes_pointer_keyboard_and_accessibility() {
    let mut k = window(1);
    let mut region = Region::<f32>::new(RegionId(1), None);
    let mut mount = |k: &mut Kernel, disabled| {
        region
            .project(k, None, |ui| {
                let slider = ui
                    .slider(0.5)
                    .width(110)
                    .inset(5)
                    .step(0.125)
                    .name("Opacity")
                    .on_value_change(|v| v);
                ui.column([slider]).disabled(disabled).build()
            })
            .unwrap()
    };
    let root = mount(&mut k, false);
    let f = committed(&mut k);
    let id = k.node(root).unwrap().children[0];
    let slider = &f
        .accessibility
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Slider)
        .unwrap()
        .1;
    assert_eq!(slider.numeric_value_step(), Some(0.125));
    assert!(!slider.supports_action(Action::Click));
    k.key(&Key::Tab, false);
    for (key, expected) in [
        (Key::ArrowLeft, 0.375),
        (Key::ArrowUp, 0.625),
        (Key::Home, 0.),
        (Key::End, 1.),
        (Key::PageDown, 0.),
        (Key::PageUp, 1.),
    ] {
        assert_eq!(k.key(&key, false).unwrap().value, Some(expected));
    }
    for (action, expected) in [(Action::Decrement, 0.375), (Action::Increment, 0.625)] {
        let r = request(&k, id, action, None);
        assert_eq!(k.accessibility_action(&r).unwrap().value, Some(expected));
    }
    for data in [
        None,
        Some(ActionData::NumericValue(f64::NAN)),
        Some(ActionData::Value("bad".into())),
    ] {
        let r = request(&k, id, Action::SetValue, data);
        assert!(k.accessibility_action(&r).is_none());
    }
    let point = Point::new(30., 10.);
    assert_eq!(k.press(point), Some(id));
    assert_eq!(k.drag_fraction(point).unwrap().value, Some(0.25));
    let stale = k.release(Point::new(1000., -1.)).unwrap();
    assert_eq!(stale.value, Some(1.));
    assert!(k.capture().is_none());
    assert_eq!(k.press(point), Some(id));
    mount(&mut k, true);
    let f = committed(&mut k);
    assert!(k.focus().is_none() && k.capture().is_none());
    assert!(k.slider_fraction(id, point).is_none());
    assert!(region.take_action(&k, &stale).is_none());
    let slider = &f
        .accessibility
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Slider)
        .unwrap()
        .1;
    assert!(slider.is_disabled() && !slider.supports_action(Action::Increment));
}

struct Items(bool);
impl VirtualListSource<usize> for Items {
    fn row_count(&self) -> usize {
        1_000_000
    }
    fn item_key(&self, i: usize) -> u64 {
        if self.0 { 1 } else { i as u64 + 100 }
    }
    fn summary(&self, i: usize) -> Option<String> {
        Some(format!("Row {i}"))
    }
    fn project_item(&self, i: usize, ui: &mut ViewBuilder<'_, usize>) -> Node {
        ui.list_item(&self.summary(i).unwrap(), i == 900_001)
            .on_click(i)
    }
}

#[test]
fn virtual_rows_keep_identity_global_positions_and_action_guards() {
    let mut k = window(2);
    let mut r = Region::<usize>::new(RegionId(1), None);
    let root = r
        .project(&mut k, None, |ui| {
            ui.virtual_list(&Items(false), 900_000, 3, 0)
        })
        .unwrap();
    let f = committed(&mut k);
    let rows = k.node(root).unwrap().children.clone();
    assert_eq!(rows.len(), 3);
    let id = rows[1];
    assert!(
        f.accessibility
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::List && n.size_of_set() == Some(1_000_000))
    );
    assert!(
        f.accessibility
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::ListItem
                && n.position_in_set() == Some(900_001)
                && n.is_selected() == Some(true))
    );
    k.set_focus(Some(id));
    let old = k.key(&Key::Enter, false).unwrap();
    let semantic = k.node(id).unwrap().semantic;
    r.project(&mut k, None, |ui| {
        ui.virtual_list(&Items(false), 900_001, 3, 0)
    })
    .unwrap();
    committed(&mut k);
    assert_eq!(k.node(root).unwrap().children[0], id);
    assert_eq!(k.node(id).unwrap().semantic, semantic);
    assert_eq!(k.focus(), Some(id));
    assert!(k.node(rows[0]).is_none());
    assert_eq!(r.take_action(&k, &old), None);
    assert_eq!(
        r.project(&mut k, None, |ui| ui.virtual_list(&Items(true), 0, 2, 0)),
        Err(ProjectionError::DuplicateKey)
    );
    let d = k.key(&Key::Enter, false).unwrap();
    assert_eq!(r.take_action(&k, &d), Some(900_001));
}

#[test]
fn named_toolbar_reenters_at_last_button_and_rejects_unsupported_actions() {
    let mut k = window(3);
    let mut r = Region::new(RegionId(1), None);
    let root = r
        .project(&mut k, None, |ui| {
            let bar = ui
                .toolbar(
                    "History",
                    [
                        ui.icon_button(Icon::Previous, "Back").on_click(1),
                        ui.icon_button(Icon::Add, "Add").disabled(true).on_click(2),
                        ui.icon_button(Icon::Next, "Forward").on_click(3),
                    ],
                )
                .build();
            ui.column([bar, ui.link("Help").on_click(4), ui.toast("Saved").build()])
                .build()
        })
        .unwrap();
    let frame = committed(&mut k);
    let nodes = frame.accessibility.nodes;
    assert!(
        nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Status && n.live() == Some(accesskit::Live::Polite))
    );
    assert!(
        nodes
            .iter()
            .any(|(_, n)| n.label() == Some("Forward") && n.role() == Role::Button)
    );
    let bar = k.node(root).unwrap().children[0];
    let items = k.node(bar).unwrap().children.clone();
    assert_eq!(k.node(items[0]).unwrap().children.len(), 1);
    k.key(&Key::Tab, false);
    assert_eq!(k.focus(), Some(items[0]));
    k.key(&Key::ArrowRight, false);
    assert_eq!(k.focus(), Some(items[2]));
    k.key(&Key::Tab, false);
    assert_eq!(k.props(k.focus().unwrap()).unwrap().role, Some(Role::Link));
    k.key(&Key::Tab, true);
    assert_eq!(k.focus(), Some(items[2]));
    for (id, action, data) in [
        (items[0], Action::Increment, None),
        (items[0], Action::Click, Some(ActionData::NumericValue(2.))),
        (items[1], Action::Click, None),
        (bar, Action::Focus, None),
        (items[2], Action::Expand, None),
    ] {
        let req = request(&k, id, action, data);
        assert!(k.accessibility_action(&req).is_none());
    }
    let d = k.key(&Key::Space, false).unwrap();
    assert_eq!(r.take_action(&k, &d), Some(3));
}

#[test]
fn disabled_modal_is_inert_and_removing_the_active_item_repairs_focus() {
    let mut k = window(4);
    let mut r = Region::new(RegionId(1), None);
    let mut show = |k: &mut Kernel, disabled, hide: bool| {
        let id = r
            .project(k, None, |ui| {
                let opener = ui.menu_button("Open", false).on_click(0);
                let mut items = vec![];
                if !hide {
                    items.push(ui.button("First").key(1).on_click(1));
                }
                items.push(ui.button("Last").key(2).on_click(2));
                let dialog = ui.dialog("Dialog", items).on_dismiss(3);
                ui.column([opener, ui.backdrop(dialog).disabled(disabled).build()])
                    .build()
            })
            .unwrap();
        committed(k);
        k.node(id).unwrap().children[0]
    };
    let opener = show(&mut k, true, false);
    let expand = request(&k, opener, Action::Expand, None);
    assert_eq!(k.accessibility_action(&expand).unwrap().target, opener);
    assert!(
        k.accessibility_action(&request(&k, opener, Action::Collapse, None))
            .is_none()
    );
    show(&mut k, false, false);
    assert!(!k.interactive(opener));
    assert_eq!(
        k.props(k.focus().unwrap()).unwrap().name.as_deref(),
        Some("First")
    );
    show(&mut k, false, true);
    assert_eq!(
        k.props(k.focus().unwrap()).unwrap().name.as_deref(),
        Some("Last")
    );
    show(&mut k, true, true);
    assert_eq!(k.focus(), Some(opener));
}

#[test]
fn nested_layout_bubbles_to_action_but_preserves_nested_controls() {
    let mut k = window(5);
    let mut r = Region::new(RegionId(1), None);
    let root = r
        .project(&mut k, None, |ui| {
            let label = ui
                .row([ui.text("A").width(30).height(20).build()])
                .width(100)
                .height(40)
                .build();
            let button = ui.button("Details").on_context_menu(4).on_click(2);
            ui.column([label, button]).on_click(1)
        })
        .unwrap();
    committed(&mut k);
    let id = k.node(root).unwrap().children[1];
    let p = Point::new(5., 5.);
    assert_eq!(k.press(p), Some(root));
    let d = k.release(p).unwrap();
    assert_eq!(r.take_action(&k, &d), Some(1));
    let leaf = k.node(id).unwrap().children[0];
    let rect = k.node(leaf).unwrap().bounds;
    let p = Point::new(rect.x + 1., rect.y + 1.);
    assert_eq!(k.press(p), Some(id));
    let d = k.release(p).unwrap();
    assert_eq!(r.take_action(&k, &d), Some(2));
    let d = k.context_at(p).unwrap();
    assert_eq!(r.take_action(&k, &d), Some(4));
}

#[cfg(feature = "ui-testing")]
#[test]
fn controlled_state_roundtrip_matches_pixels_semantics_and_focus() {
    let mut session = meneau::test::Session::new(WindowKey(7), 360, 240);
    let mut region = Region::new(RegionId(1), None);
    let mut snapshot = |on: bool| {
        region
            .project(&mut session.kernel, None, |ui| {
                let header = ui
                    .toolbar(
                        "Controls",
                        [
                            ui.icon_button(Icon::Add, "Create").on_click(1),
                            ui.icon_button(Icon::Close, "Remove")
                                .disabled(!on)
                                .on_click(2),
                        ],
                    )
                    .build();
                ui.column([
                    header,
                    ui.checkbox("Enabled", on).on_click(3),
                    ui.slider(if on { 0.75 } else { 0.25 })
                        .name("Volume")
                        .on_value_change(|_| 4),
                    ui.progress(if on { 1. } else { 0. })
                        .name("Progress")
                        .build(),
                    ui.link("Help").on_click(5),
                ])
                .gap(5)
                .build()
            })
            .unwrap();
        if session.kernel.focus().is_none() {
            session.kernel.key(&Key::Tab, false);
        }
        session.snapshot().unwrap()
    };
    let a = snapshot(false);
    let b = snapshot(true);
    let c = snapshot(false);
    assert!(a.semantics.contains("focus=true") && a.semantics.contains("numeric=Some(0.25)"));
    assert!(
        b.semantics.contains("toggled=Some(True)") && b.semantics.contains("numeric=Some(0.75)")
    );
    assert_ne!(a.semantics, b.semantics);
    assert!(a.image.pixels() != b.image.pixels());
    assert_eq!(a.semantics, c.semantics);
    assert!(a.image.pixels() == c.image.pixels());
}
