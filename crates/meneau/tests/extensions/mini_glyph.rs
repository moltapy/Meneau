//! P1. Aspect-preserving translucent glyph in a clipped rail.
use super::*;
struct Glyph;
impl View for Glyph {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let scale = ui.scale_factor();
        let pixels = ImageData::from_rgba8(2, 1, [240, 60, 20, 128, 240, 60, 20, 128]).unwrap();
        div()
            .size_full()
            .bg(Color::BLACK)
            .child(
                div()
                    .w(12.)
                    .h(16.)
                    .clip()
                    .child(canvas(Size::new(16., 16.), move |info, p| {
                        assert_eq!(info.bounds, Rect::new(0., 0., 16., 16.));
                        assert_eq!(info.clip, Rect::new(0., 0., 12., 16.));
                        assert_eq!(info.scale_factor, scale);
                        p.image(info.bounds, pixels.clone(), ImageFit::Contain);
                    })),
            )
            .into_node()
    }
}

#[test]
fn containment_alpha_and_ancestor_clip() {
    for scale in [1., 1.25, 2.] {
        let mut h = Harness::new(Size::new(20., 20.), scale, |_| Glyph);
        let scene = h.frame();
        let data = &scene.images()[0];
        assert_eq!((data.width(), data.height()), (2, 1));
        assert_eq!(data.pixels()[3], 128);
        assert!(scene.commands().iter().any(|cmd|matches!(cmd,SceneCommand::ImageRect{uv_y,rect,..} if uv_y[1]==2. && rect.width==16.)));
        assert_eq!(h.window.focus_next(), None);
        assert_eq!(h.window.accessibility().unwrap().iter().count(), 1);
        assert!(!h.window.dispatch_input(
            InputEvent::Pointer(PointerEvent::Moved {
                position: Point::new(4., 4.),
                pointer_id: PointerId::MOUSE,
                contact: Default::default()
            }),
            &mut h.app
        ));
        #[cfg(feature = "software")]
        {
            let mut cpu = meneau::render::CpuRenderer::new(20, 20).unwrap();
            let image = cpu.render(&scene, &mut CosmicTextEngine::new()).unwrap();
            for (x, y, expected) in [
                (6, 8, [120, 30, 10, 255]),
                (6, 2, [0, 0, 0, 255]),
                (14, 8, [0, 0, 0, 255]),
            ] {
                let pixel = image.pixel(x, y).unwrap();
                assert!(
                    pixel
                        .into_iter()
                        .zip(expected)
                        .all(|(a, b)| a.abs_diff(b) <= 1),
                    "{pixel:?}"
                );
            }
        }
    }
}
