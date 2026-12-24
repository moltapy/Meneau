use kernel::{DataVersion, Kernel, PaneId, Point, RegionId, Size, WindowKey};
use meneau_view::*;
#[test]
fn dock_undo_and_collapse() {
    let (a, b, split) = (PaneId(1), PaneId(2), PaneId(3));
    let mut g = PaneGraph::single(a, TabId(10));
    let before = g
        .apply(DockOp::SplitPane(a, Axis::Horizontal, split, b, TabId(20)))
        .unwrap();
    let bytes = serde_json::to_vec(&g).unwrap();
    assert_eq!(serde_json::from_slice::<PaneGraph>(&bytes).unwrap(), g);
    let original = g.clone();
    for bad in [
        DockOp::ActivateTab(a, TabId(55)),
        DockOp::ResizeSplit(split, vec![f32::NAN, 0.]),
        DockOp::MoveTab(a, TabId(10), PaneId(99)),
    ] {
        assert!(g.apply(bad).is_err());
        assert_eq!(original, g);
    }
    g.apply(DockOp::CloseTab(b, TabId(20))).unwrap();
    assert_eq!(g, before);
}
struct Counter;
impl AppProjection for Counter {
    type State = u64;
    type Action = u64;
    fn view(&self, state: &u64, ui: &mut ViewBuilder<'_, u64>) -> Node {
        ui.keyed_button(1, &state.to_string(), 3)
    }
    fn apply(&mut self, state: &mut u64, action: u64, commands: &mut CommandQueue<u64>) {
        *state += action;
        commands.push_back(Command::Clipboard(state.to_string()));
    }
}
#[test]
fn explicit_action_and_projection() {
    assert_eq!(std::mem::size_of::<Node>(), 4);
    let mut k =
        Kernel::with_text_measure(WindowKey(1), Size::new(200., 50.), |_| Size::new(24., 20.));
    let mut r = Region::new(RegionId(9), None);
    let mut app = Counter;
    let mut value = 7;
    let root = r.refresh(&mut k, &app, &value).unwrap();
    let f = k.prepare_frame().unwrap();
    k.acknowledge_frame(f.token);
    let pt = Point::new(1., 1.);
    assert_eq!(k.press(pt), Some(root));
    let event = k.release(pt).unwrap();
    let mut queue = CommandQueue::new();
    assert!(r.dispatch(&k, &event, &mut app, &mut value, &mut queue));
    assert_eq!(value, 10);
    assert!(matches!(queue.pop_front(),Some(Command::Clipboard(s)) if s=="10"));
    r.refresh(&mut k, &app, &value).unwrap();
    assert_eq!(k.props(root).unwrap().text.as_ref(), "10");
    r.project(&mut k, Some(DataVersion(2)), |ui| app.view(&value, ui))
        .unwrap();
    r.project(&mut k, Some(DataVersion(2)), |_| unreachable!())
        .unwrap();
    let f = k.prepare_frame().unwrap();
    assert!(!f.trace.diagnostics.regions.last().unwrap().projected);
}

#[test]
fn dialog_reply_is_single_use_and_mount_bound() {
    use kernel::core::{
        DesktopDialogRequest, DesktopDialogResponse, DialogOutcome, DialogRequestId,
        FileDialogRequest,
    };
    let mut k = Kernel::new(WindowKey(1), Size::new(40., 40.));
    let mut r = Region::new(RegionId(1), None);
    let id = r.refresh(&mut k, &Counter, &0).unwrap();
    let mount = k.node(id).unwrap().mount;
    let mut dialogs = Dialogs::default();
    let cmd = |n| {
        Command::Dialog(
            WindowKey(1),
            mount,
            DialogRequestId::from_raw(n),
            DesktopDialogRequest::PickFile(FileDialogRequest::new()),
            Box::new(|_| 7u64),
        )
    };
    let cancel = || DesktopDialogResponse::Path(Ok(DialogOutcome::Cancelled));
    let (_, first, _) = dialogs.start(&k, cmd(1)).ok().unwrap();
    assert!(dialogs.start(&k, cmd(1)).is_err());
    assert_eq!(dialogs.complete(&mut k, mount, first, cancel()), Some(7));
    assert_eq!(dialogs.complete(&mut k, mount, first, cancel()), None);
    let (_, second, _) = dialogs.start(&k, cmd(2)).ok().unwrap();
    r.project(&mut k, None, |ui| ui.label("new")).unwrap();
    assert_eq!(dialogs.complete(&mut k, mount, second, cancel()), None);
    assert_eq!(
        k.prepare_frame().unwrap().trace.diagnostics.rejected,
        [mount]
    );
}

