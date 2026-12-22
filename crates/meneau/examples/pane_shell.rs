//! Three-pane IDE shell built on read-only views.
//!
//! Showcases all ten batteries-included interactive components on the new
//! `UiElement` / `Entity<T>` / `Signal<T>` / `SceneCommand::Text` runtime:
//! - [`splitter`]: nested resizable Explorer | Editor | Agent split panes (drag + double-click reset)
//! - [`tab_bar`]: closable open-file editor tabs with keyboard navigation (`ArrowLeft`/`Right`, `Primary+W`)
//! - [`text_area`]: viewport-virtualized editable Code Editor with line numbers, sticky `goal_x`,
//!   `PageUp`/`PageDown`, `Tab` indentation, undo/redo, clipboard, and IME
//! - [`text_field`]: live Explorer filter (`Primary+F`) & Agent prompt input
//! - [`scroll_view`]: Flexbox-native scrollable Explorer & Agent log with draggable overlay scrollbar
//! - [`select`]: dropdown theme/preset selector using deferred overlay popups
//! - [`popover`] & [`tooltip`]: anchored info popover & hover tooltips escaping clipped panes
//! - [`modal`] + [`menu`]: `Primary+K` Quick Actions command palette

mod support;
use meneau::prelude::*;
use meneau::runtime::{AnyElement, IntoUiElement};

const FILES: [&str; 12] = [
    "Cargo.toml",
    "docs/adr/0001-architecture-foundation.md",
    "crates/meneau/src/lib.rs",
    "crates/meneau/examples/pane_shell.rs",
    "crates/meneau-core/src/units.rs",
    "crates/meneau-core/src/scene.rs",
    "crates/meneau-ui/src/runtime/element.rs",
    "crates/meneau-ui/src/runtime/text_field.rs",
    "crates/meneau-ui/src/runtime/text_area.rs",
    "crates/meneau-ui/src/runtime/scroll_view.rs",
    "crates/meneau-ui/src/runtime/splitter.rs",
    "crates/meneau/src/host/window_host.rs",
];

fn sample_document(file: &str) -> String {
    let mut lines = vec![
        format!("// {file}"),
        "// Meneau — Pure Rust GPU UI Framework".to_owned(),
        "mod support;
use meneau::prelude::*;
use meneau::runtime::{AnyElement, IntoUiElement};"
            .to_owned(),
        String::new(),
        "pub fn render_workspace(window: &mut WindowContext, cx: &mut AppContext) -> AnyElement {"
            .to_owned(),
        meneau::format_shortcut(
            "    // Edit me! Supports Tab indent, Primary+Z/Y, Primary+C/X/V, sticky Up/Down, and IME.",
        ),
        "    div().size_full().child(text(\"First-class SceneCommand::Text\")).into_any_element()"
            .to_owned(),
        "}".to_owned(),
        String::new(),
    ];
    for idx in 1..=120 {
        lines.push(format!(
            "    // Line {:03}: viewport-virtualized TextArea only shapes & paints visible lines",
            idx + 9
        ));
    }
    lines.join("\n")
}

#[derive(Clone, Debug)]
struct ToggleModalAction;
impl KeyAction for ToggleModalAction {
    fn action_name(&self) -> &'static str {
        "shell::toggle-modal"
    }
    fn boxed_clone(&self) -> Box<dyn KeyAction> {
        Box::new(self.clone())
    }
}

#[derive(Clone, Debug)]
struct ToggleThemeAction;
impl KeyAction for ToggleThemeAction {
    fn action_name(&self) -> &'static str {
        "shell::toggle-theme"
    }
    fn boxed_clone(&self) -> Box<dyn KeyAction> {
        Box::new(self.clone())
    }
}

#[derive(Clone, Debug)]
struct FocusSearchAction;
impl KeyAction for FocusSearchAction {
    fn action_name(&self) -> &'static str {
        "shell::focus-search"
    }
    fn boxed_clone(&self) -> Box<dyn KeyAction> {
        Box::new(self.clone())
    }
}

struct PaneShell {
    open_tabs: Vec<usize>,
    modal_open: bool,
    info_popover_open: bool,
    dim_backdrop: bool,
    show_line_numbers: bool,
    focus_id: FocusId,
    status_line: Signal<SharedString>,
    left_split: Entity<SplitterModel>,
    right_split: Entity<SplitterModel>,
    editor_tabs: Entity<TabBarModel>,
    theme_select: Entity<SelectModel>,
    search_field: Entity<TextFieldModel>,
    agent_input: Entity<TextFieldModel>,
    code_editor: Entity<TextAreaModel>,
    explorer_scroll: Entity<ScrollViewModel>,
    agent_scroll: Entity<ScrollViewModel>,
    actions_menu: Entity<MenuModel>,
    agent_messages: Vec<String>,
}

