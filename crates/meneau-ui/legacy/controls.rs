use meneau_core::{AccessibilityRole, Color, Size};
use meneau_render::{CpuRenderer, Image};
use meneau_text::CosmicTextEngine;
use meneau_ui::runtime::*;

const BLACK: Color = Color::rgb(0, 0, 0);
const WHITE: Color = Color::rgb(255, 255, 255);
const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
    image.pixel(x, y).expect("pixel in bounds")
}

struct Controls<F>(F);
impl<F: Fn() -> Node + 'static> View for Controls<F> {
    fn view(&self, _: &Ui<Self>) -> Node {
        (self.0)()
    }
}

fn runtime_frame(
    app: &mut AppContext,
    window: &mut WindowContext,
    build: impl Fn() -> Node + 'static,
) -> Image {
    let view = AnyView::from_view(app.new_entity(|_| Controls(build)));
    let mut fonts = CosmicTextEngine::new();
    let scene = window.render_root(&view, app, &mut fonts);
    let size = window.viewport();
    CpuRenderer::new(size.width as u32, size.height as u32)
        .unwrap()
        .render(&scene, &mut fonts)
        .unwrap()
}

#[test]
fn switch_renders_a_track_and_moving_thumb() {
    let mut app = AppContext::new();
    let mut theme = meneau_theme::Theme::light();
    theme.border = BLACK;
    theme.accent = WHITE;
    theme.text = WHITE;
    theme.on_accent = BLACK;
    app.set_global(theme);

    let mut window = WindowContext::new(Size::new(40., 22.), 1.);
    let off = runtime_frame(&mut app, &mut window, || switch("", false).into_node());
    assert_eq!(pixel(&off, 11, 11), [255, 255, 255, 255], "off thumb");
    assert_eq!(pixel(&off, 30, 11), [0, 0, 0, 255], "off track");
    assert_eq!(pixel(&off, 0, 0), [0, 0, 0, 0], "rounded corner");

    let on = runtime_frame(&mut app, &mut window, || switch("", true).into_node());
    assert_eq!(pixel(&on, 10, 11), [255, 255, 255, 255], "on track");
    assert_eq!(pixel(&on, 29, 11), [0, 0, 0, 255], "on thumb");
    assert_eq!(pixel(&on, 0, 0), [0, 0, 0, 0], "rounded corner");
}

#[test]
fn radio_renders_an_outline_and_center_dot() {
    let mut app = AppContext::new();
    let mut theme = meneau_theme::Theme::light();
    theme.background = Color::TRANSPARENT;
    theme.border = WHITE;
    theme.accent = WHITE;
    app.set_global(theme);

    let mut window = WindowContext::new(Size::new(18., 18.), 1.);
    let checked = runtime_frame(&mut app, &mut window, || radio("", true).into_node());
    assert_eq!(pixel(&checked, 9, 9), [255, 255, 255, 255], "center dot");
    assert_eq!(pixel(&checked, 9, 1), [255, 255, 255, 255], "outline");
    assert_eq!(pixel(&checked, 0, 0), [0, 0, 0, 0], "corner");

    let unchecked = runtime_frame(&mut app, &mut window, || radio("", false).into_node());
    assert_eq!(pixel(&unchecked, 9, 9), [0, 0, 0, 0], "empty center");
    assert_eq!(pixel(&unchecked, 9, 1), [255, 255, 255, 255], "outline");
}

#[test]
fn progress_renders_a_proportional_fill() {
    let mut app = AppContext::new();
    let mut window = WindowContext::new(Size::new(100., 6.), 1.);
    let image = runtime_frame(&mut app, &mut window, || {
        progress(0.5)
            .w(100.0)
            .h(6.0)
            .track_color(BLACK)
            .fill_color(RED)
            .into_node()
    });
    assert_eq!(pixel(&image, 10, 3), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 40, 3), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 80, 3), [0, 0, 0, 255]);
}

