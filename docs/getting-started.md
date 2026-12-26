# Getting started with Meneau 0.4.0

Use Rust 1.92 or later with the platform linker. Run `cargo new counter` and add the following dependency to Cargo.toml.

```toml
[dependencies]
meneau = "0.4.0"
```

## Counter

Replace src/main.rs and run `cargo run`. Click Add twice and then Reset.

```rust
use meneau::{desktop::SingleWindow, prelude::*};

struct Counter;
#[derive(Clone)]
enum Action {
    Add,
    Reset,
}

impl AppProjection for Counter {
    type State = u32;
    type Action = Action;

    fn view(&self, count: &u32, ui: &mut ViewBuilder<'_, Action>) -> Node {
        ui.row([
            ui.button("Add")
                .icon(Icon::Add)
                .primary()
                .on_click(Action::Add),
            ui.text(*count).font_size(22).build(),
            ui.button("Reset")
                .disabled(*count == 0)
                .on_click(Action::Reset),
        ])
        .gap(16)
        .padding(24)
        .align_center()
        .build()
    }

    fn apply(&mut self, count: &mut u32, action: Action, _: &mut CommandQueue<Action>) {
        *count = match action {
            Action::Add => count.saturating_add(1),
            Action::Reset => 0,
        };
    }
}

fn main() -> Result<(), String> {
    SingleWindow::new("Counter", (360, 112), Counter, 0).run()
}
```

## Edit a document

This headless example uses a text buffer and a saved revision. Try undo after a line edit.

```rust
use meneau::editor::{DocumentId, LineEdit, TextBuffer};

fn main() {
    let mut text = TextBuffer::new(DocumentId(7), "one\r\ntwo".to_owned());
    text.mark_saved();
    text.select_all();
    assert!(text.edit_lines(LineEdit::ToggleComment("//")));
    assert!(text.is_modified());
    assert!(text.text().contains("\r\n"));
    assert!(text.undo());
    assert!(!text.is_modified());
    text.select_all();
    text.set_preedit("中文");
    assert_eq!(text.displayed(), "中文");
    assert_eq!(text.text(), "one\r\ntwo");
    text.set_preedit("");
    assert!(text.insert("中文"));
    println!("{}", text.text());
}

#[test]
fn composition_and_history() {
    main()
}
```

## Keep task identities stable

Choose a task, change its position, then toggle it. The task ID follows the task through the reorder.

```rust
use meneau::{desktop::SingleWindow, prelude::*};

struct Checklist;
struct Task {
    id: u64,
    title: &'static str,
    done: bool,
}
#[derive(Clone)]
enum Action {
    Toggle(u64),
    Reset,
}

fn tasks() -> Vec<Task> {
    [
        "Design the layout",
        "Connect actions",
        "Test keyboard input",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, title)| Task {
        id: i as u64,
        title,
        done: i == 0,
    })
    .collect()
}

impl AppProjection for Checklist {
    type State = Vec<Task>;
    type Action = Action;

    fn view(&self, tasks: &Vec<Task>, ui: &mut ViewBuilder<'_, Action>) -> Node {
        let done = tasks.iter().filter(|t| t.done).count();
        let rows = tasks.iter().map(|task| {
            ui.checkbox(task.title, task.done)
                .key(task.id)
                .on_click(Action::Toggle(task.id))
        });
        let summary = format!("{done} / {} complete", tasks.len());
        let progress = done as f32 / tasks.len().max(1) as f32;
        ui.column([
            ui.text(summary).semibold().build(),
            ui.progress(progress).name("Completion").build(),
            ui.column(rows).build(),
            ui.button("Reset").ghost().on_click(Action::Reset),
        ])
        .gap(12)
        .padding(24)
        .full_width()
        .build()
    }

    fn apply(&mut self, items: &mut Vec<Task>, action: Action, _: &mut CommandQueue<Action>) {
        match action {
            Action::Toggle(id) => {
                if let Some(t) = items.iter_mut().find(|t| t.id == id) {
                    t.done = !t.done;
                }
            }
            Action::Reset => *items = tasks(),
        }
    }
}

fn main() -> Result<(), String> {
    SingleWindow::new("Checklist", (420, 320), Checklist, tasks()).run()
}

#[test]
fn identity_survives_reordering() {
    let mut items = tasks();
    items.reverse();
    Checklist.apply(&mut items, Action::Toggle(0), &mut CommandQueue::new());
    assert!(items.iter().all(|t| !t.done));
}
```

## Render on the CPU

From the v0.4.0 workspace run `cargo run --locked -p meneau-render --no-default-features --features software --example render_cpu`.

```rust
use meneau_core::{Color, Rect, Scene, SceneCommand};
use meneau_render::CpuRenderer;
use meneau_text::CosmicTextEngine;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut scene = Scene::new();
    for (x, width, color) in [
        (0., 64., Color::rgb(20, 22, 27)),
        (16., 32., Color::rgb(48, 108, 220)),
    ] {
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(x, 0., width, 32.),
            color,
            radius: [0.; 2],
        });
    }
    let mut cpu = CpuRenderer::new(64, 32)?;
    let image = cpu.render(&scene, &mut CosmicTextEngine::new())?;
    assert_eq!(image.pixel(32, 16), Some([48, 108, 220, 255]));
    assert_eq!(image.pixel(8, 16), Some([20, 22, 27, 255]));
    Ok(())
}
```

[Developer guide](https://moltapy.github.io/Meneau/en-intro.html) · [中文教程](https://moltapy.github.io/Meneau/intro.html) · [Migration](implementation/0.4.0-migration.en.md)
