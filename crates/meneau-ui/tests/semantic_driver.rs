//! Semantic automation selects identities and follows the actual z-ordered hit path.
#![cfg(feature = "semantic-driver")]
use meneau_core::{Accessibility, AccessibilityRole, Size};
use meneau_ui::runtime::*;

#[derive(Default)]
struct Root {
    overlay: bool,
    clicks: usize,
}
impl View for Root {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let button = |key: &str| {
            div()
                .key(key)
                .w(100.)
                .h(32.)
                .accessibility(Accessibility::new(AccessibilityRole::Button).label("Button"))
                .on_activate(ui.action(|model, tx| {
                    model.clicks += 1;
                    tx.notify()
                }))
        };
        let mut root = div()
            .size_full()
            .child(button("alpha"))
            .child(button("duplicate"))
            .child(button("duplicate"))
            .child(
                div()
                    .w(80.)
                    .h(32.)
                    .accessibility(Accessibility::new(AccessibilityRole::Status).label("Status")),
            );
        if self.overlay {
            root = root.child(div().absolute().z_index(9).w(120.).h(40.).stop_mouse_down());
        }
        root.into_node()
    }
}
#[test]
fn exact_keys_role_lookup_ambiguity_and_occlusion() {
    let mut cx = AppContext::new();
    let model = cx.new_entity(|_| Root::default());
    let root = AnyView::from_view(model.clone());
    let mut w = WindowContext::new(Size::new(240., 200.), 1.);
    let paint = |w: &mut WindowContext, cx: &mut AppContext| {
        let _ = w.render_root(&root, cx, &mut MonospaceEstimateMeasurer);
    };
    paint(&mut w, &mut cx);
    let alpha = Locator::Key("alpha".into());
    let id = w.resolve(&alpha).unwrap().generation;
    let tree = w.query_semantic_tree().unwrap();
    assert!(tree.iter().any(|n| n.id.get() == id && n.key.is_some()));
    assert_eq!(
        w.resolve(&Locator::Key("missing".into())),
        Err(DriveError::NotFound)
    );
    assert_eq!(
        w.resolve(&Locator::Key("duplicate".into())),
        Err(DriveError::Ambiguous)
    );
    assert_eq!(
        w.resolve(&Locator::Role {
            role: AccessibilityRole::Button,
            name: None
        }),
        Err(DriveError::Ambiguous)
    );
    assert!(
        w.resolve(&Locator::Role {
            role: AccessibilityRole::Status,
            name: Some("Status".into())
        })
        .is_ok()
    );
    let click = SemanticAction::Click(alpha.clone());
    assert_eq!(w.drive(click.clone(), &mut cx).unwrap().generation, id);
    assert_eq!(model.read(&cx).unwrap().clicks, 1);
    model.update(&mut cx, |m, cx| {
        m.overlay = true;
        cx.notify()
    });
    paint(&mut w, &mut cx);
    assert_eq!(w.resolve(&alpha).unwrap().generation, id);
    assert_eq!(w.drive(click, &mut cx), Err(DriveError::NotActionable));
    assert_eq!(model.read(&cx).unwrap().clicks, 1);
}

struct Region(UiAction<SurfaceEvent>);
impl Surface for Region {
    type State = ();
    type Prepared = ();
    fn prepare(&self, _: &mut (), cx: &mut SurfaceContext<'_>) -> Result<(), SurfaceError> {
        cx.register_region(
            HitRegion::new("region", cx.bounds())
                .accessibility(Accessibility::new(AccessibilityRole::Button).label("Draw"))
                .on_input(self.0.clone()),
        )
    }
    fn draw(&self, _: &(), _: &mut Painter<'_>) -> Result<(), SurfaceError> {
        Ok(())
    }
}
struct Pad(usize);
impl View for Pad {
    fn view(&self, ui: &Ui<Self>) -> Node {
        surface(
            "pad",
            Region(ui.action_with(|s, e, _| {
                if matches!(e, SurfaceEvent::Click(_)) {
                    s.0 += 1
                }
            })),
        )
        .size(Size::new(80., 60.))
        .into_node()
    }
}
#[test]
fn surface_region_uses_authored_key_and_real_pointer_dispatch() {
    let mut cx = AppContext::new();
    let model = cx.new_entity(|_| Pad(0));
    let mut w = WindowContext::new(Size::new(240., 200.), 1.);
    let _ = w.render_root(
        &AnyView::from_view(model.clone()),
        &mut cx,
        &mut MonospaceEstimateMeasurer,
    );
    let key = Locator::Key("region".into());
    assert_eq!(w.resolve(&key).unwrap().name.as_deref(), Some("Draw"));
    w.drive(SemanticAction::Click(key), &mut cx).unwrap();
    assert_eq!(model.read(&cx).unwrap().0, 1);
}

#[test]
fn keyed_paragraphs_and_wrapped_links_have_unique_locators() {
    struct Article;
    impl View for Article {
        fn view(&self, _: &Ui<Self>) -> Node {
            div()
                .size_full()
                .flex_col()
                .child(rich_text().key("intro").push_str("Introduction"))
                .child(
                    rich_text()
                        .key("body")
                        .span(RichSpan::new("one long link that must wrap").link("guide"))
                        .on_link(|_, _, _| {}),
                )
                .into_node()
        }
    }
    let mut app = AppContext::new();
    let root = AnyView::from_view(app.new_entity(|_| Article));
    let mut window = WindowContext::new(Size::new(64., 300.), 1.);
    let _ = window.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    let find = |s: &str| window.resolve(&Locator::Key(s.into())).unwrap();
    assert_eq!(find("intro").name.as_deref(), Some("Introduction"));
    assert_eq!(find("body/link/guide").role, AccessibilityRole::Link);
    assert_ne!(find("body").generation, find("body/link/guide").generation);
}