impl PaneShell {
    fn new(window: &mut WindowContext, cx: &mut EntityContext<'_, Self>) -> Self {
        let focus_id = FocusId::new();
        window.focus(focus_id);
        window.bind_key(
            Some("shell"),
            KeyChord::new(InputKey::Character('k'), Modifiers::PRIMARY),
            ToggleModalAction,
        );
        window.bind_key(
            Some("shell"),
            KeyChord::new(InputKey::Character('t'), Modifiers::PRIMARY),
            ToggleThemeAction,
        );
        window.bind_key(
            Some("shell"),
            KeyChord::new(InputKey::Character('f'), Modifiers::PRIMARY),
            FocusSearchAction,
        );

        let left_split = cx.app().new_entity(|cx| SplitterModel::new(0.22, cx));
        let right_split = cx.app().new_entity(|cx| SplitterModel::new(0.72, cx));
        let editor_tabs = cx.app().new_entity(|cx| TabBarModel::new(0, cx));
        let theme_select = cx.app().new_entity(|cx| SelectModel::new(Some(0), cx));
        let search_field = cx.app().new_entity(|cx| TextFieldModel::new("", cx));
        let agent_input = cx.app().new_entity(|cx| TextFieldModel::new("", cx));
        let code_editor = cx
            .app()
            .new_entity(|cx| TextAreaModel::new(sample_document(FILES[3]), cx));
        let explorer_scroll = cx.app().new_entity(ScrollViewModel::new);
        let agent_scroll = cx.app().new_entity(ScrollViewModel::new);
        let actions_menu = cx.app().new_entity(MenuModel::new);

        Self {
            open_tabs: vec![3, 8, 6],
            modal_open: false,
            info_popover_open: false,
            dim_backdrop: true,
            show_line_numbers: true,
            focus_id,
            status_line: cx.signal(SharedString::from(
                meneau::format_shortcut("Primary+F search  ·  Primary+K actions  ·  Primary+T theme  ·  Drag splitters to resize"),
            )),
            left_split,
            right_split,
            editor_tabs,
            theme_select,
            search_field,
            agent_input,
            code_editor,
            explorer_scroll,
            agent_scroll,
            actions_menu,
            agent_messages: vec![
                "Meneau 组件生态已全部就绪。".to_owned(),
                "中间代码区是视口虚拟化 TextArea（129 行文档仅整形并绘制可见行）。".to_owned(),
                "拖动三栏分隔线可实时缩放，双击分隔线复位。".to_owned(),
                "点击顶部下拉框切换主题，或悬停按钮查看 Tooltip。".to_owned(),
            ],
        }
    }

    fn open_file(&mut self, file_index: usize, cx: &mut EntityContext<'_, Self>) {
        let tab_idx = if let Some(pos) = self.open_tabs.iter().position(|&f| f == file_index) {
            pos
        } else {
            self.open_tabs.push(file_index);
            self.open_tabs.len() - 1
        };
        self.editor_tabs.update(cx.app(), |m, cx| {
            m.select(tab_idx, Some(SharedString::from(FILES[file_index])), cx);
        });
        let doc = sample_document(FILES[file_index]);
        self.code_editor
            .update(cx.app(), |ed, cx| ed.set_text(doc, cx));
        self.status_line.set(
            SharedString::from(format!("Opened {}", FILES[file_index])),
            cx.app(),
        );
        cx.notify();
    }

    fn close_tab(&mut self, tab_idx: usize, cx: &mut EntityContext<'_, Self>) {
        if self.open_tabs.len() <= 1 || tab_idx >= self.open_tabs.len() {
            return;
        }
        self.open_tabs.remove(tab_idx);
        let new_len = self.open_tabs.len();
        let mut active = 0;
        self.editor_tabs.update(cx.app(), |m, cx| {
            m.clamp_active(new_len, cx);
            active = m.active_index();
        });
        let file_idx = self.open_tabs[active];
        let doc = sample_document(FILES[file_idx]);
        self.code_editor
            .update(cx.app(), |ed, cx| ed.set_text(doc, cx));
        cx.notify();
    }

