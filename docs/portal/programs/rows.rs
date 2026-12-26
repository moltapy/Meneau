use meneau::{desktop::SingleWindow, prelude::*, widgets::VirtualListSource};

#[derive(Default)]
struct Files {
    first: usize,
    selected: Option<u64>,
}
#[derive(Clone)]
enum Action {
    Pick(u64),
    Page(usize),
}
struct Browser;
const PAGE: usize = 6;

impl VirtualListSource<Action> for Files {
    fn row_count(&self) -> usize {
        1_000_000
    }
    fn item_key(&self, i: usize) -> u64 {
        100 + i as u64
    }
    fn summary(&self, i: usize) -> Option<String> {
        (i < self.row_count()).then(|| format!("File {:06}", i + 1))
    }
    fn project_item(&self, i: usize, ui: &mut ViewBuilder<'_, Action>) -> Node {
        let id = self.item_key(i);
        ui.list_item(
            &self.summary(i).unwrap_or_default(),
            self.selected == Some(id),
        )
        .on_click(Action::Pick(id))
    }
}

impl AppProjection for Browser {
    type State = Files;
    type Action = Action;
    fn view(&self, files: &Files, ui: &mut ViewBuilder<'_, Action>) -> Node {
        let first = files.first;
        let list = ui.virtual_list(files, first, PAGE, 0);
        let pager = ui
            .row([
                ui.button("Previous")
                    .disabled(first == 0)
                    .on_click(Action::Page(first.saturating_sub(PAGE))),
                ui.button("Next")
                    .disabled(first + PAGE >= files.row_count())
                    .on_click(Action::Page(first + PAGE)),
            ])
            .gap(12)
            .build();
        ui.column([list, pager])
            .full_width()
            .padding(20)
            .gap(16)
            .build()
    }
    fn apply(&mut self, files: &mut Files, action: Action, _: &mut CommandQueue<Action>) {
        match action {
            Action::Pick(id) => files.selected = Some(id),
            Action::Page(first) if first < files.row_count() => files.first = first,
            Action::Page(_) => {}
        }
    }
}

fn main() -> Result<(), String> {
    SingleWindow::new("Files", (380, 380), Browser, Files::default()).run()
}
