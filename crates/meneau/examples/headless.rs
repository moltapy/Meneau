use meneau::prelude::*;
use meneau::runtime::MonospaceEstimateMeasurer;

struct LayoutDemo;

impl View for LayoutDemo {
    fn view(&self, _: &Ui<Self>) -> Node {
        div()
            .size_full()
            .flex_col()
            .padding(Edges::symmetric(24.0, 16.0))
            .gap(12.0)
            .child(
                div()
                    .h(56.0)
                    .px(16.0)
                    .items_center()
                    .bg(Color::rgb(28, 30, 34))
                    .rounded(12.0)
                    .child(text("Meneau Headless").size(16.0).color(Color::WHITE)),
            )
            .child(
                div()
                    .flex_row()
                    .gap(12.0)
                    .child(
                        div()
                            .w(160.0)
                            .h(40.0)
                            .px(12.0)
                            .items_center()
                            .bg(Color::rgb(52, 56, 64))
                            .rounded(8.0)
                            .child(text("Sidebar").size(13.0).color(Color::WHITE)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(40.0)
                            .px(12.0)
                            .items_center()
                            .bg(Color::rgb(40, 44, 50))
                            .rounded(8.0)
                            .child(text("Main Content").size(13.0).color(Color::WHITE)),
                    ),
            )
            .into_node()
    }
}

fn main() {
    let mut app = AppContext::new();
    let root = AnyView::from_view(app.new_entity(|_| LayoutDemo));
    let mut window = WindowContext::new(Size::new(720.0, 420.0), 1.0);
    let scene = window.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer);

    println!("viewport: {:?}", window.viewport());
    println!("scene commands: {}", scene.len());
    for command in scene.commands() {
        println!("{command:?}");
    }
    if let Some(a11y) = window.accessibility() {
        println!("a11y root: {:?}", a11y.root.rect);
    }
}
