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