#[test]
fn slider_renders_track_fill_and_thumb() {
    let mut app = AppContext::new();
    let mut theme = meneau_theme::Theme::light();
    theme.border = BLACK;
    theme.accent = RED;
    theme.on_accent = WHITE;
    app.set_global(theme);

    let model = app.new_entity(|cx| SliderModel::new(0.5, 0.0, 1.0, cx));
    let mut window = WindowContext::new(Size::new(200., 20.), 1.);
    let image = runtime_frame(&mut app, &mut window, move || {
        slider(&model).w(200.0).into_node()
    });
    assert_eq!(pixel(&image, 10, 10), [255, 0, 0, 255], "filled track");
    assert_eq!(pixel(&image, 100, 10), [255, 255, 255, 255], "thumb");
    assert_eq!(pixel(&image, 150, 10), [0, 0, 0, 255], "unfilled track");
    assert_eq!(pixel(&image, 0, 0), [0, 0, 0, 0], "above track");
}

#[test]
fn select_renders_an_anchored_popup_above_later_flow_content() {
    let mut app = AppContext::new();
    let mut theme = meneau_theme::Theme::light();
    theme.panel = WHITE;
    theme.selected = RED;
    app.set_global(theme);
    let mut window = WindowContext::new(Size::new(300., 200.), 1.);
    let model = app.new_entity(|cx| SelectModel::new(Some(0), cx));
    model.update(&mut app, |m, cx| m.open(&mut window, cx));
    let image = runtime_frame(&mut app, &mut window, move || {
        div()
            .size_full()
            .flex_col()
            .child(
                select(&model)
                    .w(160.)
                    .h(28.)
                    .options([SelectOption::label("Dark"), SelectOption::label("Light")]),
            )
            .child(div().w_full().h(100.).bg(BLUE))
            .into_node()
    });
    assert_eq!(pixel(&image, 260, 50), [0, 0, 255, 255], "later sibling");
    assert_eq!(pixel(&image, 80, 54), [255, 0, 0, 255], "selected row");
    assert_eq!(pixel(&image, 11, 54), [255, 255, 255, 255], "panel padding");
    assert_eq!(pixel(&image, 80, 84), [255, 255, 255, 255], "other option");
    assert_eq!(pixel(&image, 80, 180), [0; 4], "below popup");
}

#[test]
fn menu_bar_renders_an_open_title_and_popup_above_later_flow_content() {
    let mut app = AppContext::new();
    let mut theme = meneau_theme::Theme::light();
    theme.header = BLACK;
    theme.border = BLACK;
    theme.selected = RED;
    theme.panel = WHITE;
    theme.on_selected = WHITE;
    theme.text = BLACK;
    app.set_global(theme);

    let model = app.new_entity(|cx| {
        MenuBarModel::new(
            vec![MenuBarItem::new(
                "file",
                "File",
                vec![MenuItemSpec::item("Open"), MenuItemSpec::item("Close")],
            )],
            cx,
        )
    });
    model.update(&mut app, |m, cx| {
        m.open(0, cx);
    });

    let mut window = WindowContext::new(Size::new(300., 200.), 1.);
    let image = runtime_frame(&mut app, &mut window, move || {
        div()
            .size_full()
            .flex_col()
            .child(menu_bar(&model))
            .child(div().w_full().h(100.).bg(BLUE))
            .into_node()
    });

    let a11y = window.accessibility().expect("a11y tree");
    let trigger = a11y
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::MenuItem && n.label.as_deref() == Some("File"))
        .expect("File trigger");
    let menu = a11y
        .root
        .iter()
        .find(|n| n.role == AccessibilityRole::Menu)
        .expect("open menu popup");
    let open_item = menu
        .iter()
        .find(|n| n.role == AccessibilityRole::MenuItem && n.label.as_deref() == Some("Open"))
        .expect("Open item");
    let close_item = menu
        .iter()
        .find(|n| n.role == AccessibilityRole::MenuItem && n.label.as_deref() == Some("Close"))
        .expect("Close item");

    assert_eq!(
        pixel(
            &image,
            (trigger.rect.x + 3.0) as u32,
            (trigger.rect.y + trigger.rect.height * 0.5) as u32,
        ),
        [255, 0, 0, 255],
        "open title"
    );
    assert_eq!(pixel(&image, 260, 15), [0, 0, 0, 255], "bar remainder");
    assert_eq!(
        pixel(
            &image,
            (menu.rect.x + 3.0) as u32,
            (menu.rect.y + 10.0) as u32
        ),
        [255, 255, 255, 255],
        "menu padding"
    );
    assert_eq!(
        pixel(
            &image,
            (open_item.rect.x + 4.0) as u32,
            (open_item.rect.y + open_item.rect.height * 0.5) as u32,
        ),
        [255, 0, 0, 255],
        "first highlighted command"
    );
    assert_eq!(
        pixel(
            &image,
            (close_item.rect.x + 4.0) as u32,
            (close_item.rect.y + close_item.rect.height * 0.5) as u32,
        ),
        [255, 255, 255, 255],
        "second command"
    );
    assert_eq!(pixel(&image, 260, 60), [0, 0, 255, 255], "later sibling");
}

