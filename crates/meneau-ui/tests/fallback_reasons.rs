use meneau_core::{Color, FallbackReason, Size, px};
use meneau_ui::runtime::*;
struct Panel {
    text: Signal<SharedString>,
    width: Signal<meneau_core::Pixels>,
    text_color: Signal<Color>,
    show: Signal<bool>,
    dual: Signal<f32>,
}
impl View for Panel {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let mut root = div().size_full().opacity(self.dual.clone());
        if ui.get(&self.show) == Some(true) {
            root = root.child(
                div()
                    .w(self.width.clone())
                    .h(35.)
                    .bg(Color::BLACK)
                    .child(text(self.text.clone()).color(self.text_color.clone())),
            );
        }
        root.into_node()
    }
}
#[test]
fn fallback_tracks_exact_reason_and_real_work() {
    use FallbackReason::*;
    let mut cx = AppContext::new();
    let width = cx.signal(px(60.));
    let text = cx.signal(SharedString::from("before"));
    let color = cx.signal(Color::BLACK);
    let show = cx.signal(true);
    let dual = cx.signal(1.);
    let panel = cx.new_entity(|_| Panel {
        width: width.clone(),
        text: text.clone(),
        text_color: color.clone(),
        show: show.clone(),
        dual: dual.clone(),
    });
    let root = AnyView::from_view(panel.clone());
    let mut w = WindowContext::new(Size::new(100., 100.), 1.);
    let frame = |w: &mut WindowContext, cx: &mut AppContext, expected: FallbackReason| {
        let _ = w.render_root(&root, cx, &mut MonospaceEstimateMeasurer);
        let report = w.last_frame_report().unwrap();
        assert_eq!(report.fallback, Some(expected));
        assert_eq!(report.views_rebuilt, 1);
        assert_eq!(report.layout_passes, 2);
        assert!(report.damage.is_full());
    };
    frame(&mut w, &mut cx, InitialMount);
    cx.set_global(meneau_theme::Theme::dark());
    frame(&mut w, &mut cx, EnvironmentChanged);
    text.set("new".into(), &mut cx);
    frame(&mut w, &mut cx, TextChanged);
    color.set(Color::WHITE, &mut cx);
    frame(&mut w, &mut cx, UnsupportedBinding);
    dual.set(0.5, &mut cx);
    width.set(px(50.), &mut cx);
    frame(&mut w, &mut cx, LayoutChanged);
    show.set(false, &mut cx);
    frame(&mut w, &mut cx, StructureChanged);
    width.set(px(80.), &mut cx);
    assert!(!w.has_pending_frame(&cx));
    w.set_viewport(Size::new(80., 80.), 1.5);
    frame(&mut w, &mut cx, EnvironmentChanged);
    panel.update(&mut cx, |_, tx| tx.notify());
    frame(&mut w, &mut cx, ExplicitInvalidation);
}

#[test]
fn one_source_layout_and_paint_requires_layout() {
    struct Dual(Memo<meneau_core::Pixels>, Memo<Color>);
    impl View for Dual {
        fn view(&self, _: &Ui<Self>) -> Node {
            div()
                .size_full()
                .child(div().w(self.0.clone()).h(30.).bg(self.1.clone()))
                .into_node()
        }
    }
    let mut cx = AppContext::new();
    let source = cx.signal(20u8);
    let a = source.clone();
    let b = source.clone();
    let width = cx.memo(move |cx| px(a.get(cx).unwrap() as f32));
    let color = cx.memo(move |cx| Color::rgb(b.get(cx).unwrap(), 2, 3));
    let root = AnyView::from_view(cx.new_entity(|_| Dual(width, color)));
    let mut w = WindowContext::new(Size::new(100., 100.), 1.);
    let _ = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    source.set(60, &mut cx);
    let scene = w.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    assert_eq!(
        w.last_frame_report().unwrap().fallback,
        Some(FallbackReason::LayoutChanged)
    );
    assert!(scene.iter_commands().any(|cmd|matches!(cmd,meneau_core::SceneCommand::FillRect{rect,color,..} if rect.width==60. && *color==Color::rgb(60,2,3))));
}
