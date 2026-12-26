//! Close a clean scratch pad to the Windows tray. Modified text requires confirmation.
#![forbid(unsafe_code)]
use meneau::{
    desktop::{
        self, CloseDecision, CloseRequest, DesktopProgram, EditorResponse, TextInput, TrayOptions,
        Wake,
    },
    editor::{
        ControlledEditor, DocumentId, DocumentSnapshot, EditorViewId, RawByteOffset, TextBuffer,
    },
    kernel::{Delivery, FrameTraceRecord, ProjectionError},
    prelude::*,
    text::{CosmicTextEngine, TextEngine, TextStyle},
    view::Store,
    widgets::{ControlledTextArea, FieldLayout, TextArea},
    window::{
        SystemTray, TrayConfig, TrayEvent, TrayMenuEntry,
        protocol::*,
        winit::{
            event::{MouseButton, WindowEvent as Native},
            event_loop::EventLoopProxy,
            keyboard::ModifiersState,
        },
    },
};
const MAIN: WindowKey = WindowKey(1);
const LIMIT: usize = 8192;
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Scope {
    Document,
    Selection,
}
struct Pad {
    doc: Store<TextBuffer, Scope>,
    view: Option<ControlledEditor>,
    region: Region<()>,
    fonts: std::cell::RefCell<CosmicTextEngine>,
    layout: Option<FieldLayout>,
    pointer: Point,
    scale: f64,
    mods: ModifiersState,
    open: bool,
    smoke: bool,
    proxy: Option<EventLoopProxy<Wake>>,
    attempts: usize,
}
impl Pad {
    fn new(smoke: bool) -> Self {
        let mut doc = TextBuffer::new(
            DocumentId(1),
            "Meneau · Scratch pad\nEdit here. Close to test the guard.".into(),
        );
        doc.set_byte_limit(LIMIT);
        Self {
            doc: Store::new(doc),
            view: None,
            region: Region::new(RegionId(1), None),
            fonts: CosmicTextEngine::new().into(),
            layout: None,
            pointer: Point::new(0., 0.),
            scale: 1.,
            mods: ModifiersState::empty(),
            open: true,
            smoke,
            proxy: None,
            attempts: 0,
        }
    }
}
impl DesktopProgram for Pad {
    fn windows(&self) -> WindowSet {
        if !self.open {
            return WindowSet::new();
        }
        let title = if self.doc.read().is_modified() {
            "Scratch pad · Edited"
        } else {
            "Scratch pad"
        };
        WindowSet::from([(MAIN, WindowDesc::new(title, (640, 360)))])
    }
    fn observe(&mut self, e: WindowEvent) {
        match e {
            WindowEvent::Created(_, _, scale) | WindowEvent::ScaleFactorChanged(_, scale) => {
                self.scale = scale
            }
            WindowEvent::Resized(..) => self.region.invalidate(),
            WindowEvent::CloseRequested(_)
            | WindowEvent::Destroyed(_)
            | WindowEvent::CreationFailed(..) => self.open = false,
            _ => {}
        }
    }
    fn project(&mut self, k: &mut Kernel) -> Result<(), ProjectionError> {
        let bounds = k.viewport();
        let root = self.doc.project(
            &mut self.region,
            k,
            [Scope::Document, Scope::Selection],
            |doc, ui| {
                let page = self.view.as_ref().map(|view| {
                    ControlledTextArea::lines(doc, view, 0..doc.line_count(), LIMIT)
                        .expect("synchronized scratch document")
                });
                let field = TextArea::new(
                    page.as_ref().map_or(doc, ControlledTextArea::buffer),
                    bounds,
                    22.,
                )
                .named("Scratch pad");
                let layout = field.layout(|s| {
                    self.fonts
                        .borrow_mut()
                        .shape_line(s, &TextStyle::default())
                        .map_or(0., |l| l.width)
                });
                let node = field.build(ui, &layout, 1);
                self.layout = Some(layout);
                node
            },
        )?;
        let mount = k.node(root).ok_or(ProjectionError::Unmounted)?.mount;
        if self.view.as_ref().is_none_or(|v| v.mount() != mount) {
            self.view = Some(
                ControlledEditor::new(
                    self.doc.read(),
                    EditorViewId(1),
                    mount,
                    self.doc.read().selection(),
                )
                .unwrap(),
            );
            k.set_focus(Some(root));
        }
        k.set_caret(root, self.layout.as_ref().and_then(|l| l.caret));
        Ok(())
    }
    fn input(&mut self, k: &mut Kernel, e: &Native, _: Option<Delivery>) {
        let Some(view) = self.view.as_mut() else {
            return;
        };
        match e {
            Native::ModifiersChanged(m) => self.mods = m.state(),
            Native::CursorMoved { position, .. } => {
                self.pointer = Point::new(
                    (position.x / self.scale) as f32,
                    (position.y / self.scale) as f32,
                )
            }
            Native::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } if state.is_pressed() => {
                if let Some(layout) = &self.layout
                    && let Some(at) = layout.hit(self.pointer, |s, x| {
                        RawByteOffset(
                            self.fonts
                                .borrow_mut()
                                .shape_line(s, &TextStyle::default())
                                .map_or(0, |l| l.hit_test(s, x).byte),
                        )
                    })
                    && view.composition().is_none()
                {
                    let _ = view.select(self.doc.read(), meneau::editor::RawSelection::caret(at));
                    k.set_focus(self.region.root());
                    self.doc.update([Scope::Selection], |_| ());
                }
            }
            Native::Focused(true) => {
                k.set_focus(self.region.root());
            }
            _ => {}
        }
        match TextInput::multi_line().max_bytes(LIMIT).route_controlled(
            k,
            view,
            self.doc.read(),
            e,
            self.mods,
        ) {
            Ok(EditorResponse::Edit(p)) => self.doc.update([Scope::Document], |doc| {
                if let Ok(c) = doc.apply_pending(view, p) {
                    view.observe(doc, &c).unwrap();
                }
            }),
            Ok(EditorResponse::Refresh) => self.doc.update([Scope::Selection], |_| ()),
            _ => {}
        }
    }
    fn tray(&self) -> Option<TrayOptions> {
        SystemTray::is_supported().then(|| {
            let menu = [(1, "Show"), (2, "Quit")].map(|(id, label)| TrayMenuEntry::Item {
                id,
                label: label.into(),
                default: id == 1,
            });
            TrayOptions::new(
                TrayConfig::new("Scratch pad", [28, 137, 171, 255].repeat(256), 16, 16)
                    .with_menu(menu.to_vec()),
            )
            .menu(1, 2)
        })
    }
    fn close_requested(&mut self, req: CloseRequest) -> CloseDecision {
        if self.smoke {
            self.attempts += 1;
            assert!(req.quitting());
            assert!(req.resolve(self.attempts == 2));
            if self.attempts == 1 {
                self.proxy
                    .as_ref()
                    .unwrap()
                    .send_event(Wake::Tray(TrayEvent::MenuItem(2)))
                    .unwrap();
            }
            println!("Confirmed close attempt {}", self.attempts);
            return CloseDecision::Defer;
        }
        if self.doc.read().is_modified() {
            CloseDecision::confirm("Scratch pad", "Discard unsaved edits and close?")
        } else if req.can_hide() {
            CloseDecision::HideToTray
        } else {
            CloseDecision::Allow
        }
    }
    fn tray_error(&mut self, e: meneau::window::TrayError) {
        eprintln!("{e}");
        assert!(!self.smoke);
    }
    fn start(&mut self, proxy: EventLoopProxy<Wake>) {
        self.proxy = Some(proxy);
    }
    fn presented(&mut self, _: &FrameTraceRecord) -> bool {
        if self.smoke && self.attempts == 0 {
            if !SystemTray::is_supported() {
                return true;
            }
            self.proxy
                .as_ref()
                .unwrap()
                .send_event(Wake::Tray(TrayEvent::MenuItem(2)))
                .unwrap();
        }
        false
    }
}
fn main() -> Result<(), String> {
    desktop::run(
        Pad::new(std::env::args().any(|a| a == "--smoke")),
        AppExitPolicy::OnLastWindowClosed,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use meneau::window::winit::event::Ime;
    #[test]
    fn real_mount_composes_then_commits() {
        let mut k = Kernel::new(MAIN, Size::new(640., 360.));
        let mut p = Pad::new(false);
        p.project(&mut k).unwrap();
        let old = p.doc.read().text().to_owned();
        p.input(&mut k, &Native::Ime(Ime::Preedit("ni".into(), None)), None);
        p.project(&mut k).unwrap();
        assert_eq!(p.doc.read().text(), old);
        p.input(&mut k, &Native::Ime(Ime::Commit("你".into())), None);
        p.project(&mut k).unwrap();
        assert_eq!(p.doc.read().text(), format!("你{old}"));
        assert!(p.doc.read().is_modified());
    }

    #[test]
    fn accessible_text_and_selection_follow_commits_and_navigation() {
        use meneau::kernel::accesskit::Role;
        let mut k = Kernel::new(MAIN, Size::new(640., 360.));
        let mut pad = Pad::new(false);
        pad.project(&mut k).unwrap();
        let initial = k.prepare_frame().unwrap();
        let root = initial.accessibility.focus;
        let field = &initial
            .accessibility
            .nodes
            .iter()
            .find(|(id, _)| *id == root)
            .unwrap()
            .1;
        assert_eq!(field.role(), Role::MultilineTextInput);
        assert_eq!(field.label(), Some("Scratch pad"));
        assert_eq!(field.value(), Some(pad.doc.read().text()));
        let first = field.children()[0];
        assert_eq!(field.text_selection().unwrap().focus.character_index, 0);
        assert!(k.acknowledge_frame(initial.token));

        pad.input(&mut k, &Native::Ime(Ime::Commit("中👩‍💻a".into())), None);
        pad.project(&mut k).unwrap();
        let frame = k.prepare_frame().unwrap();
        let node = |id| {
            &frame
                .accessibility
                .nodes
                .iter()
                .find(|(n, _)| *n == id)
                .unwrap()
                .1
        };
        assert_eq!(node(root).value(), Some(pad.doc.read().text()));
        let sel = node(root).text_selection().unwrap();
        assert_eq!(sel.focus.node, first);
        assert_eq!(sel.anchor, sel.focus);
        assert_eq!(sel.focus.character_index, 3);
        assert_eq!(node(first).role(), Role::TextRun);
        assert_eq!(&node(first).character_lengths()[..3], &[3, 11, 1]);
        assert!(node(first).value().unwrap().ends_with('\n'));
        assert!(k.acknowledge_frame(frame.token));

        pad.view
            .as_mut()
            .unwrap()
            .select(
                pad.doc.read(),
                meneau::editor::RawSelection {
                    anchor: RawByteOffset("中👩‍💻a".len()),
                    focus: RawByteOffset(0),
                },
            )
            .unwrap();
        pad.doc.update([Scope::Selection], |_| ());
        pad.project(&mut k).unwrap();
        let frame = k.prepare_frame().unwrap();
        let field = &frame
            .accessibility
            .nodes
            .iter()
            .find(|(id, _)| *id == root)
            .unwrap()
            .1;
        let selection = field.text_selection().unwrap();
        assert_eq!(
            (
                selection.anchor.character_index,
                selection.focus.character_index
            ),
            (3, 0)
        );
        assert!(k.acknowledge_frame(frame.token));
    }

    #[test]
    fn scratch_pad_text_survives_software_presentation() {
        let mut k = Kernel::new(MAIN, Size::new(640., 360.));
        let mut p = Pad::new(false);
        p.project(&mut k).unwrap();
        p.input(&mut k, &Native::Ime(Ime::Commit("abc".into())), None);
        p.project(&mut k).unwrap();
        let frame = k.prepare_frame().unwrap();
        assert!(p.doc.read().text().starts_with("abc"));
        let image = meneau::render::retained_image(&k.scene(), 640, 360, &mut p.fonts.borrow_mut())
            .unwrap();
        let bg = image.pixel(600, 330).unwrap();
        assert_eq!(bg[3], 255, "the window needs an opaque canvas");
        let caret = k.caret_rect(k.root().unwrap()).unwrap();
        let visible = |x, y| {
            let px = image.pixel(x, y).unwrap();
            (0..3).any(|i| px[i].abs_diff(bg[i]) > 55)
        };
        assert!(caret.x > 10.);
        assert!(
            (2..caret.x as u32 - 1).any(|x| (2..20).any(|y| visible(x, y))),
            "typed glyphs"
        );
        assert!(
            (caret.x as u32..=caret.x.ceil() as u32).any(|x| visible(x, 10)),
            "caret"
        );
        assert!(k.acknowledge_frame(frame.token));
    }
}