#[test]
fn deferred_actions_are_bound_to_the_installed_projection() {
    let mut k = Kernel::new(WindowKey(1), Size::new(200., 50.));
    let mut r = Region::new(RegionId(9), None);
    let list = |ui: &mut ViewBuilder<'_, u64>, rows: [(u64, u64); 2]| {
        let buttons = rows.map(|(key, value)| ui.keyed_button(key, "row", value));
        ui.stack(false, buttons)
    };
    let root = r
        .project(&mut k, Some(DataVersion(1)), |ui| {
            list(ui, [(1, 1), (2, 2)])
        })
        .unwrap();
    let id = k.node(root).unwrap().children[0];
    k.set_focus(Some(id));
    let enter = |k: &mut Kernel| k.key(&kernel::core::InputKey::Enter, false).unwrap();
    let old = enter(&mut k);
    r.project(&mut k, Some(DataVersion(2)), |ui| {
        list(ui, [(2, 2), (1, 1)])
    })
    .unwrap();
    assert_eq!(k.focus(), Some(id));
    assert_eq!(k.node(id).unwrap().mount, old.mount);
    let mut value = 0;
    let mut q = CommandQueue::new();
    assert!(!r.dispatch(&k, &old, &mut Counter, &mut value, &mut q));
    let moved = enter(&mut k);
    r.invalidate();
    r.project(&mut k, Some(DataVersion(2)), |ui| {
        list(ui, [(2, 2), (1, 9)])
    })
    .unwrap();
    assert!(!r.dispatch(&k, &moved, &mut Counter, &mut value, &mut q));
    assert!(q.is_empty());
    let fresh = enter(&mut k);
    r.project(&mut k, Some(DataVersion(2)), |_| unreachable!())
        .unwrap();
    assert_eq!(
        r.project(&mut k, None, |ui| list(ui, [(1, 4), (1, 5)])),
        Err(ProjectionError::DuplicateKey)
    );
    assert!(r.dispatch(&k, &fresh, &mut Counter, &mut value, &mut q));
    assert_eq!(value, 9);
}

#[test]
fn deadlines_survive_refresh_but_never_pause_or_remount() {
    use std::{cell::Cell, time::Duration};
    #[derive(Default)]
    struct Clock(Cell<u64>);
    impl kernel::KernelClock for Clock {
        fn elapsed(&self) -> Duration {
            Duration::from_millis(self.0.get())
        }
    }
    let clock = Clock::default();
    let mut k = Kernel::new(WindowKey(1), Size::new(200., 30.));
    let mut region = Region::new(RegionId(3), None);
    let root = region.refresh(&mut k, &Counter, &0).unwrap();
    let m = k.node(root).unwrap().mount;
    let ms = Duration::from_millis;
    let sub = |a| [(m, Subscription::every(7, ms(250), a))];
    let mut t = Timers::default();
    t.sync(&clock, &k, sub(1));
    clock.0.set(230);
    t.sync(&clock, &k, sub(2));
    assert_eq!(t.next_deadline(), Some(ms(250)));
    let mut got = vec![];
    clock.0.set(1500);
    t.poll(&clock, &mut k, |_, v| got.push(*v));
    assert_eq!(got, [2]);
    t.after(&clock, m, ms(10), 3);
    t.sync(
        &clock,
        &k,
        [(m, Subscription::every(7, ms(250), 4).when(false))],
    );
    clock.0.set(2000);
    t.poll(&clock, &mut k, |_, v| got.push(*v));
    assert_eq!(got, [2, 3]);
    assert_eq!(t.next_deadline(), None);
    t.sync(&clock, &k, sub(5));
    t.after(&clock, m, ms(10), 6);
    region
        .project(&mut k, None, |ui| ui.keyed_button(99, "new", 0))
        .unwrap();
    assert!(!k.is_mount_alive(m));
    clock.0.set(3000);
    t.poll(&clock, &mut k, |_, v| got.push(*v));
    assert_eq!(got, [2, 3]);
    assert_eq!(t.next_deadline(), None);
}
