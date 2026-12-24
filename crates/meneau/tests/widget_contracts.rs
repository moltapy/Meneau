use super::*;
use accesskit::{Action, ActionData, Role};
use meneau::{core::InputKey as Key, widgets::WidgetExt};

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
