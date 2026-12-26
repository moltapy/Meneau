use meneau::{
    core::identity::PaneId,
    view::{Axis, DockOp, PaneGraph, TabId},
};

fn main() {
    let mut graph = PaneGraph::single(PaneId(1), TabId(10));
    let split = DockOp::SplitPane(PaneId(1), Axis::Horizontal, PaneId(2), PaneId(3), TabId(11));
    let before = graph.apply(split).expect("fresh pane IDs");
    assert_eq!(graph.pane_for_tab(TabId(11)), Some(PaneId(3)));
    let saved = graph.clone();
    assert!(
        graph
            .apply(DockOp::MoveTab(PaneId(1), TabId(10), PaneId(99)))
            .is_err()
    );
    assert_eq!(graph, saved);
    graph = before;
    assert_eq!(graph.root, Some(PaneId(1)));
}

#[test]
fn atomic_docking() {
    main()
}
