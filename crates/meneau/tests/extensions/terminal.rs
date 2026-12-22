//! P4. A mock terminal, with no PTY or platform integration.
use super::*;

#[derive(Default)]
struct Terminal {
    focus: FocusId,
    grid: (usize, usize),
    resizes: usize,
    last_drag: Option<Point>,
    lease: Option<PointerCaptureLease>,
    input: String,
    preedit: String,
    escaped: bool,
    detached: bool,
    #[cfg(feature = "ui-editing")]
    field: Option<Entity<TextFieldModel>>,
}

impl View for Terminal {
    fn view(&self, ui: &Ui<Self>) -> Node {
        if self.detached {
            return div().into_node();
        }
        let events = ui.action_with(|m, e, tx| {
            match e {
                SurfaceEvent::PointerDown(_) => {
                    tx.focus(m.focus).unwrap();
                    m.lease = Some(tx.capture_pointer("grid".into()).unwrap());
                }
                SurfaceEvent::PointerMove(ev) if m.lease.is_some() => {
                    m.last_drag = Some(ev.position)
                }
                SurfaceEvent::CaptureEnded(_) => m.lease = None,
                SurfaceEvent::KeyDown(key) if key.key == InputKey::Escape => {
                    m.escaped = true;
                    tx.prevent_default().unwrap();
                    tx.stop_propagation().unwrap();
                }
                SurfaceEvent::TextInput(t) => m.input.push_str(&t.text),
                SurfaceEvent::Ime(ImeUpdate::Preedit { text, .. }) => m.preedit.clone_from(text),
                SurfaceEvent::Ime(ImeUpdate::Commit(text)) => {
                    m.preedit.clear();
                    m.input.push_str(text);
                }
                SurfaceEvent::Ime(ImeUpdate::Disabled) => m.preedit.clear(),
                _ => return,
            }
            tx.notify();
        });
        let screen = Screen {
            focus: self.focus,
            preedit: self.preedit.clone(),
            selected: self.last_drag.is_some(),
            events,
        };
        let viewport = observe_bounds(
            "viewport",
            surface("screen", screen).size_full().clip(),
            ui.action_with(|m, b: &BoundsSnapshot, tx| {
                let grid = (
                    (b.bounds.width / (8. * b.text_scale)) as usize,
                    (b.bounds.height / (16. * b.text_scale)) as usize,
                );
                let grid = (grid.0.clamp(20, 400), grid.1.clamp(4, 160));
                if m.grid != grid {
                    m.grid = grid;
                    m.resizes += 1;
                    tx.notify();
                }
            }),
        );
        let body = div()
            .size_full()
            .flex_col()
            .on_key_down(ui.action_with(|_, _, _| panic!("Esc leaked")))
            .child(div().flex_1().min_w(0.).min_h(0.).clip().child(viewport));
        #[cfg(feature = "ui-editing")]
        let body = if let Some(field) = &self.field {
            body.child(text_field(field).h(28.).w_full())
        } else {
            body
        };
        body.into_node()
    }
}

struct Screen {
    focus: FocusId,
    preedit: String,
    selected: bool,
    events: UiAction<SurfaceEvent>,
}

struct Grid {
    bounds: Rect,
    caret: Rect,
    focused: bool,
    cell: Size,
}

impl Surface for Screen {
    type State = ();
    type Prepared = Grid;
    fn prepare(&self, _: &mut (), cx: &mut SurfaceContext<'_>) -> Result<Grid, SurfaceError> {
        let bounds = cx.bounds();
        let cell = Size::new(8. * cx.text_scale(), 16. * cx.text_scale());
        let caret = Rect::new(bounds.x + cell.width * 6., bounds.y, 1., cell.height);
        let semantic = Accessibility::new(AccessibilityRole::MultilineTextInput)
            .label("Console")
            .description("Interactive grid")
            .value("A中文");
        cx.register_region(
            HitRegion::new("grid", bounds)
                .focus(self.focus)
                .accessibility(semantic)
                .on_input(self.events.clone()),
        )?;
        cx.set_ime_client(
            self.focus,
            TextInputClient {
                caret: Some(caret),
                allowed: true,
                composing: !self.preedit.is_empty(),
            },
        )?;
        Ok(Grid {
            bounds,
            cell,
            caret,
            focused: cx.is_focused(self.focus),
        })
    }
    fn draw(&self, g: &Grid, p: &mut Painter<'_>) -> Result<(), SurfaceError> {
        let b = g.bounds;
        p.fill_rect(b, Color::BLACK);
        if self.selected {
            p.fill_rect(
                Rect::new(b.x, b.y, g.cell.width * 5., g.cell.height),
                Color::rgb(20, 80, 160),
            );
        }
        let run = |x, text: &str| {
            let mut run = SceneTextRun::new(
                Rect::new(x, b.y, b.width, g.cell.height),
                text,
                Color::WHITE,
            );
            run.font_family = Some("monospace".into());
            run.font_size = g.cell.height * 0.8;
            run.line_height = g.cell.height;
            run
        };
        p.text(run(b.x, "A中文"));
        if g.focused {
            p.fill_rect(g.caret, Color::WHITE);
            if !self.preedit.is_empty() {
                let mut preedit = run(g.caret.x, &self.preedit);
                preedit.underline = true;
                p.text(preedit);
            }
        }
        p.stroke_rect(b, 1., Color::WHITE);
        Ok(())
    }
}

