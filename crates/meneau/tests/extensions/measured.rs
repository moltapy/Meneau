//! P3. Observe an overlay without changing its layout or recursively laying it out.
use super::*;
struct List {
    first: f32,
    follow_bottom: bool,
    offset: f32,
    reveal: u64,
    measured: bool,
    changes: Vec<BoundsSnapshot>,
}
impl View for List {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let card = div()
            .flex_col()
            .w(80.)
            .h(40.)
            .clip()
            .child(div().h(self.first).flex_shrink(0.).bg(Color::WHITE))
            .child(div().h(30.).flex_shrink(0.).bg(Color::BLACK));
        let child = if self.measured {
            observe_bounds(
                self.reveal,
                card,
                ui.action_with(|m, s: &BoundsSnapshot, _| {
                    if m.follow_bottom {
                        m.offset =
                            (s.children.last().unwrap().bottom() - s.bounds.bottom()).max(0.);
                    }
                    m.changes.push(s.clone());
                }),
            )
        } else {
            card.into_node()
        };
        div().size_full().p(4.).child(child).into_node()
    }
}

#[test]
fn transparent_layout_child_heights_follow_and_reveal() {
    let mut h = Harness::new(Size::new(100., 60.), 1., |_| List {
        first: 20.,
        follow_bottom: true,
        offset: 0.,
        reveal: 0,
        measured: false,
        changes: vec![],
    });
    let bare = h.frame();
    h.change(|m| m.measured = true);
    assert!(h.frame().draws_same(&bare));
    let initial = h.read().changes[0].clone();
    assert_eq!(initial.bounds, Rect::new(4., 4., 80., 40.));
    assert_eq!(
        initial.children,
        [Rect::new(4., 4., 80., 20.), Rect::new(4., 24., 80., 30.)]
    );
    assert_eq!(h.read().offset, 10.);
    h.change(|m| m.first = 25.);
    let _ = h.frame();
    assert_eq!(h.read().changes[1].bounds, initial.bounds);
    assert_eq!(h.read().changes[1].children[0].height, 25.);
    assert_eq!(h.read().offset, 15.);
    h.change(|m| {
        m.follow_bottom = false;
        m.offset = 3.;
        m.first = 26.;
    });
    let _ = h.frame();
    assert_eq!(h.read().offset, 3.);
    let _ = h.frame();
    assert_eq!(h.read().changes.len(), 3);
    h.change(|m| m.reveal += 1);
    let _ = h.frame();
    assert_eq!(h.read().changes.len(), 4);
    assert_eq!(h.window.layout_frames(), 6);
}
