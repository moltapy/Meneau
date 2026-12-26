use meneau_test::{Session, VirtualClock, kernel::*};
use std::time::Duration;
fn surface() -> Session {
    let mut session = Session::new(WindowKey(1), 128, 40);
    let mut arena = DescriptionArena::default();
    let mut button = NodeDesc::new(WidgetKind::Button);
    button.props.text = "Escape <test>".into();
    button.props.fill = Color::WHITE;
    button.props.hover = Some(Color::rgb(220, 50, 20));
    button.props.radius = 5.;
    let root = arena.push(button, []);
    session.kernel.project(&arena, root, false).unwrap();
    session
}
#[test]
fn same_kernel_pixels_semantics_and_standalone_diff() {
    let mut session = surface();
    let first = session.snapshot().unwrap();
    let clean = surface().snapshot().unwrap();
    let path = std::env::temp_dir().join(format!("meneau-report-{}.html", std::process::id()));
    assert!(first.compare(&clean, &path).unwrap());
    assert_eq!(first.image.pixel(0, 0), Some([0; 4]));
    assert!(
        first
            .image
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] > 0 && p[0] < 240)
    );
    session.kernel.hover(session.kernel.root());
    session.kernel.set_focus(session.kernel.root());
    let changed = session.snapshot().unwrap();
    assert!(!first.compare(&changed, &path).unwrap());
    let html = std::fs::read_to_string(&path).unwrap();
    assert_eq!(html.matches("data:image/png;base64,").count(), 3);
    assert!(html.contains("&lt;test&gt;"));
    assert!(!html.contains("<test>"));
    assert!(html.contains("focus=true"));
    std::fs::remove_file(path).unwrap();
    assert_eq!(session.timeline.records().len(), 2);
    assert!(
        session
            .timeline
            .export()
            .unwrap()
            .contains("meneau-devtools/v1")
    );
}
#[test]
fn virtual_clock_and_receipts() {
    let mut clock = VirtualClock::default();
    clock.advance(Duration::from_millis(420));
    assert_eq!(clock.elapsed().as_millis(), 420);
    let mut session = surface();
    assert!(session.present(false).unwrap().damage.is_full());
    assert!(session.present(true).unwrap().damage.is_full());
    assert!(session.present(true).unwrap().damage.is_none());
}

#[test]
fn typography_drives_intrinsic_layout_hit_testing_and_paint() {
    let mut session = Session::new(WindowKey(1), 400, 100);
    let mut fonts = meneau_text::CosmicTextEngine::new_empty();
    fonts.load_font_data(epaint_default_fonts::HACK_REGULAR.to_vec());
    fonts.set_sans_serif_family("Hack");
    let mut previous = 0.;
    for size in [14., 24.] {
        let mut arena = DescriptionArena::default();
        let mut label = NodeDesc::new(WidgetKind::Text);
        label.props.text = "ABCxyz".into();
        let mut typography = Typography::default();
        typography.size = Some(size);
        typography.weight = Some(500);
        typography.line_height = Some(size * 1.5);
        label.props.typography = Some(typography.into());
        let child = arena.push(label, []);
        let row = arena.push(NodeDesc::new(WidgetKind::Container), [child]);
        let root = session.kernel.project(&arena, row, true).unwrap();
        let frame = session.present(true).unwrap();
        assert!(frame.trace.diagnostics.text_measurements > 0);
        let k = &mut session.kernel;
        let id = k.node(root).unwrap().children[0];
        let scene = k.scene();
        let run = &scene.texts()[0];
        assert_eq!(
            (run.font_size, run.weight, run.line_height),
            (size, 500, size * 1.5)
        );
        let shaped = fonts
            .shape_line_shared(&run.text, &meneau_text::scene_text_style(run))
            .unwrap();
        let bounds = k.node(id).unwrap().bounds;
        assert!((bounds.width - shaped.width).abs() < 0.01);
        assert!((bounds.height - shaped.line_height).abs() < 0.01);
        assert_eq!(run.bounds, bounds);
        assert!(bounds.width > previous);
        previous = bounds.width;
        assert_eq!(k.hit_test(Point::new(bounds.width - 0.1, 1.)), Some(id));
        assert_ne!(k.hit_test(Point::new(bounds.width + 0.1, 1.)), Some(id));
        k.set_focus(Some(id));
        let clean = session.present(true).unwrap();
        assert_eq!(clean.trace.diagnostics.text_measurements, 0);
        session.snapshot().unwrap();
    }
}