#[test]
fn data_grid_renders_a_header_row_and_selected_row_backgrounds() {
    let mut app = AppContext::new();
    let mut theme = meneau_theme::Theme::light();
    theme.header = RED;
    theme.background = BLACK;
    theme.panel = BLACK;
    theme.selected = WHITE;
    theme.border = BLACK;
    app.set_global(theme);

    let model = app.new_entity(|cx| {
        DataGridModel::new(
            vec![
                DataGridColumn::new("Name").width(60.0),
                DataGridColumn::new("Size").width(80.0),
            ],
            vec![
                DataGridRow::new("r1", vec!["a".into(), "1".into()]),
                DataGridRow::new("r2", vec!["b".into(), "2".into()]),
            ],
            cx,
        )
    });
    model.update(&mut app, |m, cx| {
        m.select(1, cx);
    });

    let mut window = WindowContext::new(Size::new(300., 200.), 1.);
    let image = runtime_frame(&mut app, &mut window, move || {
        div()
            .size_full()
            .flex_col()
            .child(data_grid(&model).w_full().row_height(30.0))
            .child(div().w_full().h(100.).bg(BLUE))
            .into_node()
    });

    assert_eq!(pixel(&image, 200, 15), [255, 0, 0, 255], "header");
    assert_eq!(pixel(&image, 200, 45), [0, 0, 0, 255], "unselected row");
    assert_eq!(pixel(&image, 200, 75), [255, 255, 255, 255], "selected row");
    assert_eq!(pixel(&image, 10, 120), [0, 0, 255, 255], "later sibling");
}

#[test]
fn splitter_renders_fixed_panes_and_handles() {
    let mut app = AppContext::new();
    let mut theme = meneau_theme::Theme::light();
    theme.border = Color::rgb(0, 255, 0);
    app.set_global(theme);
    let mut window = WindowContext::new(Size::new(300., 60.), 1.);
    let left = app.new_entity(|cx| SplitterModel::new(0.27, cx));
    let right = app.new_entity(|cx| SplitterModel::new(151. / 210., cx));
    let image = runtime_frame(&mut app, &mut window, move || {
        splitter(
            &left,
            div().size_full().bg(RED),
            splitter(
                &right,
                div().size_full().bg(WHITE),
                div().size_full().bg(BLUE),
            )
            .min_sizes(40., 20.)
            .size_full(),
        )
        .size_full()
        .into_node()
    });
    assert_eq!(pixel(&image, 10, 15), [255, 0, 0, 255], "leading pane");
    assert_eq!(pixel(&image, 150, 15), [255, 255, 255, 255], "middle pane");
    assert_eq!(pixel(&image, 260, 15), [0, 0, 255, 255], "trailing pane");
    assert_eq!(pixel(&image, 82, 15), [0, 255, 0, 255], "leading handle");
    assert_eq!(pixel(&image, 238, 15), [0, 255, 0, 255], "trailing handle");
}

#[test]
fn text_area_frame_paints_every_shaped_line() {
    let mut app = AppContext::new();
    let mut theme = meneau_theme::Theme::light();
    theme.text = BLACK;
    app.set_global(theme);
    let mut window = WindowContext::new(Size::new(200., 80.), 1.);
    let model = app.new_entity(|cx| TextAreaModel::new("first line\nsecond line", cx));
    let image = runtime_frame(&mut app, &mut window, move || {
        text_area(&model)
            .font_size(14.)
            .line_numbers(false)
            .highlight_active_line(false)
            .border_color(WHITE)
            .bg(WHITE)
            .w_full()
            .h_full()
            .into_node()
    });
    for range in [9..23, 29..43] {
        assert!(
            range.into_iter().any(|y| (12..100).any(|x| {
                let [r, g, b, a] = pixel(&image, x, y);
                a != 0 && r < 128 && g < 128 && b < 128
            })),
            "line has dark glyphs"
        );
    }
}
