use std::sync::Arc;

use meneau_core::{Element, LayoutEngine, Measure, MeasureInput, Size, intrinsic_size, layout};

#[derive(Debug)]
struct Fixed(Size);

impl Measure for Fixed {
    fn measure(&self, _input: MeasureInput) -> Size {
        self.0
    }
}

fn fixed(width: f32, height: f32) -> Arc<dyn Measure> {
    Arc::new(Fixed(Size::new(width, height)))
}

#[test]
fn measured_leaf_supplies_main_axis_height() {
    let ui = Element::column()
        .size(200.0, 100.0)
        .child(Element::row().measure(Fixed(Size::new(40.0, 10.0))));

    let tree = layout(&ui, Size::new(200.0, 100.0));
    let row = &tree.root.children[0];

    assert_eq!(row.rect.width, 200.0, "cross axis still stretches");
    assert_eq!(row.rect.height, 10.0, "main axis follows measurement");
}

#[test]
fn measured_children_size_a_row_on_the_main_axis() {
    let ui = Element::column().size(300.0, 200.0).child(
        Element::row()
            .gap(5.0)
            .child(Element::row().measure(Fixed(Size::new(40.0, 10.0))))
            .child(Element::row().measure(Fixed(Size::new(60.0, 14.0)))),
    );

    let tree = layout(&ui, Size::new(300.0, 200.0));
    let row = &tree.root.children[0];

    assert_eq!(row.rect.height, 14.0);
    assert_eq!(row.children[0].rect.width, 40.0);
    assert_eq!(row.children[1].rect.width, 60.0);
    assert_eq!(row.children[0].rect.x, 0.0);
    assert_eq!(row.children[1].rect.x, 45.0);
    assert_eq!(row.children[1].rect.height, 14.0);
}

#[test]
fn explicit_sizes_override_measurement() {
    let ui = Element::column().size(300.0, 200.0).child(
        Element::row().child(
            Element::row()
                .measure(Fixed(Size::new(40.0, 10.0)))
                .width(100.0)
                .height(30.0)
                .padding(5.0),
        ),
    );

    let tree = layout(&ui, Size::new(300.0, 200.0));
    let child = &tree.root.children[0].children[0];

    assert_eq!(child.rect.width, 100.0);
    assert_eq!(child.rect.height, 30.0);
}

#[test]
fn measurement_is_ignored_for_containers_with_children() {
    let ui = Element::column().size(300.0, 200.0).child(
        Element::row()
            .measure(Fixed(Size::new(500.0, 500.0)))
            .child(Element::container().size(40.0, 20.0)),
    );

    let tree = layout(&ui, Size::new(300.0, 200.0));
    let row = &tree.root.children[0];

    assert_eq!(row.rect.width, 300.0);
    assert_eq!(row.rect.height, 20.0);
}

#[test]
fn intrinsic_size_includes_measured_content_and_padding() {
    let ui = Element::column()
        .padding(4.0)
        .child(Element::row().child(Element::row().measure(Fixed(Size::new(40.0, 10.0)))));

    assert_eq!(intrinsic_size(&ui), Size::new(48.0, 18.0));
}

#[test]
fn retained_layout_recomputes_when_the_measure_handle_changes() {
    let mut engine = LayoutEngine::new();
    let first = fixed(40.0, 10.0);
    let root = |measurement| {
        Element::column()
            .size(200.0, 100.0)
            .child(Element::row().share_measure(measurement))
    };

    let height = engine
        .layout(&root(Arc::clone(&first)), Size::new(200.0, 100.0))
        .root
        .children[0]
        .rect
        .height;
    assert_eq!(height, 10.0);

    let second = fixed(40.0, 22.0);
    let height = engine
        .layout(&root(Arc::clone(&second)), Size::new(200.0, 100.0))
        .root
        .children[0]
        .rect
        .height;
    assert_eq!(height, 22.0);
    assert_eq!(engine.stats().recomputes, 2);

    let height = engine
        .layout(&root(Arc::clone(&second)), Size::new(200.0, 100.0))
        .root
        .children[0]
        .rect
        .height;
    assert_eq!(height, 22.0);
    assert_eq!(engine.stats().recomputes, 2);
    assert_eq!(engine.stats().cache_hits, 1);
}

#[test]
fn cloned_elements_share_their_measurement_handle() {
    let measurement = fixed(40.0, 10.0);
    let first = Element::row().share_measure(Arc::clone(&measurement));
    let second = first.clone();
    let separate = Element::row().measure(Fixed(Size::new(40.0, 10.0)));

    assert_eq!(first, second);
    assert_ne!(first, separate);
}
