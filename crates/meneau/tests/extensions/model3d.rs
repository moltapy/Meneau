//! P5. Resource preparation with a small CPU stand-in for an offscreen renderer.
use super::*;
use std::{cell::Cell, rc::Rc};

#[derive(Default, Clone, Copy, PartialEq)]
struct Parameters {
    revision: u32,
    orbit: i32,
    pan: i32,
    light: bool,
    wireframe: bool,
}

#[derive(Default)]
struct Metrics {
    renders: Cell<usize>,
    drops: Cell<usize>,
}

#[derive(Default)]
struct Model {
    parameters: Parameters,
    metrics: Rc<Metrics>,
    fail: bool,
    detached: bool,
    drag: Option<(PointerButton, Point, PointerCaptureLease)>,
}
impl View for Model {
    fn view(&self, ui: &Ui<Self>) -> Node {
        if self.detached {
            return div().into_node();
        }
        let events = ui.action_with(|m, event, tx| match event {
            SurfaceEvent::PointerDown(e) => {
                m.drag = Some((
                    e.button,
                    e.position,
                    tx.capture_pointer("orbit".into()).unwrap(),
                ));
            }
            SurfaceEvent::PointerMove(e) => {
                if let Some((button, last, _)) = m.drag.as_mut() {
                    let dx = (e.position.x - last.x) as i32;
                    if *button == PointerButton::Left {
                        m.parameters.orbit += dx;
                    } else {
                        m.parameters.pan += dx;
                    }
                    *last = e.position;
                    tx.notify();
                }
            }
            SurfaceEvent::CaptureEnded(_) => m.drag = None,
            _ => {}
        });
        let viewport = Viewport {
            params: self.parameters,
            metrics: self.metrics.clone(),
            fail: self.fail,
            events,
        };
        div()
            .size_full()
            .child(surface("model", viewport).absolute_fill().clip())
            .into_node()
    }
}

struct Viewport {
    params: Parameters,
    metrics: Rc<Metrics>,
    fail: bool,
    events: UiAction<SurfaceEvent>,
}
struct Frame {
    params: Parameters,
    image: ImageData,
    metrics: Rc<Metrics>,
}
impl Drop for Frame {
    fn drop(&mut self) {
        self.metrics.drops.set(self.metrics.drops.get() + 1);
    }
}

impl Surface for Viewport {
    type State = Option<Frame>;
    type Prepared = Option<(ImageData, Rect)>;
    fn prepare(
        &self,
        state: &mut Self::State,
        cx: &mut SurfaceContext<'_>,
    ) -> Result<Self::Prepared, SurfaceError> {
        let bounds = cx.bounds();
        let (bw, bh) = (bounds.width, bounds.height);
        if bw < 2. || bh < 2. {
            return Ok(None);
        }
        cx.register_region(HitRegion::new("orbit", bounds).on_input(self.events.clone()))?;
        let scale = (1120.0 / bw).min(960.0 / bh).min(1.25);
        let (w, h) = ((bw * scale).round() as u32, (bh * scale).round() as u32);
        if let Some(cached) = state
            && (cx.is_interactive_resizing()
                || (cached.params == self.params
                    && (cached.image.width(), cached.image.height()) == (w, h)))
        {
            return Ok(Some((cached.image.clone(), bounds)));
        }
        if self.fail {
            return Err(SurfaceError::Resource("renderer offline".into()));
        }
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let sample = if self.params.wireframe {
                    ((x + y) % 16 == 0) as u8 * 255
                } else {
                    (x * 255 / w) as u8
                };
                pixels.extend([
                    sample,
                    (y * 255 / h) as u8,
                    if self.params.light { 240 } else { 40 },
                    255,
                ]);
            }
        }
        let image = ImageData::from_rgba8(w, h, pixels)
            .map_err(|e| SurfaceError::Resource(e.to_string()))?;
        self.metrics.renders.set(self.metrics.renders.get() + 1);
        *state = Some(Frame {
            params: self.params,
            image: image.clone(),
            metrics: self.metrics.clone(),
        });
        Ok(Some((image, bounds)))
    }
    fn draw(&self, frame: &Self::Prepared, p: &mut Painter<'_>) -> Result<(), SurfaceError> {
        if let Some((image, rect)) = frame {
            p.image(*rect, image.clone(), ImageFit::Contain);
            p.stroke_rect(*rect, 1., Color::WHITE);
        }
        Ok(())
    }
}

#[test]
fn resource_identity_drag_resize_recovery_and_drop() {
    let mut h = Harness::new(Size::new(1., 1.), 1., |_| Model::default());
    assert!(h.frame().images().is_empty());
    let metrics = h.read().metrics.clone();
    h.window.set_viewport(Size::new(160., 80.), 1.);
    let first = h.frame();
    let image = &first.images()[0];
    assert_eq!((image.width(), image.height()), (200, 100));
    assert!(
        first
            .commands()
            .iter()
            .any(|c| matches!(c,SceneCommand::StrokeRect{width,..} if *width==1.))
    );
    assert_eq!(h.frame().images()[0].cache_id(), image.cache_id());
    assert_eq!(metrics.renders.get(), 1);
    h.change(|m| m.parameters.revision += 1);
    let _ = h.frame();
    h.change(|m| m.parameters.light = true);
    let _ = h.frame();
    h.change(|m| m.parameters.wireframe = true);
    let _ = h.frame();
    assert_eq!(metrics.renders.get(), 4);
    for button in [PointerButton::Left, PointerButton::Right] {
        h.button(button, Point::new(30., 25.), true);
        assert!(h.window.has_pointer_capture());
        h.motion(Point::new(180., 50.));
        h.button(button, Point::new(180., 50.), false);
        assert!(!h.window.has_pointer_capture());
        assert!(h.read().drag.is_none());
        let _ = h.frame();
    }
    assert_eq!(
        (h.read().parameters.orbit, h.read().parameters.pan),
        (150, 150)
    );
    assert_eq!(metrics.renders.get(), 6);
    h.window.set_viewport(Size::new(160., 160.), 1.);
    h.window.mark_interactive_resizing();
    let resizing = h.frame();
    assert_eq!(metrics.renders.get(), 6);
    assert!(
        resizing
            .commands()
            .iter()
            .any(|c| matches!(c,SceneCommand::ImageRect{uv_y,..} if uv_y[1]==2.))
    );
    assert_eq!(h.frame().images()[0].height(), 200);
    assert_eq!(metrics.renders.get(), 7);
    h.change(|m| {
        m.parameters.revision += 1;
        m.fail = true;
    });
    assert!(h.frame().images().is_empty());
    assert!(matches!(
        &h.window.surface_errors()[0].1,
        SurfaceError::Resource(_)
    ));
    h.change(|m| m.fail = false);
    assert_eq!(h.frame().images().len(), 1);
    h.change(|m| m.detached = true);
    let _ = h.frame();
    assert_eq!(metrics.drops.get(), metrics.renders.get());
}
