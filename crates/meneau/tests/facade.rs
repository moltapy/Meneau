use meneau::prelude::*;
use std::any::TypeId;

struct Card;

impl View for Card {
    fn view(&self, _: &Ui<Self>) -> Node {
        div()
            .p(8.0)
            .flex_col()
            .gap(4.0)
            .child(div().h(24.0).bg(Color::BLACK))
            .child(text("Meneau"))
            .child(progress(0.5).w(80.0))
            .child(switch("Notifications", true))
            .into_node()
    }
}

#[test]
fn facade_re_exports_the_reactive_runtime() {
    let mut app = AppContext::new();
    let root = AnyView::from_view(app.new_entity(|_| Card));
    let mut window = WindowContext::new(Size::new(160.0, 120.0), 1.0);
    let scene = window.render_root(
        &root,
        &mut app,
        &mut meneau::runtime::MonospaceEstimateMeasurer,
    );

    assert!(!scene.is_empty());
    assert!(
        scene
            .texts()
            .iter()
            .any(|run| run.text.as_ref() == "Meneau"),
        "expected text run from prelude view"
    );
    let a11y = window.accessibility().expect("accessibility tree");
    assert!(
        a11y.root
            .iter()
            .any(|node| node.role == AccessibilityRole::ProgressIndicator)
    );
    assert!(
        a11y.root
            .iter()
            .any(|node| node.role == AccessibilityRole::Switch)
    );
}

#[test]
fn facade_re_exports_config_and_text_types() {
    let config = TextConfig::code();
    assert_eq!(config.validate(), Ok(()));
    let style = TextStyle::from_config(&config);
    assert_eq!(style.family, FontFamily::Monospace);
    assert_eq!(style.weight, FontWeight::NORMAL);
    assert_eq!(style.font_size, config.font_size);
}

#[test]
fn the_prelude_resolves_every_shared_name_to_one_stack() {
    assert_eq!(
        TypeId::of::<Entity<()>>(),
        TypeId::of::<meneau::runtime::Entity<()>>()
    );
    assert_eq!(
        TypeId::of::<WeakEntity<()>>(),
        TypeId::of::<meneau::runtime::WeakEntity<()>>()
    );
    assert_eq!(
        TypeId::of::<Popover>(),
        TypeId::of::<meneau::runtime::Popover>()
    );
    assert_eq!(TypeId::of::<Popover>(), TypeId::of::<meneau::ui::Popover>());
    assert_eq!(
        TypeId::of::<Tooltip>(),
        TypeId::of::<meneau::runtime::Tooltip>()
    );
    assert_eq!(TypeId::of::<Tooltip>(), TypeId::of::<meneau::ui::Tooltip>());
    assert_eq!(
        TypeId::of::<SelectOption>(),
        TypeId::of::<meneau::runtime::SelectOption>()
    );
    assert_eq!(
        TypeId::of::<SelectOption>(),
        TypeId::of::<meneau::ui::SelectOption>()
    );
    assert_eq!(TypeId::of::<Switch>(), TypeId::of::<meneau::ui::Switch>());
    assert_eq!(TypeId::of::<Slider>(), TypeId::of::<meneau::ui::Slider>());
    assert_eq!(TypeId::of::<Dialog>(), TypeId::of::<meneau::ui::Dialog>());
    assert_eq!(
        TypeId::of::<DataGrid>(),
        TypeId::of::<meneau::ui::DataGrid>()
    );
}
