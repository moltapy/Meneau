//! P2. Keyed message positions relative to a scrolling column.
use super::*;
use std::collections::HashMap;

struct Column {
    scroll: Entity<ScrollViewModel>,
    ids: Vec<u64>,
    top: f32,
    rows: HashMap<u64, f32>,
    order: Vec<u64>,
}
impl View for Column {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let mut list = div().flex_col().child(layout_anchor(
            "top",
            ui.action_with(|m, p: &AnchorPosition, _| {
                m.top = p.origin.y;
                m.order.push(0);
            }),
        ));
        for &id in &self.ids {
            list = list
                .child(layout_anchor(
                    id,
                    ui.action_with(move |m, p: &AnchorPosition, _| {
                        m.rows.insert(id, (p.origin.y - m.top).max(0.));
                        m.order.push(id);
                    }),
                ))
                .child(div().w(80.).h(30.).flex_shrink(0.));
        }
        scroll_view(&self.scroll)
            .w(100.)
            .h(60.)
            .child(list)
            .into_node()
    }
}

#[test]
fn stable_message_offsets_after_scroll_insert_delete_and_reorder() {
    let mut h = Harness::new(Size::new(100., 60.), 1., |app| Column {
        scroll: app.new_entity(ScrollViewModel::new),
        ids: vec![1, 2, 3],
        top: f32::NAN,
        rows: HashMap::new(),
        order: vec![],
    });
    let _ = h.frame();
    assert_eq!(h.read().order, [0, 1, 2, 3]);
    assert_eq!(h.read().rows[&3], 60.);
    assert_eq!(h.read().scroll.read(&h.app).unwrap().content_height(), 90.);
    let _ = h.frame();
    assert_eq!(h.read().order.len(), 4);
    let scroll = h.read().scroll.clone();
    scroll.update(&mut h.app, |s, cx| s.scroll_to(16., cx));
    let _ = h.frame();
    assert_eq!(h.read().top, -16.);
    assert_eq!(h.read().rows[&2], 30.);
    h.change(|m| {
        m.ids = vec![3, 4, 1];
        m.order.clear();
        m.rows.remove(&2);
    });
    let _ = h.frame();
    assert_eq!(h.read().order, [3, 4, 1]);
    assert_eq!(h.read().rows, HashMap::from([(1, 60.), (3, 0.), (4, 30.)]));
}