fn setup() -> Harness<Terminal> {
    Harness::new(Size::new(321., 162.), 2., |_| Terminal::default())
}
#[test]
fn bounded_grid_resizes_once_per_cell_change() {
    let mut h = setup();
    for (w, height, grid, count) in [
        (321., 162., (40, 10), 1),
        (322., 163., (40, 10), 1),
        (90., 40., (20, 4), 2),
        (5000., 4000., (400, 160), 3),
    ] {
        h.window.set_viewport(Size::new(w, height), 2.);
        for _ in 0..2 {
            let _ = h.frame();
            assert_eq!(h.read().grid, grid);
            assert_eq!(h.read().resizes, count);
        }
    }
    h.app.set_text_scale(1.5);
    h.window.set_viewport(Size::new(360., 240.), 2.);
    let scene = h.frame();
    assert_eq!(h.read().grid, (30, 10));
    assert_eq!(scene.texts()[0].line_height, 24.);
}

#[test]
fn select_type_compose_commit_and_detach() {
    let mut h = setup();
    let _ = h.frame();
    let tree = h.window.accessibility().unwrap();
    let node = tree
        .iter()
        .find(|n| n.label.as_deref() == Some("Console"))
        .unwrap();
    assert_eq!(node.role, AccessibilityRole::MultilineTextInput);
    assert_eq!(node.value.as_deref(), Some("A中文"));
    assert_eq!(node.description.as_deref(), Some("Interactive grid"));
    h.button(PointerButton::Left, Point::new(6., 8.), true);
    assert!(h.window.has_pointer_capture());
    assert!(h.window.is_focused(h.read().focus));
    assert_eq!(
        h.window.ime_cursor_rect(),
        Some(Rect::new(48., 0., 1., 16.))
    );
    let outside = Point::new(500., 220.);
    h.motion(outside);
    h.button(PointerButton::Left, outside, false);
    assert_eq!(h.read().last_drag, Some(outside));
    assert!(h.read().lease.is_none());
    h.escape();
    assert!(h.read().escaped);
    h.input(InputEvent::Text("x".into()));
    h.window.dispatch_ime(
        ImeUpdate::Preedit {
            text: "中文".into(),
            cursor: Some((6, 6)),
        },
        &mut h.app,
    );
    let scene = h.frame();
    assert_eq!(scene.texts()[0].text.as_ref(), "A中文");
    assert_eq!(scene.texts()[1].text.as_ref(), "中文");
    assert!(scene.texts()[1].underline);
    assert!(
        scene
            .commands()
            .iter()
            .any(|c| matches!(c,SceneCommand::FillRect{rect,..} if rect.width==40.))
    );
    assert!(
        scene
            .commands()
            .iter()
            .any(|c| matches!(c,SceneCommand::FillRect{rect,..} if rect.width==1.))
    );
    h.window
        .dispatch_ime(ImeUpdate::Commit("中文".into()), &mut h.app);
    assert_eq!(h.read().input, "x中文");
    assert!(h.read().preedit.is_empty());
    h.change(|m| m.detached = true);
    let _ = h.frame();
    assert!(h.window.focused().is_none());
    assert!(h.window.ime_client().is_none());
    assert!(
        !h.window
            .dispatch_ime(ImeUpdate::Commit("残".into()), &mut h.app)
    );
    assert_eq!(h.read().input, "x中文");
}

#[cfg(feature = "ui-editing")]
#[test]
fn editing_field_and_surface_have_separate_ime_clients() {
    let mut h = setup();
    let field = h.app.new_entity(|cx| TextFieldModel::new("", cx));
    let other = field.read(&h.app).unwrap().focus_id();
    h.change(|m| m.field = Some(field.clone()));
    let _ = h.frame();
    h.window.focus(h.read().focus);
    h.window.dispatch_ime(
        ImeUpdate::Preedit {
            text: "旧".into(),
            cursor: None,
        },
        &mut h.app,
    );
    h.window.focus(other);
    h.window
        .dispatch_ime(ImeUpdate::Commit("旧".into()), &mut h.app);
    assert_eq!(field.read(&h.app).unwrap().text(), "");
    h.window.dispatch_ime(
        ImeUpdate::Preedit {
            text: "新".into(),
            cursor: None,
        },
        &mut h.app,
    );
    h.window
        .dispatch_ime(ImeUpdate::Commit("新".into()), &mut h.app);
    assert_eq!(field.read(&h.app).unwrap().text(), "新");
    assert!(h.read().input.is_empty());
}
