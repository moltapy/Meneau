//! A headless badge drawn by a canvas and measured at frame commit.
use meneau::prelude::*;

#[derive(Default)]
struct Badge(Option<Rect>);
impl View for Badge {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let accent = ui.theme().accent;
        let dot = canvas(Size::new(12., 12.), move |info, p| {
            p.fill_rect(info.bounds, accent);
            p.stroke_rect(info.bounds, 1., Color::BLACK);
        });
        div()
            .size_full()
            .p(8.)
            .child(observe_bounds(
                "badge",
                dot,
                ui.action_with(|model, value: &BoundsSnapshot, _| model.0 = Some(value.bounds)),
            ))
            .into_node()
    }
}

fn main() {
    let mut app = AppContext::new();
    let model = app.new_entity(|_| Badge::default());
    let mut window = WindowContext::new(Size::new(48., 48.), 1.);
    let scene = window.render_root(
        &AnyView::from_view(model.clone()),
        &mut app,
        &mut meneau::runtime::MonospaceEstimateMeasurer,
    );
    println!(
        "Badge bounds {:?}, {} drawing commands",
        model.read(&app).and_then(|badge| badge.0),
        scene.commands().len()
    );
}
