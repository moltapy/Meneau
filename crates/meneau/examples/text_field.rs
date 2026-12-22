//! Click, drag, paste, undo or use an IME. Enter submits the current value.
mod support;
use meneau::prelude::*;

struct Form {
    field: Entity<TextFieldModel>,
    submitted: String,
}
impl View for Form {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let theme = ui.theme();
        let submit = ui.action_with(|form, value: &String, tx| {
            form.submitted.clone_from(value);
            tx.notify();
        });
        div()
            .size_full()
            .flex_col()
            .p(32.)
            .gap(16.)
            .bg(theme.background)
            .child(text("Text input").bold().size(22.).color(theme.text))
            .child(
                text_field(&self.field)
                    .key("input")
                    .w_full()
                    .h(44.)
                    .placeholder("Type here, then press Enter")
                    .on_submit(move |value, w, cx| {
                        let _ = submit.dispatch(&value.to_string(), w, cx);
                    }),
            )
            .child(text(format!("Submitted  {}", self.submitted)).color(theme.muted))
            .on_key_down_capture(ui.action_with(|_, ev: &KeyDownEvent, tx| {
                if ev.key == InputKey::Escape
                    && let Some(app) = tx.global::<AppHandle>()
                {
                    app.quit();
                }
            }))
            .into_node()
    }
}
fn main() -> Result<(), meneau::window::WindowError> {
    support::desktop("Meneau — Text field", 720, 240).run_view(|window, app| {
        let field = app.new_entity(|cx| TextFieldModel::new("", cx));
        if let Some(f) = field.read(app) {
            window.focus(f.focus_id());
        }
        app.new_entity(|_| Form {
            field,
            submitted: String::new(),
        })
    })
}
