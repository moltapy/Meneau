//! A 100,000-row list. The runtime clips, scrolls and exposes each visible row.
//! Use arrows, Page Up/Down, Home/End, wheel or drag a scrollbar. Esc exits.
//! Pass --smoke to present and exit automatically.
use meneau::prelude::*;
use std::{cell::Cell, rc::Rc, time::Duration};

const ROW_HEIGHT: f32 = 26.;
const ROW_COUNT: usize = 100_000;
const MARGIN: f32 = 22.;
const HEADER: f32 = 62.;
const FOOTER: f32 = 28.;
const GAP: f32 = 12.;

const HINT: &str =
    "100,000 rows · only the visible window is built · wheel / keys / drag bar · Esc closes";

fn total_height() -> f32 {
    ROW_COUNT as f32 * ROW_HEIGHT
}

fn row_offset(index: usize) -> f32 {
    index as f32 * ROW_HEIGHT
}

fn visible_range(offset: f32, viewport_height: f32, overscan: usize) -> std::ops::Range<usize> {
    if viewport_height <= 0.0 || ROW_COUNT == 0 {
        return 0..0;
    }
    let first = (offset.max(0.0) / ROW_HEIGHT).floor() as usize;
    let last = ((offset.max(0.0) + viewport_height) / ROW_HEIGHT).ceil() as usize;
    first.saturating_sub(overscan)..last.saturating_add(overscan).min(ROW_COUNT)
}

struct Demo {
    scroll: Entity<ScrollViewModel>,
    keys: Option<Subscription>,
}
impl EventEmitter<InputKey> for Demo {}

fn mount(app: &mut AppContext) -> Entity<Demo> {
    let scroll = app.new_entity(ScrollViewModel::new);
    let root = app.new_entity(|_| Demo {
        scroll: scroll.clone(),
        keys: None,
    });
    // The subscription runs after the key action's model lease is released.
    let keys = app.subscribe(&root, move |key: &InputKey, app| {
        scroll.update(app, |model, cx| {
            let page = model.viewport_height() * 0.9;
            match key {
                InputKey::ArrowUp => {
                    model.scroll_by(-ROW_HEIGHT, cx);
                }
                InputKey::ArrowDown => {
                    model.scroll_by(ROW_HEIGHT, cx);
                }
                InputKey::PageUp => {
                    model.scroll_by(-page, cx);
                }
                InputKey::PageDown => {
                    model.scroll_by(page, cx);
                }
                InputKey::Home => {
                    model.scroll_to_top(cx);
                }
                InputKey::End => {
                    model.scroll_to_bottom(cx);
                }
                _ => {}
            }
        });
    });
    root.update(app, |model, _| model.keys = keys);
    root
}

