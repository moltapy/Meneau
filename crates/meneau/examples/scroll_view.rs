//! Dual-axis scrolling. Shift-wheel scrolls horizontally.
//! Use arrows, Page Up/Down, Home/End, wheel or drag a scrollbar. Esc exits.
//! Pass --smoke to present and exit automatically.
use meneau::prelude::*;
use std::{cell::Cell, rc::Rc, time::Duration};

const ROW_HEIGHT: f32 = 34.;
const ROW_COUNT: usize = 80;
const MARGIN: f32 = 22.;
const HEADER: f32 = 58.;
const FOOTER: f32 = 30.;
const GAP: f32 = 12.;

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
                InputKey::ArrowLeft => {
                    model.scroll_by_x(-ROW_HEIGHT, cx);
                }
                InputKey::ArrowRight => {
                    model.scroll_by_x(ROW_HEIGHT, cx);
                }
                InputKey::Home => {
                    model.scroll_to_x(0., cx);
                    model.scroll_to_top(cx);
                }
                InputKey::End => {
                    model.scroll_to_x(model.max_scroll_x(), cx);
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
        let content_width = (width * 1.8).max(1400.);
        let content_height = ROW_HEIGHT * ROW_COUNT as f32 + 24.;
        let (x, y) = ui
            .read(&self.scroll)
            .map_or((0., 0.), |m| (m.offset_x(), m.offset_y()));
        let status = format!(
            "offset ({x:.0}, {y:.0}) / ({:.0}, {:.0})  ·  content {content_width:.0}×{content_height:.0}",
            (content_width - width).max(0.),
            (content_height - height).max(0.)
        );
        let mut content = div()
            .w(content_width)
            .h(content_height)
            .flex_shrink(0.)
            .accessibility(Accessibility::new(AccessibilityRole::List).label("Source rows"))
            .children((0..ROW_COUNT).map(|i| {
                row(i)
                    .w(content_width)
                    .child(
                        div().px(55.).child(
                            text(format!("row {i:02}   let sample = values[{i}];"))
                                .monospace()
                                .size(13.)
                                .color(Color::rgb(206, 214, 226)),
                        ),
                    )
                    .child(div().flex_1())
                    .child(
                        div().w(416.).child(
                            text(format!("values[{i}].finish();  // right edge"))
                                .monospace()
                                .size(13.)
                                .color(Color::rgb(154, 169, 194)),
                        ),
                    )
                    .child(
                        div()
                            .w(104.)
                            .h(ROW_HEIGHT)
                            .items_center()
                            .justify_center()
                            .bg(accent.with_alpha(26))
                            .when(i.is_multiple_of(10), |marker| {
                                marker.child(text("END OF ROWS").size(12.).color(accent))
                            }),
                    )
            }));
        let mut column = 240.;
        while column < content_width {
            content = content.child(
                div()
                    .absolute()
                    .inset(Insets::new(Some(0.), None, None, Some(column)))
                    .w(1.)
                    .h(content_height)
                    .bg(Color::rgba(255, 255, 255, 12)),
            );
            column += 240.;
        }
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
                    | InputKey::ArrowLeft
                    | InputKey::ArrowRight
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
                        text("ScrollView")
                            .size(27.)
                            .bold()
                            .color(Color::rgb(228, 232, 240)),
                    )
                    .child(
                        text(
                            "Wheel · drag thumb · click track · arrows/Page/Home/End · Esc closes",
                        )
                        .size(13.)
                        .color(Color::rgb(132, 143, 160)),
                    ),
            )
            .child(
                scroll_view(&self.scroll)
                    .key("viewport")
                    .w(width)
                    .h(height)
                    .line_step(ROW_HEIGHT)
                    .allow_horizontal(true)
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
        .title("Meneau — ScrollView")
        .size(1100, 760);
    if smoke {
        let seen = frames.clone();
        let observed = frames.clone();

        desktop = desktop
            .on_frame_observed(move |frame| {
                if !frame.scene.is_empty() {
                    seen.set(seen.get() + 1);
                }
            })
            .on_update(move |app, update| {
                let count = observed.get();

                if count >= 1 {
                    update.handle.quit();
                } else {
                    update.deadline = Some(update.now + Duration::from_millis(32));
                    app.request_redraw();
                }
            });
    }
    desktop.run_view(move |_, app| mount(app))?;
    if smoke && frames.get() < 1 {
        return Err("smoke closed before presenting all frames".into());
    }
    println!("scroll view example closed");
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
        assert!(m.offset_x() > 0.);
        assert_eq!(m.offset_x(), m.max_scroll_x());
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
