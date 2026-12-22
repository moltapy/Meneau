//! Filter by typing, navigate with the arrow keys and run a command with Enter.
mod support;
use meneau::prelude::*;
use meneau::ui::{Command, CommandId, CommandPaletteModel, CommandRegistry, CommandRouter};

const COMMANDS: [(&str, &str); 8] = [
    ("demo.toggle_theme", "Toggle theme"),
    ("demo.focus_editor", "Focus editor"),
    ("demo.open_settings", "Open settings"),
    ("demo.reload_window", "Reload window"),
    ("demo.close_tab", "Close tab"),
    ("demo.split_editor", "Split editor"),
    ("demo.show_notifications", "Show notifications"),
    ("demo.quit", "Quit"),
];

const SHORTCUTS: [(&str, char); 8] = [
    ("demo.toggle_theme", 't'),
    ("demo.focus_editor", 'e'),
    ("demo.open_settings", ','),
    ("demo.reload_window", 'r'),
    ("demo.close_tab", 'w'),
    ("demo.split_editor", '\\'),
    ("demo.show_notifications", 'n'),
    ("demo.quit", 'q'),
];

const PALETTE_CONDITION: &str = "palette.open";

#[derive(Default)]
struct CommandState {
    status: String,
}

fn build_router() -> CommandRouter<CommandState> {
    let mut registry = CommandRegistry::new();
    for (id, title) in COMMANDS {
        let title = title.to_owned();
        registry
            .register(Command::new(
                id,
                title.clone(),
                move |state: &mut CommandState| state.status = format!("Ran: {title}"),
            ))
            .expect("command ids are unique");
    }

    let mut keymap = Keymap::new();
    for (id, key) in SHORTCUTS {
        keymap.bind_when(
            KeyChord::new(InputKey::Character(key), Modifiers::PRIMARY),
            WhenExpr::condition(PALETTE_CONDITION),
            CommandId::new(id),
        );
    }
    CommandRouter::new(registry, keymap)
}

struct Palette {
    field: Entity<TextFieldModel>,
    router: CommandRouter<CommandState>,
    state: CommandState,
    model: CommandPaletteModel,
}
impl Palette {
    fn run(&mut self) {
        if self
            .model
            .execute_selected(self.router.registry(), &mut self.state)
            .is_none()
        {
            self.state.status = "No matching command".into();
        }
    }
}
impl View for Palette {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let theme = ui.theme();
        let change = ui.action_with(|p, q: &String, tx| {
            p.model.set_query(q);
            tx.notify();
        });
        let rows = self.model.visible().iter().enumerate().map(|(i, entry)| {
            list_row(
                format!(
                    "{}    {}",
                    entry.title(),
                    meneau::format_shortcut(
                        &entry
                            .shortcut()
                            .unwrap_or_default()
                            .replace("Meta+", "Primary+")
                    )
                ),
                self.model.state().selected_index() == Some(i),
                theme,
            )
            .key(entry.id().as_str())
            .on_activate(ui.action(move |p, tx| {
                p.model.state_mut().set_selected(Some(i));
                p.run();
                tx.notify();
            }))
        });
        let composing = ui
            .read(&self.field)
            .is_some_and(TextFieldModel::is_composing);
        div()
            .size_full()
            .flex_col()
            .p(32.)
            .gap(10.)
            .bg(theme.background)
            .child(text("Commands").size(22.).bold().color(theme.text))
            .child(
                text_field(&self.field)
                    .key("filter")
                    .w_full()
                    .h(44.)
                    .placeholder("Find a command")
                    .on_change(move |q, w, cx| {
                        let _ = change.dispatch(&q.to_string(), w, cx);
                    }),
            )
            .children(rows)
            .child(text(self.state.status.clone()).color(theme.muted))
            .on_key_down_capture(ui.action_with(move |p, ev: &KeyDownEvent, tx| {
                if composing {
                    return;
                }
                match ev.key {
                    InputKey::ArrowUp | InputKey::ArrowDown => {
                        p.model.move_selection(ev.key == InputKey::ArrowDown);
                    }
                    InputKey::Enter => p.run(),
                    InputKey::Escape => {
                        if let Some(handle) = tx.global::<AppHandle>() {
                            handle.quit();
                        }
                    }
                    _ => {
                        if !p
                            .router
                            .handle_chord_with_conditions_at(
                                &mut p.state,
                                &KeyContextStack::new(),
                                &KeyConditions::new([PALETTE_CONDITION]),
                                KeyChord::new(ev.key, ev.modifiers),
                                tx.now(),
                            )
                            .is_handled()
                        {
                            return;
                        }
                    }
                }
                let _ = tx.prevent_default();
                tx.notify();
            }))
            .into_node()
    }
}
fn main() -> Result<(), meneau::window::WindowError> {
    support::desktop("Meneau — Command palette", 900, 640).run_view(|w, app| {
        let field = app.new_entity(|cx| TextFieldModel::new("", cx));
        if let Some(f) = field.read(app) {
            w.focus(f.focus_id());
        }
        let router = build_router();
        let state = CommandState::default();
        let model = CommandPaletteModel::from_registry_with_keymap(
            router.registry(),
            &state,
            router.keymap(),
            &KeyContextStack::new(),
            &KeyConditions::new([PALETTE_CONDITION]),
        );
        app.new_entity(|_| Palette {
            field,
            router,
            state,
            model,
        })
    })
}

#[test]
fn palette_routes_primary_shortcuts() {
    let router = build_router();
    for (id, key) in SHORTCUTS {
        let action = router.keymap().resolve_with_conditions(
            &KeyContextStack::new(),
            &KeyConditions::new([PALETTE_CONDITION]),
            KeyChord::new(InputKey::Character(key), Modifiers::PRIMARY),
        );
        assert_eq!(action.unwrap().as_str(), id);
    }
}
