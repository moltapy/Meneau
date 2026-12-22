//! C01–C05. Logical geometry, command ownership and clip discipline.
use meneau_core::{Color, ImageData, ImageFit, Rect, SceneCommand, Size, px};
use meneau_ui::runtime::*;

struct Drawing;

impl View for Drawing {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let scale = ui.scale_factor();
        div()
            .size_full()
            .p(px(5.))
            .child(div().w(px(15.)).h(px(10.)).clip().child(canvas(
                Size::new(20., 20.),
                move |info, p| {
                    assert_eq!(info.bounds, Rect::new(5., 5., 20., 20.));
                    assert_eq!(info.clip, Rect::new(5., 5., 15., 10.));
                    assert_eq!(info.scale_factor, scale);
                    assert_eq!(info.text_scale, 1.5);
                    p.fill_rect(Rect::ZERO, Color::WHITE);
                    p.stroke_rect(info.bounds, f32::NAN, Color::WHITE);
                    p.with_clip(Rect::ZERO, |_| panic!("empty clip invoked draw"));
                    p.with_clip(Rect::new(15., 10., 30., 30.), |p| {
                        p.image(
                            info.bounds,
                            ImageData::from_rgba8(2, 1, [255u8; 8]).unwrap(),
                            ImageFit::Contain,
                        );
                        p.fill_rect(info.bounds, Color::BLACK);
                        p.stroke_rect(info.bounds, 1., Color::WHITE);
                    });
                },
            )))
            .child(canvas(Size::new(f32::NAN, 1.), |_, _| {
                panic!("invalid geometry")
            }))
            .into_node()
    }
}

#[test]
fn nested_clips_preserve_logical_geometry_and_image_fit() {
    for scale in [1., 1.25, 2.] {
        let mut app = AppContext::new();
        app.set_text_scale(1.5);
        let root = AnyView::from_view(app.new_entity(|_| Drawing));
        let mut window = WindowContext::new(Size::new(50., 40.), scale);
        let scene = window.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
        let mut depth = 0usize;
        let mut shapes = 0;
        let mut nested = false;
        for command in scene.commands() {
            match command {
                SceneCommand::PushClip { rect } => {
                    depth += 1;
                    nested |= *rect == Rect::new(15., 10., 5., 5.);
                }
                SceneCommand::PopClip => depth = depth.checked_sub(1).unwrap(),
                SceneCommand::ImageRect { image, uv_y, .. } => {
                    assert_eq!(scene.image(*image).unwrap().width(), 2);
                    assert_eq!(uv_y[1], 2.);
                    shapes += 1;
                }
                SceneCommand::StrokeRect { .. } | SceneCommand::FillRect { .. } => shapes += 1,
                _ => {}
            }
        }
        assert!(nested);
        assert_eq!((depth, shapes), (0, 3));
        assert_eq!(window.focus_next(), None);
    }
}
