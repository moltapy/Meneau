#![cfg(all(feature = "window", feature = "ui-testing"))]

use meneau::{
    PresentationOutcome,
    prelude::*,
    window::{Viewport, WindowView},
};

struct Swatch(Signal<Color>);
impl View for Swatch {
    fn view(&self, _: &Ui<Self>) -> Node {
        // Layout assigns the root the entire viewport. Only the leaf should change.
        div()
            .size_full()
            .child(div().w(px(29.)).h(px(19.)).bg(self.0.clone()))
            .into_node()
    }
}

fn present(host: &mut WindowHost) {
    let damage = host.frame().damage;
    assert!(!damage.is_none());
    host.presentation_outcome(PresentationOutcome::Presented { damage });
}

fn assert_fast(host: &WindowHost) {
    let r = host.last_frame_report().unwrap();
    assert_eq!(r.fallback, None);
    assert_eq!(
        (
            r.views_rebuilt,
            r.layout_passes,
            r.nodes_laid_out,
            r.scene_bytes_copied,
            r.full_scene_clones
        ),
        (0, 0, 0, 0, 0)
    );
}

#[test]
fn physical_patch_preserves_old_snapshots_at_four_scales() {
    let mut fonts = CosmicTextEngine::new_empty();
    for scale in [1., 1.25, 1.5, 2.] {
        let mut app = AppContext::new();
        let color = app.signal(Color::BLACK);
        let root = AnyView::from_view(app.new_entity(|_| Swatch(color.clone())));
        let mut host = WindowHost::new(
            app,
            WindowContext::new(Size::new(800., 600.), 1.),
            root,
            false,
        );
        host.resize(
            Viewport {
                width: 800,
                height: 600,
                scale_factor: scale,
            },
            &mut fonts,
        )
        .unwrap();
        host.prepare(&mut fonts).unwrap();
        let old = host.frame().layers[0].scene.clone();
        let original = old.commands();
        assert!(!original.is_empty());
        present(&mut host);
        host.update_app(|cx| assert!(color.set(Color::WHITE, cx)));
        assert!(host.needs_redraw());
        host.prepare(&mut fonts).unwrap();
        assert_fast(&host);
        let r = host.last_frame_report().unwrap();
        assert_eq!(r.paint_slots_changed, 1);
        let bounds = r.damage.bounds().expect("small leaf needs partial damage");
        assert!(bounds.right() >= (29. * scale as f32).ceil());
        assert!(bounds.bottom() >= (19. * scale as f32).ceil());
        assert!(bounds.width <= (29. * scale as f32).ceil() + 1.);
        assert!(bounds.height <= (19. * scale as f32).ceil() + 1.);
        assert!(host.frame().layers[0].scene.iter_commands().any(|c| matches!(c,
            SceneCommand::FillRect { rect, color, .. } if *color == Color::WHITE && rect.width == 29.*scale as f32)));
        assert!(
            original
                .iter()
                .any(|c| matches!(c,SceneCommand::FillRect { color,.. } if *color == Color::BLACK))
        );
        present(&mut host);
        host.prepare(&mut fonts).unwrap();
        assert_fast(&host);
        assert!(host.frame().damage.is_none());
        host.presentation_outcome(PresentationOutcome::Unchanged);
        assert!(!host.needs_redraw());
    }
}

#[test]
fn retry_does_not_drop_pixels_or_another_windows_batch() {
    let mut fonts = CosmicTextEngine::new_empty();
    let mut app = AppContext::new();
    let color = app.signal(Color::BLACK);
    let window = || WindowContext::new(Size::new(800., 600.), 1.);
    let mut root = || AnyView::from_view(app.new_entity(|_| Swatch(color.clone())));
    let (first, second) = (root(), root());
    let mut a = WindowHost::new(app, window(), first, false);
    let mut b = a.sibling(window(), second);
    for h in [&mut a, &mut b] {
        h.prepare(&mut fonts).unwrap();
        present(h);
    }
    a.update_app(|cx| color.set(Color::WHITE, cx));
    a.prepare(&mut fonts).unwrap();
    assert_fast(&a);
    a.presentation_outcome(PresentationOutcome::Retry);
    assert!(b.needs_redraw());
    b.prepare(&mut fonts).unwrap();
    assert_fast(&b);
    present(&mut b);
    assert!(!b.needs_redraw());
    assert!(a.needs_redraw());
    a.prepare(&mut fonts).unwrap();
    assert!(!a.frame().damage.is_none());
    a.presentation_outcome(PresentationOutcome::Occluded);
    a.prepare(&mut fonts).unwrap();
    present(&mut a);
    a.presentation_outcome(PresentationOutcome::TargetInvalidated);
    a.prepare(&mut fonts).unwrap();
    assert!(a.frame().damage.is_full());
    present(&mut a);
}