    fn close_modal(&mut self, window: &mut WindowContext, cx: &mut EntityContext<'_, Self>) {
        self.modal_open = false;
        window.focus(self.focus_id);
        cx.notify();
    }

    fn open_modal_tx(&mut self, tx: &mut Transaction<'_, Self>) {
        self.modal_open = true;
        self.info_popover_open = false;
        let menu_focus = tx.read(&self.actions_menu).map(|m| m.focus_id());
        let _ = tx.update(&self.actions_menu, |m, tx| {
            m.set_active(Some(0), &mut tx.entity_context());
        });
        if let Some(fid) = menu_focus {
            let _ = tx.request_focus(fid);
        }
        tx.notify();
    }

    fn close_modal_tx(&mut self, tx: &mut Transaction<'_, Self>) {
        self.modal_open = false;
        let _ = tx.request_focus(self.focus_id);
        tx.notify();
    }
}

impl View for PaneShell {
    fn view(&self, cx: &Ui<Self>) -> Node {
        let theme = cx.theme();
        let query = cx
            .read(&self.search_field)
            .map(|m| m.text().to_ascii_lowercase())
            .unwrap_or_default();
        let active_tab_idx = cx
            .read(&self.editor_tabs)
            .map_or(0, |m| m.active_index())
            .min(self.open_tabs.len().saturating_sub(1));
        let active_file_idx = self.open_tabs.get(active_tab_idx).copied().unwrap_or(0);
        let cursor_sig = cx
            .read(&self.code_editor)
            .map(|m| m.cursor_position_signal());
        let (cursor_line, cursor_col) = cursor_sig
            .and_then(|sig| cx.read_signal(&sig))
            .unwrap_or((1, 1));
        let line_count = cx.read(&self.code_editor).map_or(1, |m| m.line_count());

        let weak_info_close = cx.weak_entity();

        let info_popover = popover(
            self.info_popover_open,
            tooltip(
                "View runtime diagnostics",
                button("Info", theme).on_activate(cx.action(|s, tx| {
                    s.info_popover_open = !s.info_popover_open;
                    tx.notify();
                })),
            ),
            div()
                .w(240.0.px())
                .flex_col()
                .gap(6.0.px())
                .child(text("Meneau Runtime").bold().size(13.0).color(theme.text))
                .child(
                    text("Deferred Popover + Tooltip escape clipped panes automatically.")
                        .size(12.0)
                        .color(theme.muted)
                        .wrap(),
                )
                .child(
                    text(format!(
                        "Document: {line_count} lines · Ln {cursor_line}, Col {cursor_col}"
                    ))
                    .monospace()
                    .size(11.5)
                    .color(theme.accent),
                ),
        )
        .on_close(move |_w, cx| {
            if let Some(e) = weak_info_close.upgrade(cx) {
                e.update(cx, |s, cx| {
                    s.info_popover_open = false;
                    cx.notify();
                });
            }
        });

        let theme_picker = select(&self.theme_select)
            .w(128.0.px())
            .h(30.0.px())
            .option(SelectOption::new("dark", "Dark Theme"))
            .option(SelectOption::new("light", "Light Theme"))
            .on_change(|_idx, val, _window, cx| {
                let target = if val.as_str() == "light" {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                };
                let _ = cx.update_global::<Theme, _>(|t| t.set_mode(target));
            });

        let header = div()
            .flex_row()
            .items_center()
            .justify_between()
            .h(44.0.px())
            .px(12.0.px())
            .bg(theme.header)
            .border_widths(Edges::new(0.0, 0.0, 1.0, 0.0), theme.border)
            .child(
                div()
                    .flex_row()
                    .items_center()
                    .gap(10.0.px())
                    .child(text("Meneau").bold().size(15.0).color(theme.text))
                    .child(text("IDE Shell").size(12.5).color(theme.muted)),
            )
            .child(
                div()
                    .flex_row()
                    .items_center()
                    .gap(8.0.px())
                    .child(theme_picker)
                    .child(info_popover)
                    .child(tooltip(
                        meneau::format_shortcut("Open Quick Actions (Primary+K)"),
                        button("Actions", theme).on_activate(cx.action(|s, tx| {
                            if s.modal_open {
                                s.close_modal_tx(tx);
                            } else {
                                s.open_modal_tx(tx);
                            }
                        })),
                    )),
            );

        let file_rows: Vec<AnyElement> = FILES
            .iter()
            .enumerate()
            .filter(|(_, name)| query.is_empty() || name.to_ascii_lowercase().contains(&query))
            .map(|(i, name)| {
                list_row(*name, active_file_idx == i, theme)
                    .on_activate(cx.action(move |s, tx| s.open_file(i, &mut tx.entity_context())))
                    .into_any_element()
            })
            .collect();

        let explorer = div()
            .size_full()
            .flex_col()
            .gap(8.0.px())
            .p(10.0.px())
            .bg(theme.panel)
            .child(text("EXPLORER").bold().size(11.0).color(theme.muted))
            .child(
                text_field(&self.search_field)
                    .w_full()
                    .placeholder(meneau::format_shortcut("Filter files... (Primary+F)")),
            )
            .child(
                scroll_view(&self.explorer_scroll)
                    .flex_1()
                    .gap(2.0.px())
                    .children(file_rows),
            );

        let weak_tab_sel = cx.weak_entity();
        let weak_tab_close = cx.weak_entity();
        let tabs_strip = tab_bar(&self.editor_tabs)
            .tabs(self.open_tabs.iter().map(|&file_idx| {
                let short = FILES[file_idx]
                    .rsplit('/')
                    .next()
                    .unwrap_or(FILES[file_idx]);
                TabSpec::new(short)
                    .id(FILES[file_idx])
                    .closable(self.open_tabs.len() > 1)
            }))
            .on_select(move |idx, _window, cx| {
                if let Some(e) = weak_tab_sel.upgrade(cx) {
                    e.update(cx, |s, cx| {
                        if let Some(&file_idx) = s.open_tabs.get(idx) {
                            let doc = sample_document(FILES[file_idx]);
                            s.code_editor
                                .update(cx.app(), |ed, cx| ed.set_text(doc, cx));
                            cx.notify();
                        }
                    });
                }
            })
            .on_close(move |idx, _window, cx| {
                if let Some(e) = weak_tab_close.upgrade(cx) {
                    e.update(cx, |s, cx| s.close_tab(idx, cx));
                }
            });

        let editor = div()
            .size_full()
            .flex_col()
            .bg(theme.background)
            .child(tabs_strip)
            .child(
                text_area(&self.code_editor)
                    .flex_1()
                    .w_full()
                    .line_numbers(self.show_line_numbers)
                    .rounded(0.0.px())
                    .border_color(Color::TRANSPARENT)
                    .placeholder("Start typing code..."),
            );

        let weak_submit = cx.weak_entity();
        let agent_input_for_submit = self.agent_input.clone();
        let agent = div()
            .size_full()
            .flex_col()
            .gap(8.0.px())
            .p(12.0.px())
            .bg(theme.panel)
            .child(text("AGENT").bold().size(11.0).color(theme.muted))
            .child(
                scroll_view(&self.agent_scroll)
                    .flex_1()
                    .gap(8.0.px())
                    .children(self.agent_messages.iter().map(|msg| {
                        div()
                            .p(8.0.px())
                            .rounded(6.0.px())
                            .bg(theme.background)
                            .border(1.0.px(), theme.border)
                            .child(text(msg.clone()).size(12.5).color(theme.text).wrap())
                    })),
            )
            .child(
                text_field(&self.agent_input)
                    .w_full()
                    .placeholder("Ask Agent and press Enter...")
                    .on_submit(move |val, _window, cx| {
                        let trimmed = val.as_str().trim();
                        if trimmed.is_empty() {
                            return;
                        }
                        let prompt = trimmed.to_owned();
                        agent_input_for_submit.update(cx, |m, cx| m.clear(cx));
                        if let Some(e) = weak_submit.upgrade(cx) {
                            e.update(cx, |s, cx| {
                                s.agent_messages.push(format!("You: {prompt}"));
                                s.agent_messages
                                    .push(format!("Agent: 已收到「{prompt}」 🚀"));
                                cx.notify();
                            });
                        }
                    }),
            );

        let workspace = splitter(
            &self.left_split,
            explorer,
            splitter(&self.right_split, editor, agent)
                .size_full()
                .min_sizes(240.0.px(), 180.0.px()),
        )
        .flex_1()
        .min_sizes(160.0.px(), 420.0.px());

        let footer = div()
            .flex_row()
            .items_center()
            .justify_between()
            .h(28.0.px())
            .px(12.0.px())
            .bg(theme.footer)
            .border_widths(Edges::new(1.0, 0.0, 0.0, 0.0), theme.border)
            .child(text(self.status_line.clone()).size(12.0).color(theme.muted))
            .child(
                text(format!(
                    "Ln {cursor_line}, Col {cursor_col}  ·  {line_count} lines"
                ))
                .monospace()
                .size(11.5)
                .color(theme.muted),
            );

        let weak_dim = cx.weak_entity();
        let weak_ln = cx.weak_entity();
        let weak_close_item = cx.weak_entity();
        let weak_close_modal = cx.weak_entity();
        let dim_backdrop = self.dim_backdrop;
        let show_ln = self.show_line_numbers;

        let actions_menu = menu(&self.actions_menu)
            .w(340.0.px())
            .item(
                MenuItemSpec::item("Toggle Dark / Light Theme")
                    .shortcut(meneau::format_shortcut("Primary+T"))
                    .on_select(|_window, cx| {
                        let _ = cx.update_global::<Theme, _>(|t| t.toggle());
                    }),
            )
            .item(
                MenuItemSpec::item("Show Editor Line Numbers")
                    .checked(show_ln)
                    .on_select(move |_window, cx| {
                        if let Some(e) = weak_ln.upgrade(cx) {
                            e.update(cx, |s, cx| {
                                s.show_line_numbers = !s.show_line_numbers;
                                cx.notify();
                            });
                        }
                    }),
            )
            .item(
                MenuItemSpec::item("Dim Modal Backdrop")
                    .checked(dim_backdrop)
                    .on_select(move |_window, cx| {
                        if let Some(e) = weak_dim.upgrade(cx) {
                            e.update(cx, |s, cx| {
                                s.dim_backdrop = !s.dim_backdrop;
                                cx.notify();
                            });
                        }
                    }),
            )
            .separator()
            .item(
                MenuItemSpec::item("Close Quick Actions")
                    .shortcut("Esc")
                    .on_select(move |window, cx| {
                        if let Some(e) = weak_close_item.upgrade(cx) {
                            e.update(cx, |s, cx| s.close_modal(window, cx));
                        }
                    }),
            );

        let quick_actions_modal = modal(self.modal_open, "Quick Actions", actions_menu)
            .w(380.0.px())
            .dim_backdrop(dim_backdrop)
            .on_close(move |window, cx| {
                if let Some(e) = weak_close_modal.upgrade(cx) {
                    e.update(cx, |s, cx| s.close_modal(window, cx));
                }
            });

        div()
            .size_full()
            .flex_col()
            .bg(theme.background)
            .track_focus(self.focus_id)
            .key_context("shell")
            .on_action::<ToggleModalAction>(cx.action_with(|s, _, tx| {
                if s.modal_open {
                    s.close_modal_tx(tx);
                } else {
                    s.open_modal_tx(tx);
                }
                let _ = tx.stop_propagation();
            }))
            .on_action::<ToggleThemeAction>(cx.action_with(|_, _, tx| {
                if let Some(mut theme) = tx.global::<Theme>().copied() {
                    theme.toggle();
                    tx.set_theme(theme);
                }
                let _ = tx.stop_propagation();
            }))
            .on_action::<FocusSearchAction>(cx.action_with(|s, _, tx| {
                s.modal_open = false;
                if let Some(fid) = tx.read(&s.search_field).map(|m| m.focus_id()) {
                    let _ = tx.request_focus(fid);
                }
                tx.notify();
                let _ = tx.stop_propagation();
            }))
            .child(header)
            .child(workspace)
            .child(footer)
            .child(quick_actions_modal)
            .into_node()
    }
}

fn main() {
    let result = support::desktop("Meneau — Pane Shell", 1200, 760)
        .min_size(640, 420)
        .run_view(|window, cx| -> Entity<PaneShell> {
            cx.new_entity(|cx| PaneShell::new(window, cx))
        });
    if let Err(error) = result {
        eprintln!("pane_shell: {error}");
        std::process::exit(1);
    }
}

#[test]
fn shell_routes_primary_shortcuts() {
    let mut w = WindowContext::new(meneau::Size::new(800., 600.), 1.);
    let mut app = AppContext::new();
    let _shell = app.new_entity(|cx| PaneShell::new(&mut w, cx));
    let mut contexts = KeyContextStack::new();
    contexts.push("shell");
    for key in ['k', 't', 'f'] {
        assert!(
            w.keymap()
                .resolve(
                    &contexts,
                    KeyChord::new(InputKey::Character(key), Modifiers::PRIMARY)
                )
                .is_some()
        );
    }
}
