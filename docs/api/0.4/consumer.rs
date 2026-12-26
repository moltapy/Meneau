//! External caller with no direct dependencies on implementation crates.
use meneau::{
    core::InputKey, desktop::SingleWindow, prelude::*, test::Session, theme::Theme,
    view::Subscription,
};
use std::{path::Path, time::Duration};

struct Inbox;
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Open,
    Tick,
}

impl AppProjection for Inbox {
    type State = u32;
    type Action = Action;

    fn view(&self, count: &u32, ui: &mut ViewBuilder<'_, Action>) -> Node {
        let title = String::from("Inbox");
        let t = ui.theme();
        let mut button = String::from("Open");
        let label: &str = title.as_ref();
        // All four builders expose the same consuming layout methods.
        macro_rules! layout {
            ($b:expr) => {
                $b.key(1)
                    .at(Rect::new(0., 0., 1., 1.))
                    .width(4)
                    .height(8)
                    .grow()
                    .full_width()
                    .full_height()
            };
        }
        let _ = layout!(ui.button("A")).background(t.accent).fill(t.panel);
        let _ = layout!(ui.text("B"));
        let _ = layout!(ui.slider(0.5));
        let _ = layout!(ui.column([])).background(t.panel);

        ui.column([
            ui.text(&title).title().build(),
            ui.text(label).span(" / ", t.muted).accent(*count).build(),
            ui.text(title.as_str()).caption().secondary().build(),
            ui.button(&mut button)
                .icon(Icon::Play)
                .primary()
                .height(40)
                .padding_x(20)
                .rounded_full()
                .on_click(Action::Open),
            ui.button(rich!("Read ", bold(count)))
                .disabled(true)
                .build(),
        ])
        .card()
        .width(222)
        .build()
    }

    fn apply(&mut self, n: &mut u32, action: Action, q: &mut CommandQueue<Action>) {
        if action == Action::Open {
            q.copy_text(format!("Opened {n}"));
            *n = 0;
        }
    }
}

fn main() {
    let out = std::env::args_os().nth(1).unwrap();
    let _app = SingleWindow::new("Inbox", (240, 220), Inbox, 7).subscriptions(|n| {
        vec![Subscription::every(1, Duration::from_secs(1), Action::Tick).when(*n > 0)]
    });
    for (name, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        let mut s = Session::new(WindowKey(1), 240, 220);
        let mut r = Region::new(RegionId(1), None);
        r.set_theme(theme);
        let mut n = 7;
        let mut q = CommandQueue::new();
        let mut app = Inbox;
        r.refresh(&mut s.kernel, &app, &n).unwrap();
        let before = s.snapshot().unwrap();
        assert!(before.semantics.contains("Inbox"));
        before
            .save_png(Path::new(&out).join(format!("{name}.png")))
            .unwrap();
        std::fs::write(
            Path::new(&out).join(format!("{name}.rgba")),
            before.image.pixels(),
        )
        .unwrap();
        s.kernel.key(&InputKey::Tab, false);
        let d = s.kernel.key(&InputKey::Enter, false).unwrap();
        assert!(r.dispatch(&s.kernel, &d, &mut app, &mut n, &mut q));
        assert_eq!(n, 0);
        assert!(matches!(q.pop_front(), Some(Command::Clipboard(v)) if v == "Opened 7"));
        assert!(q.is_empty());
        r.invalidate();
        r.refresh(&mut s.kernel, &app, &n).unwrap();
        let after = s.snapshot().unwrap();
        assert!(after.semantics.contains("focus=true"));
        assert!(before.image.pixels() != after.image.pixels());
        assert!(r.take_action(&s.kernel, &d).is_none());
    }
}
