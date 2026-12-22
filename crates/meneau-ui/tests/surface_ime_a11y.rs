//! S09–13. IME ownership and semantic dispatch.
use meneau_core::{
    A11yAction, A11yActionKind, Accessibility, AccessibilityRole, InputEvent, Rect, Size,
};
use meneau_ui::runtime::*;

const CARET: Rect = Rect::new(8., 9., 1., 12.);
struct Editor(FocusId, UiAction<SurfaceEvent>);
impl Surface for Editor {
    type State = ();
    type Prepared = ();
    fn prepare(&self, _: &mut (), cx: &mut SurfaceContext<'_>) -> Result<(), SurfaceError> {
        let client = TextInputClient {
            caret: Some(CARET),
            allowed: true,
            composing: false,
        };
        cx.register_region(
            HitRegion::new("editor", cx.bounds())
                .focus(self.0)
                .accessibility(
                    Accessibility::new(AccessibilityRole::MultilineTextInput)
                        .label("editor")
                        .value("abc")
                        .description("sample"),
                )
                .on_input(self.1.clone()),
        )?;
        cx.set_ime_client(self.0, client)
    }
    fn draw(&self, _: &(), _: &mut Painter<'_>) -> Result<(), SurfaceError> {
        Ok(())
    }
}

#[derive(Default)]
struct Model {
    primary: FocusId,
    key: u64,
    other: FocusId,
    received: Vec<SurfaceEvent>,
    other_text: String,
}
impl View for Model {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let editor = Editor(
            self.primary,
            ui.action_with(|m, e: &SurfaceEvent, _| m.received.push(e.clone())),
        );
        let other = Editor(
            self.other,
            ui.action_with(|m, e, _| {
                if let SurfaceEvent::Ime(ImeUpdate::Commit(text)) = e {
                    m.other_text.push_str(text);
                }
            }),
        );
        div()
            .size_full()
            .child(surface(self.key, editor).size(Size::new(80., 30.)))
            .child(surface("other", other).size(Size::new(80., 30.)))
            .into_node()
    }
}

fn setup() -> (AppContext, WindowContext, Entity<Model>) {
    let mut app = AppContext::new();
    let entity = app.new_entity(|_| Model::default());
    let mut window = WindowContext::new(Size::new(100., 90.), 2.);
    let _ = window.render_root(
        &AnyView::from_view(entity.clone()),
        &mut app,
        &mut MonospaceEstimateMeasurer,
    );
    assert!(window.surface_errors().is_empty());
    (app, window, entity)
}

#[test]
fn semantic_focus_click_and_set_value() {
    let (mut app, mut window, entity) = setup();
    let node = window
        .accessibility()
        .unwrap()
        .iter()
        .find(|n| n.label.as_deref() == Some("editor"))
        .unwrap();
    assert_eq!(node.role, AccessibilityRole::MultilineTextInput);
    assert_eq!(node.value.as_deref(), Some("abc"));
    assert_eq!(node.description.as_deref(), Some("sample"));
    let target = node.id;
    for kind in [
        A11yActionKind::Focus,
        A11yActionKind::Click,
        A11yActionKind::SetValue("xyz".into()),
    ] {
        assert!(window.accessibility_action(A11yAction { kind, target }, &mut app));
    }
    let model = entity.read(&app).unwrap();
    assert!(window.is_focused(model.primary));
    assert!(matches!(model.received.as_slice(),[SurfaceEvent::Click(_),
        SurfaceEvent::Accessibility(A11yActionKind::SetValue(s))] if s=="xyz"));
}

fn preedit(s: &str) -> ImeUpdate {
    ImeUpdate::Preedit {
        text: s.into(),
        cursor: Some((s.len(), s.len())),
    }
}

#[test]
fn logical_caret_chinese_commit_and_cancel() {
    let (mut app, mut window, entity) = setup();
    window.focus(entity.read(&app).unwrap().primary);
    assert_eq!(window.ime_cursor_rect(), Some(CARET));
    window.dispatch_input(InputEvent::Text("q".into()), &mut app);
    for event in [
        preedit("中文"),
        ImeUpdate::Commit("中文".into()),
        preedit("取消"),
        preedit(""),
        ImeUpdate::Disabled,
    ] {
        assert!(window.dispatch_ime(event, &mut app));
    }
    assert!(!window.ime_client().unwrap().composing);
    let events = &entity.read(&app).unwrap().received;
    assert!(
        matches!(events.as_slice(),[SurfaceEvent::TextInput(t),SurfaceEvent::Ime(ImeUpdate::Preedit{..}),
        SurfaceEvent::Ime(ImeUpdate::Commit(c)),SurfaceEvent::Ime(ImeUpdate::Preedit{..}),
        SurfaceEvent::Ime(ImeUpdate::Preedit{text,..}),SurfaceEvent::Ime(ImeUpdate::Disabled)]
        if t.text=="q" && c=="中文" && text.is_empty()),
        "{events:?}"
    );
}

#[test]
fn delayed_commit_rejected_after_focus_loss_or_replacement_with_same_focus() {
    for replace in [true, false] {
        let (mut app, mut window, entity) = setup();
        let focus = entity.read(&app).unwrap().primary;
        window.focus(focus);
        assert!(window.dispatch_ime(preedit("旧"), &mut app));
        if replace {
            entity.update(&mut app, |m, cx| {
                m.key += 1;
                cx.notify();
            });
            let _ = window.render_root(
                &AnyView::from_view(entity.clone()),
                &mut app,
                &mut MonospaceEstimateMeasurer,
            );
        } else {
            window.focus_lost(&mut app);
        }
        window.focus(focus);
        assert!(!window.dispatch_ime(ImeUpdate::Commit("旧".into()), &mut app));
        assert!(window.dispatch_ime(preedit("新"), &mut app));
        assert!(window.dispatch_ime(ImeUpdate::Commit("新".into()), &mut app));
        let commits: Vec<_> = entity
            .read(&app)
            .unwrap()
            .received
            .iter()
            .filter_map(|event| {
                if let SurfaceEvent::Ime(ImeUpdate::Commit(text)) = event {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(commits, ["新"]);
    }
}

#[test]
fn preedit_cannot_commit_to_a_new_owner() {
    let (mut app, mut window, entity) = setup();
    window.focus(entity.read(&app).unwrap().primary);
    window.dispatch_ime(preedit("未完成"), &mut app);
    window.focus(entity.read(&app).unwrap().other);
    window.dispatch_ime(ImeUpdate::Commit("未完成".into()), &mut app);
    assert!(entity.read(&app).unwrap().other_text.is_empty());
    assert!(matches!(
        entity.read(&app).unwrap().received.last(),
        Some(SurfaceEvent::Ime(ImeUpdate::Disabled))
    ));
    window.dispatch_ime(preedit("新"), &mut app);
    window.dispatch_ime(ImeUpdate::Commit("新".into()), &mut app);
    assert_eq!(entity.read(&app).unwrap().other_text, "新");
}