impl View for Demo {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let width = (ui.viewport().width - 2. * MARGIN).max(1.);
        let height = (ui.viewport().height - 2. * MARGIN - HEADER - FOOTER - 2. * GAP).max(1.);
        let accent = Color::rgb(92, 166, 255);
        let row = |index: usize| {
            div()
                .key(format!("row-{index}"))
                .h(ROW_HEIGHT)
                .flex_shrink(0.)
                .flex_row()
                .items_center()
                .bg(if index.is_multiple_of(2) {
                    Color::rgb(17, 20, 27)
                } else {
                    Color::rgb(21, 25, 33)
                })
                .accessibility(
                    Accessibility::new(AccessibilityRole::ListItem).label(format!("Row {index}")),
                )
                .child(div().w(3.).h(ROW_HEIGHT).bg(if index.is_multiple_of(5) {
                    accent
                } else {
                    accent.with_alpha(80)
                }))
        };
        let total = total_height();
        let maximum = (total - height).max(0.);
        let offset = ui
            .read(&self.scroll)
            .map_or(0., ScrollViewModel::offset_y)
            .min(maximum);
        let range = visible_range(offset, height, 2);
        let status = format!(
            "offset {offset:.0} / {maximum:.0}   ·   built {} rows   ·   total {:.0}",
            range.len(),
            total
        );
        // One spacer owns the full scroll extent. Only visible rows and
        // overscan have text, hit nodes or layout subtrees.
        let content = div()
            .w_full()
            .h(total)
            .flex_shrink(0.)
            .accessibility(
                Accessibility::new(AccessibilityRole::List)
                    .label("Rows")
                    .description("Visible virtualized rows"),
            )
            .children(range.map(|i| {
                row(i)
                    .absolute()
                    .w_full()
                    .inset(Insets::new(Some(row_offset(i)), None, None, Some(0.)))
                    .child(
                        div().px(11.).child(
                            text(format!("row {i:06}   let sample = values[{i}];"))
                                .monospace()
                                .size(13.)
                                .color(Color::rgb(206, 214, 226)),
                        ),
                    )
            }));
        div()
            .size_full()
            .flex_col()
            .p(MARGIN)
            .gap(GAP)
            .bg(Color::rgb(10, 12, 17))
            .on_key_down_capture(ui.action_with(|_, ev: &KeyDownEvent, tx| {
                match ev.key {
                    InputKey::Escape => {
                        if let Some(handle) = tx.global::<AppHandle>() {
                            handle.quit();
                        }
                    }
                    InputKey::ArrowUp
                    | InputKey::ArrowDown
                    | InputKey::PageUp
                    | InputKey::PageDown
                    | InputKey::Home
                    | InputKey::End => tx.emit(ev.key),
                    _ => return,
                }
                let _ = tx.prevent_default();
                let _ = tx.stop_propagation();
            }))
            .child(
                div()
                    .h(HEADER)
                    .flex_shrink(0.)
                    .child(
                        text("VirtualList")
                            .size(27.)
                            .bold()
                            .color(Color::rgb(228, 232, 240)),
                    )
                    .child(text(HINT).size(13.).color(Color::rgb(132, 143, 160))),
            )
            .child(
                scroll_view(&self.scroll)
                    .key("viewport")
                    .w(width)
                    .h(height)
                    .line_step(ROW_HEIGHT)
                    .allow_horizontal(false)
                    .page_track(true)
                    .bg(Color::rgb(13, 16, 22))
                    .child(content),
            )
            .child(
                div()
                    .h(FOOTER)
                    .flex_shrink(0.)
                    .child(text(status).size(12.).color(accent)),
            )
            .into_node()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let frames = Rc::new(Cell::new(0usize));
    let mut desktop = Application::new()
        .title("Meneau — VirtualList")
        .size(1100, 760);
    if smoke {
        let seen = frames.clone();
        let observed = frames.clone();
        let mut advanced = 0;
        desktop = desktop
            .on_frame_observed(move |frame| {
                if !frame.scene.is_empty() {
                    seen.set(seen.get() + 1);
                }
            })
            .on_update(move |app, update| {
                let count = observed.get();
                if count > advanced {
                    if let Some(scroll) = app.global::<Entity<ScrollViewModel>>().cloned() {
                        scroll.update(app, |m, cx| {
                            let built = visible_range(m.offset_y(), m.viewport_height(), 2).len();
                            m.scroll_by(ROW_HEIGHT * 173., cx);
                            println!(
                                "virtual list frame: offset {:.0}, built {} rows",
                                m.offset_y(),
                                built
                            );
                        });
                    }
                    advanced = count;
                }
                if count >= 6 {
                    update.handle.quit();
                } else {
                    update.deadline = Some(update.now + Duration::from_millis(32));
                    app.request_redraw();
                }
            });
    }
    desktop.run_view(move |_, app| {
        let root = mount(app);
        if smoke && let Some(view) = root.read(app) {
            app.set_global(view.scroll.clone());
        }
        root
    })?;
    if smoke && frames.get() < 6 {
        return Err("smoke closed before presenting all frames".into());
    }
    println!("virtual list example closed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meneau::runtime::MonospaceEstimateMeasurer;
    #[test]
    fn navigation_and_accessibility_follow_the_runtime_scroll_extent() {
        let mut app = AppContext::new();
        let model = mount(&mut app);
        let scroll = model.read(&app).unwrap().scroll.clone();
        let root = AnyView::from_view(model);
        let mut window = WindowContext::new(Size::new(1100., 760.), 1.);
        let render = |w: &mut WindowContext, cx: &mut AppContext| {
            let _ = w.render_root(&root, cx, &mut MonospaceEstimateMeasurer);
        };
        render(&mut window, &mut app);
        let key = |window: &mut WindowContext, app: &mut AppContext, key| {
            assert!(window.dispatch_input(
                InputEvent::Key {
                    key,
                    state: KeyState::Pressed,
                    modifiers: Modifiers::NONE,
                    repeat: false
                },
                app
            ));
            render(window, app);
        };
        key(&mut window, &mut app, InputKey::PageDown);
        assert!(scroll.read(&app).unwrap().offset_y() > ROW_HEIGHT);
        key(&mut window, &mut app, InputKey::PageUp);
        assert_eq!(scroll.read(&app).unwrap().offset_y(), 0.);
        key(&mut window, &mut app, InputKey::End);
        let m = scroll.read(&app).unwrap();
        assert_eq!(m.offset_y(), m.max_scroll_y());
        assert!(m.offset_y() > 0.);
        assert_eq!(m.content_height(), 2_600_000.);
        let tree = window.accessibility().unwrap();
        assert!(
            tree.iter()
                .any(|n| n.role == AccessibilityRole::ScrollView && n.scroll.is_some())
        );
        let items: Vec<_> = tree
            .iter()
            .filter(|n| n.role == AccessibilityRole::ListItem)
            .collect();
        assert!(!items.is_empty() && items.len() < 40);
        let last = format!("Row {}", ROW_COUNT - 1);
        assert!(items.iter().any(|n| n.label.as_ref() == Some(&last)));
        key(&mut window, &mut app, InputKey::Home);
        assert_eq!(scroll.read(&app).unwrap().offset_x(), 0.);
        assert_eq!(scroll.read(&app).unwrap().offset_y(), 0.);
    }
}
