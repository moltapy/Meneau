//! B05/B08. Anchors occupy no space and share the ordered geometry commit.
use meneau_core::{Color, Point, Scene, Size};
use meneau_ui::runtime::*;

struct Column {
    ids: Vec<u64>,
    anchors: bool,
    top: Option<f32>,
    rows: Vec<(u64, f32)>,
    snapshots: Vec<BoundsSnapshot>,
}
impl View for Column {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let mut column = div().size_full().gap(4.).child(div().h(10.));
        if self.anchors {
            column = column.child(layout_anchor(
                "top",
                ui.action_with(|m, p: &AnchorPosition, _| {
                    assert_eq!(p.origin, Point::new(0., 14.));
                    m.top = Some(p.origin.y);
                }),
            ));
        }
        for &id in &self.ids {
            if self.anchors {
                column = column.child(layout_anchor(
                    id,
                    ui.action_with(move |m, p: &AnchorPosition, _| {
                        let top = m.top.expect("top must be committed before rows");
                        m.rows.push((id, (p.origin.y - top).max(0.)));
                    }),
                ));
            }
            column = column.child(div().h(20.).bg(Color::WHITE));
        }
        observe_bounds(
            "column",
            column,
            ui.action_with(|m, s: &BoundsSnapshot, _| m.snapshots.push(s.clone())),
        )
    }
}
fn frame(w: &mut WindowContext, cx: &mut AppContext, model: &Entity<Column>) -> Scene {
    w.render_root(
        &AnyView::from_view(model.clone()),
        cx,
        &mut MonospaceEstimateMeasurer,
    )
}

#[test]
fn anchors_leave_flex_layout_unchanged_even_with_gaps_and_follow_stable_keys() {
    let mut cx = AppContext::new();
    let mut w = WindowContext::new(Size::new(120., 140.), 1.);
    let model = cx.new_entity(|_| Column {
        ids: vec![1, 2, 3],
        anchors: false,
        top: None,
        rows: vec![],
        snapshots: vec![],
    });
    let without = frame(&mut w, &mut cx, &model);
    model.update(&mut cx, |m, _| m.anchors = true);
    let with = frame(&mut w, &mut cx, &model);
    assert_eq!(without.commands(), with.commands());
    let snapshot = &model.read(&cx).unwrap().snapshots[1];
    for idx in [1, 2, 4, 6] {
        let anchor = snapshot.children[idx];
        assert_eq!((anchor.width, anchor.height), (0., 0.));
    }
    assert_eq!(w.focus_next(), None);
    let _ = frame(&mut w, &mut cx, &model);
    assert_eq!(model.read(&cx).unwrap().rows, [(1, 0.), (2, 24.), (3, 48.)]);
    model.update(&mut cx, |m, _| {
        m.ids.swap(0, 2);
        m.rows.clear()
    });
    let _ = frame(&mut w, &mut cx, &model);
    assert_eq!(model.read(&cx).unwrap().rows, [(3, 0.), (1, 48.)]);
    model.update(&mut cx, |m, _| {
        m.ids.pop();
        m.rows.clear()
    });
    let _ = frame(&mut w, &mut cx, &model);
    assert!(model.read(&cx).unwrap().rows.is_empty());
    model.update(&mut cx, |m, _| m.ids.push(1));
    let _ = frame(&mut w, &mut cx, &model);
    assert_eq!(model.read(&cx).unwrap().rows, [(1, 48.)]);
}
