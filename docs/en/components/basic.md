# Basic Controls

Start with the event you want to handle. Every control below is a reactive runtime widget exported from `meneau::prelude`. Bind state updates through `ui.action` transactions, entity models, or signals. Run each window example in its own `src/main.rs` using the [local dependency](../guide/getting-started.md).

The headless examples below build reactive nodes and models without opening a window, so you can assert model invariants directly before mounting a view.

> [!TIP]
> Store a durable choice such as a document ID in your model. Recompute hover and focus independently. Scrolling the pointer away should never clear the active document.

<!-- anchor: button -->
## button

To run a command once per activation, return the button itself as the view root. The label reads the counter at build time. Each click increments it and `tx.notify()` schedules the next read.

Features · defaults

<!-- example: component-button; profile: desktop -->
```rust
use meneau::prelude::*;

struct Queue { jobs: u32 }

impl View for Queue {
    fn view(&self, ui: &Ui<Self>) -> Node {
        button(format!("Queued: {}", self.jobs), ui.theme())
            .on_activate(ui.action(|model, tx| {
                model.jobs += 1;
                tx.notify();
            }))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| {
        app.new_entity(|_| Queue { jobs: 0 })
    })
}
```

Binding the same work to both click and activation risks duplicate dispatch. Keep one path and verify one increment per click.

Source · [div.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element/div.rs) · [transaction.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/transaction.rs)

<!-- anchor: checkbox -->
## checkbox

A checkbox represents one independent option. Pass its current Boolean, then invert the live model field during activation. Capturing the initial value in the handler would make repeated clicks unreliable.

Features · defaults

<!-- example: component-checkbox; profile: desktop -->
```rust
use meneau::prelude::*;

struct Options { wrap: bool }

impl View for Options {
    fn view(&self, ui: &Ui<Self>) -> Node {
        checkbox("Wrap lines", self.wrap, ui.theme())
            .on_activate(ui.action(|model, tx| {
                model.wrap = !model.wrap;
                tx.notify();
            }))
            .into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| {
        app.new_entity(|_| Options { wrap: false })
    })
}
```

Source · [div.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element/div.rs)

<!-- anchor: list-row -->
## list_row

Keep selection in the list owner so selecting one row can clear another. This view binds a stable document ID to each action. After sorting, comparing by index would highlight the wrong file.

Features · defaults

<!-- example: component-list-row; profile: desktop -->
```rust
use meneau::prelude::*;

struct Files { selected: u32 }

impl View for Files {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let mut rows = div().flex_col();
        for (id, name) in [(7, "main.rs"), (4, "lib.rs")] {
            rows = rows.child(list_row(name, self.selected == id, ui.theme())
                .on_activate(ui.action(move |files, tx| {
                    files.selected = id;
                    tx.notify();
                })));
        }
        rows.into_node()
    }
}

fn main() -> Result<(), meneau::window::WindowError> {
    Application::new().run_view(|_, app| app.new_entity(|_| Files { selected: 7 }))
}
```

Source · [div.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/element/div.rs)

<!-- anchor: radio -->
## radio · radio_group · RadioGroupModel

For mutually exclusive choices, keep one `Entity<RadioGroupModel>` and pass it to `radio_group`. Arrow keys, `Home`, and `End` move selection while skipping disabled `RadioOption` entries. Use standalone `radio` when you manage mutual exclusion in your own model.

Features · no default features

<!-- example: component-radio; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let choice = app.new_entity(|cx| RadioGroupModel::new(Some(0), cx).with_count(2));
    choice.update(&mut app, |model, cx| {
        model.select(1, cx);
    });
    let _group = radio_group(&choice)
        .label("Preview")
        .option(RadioOption::new("Off"))
        .option(RadioOption::new("On"))
        .into_node();
    let _single = radio("High contrast", true).into_node();
    assert_eq!(choice.read(&app).unwrap().selected(), Some(1));
}
```

Source · [radio.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/radio.rs)

<!-- anchor: switch -->
## switch · Switch

Use `switch` for a binary setting that takes effect immediately. The widget renders its themed pill track, thumb, and visible label together, exposing `AccessibilityRole::Switch`. Bind `on_toggle` for view actions or `on_change` for direct signal updates.

Features · no default features

<!-- example: component-switch; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let auto_save = app.signal(true);
    let checked = auto_save.get(&app).unwrap_or(false);
    let target = auto_save.clone();
    let _toggle = switch("Auto save", checked)
        .key("auto-save")
        .on_change(move |next, _, cx| {
            target.set(next, cx);
        })
        .into_node();
    assert_eq!(auto_save.get(&app), Some(true));
}
```

Source · [switch.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/switch.rs)

<!-- anchor: slider -->
## slider · SliderModel

Store the numeric range and optional step increment in `Entity<SliderModel>`, then pass it to `slider`. The widget handles pointer press-to-jump, captured dragging, keyboard stepping, and `AccessibilityRole::Slider` range semantics while exposing a reactive `value_signal()`.

Features · no default features

<!-- example: component-slider; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let zoom = app.new_entity(|cx| SliderModel::new(25.0, 0.0, 100.0, cx).with_step(5.0, cx));
    zoom.update(&mut app, |model, cx| {
        model.set_value(48.0, cx);
    });
    let _control = slider(&zoom)
        .label("Zoom")
        .w(px(200.0))
        .into_node();
    assert_eq!(zoom.read(&app).unwrap().value(), 50.0);
}
```

Source · [slider.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/slider.rs)

<!-- anchor: spin-box -->
## spin_box · SpinBoxModel

Use `spin_box` with `Entity<SpinBoxModel>` when bounded numeric stepping and formatted readouts must agree. `SpinBoxModel` clamps values to `min..=max`, snaps to `step`, formats decimal precision, and emits `SpinBoxEvent::Changed`.

Features · no default features

<!-- example: component-spin-box; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let mut app = AppContext::new();
    let copies = app.new_entity(|cx| {
        SpinBoxModel::new(9.0, 1.0, 10.0, cx).with_step(1.0, cx)
    });
    copies.update(&mut app, |model, cx| {
        model.increment(cx);
        model.increment(cx);
    });
    let _control = spin_box(&copies)
        .label("Copies")
        .w(px(140.0))
        .into_node();
    assert_eq!(copies.read(&app).unwrap().value(), 10.0);
    assert_eq!(copies.read(&app).unwrap().formatted(), "10");
}
```

Source · [spin_box.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/spin_box.rs)

<!-- anchor: progress -->
## progress · progress_indeterminate · Progress

Pass a completed fraction in `0.0..=1.0` to `progress` for a determinate bar with percentage semantics. For an unknown total, call `progress_indeterminate()` so assistive technologies report a busy `ProgressIndicator` without a misleading zero percent.

Features · no default features

<!-- example: component-progress; profile: minimal -->
```rust
use meneau::prelude::*;

fn main() {
    let _done = progress(0.75)
        .label("Indexing")
        .w(px(200.0))
        .into_node();
    let _pending = progress_indeterminate()
        .label("Syncing")
        .into_node();
}
```

Source · [progress.rs](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/src/runtime/widgets/progress.rs)

Next, add [text input](text.md) or [navigation](navigation.md).
