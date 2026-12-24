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
            ui.text(&summary).semibold().build(),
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
