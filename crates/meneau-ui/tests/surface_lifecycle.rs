//! S01–04 and S14–18. Test state identity and atomic publication.
use meneau_core::{Accessibility, AccessibilityRole, Color, ImageData, ImageFit, Rect, Size};
use meneau_ui::runtime::*;
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
struct Counts {
    allocated: Cell<usize>,
    dropped: Cell<usize>,
    draws: Cell<usize>,
    refreshes: Cell<usize>,
}

#[derive(Default)]
struct Cache(Option<Rc<Counts>>, Option<Rect>);
impl Drop for Cache {
    fn drop(&mut self) {
        if let Some(log) = &self.0 {
            log.dropped.set(log.dropped.get() + 1);
        }
    }
}

#[derive(Copy, Clone)]
enum Mode {
    Normal,
    PrepareError,
    DrawError,
    Other,
    Hidden,
}

struct Widget<const N: usize> {
    mode: Mode,
    log: Rc<Counts>,
    action: UiAction<SurfaceEvent>,
}

impl<const N: usize> Surface for Widget<N> {
    type State = Cache;
    type Prepared = Rect;

    fn prepare(
        &self,
        cache: &mut Cache,
        cx: &mut SurfaceContext<'_>,
    ) -> Result<Rect, SurfaceError> {
        cache.0.get_or_insert_with(|| {
            self.log.allocated.set(self.log.allocated.get() + 1);
            self.log.clone()
        });
        if cache.1.is_none() || (!cx.is_interactive_resizing() && cache.1 != Some(cx.bounds())) {
            self.log.refreshes.set(self.log.refreshes.get() + 1);
            cache.1 = Some(cx.bounds());
        }
        cx.register_region(
            HitRegion::new("region", cx.bounds())
                .on_input(self.action.clone())
                .accessibility(Accessibility::new(AccessibilityRole::Button).label("ready")),
        )?;
        if matches!(self.mode, Mode::PrepareError) {
            return Err(SurfaceError::Resource("test".into()));
        }
        Ok(cx.bounds())
    }

    fn draw(&self, rect: &Rect, p: &mut Painter<'_>) -> Result<(), SurfaceError> {
        self.log.draws.set(self.log.draws.get() + 1);
        p.fill_rect(*rect, Color::WHITE);
        p.image(
            *rect,
            ImageData::from_rgba8(1, 1, [22u8; 4]).unwrap(),
            ImageFit::Fill,
        );
        if matches!(self.mode, Mode::DrawError) {
            return Err(SurfaceError::Draw("test".into()));
        }
        Ok(())
    }
}

struct Host(Mode, Rc<Counts>, usize);

impl View for Host {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let action = ui.action_with(|s, _, _| s.2 += 1);
        match self.0 {
            Mode::Hidden => div().into_node(),
            Mode::Other => surface(
                "key",
                Widget::<2> {
                    mode: self.0,
                    log: self.1.clone(),
                    action,
                },
            )
            .into_node(),
            _ => surface(
                "key",
                Widget::<1> {
                    mode: self.0,
                    log: self.1.clone(),
                    action,
                },
            )
            .into_node(),
        }
    }
}

#[test]
fn interactive_resize_defers_refresh_until_settled() {
    let mut app = AppContext::new();
    let log = Rc::new(Counts::default());
    let root = AnyView::from_view(app.new_entity(|_| Host(Mode::Normal, log.clone(), 0)));
    let mut window = WindowContext::new(Size::new(30., 40.), 1.);
    for (width, interactive, expected) in [
        (30., false, 1),
        (40., true, 1),
        (50., true, 1),
        (50., false, 2),
        (50., false, 2),
    ] {
        window.set_viewport(Size::new(width, 40.), 1.);
        if interactive {
            window.mark_interactive_resizing();
        }
        let scene = window.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
        assert_eq!(scene.images().len(), 1);
        assert_eq!(log.refreshes.get(), expected);
    }
}

#[test]
fn resources_are_scoped_to_window_type_and_mount() {
    let mut app = AppContext::new();
    let log = Rc::new(Counts::default());
    let entity = app.new_entity(|_| Host(Mode::Normal, log.clone(), 0));
    let root = AnyView::from_view(entity.clone());
    let mut a = WindowContext::new(Size::new(20., 20.), 1.);
    let mut b = WindowContext::new(Size::new(20., 20.), 2.);
    for window in [&mut a, &mut b] {
        for _ in 0..3 {
            let scene = window.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
            assert_eq!(scene.images().len(), 1);
        }
    }
    assert_eq!((log.allocated.get(), log.dropped.get()), (2, 0));
    entity.update(&mut app, |s, cx| {
        s.0 = Mode::Other;
        cx.notify();
    });
    let _ = a.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    assert_eq!((log.allocated.get(), log.dropped.get()), (3, 1));
    entity.update(&mut app, |s, cx| {
        s.0 = Mode::Hidden;
        cx.notify();
    });
    let _ = a.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
    assert_eq!(log.dropped.get(), 2);
    b.unmount(&mut app);
    assert_eq!(log.dropped.get(), 3);
}

#[test]
fn failure_does_not_publish_commands_or_stale_regions_and_recovers() {
    let mut app = AppContext::new();
    let log = Rc::new(Counts::default());
    let entity = app.new_entity(|_| Host(Mode::Normal, log.clone(), 0));
    let root = AnyView::from_view(entity.clone());
    let mut window = WindowContext::new(Size::new(20., 20.), 1.);
    for mode in [
        Mode::Normal,
        Mode::DrawError,
        Mode::Normal,
        Mode::PrepareError,
        Mode::Normal,
    ] {
        entity.update(&mut app, |s, cx| {
            s.0 = mode;
            cx.notify();
        });
        let previous = log.draws.get();
        let scene = window.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);
        let success = matches!(mode, Mode::Normal);
        assert_eq!(
            log.draws.get(),
            previous + usize::from(!matches!(mode, Mode::PrepareError))
        );
        assert_eq!(!scene.commands().is_empty(), success);
        assert_eq!(scene.images().len(), usize::from(success));
        assert_eq!(window.surface_errors().is_empty(), success);
        assert_eq!(
            window
                .accessibility()
                .unwrap()
                .iter()
                .any(|node| node.label.as_deref() == Some("ready")),
            success
        );
        let before = entity.read(&app).unwrap().2;
        window.dispatch_input(
            meneau_core::InputEvent::Pointer(meneau_core::PointerEvent::Moved {
                position: meneau_core::Point::new(5., 5.),
                pointer_id: Default::default(),
                contact: Default::default(),
            }),
            &mut app,
        );
        assert_eq!(entity.read(&app).unwrap().2, before + usize::from(success));
    }
}
