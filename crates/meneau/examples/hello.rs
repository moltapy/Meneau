use meneau::prelude::*;

struct Hello;

impl View for Hello {
    fn view(&self, _: &Ui<Self>) -> Node {
        div()
            .size_full()
            .flex_col()
            .items_center()
            .justify_center()
            .p(24.0)
            .child(text("Hello, Meneau!"))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new()
        .title("Meneau")
        .size(480, 240)
        .run_view(|_, app| app.new_entity(|_| Hello))
}
