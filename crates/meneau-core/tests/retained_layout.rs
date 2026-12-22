use meneau_core::prelude::*;

fn sample_ui() -> Element {
    Element::column()
        .padding(8.0)
        .gap(4.0)
        .child(
            Element::row()
                .height(30.0)
                .padding(4.0)
                .gap(2.0)
                .child(Element::container().size(40.0, 20.0))
                .child(Element::container().height(20.0).flex_grow(1.0)),
        )
        .child(
            Element::row()
                .flex_grow(1.0)
                .gap(6.0)
                .child(
                    Element::column()
                        .width(140.0)
                        .flex_shrink(0.0)
                        .padding(4.0)
                        .child(Element::container().height(20.0)),
                )
                .child(
                    Element::column()
                        .flex_grow(1.0)
                        .child(Element::container().height(20.0)),
                )
                .child(
                    Element::container()
                        .width(120.0)
                        .flex_shrink(0.0)
                        .padding(4.0),
                ),
        )
        .child(Element::container().height(24.0).padding(4.0))
}

fn assert_same_geometry(left: &LayoutNode, right: &LayoutNode) {
    assert_eq!(left.rect, right.rect);
    assert_eq!(left.children.len(), right.children.len());
    for (left, right) in left.children.iter().zip(&right.children) {
        assert_same_geometry(left, right);
    }
}

#[test]
fn matches_stateless_layout() {
    let ui = sample_ui();
    let viewport = Size::new(640.0, 480.0);
    let expected = layout(&ui, viewport);
    let mut engine = LayoutEngine::new();
    let actual = engine.layout(&ui, viewport);

    assert_same_geometry(&expected.root, &actual.root);
    assert_eq!(engine.stats().recomputes, 1);
}

#[test]
fn unchanged_tree_reuses_the_cached_layout() {
    let ui = sample_ui();
    let viewport = Size::new(640.0, 480.0);
    let mut engine = LayoutEngine::new();

    let _ = engine.layout(&ui, viewport);
    let first = engine.layout(&ui, viewport) as *const LayoutTree;
    let second = engine.layout(&ui, viewport) as *const LayoutTree;

    assert!(std::ptr::eq(first, second));
    let stats = engine.stats();
    assert_eq!(stats.passes, 3);
    assert_eq!(stats.recomputes, 1);
    assert_eq!(stats.cache_hits, 2);
    assert!(stats.nodes_reused > 0);
    assert!(stats.node_count > 0);
}

#[test]
fn layout_style_change_updates_only_the_affected_node() {
    let mut ui = Element::row().child(Element::container().width(20.0).height(10.0));
    let viewport = Size::new(100.0, 100.0);
    let mut engine = LayoutEngine::new();

    let before = engine.layout(&ui, viewport).root.children[0].rect;
    ui.children[0].style.height = Length::px(30.0);
    let after = engine.layout(&ui, viewport).root.children[0].rect;

    assert_eq!(before.height, 10.0);
    assert_eq!(after.height, 30.0);
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 2);
    assert_eq!(stats.cache_hits, 0);
    assert_eq!(stats.nodes_rebuilt, 2);
    assert_eq!(stats.nodes_updated, 1);
    assert_eq!(stats.node_count, 2);
}

#[test]
fn position_and_inset_changes_recompute_layout() {
    let mut ui = Element::column().child(Element::container().size(20.0, 10.0));
    let viewport = Size::new(100.0, 100.0);
    let mut engine = LayoutEngine::new();

    let before = engine.layout(&ui, viewport).root.children[0].rect;
    ui.children[0].style.position = Position::Absolute;
    ui.children[0].style.inset = Insets::new(Some(10.0), None, None, Some(30.0));
    let after = engine.layout(&ui, viewport).root.children[0].rect;

    assert_eq!(before, Rect::new(0.0, 0.0, 20.0, 10.0));
    assert_eq!(after, Rect::new(30.0, 10.0, 20.0, 10.0));
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 2);
    assert_eq!(stats.cache_hits, 0);
    assert_eq!(stats.nodes_updated, 1);
}

#[test]
fn paint_only_changes_reuse_the_cached_layout() {
    let mut ui = Element::row().child(Element::container().width(20.0).height(10.0));
    let viewport = Size::new(100.0, 100.0);
    let mut engine = LayoutEngine::new();

    let first_tree = engine.layout(&ui, viewport);
    let first = first_tree as *const LayoutTree;
    let before = first_tree.root.children[0].rect;
    ui.children[0].style.z_index = 5;
    let second_tree = engine.layout(&ui, viewport);
    let second = second_tree as *const LayoutTree;
    let after = second_tree.root.children[0].rect;

    assert!(std::ptr::eq(first, second));
    assert_eq!(before, after);
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 1);
    assert_eq!(stats.cache_hits, 1);
    assert_eq!(stats.nodes_updated, 0);
    assert_eq!(stats.node_count, 2);
}

#[test]
fn alignment_and_constraint_changes_recompute_layout() {
    let mut ui = Element::row()
        .size(100.0, 50.0)
        .child(Element::container().size(20.0, 10.0));
    let viewport = Size::new(100.0, 50.0);
    let mut engine = LayoutEngine::new();

    let before = engine.layout(&ui, viewport).root.children[0].rect;
    ui.style.align_items = AlignItems::Center;
    ui.children[0].style.max_width = Length::px(10.0);
    ui.style.flex_wrap = FlexWrap::Wrap;
    let after = engine.layout(&ui, viewport).root.children[0].rect;

    assert_eq!(before, Rect::new(0.0, 0.0, 20.0, 10.0));
    assert_eq!(after, Rect::new(0.0, 20.0, 10.0, 10.0));
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 2);
    assert_eq!(stats.cache_hits, 0);
    assert_eq!(stats.nodes_updated, 2);
}

#[test]
fn grid_track_and_placement_changes_recompute_layout() {
    let mut ui = Element::grid()
        .size(200.0, 100.0)
        .grid_template_columns([GridTrack::fr(1.0)])
        .child(Element::container().height(10.0));
    let viewport = Size::new(200.0, 100.0);
    let mut engine = LayoutEngine::new();

    let before = engine.layout(&ui, viewport).root.children[0].rect;
    ui.style.grid_template_columns = vec![GridTrack::px(100.0), GridTrack::fr(1.0)];
    ui.children[0].style.grid_column = GridLine::at(2);
    let after = engine.layout(&ui, viewport).root.children[0].rect;

    assert_eq!(before.width, 200.0);
    assert_eq!(after.x, 100.0);
    assert_eq!(after.width, 100.0);
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 2);
    assert_eq!(stats.cache_hits, 0);
    assert_eq!(stats.nodes_updated, 2);
}

#[test]
fn translation_rebuilds_output_geometry_without_recomputing_layout() {
    let mut ui = Element::container().child(
        Element::container()
            .size(20.0, 10.0)
            .child(Element::container().size(5.0, 5.0)),
    );
    let viewport = Size::new(100.0, 100.0);
    let mut engine = LayoutEngine::new();

    let before = engine.layout(&ui, viewport).root.children[0].rect;
    ui.children[0].style.translate = Point::new(15.0, 25.0);
    let tree = engine.layout(&ui, viewport);
    let after = tree.root.children[0].rect;
    let child = tree.root.children[0].children[0].rect;

    assert_eq!(before, Rect::new(0.0, 0.0, 20.0, 10.0));
    assert_eq!(after, Rect::new(15.0, 25.0, 20.0, 10.0));
    assert_eq!(child, Rect::new(15.0, 25.0, 5.0, 5.0));
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 1);
    assert_eq!(stats.output_rebuilds, 1);
    assert_eq!(stats.cache_hits, 0);
    assert_eq!(stats.nodes_updated, 0);
}

#[test]
fn scale_rebuilds_output_geometry_without_recomputing_layout() {
    let mut ui = Element::container().child(
        Element::container()
            .size(20.0, 10.0)
            .child(Element::container().size(5.0, 5.0)),
    );
    let viewport = Size::new(100.0, 100.0);
    let mut engine = LayoutEngine::new();

    let before = engine.layout(&ui, viewport).root.children[0].rect;
    ui.children[0].style.scale = Point::splat(2.0);
    let tree = engine.layout(&ui, viewport);
    let after = tree.root.children[0].rect;
    let child = tree.root.children[0].children[0].rect;

    assert_eq!(before, Rect::new(0.0, 0.0, 20.0, 10.0));
    assert_eq!(after, Rect::new(0.0, 0.0, 40.0, 20.0));
    assert_eq!(child, Rect::new(0.0, 0.0, 10.0, 10.0));
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 1);
    assert_eq!(stats.output_rebuilds, 1);
    assert_eq!(stats.cache_hits, 0);
    assert_eq!(stats.nodes_updated, 0);
}

#[test]
fn quarter_turn_rebuilds_output_geometry_without_recomputing_layout() {
    let mut ui = Element::container().child(
        Element::container()
            .size(20.0, 10.0)
            .transform_origin(TransformOrigin::CENTER)
            .child(Element::container().size(5.0, 5.0)),
    );
    let viewport = Size::new(100.0, 100.0);
    let mut engine = LayoutEngine::new();

    let before = engine.layout(&ui, viewport).root.children[0].rect;
    ui.children[0].style.rotation = QuarterTurn::Clockwise90;
    let tree = engine.layout(&ui, viewport);
    let after = tree.root.children[0].rect;
    let child = tree.root.children[0].children[0].rect;

    assert_eq!(before, Rect::new(0.0, 0.0, 20.0, 10.0));
    assert_eq!(after, Rect::new(5.0, -5.0, 10.0, 20.0));
    assert_eq!(child, Rect::new(10.0, -5.0, 5.0, 5.0));
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 1);
    assert_eq!(stats.output_rebuilds, 1);
    assert_eq!(stats.cache_hits, 0);
    assert_eq!(stats.nodes_updated, 0);
}

#[test]
fn adding_and_removing_children_rebuilds_only_the_children() {
    let mut ui = Element::row()
        .child(Element::container().width(20.0).height(10.0))
        .child(Element::container().width(20.0).height(10.0));
    let viewport = Size::new(100.0, 100.0);
    let mut engine = LayoutEngine::new();

    let _ = engine.layout(&ui, viewport);
    assert_eq!(engine.stats().node_count, 3);

    ui.children
        .push(Element::container().width(20.0).height(10.0));
    let tree = engine.layout(&ui, viewport);
    assert_eq!(tree.root.children.len(), 3);
    let stats = engine.stats();
    assert_eq!(stats.node_count, 4);
    assert_eq!(stats.recomputes, 2);
    assert_eq!(stats.nodes_rebuilt, 6);
    assert_eq!(stats.nodes_updated, 0);

    ui.children.pop();
    let tree = engine.layout(&ui, viewport);
    assert_eq!(tree.root.children.len(), 2);
    let stats = engine.stats();
    assert_eq!(stats.node_count, 3);
    assert_eq!(stats.recomputes, 3);
    assert_eq!(stats.nodes_rebuilt, 8);
}

#[test]
fn viewport_change_recomputes_the_root() {
    let ui = Element::row().child(Element::container().height(10.0));
    let mut engine = LayoutEngine::new();

    let _ = engine.layout(&ui, Size::new(100.0, 100.0));
    let tree = engine.layout(&ui, Size::new(300.0, 200.0));

    assert_eq!(tree.root.rect, Rect::new(0.0, 0.0, 300.0, 200.0));
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 2);
    assert_eq!(stats.cache_hits, 0);
    assert_eq!(stats.nodes_rebuilt, 2);
    assert_eq!(stats.nodes_updated, 1);
}

#[test]
fn clear_resets_nodes_geometry_and_counters() {
    let ui = sample_ui();
    let mut engine = LayoutEngine::new();
    let _ = engine.layout(&ui, Size::new(640.0, 480.0));

    engine.clear();
    assert_eq!(engine.stats(), LayoutStats::default());

    let tree = engine.layout(&ui, Size::new(320.0, 200.0));
    assert_eq!(tree.root.rect, Rect::new(0.0, 0.0, 320.0, 200.0));
    assert_eq!(engine.stats().passes, 1);
    assert_eq!(engine.stats().recomputes, 1);
}

#[test]
fn root_kind_change_rebuilds_the_retained_tree() {
    let mut ui = Element::row().child(Element::container().height(10.0));
    let mut engine = LayoutEngine::new();
    let _ = engine.layout(&ui, Size::new(100.0, 100.0));
    assert_eq!(engine.stats().node_count, 2);

    ui = Element::column().child(Element::container().height(10.0));
    let tree = engine.layout(&ui, Size::new(100.0, 100.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 100.0, 10.0));
    let stats = engine.stats();
    assert_eq!(stats.node_count, 2);
    assert_eq!(stats.recomputes, 2);
    assert_eq!(stats.nodes_rebuilt, 4);
}

#[test]
fn nested_topology_change_removes_old_descendants() {
    let mut ui = Element::row().child(
        Element::column()
            .padding(4.0)
            .child(Element::container().size(10.0, 10.0))
            .child(Element::container().size(10.0, 10.0)),
    );
    let viewport = Size::new(200.0, 100.0);
    let mut engine = LayoutEngine::new();
    let _ = engine.layout(&ui, viewport);
    assert_eq!(engine.stats().node_count, 4);

    ui.children[0].children.truncate(1);
    let tree = engine.layout(&ui, viewport);

    assert_eq!(tree.root.children[0].children.len(), 1);
    assert_eq!(engine.stats().node_count, 3);
    assert_eq!(engine.stats().recomputes, 2);
}

#[test]
fn nested_kind_change_rebuilds_the_subtree() {
    let mut ui = Element::row().child(
        Element::column()
            .height(40.0)
            .child(Element::container().size(10.0, 10.0)),
    );
    let viewport = Size::new(200.0, 100.0);
    let mut engine = LayoutEngine::new();
    let _ = engine.layout(&ui, viewport);

    ui.children[0] = Element::container()
        .height(40.0)
        .child(Element::container().size(10.0, 10.0));
    let tree = engine.layout(&ui, viewport);

    assert_eq!(tree.root.children.len(), 1);
    assert_eq!(tree.root.children[0].children.len(), 1);
    assert_eq!(tree.root.children[0].children[0].rect.width, 10.0);
    assert_eq!(engine.stats().node_count, 3);
    assert_eq!(engine.stats().recomputes, 2);
}

#[test]
fn spacer_children_are_ignored_without_a_recompute() {
    let mut ui = Element::row().child(
        Element::spacer()
            .width(10.0)
            .child(Element::container().size(4.0, 4.0)),
    );
    let viewport = Size::new(100.0, 100.0);
    let mut engine = LayoutEngine::new();
    let _ = engine.layout(&ui, viewport);
    assert_eq!(engine.stats().node_count, 2);

    ui.children[0]
        .children
        .push(Element::container().size(8.0, 8.0));
    let tree = engine.layout(&ui, viewport);

    assert!(tree.root.children[0].children.is_empty());
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 1);
    assert_eq!(stats.cache_hits, 1);
    assert_eq!(stats.node_count, 2);
}

#[test]
fn keyed_children_reorder_without_rebuilding() {
    let viewport = Size::new(100.0, 100.0);
    let mut ui = Element::row()
        .child(Element::container().key(1u64).width(10.0).height(10.0))
        .child(Element::container().key(2u64).width(20.0).height(10.0));
    let mut engine = LayoutEngine::new();

    let tree = engine.layout(&ui, viewport);
    assert_eq!(tree.root.children[0].key, Some(ElementKey::new(1)));
    assert_eq!(tree.root.children[1].key, Some(ElementKey::new(2)));
    assert_eq!(tree.root.children[1].rect.x, 10.0);
    assert_eq!(engine.stats().nodes_rebuilt, 3);

    ui.children.swap(0, 1);
    let tree = engine.layout(&ui, viewport);

    assert_eq!(tree.root.children[0].key, Some(ElementKey::new(2)));
    assert_eq!(tree.root.children[1].key, Some(ElementKey::new(1)));
    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 20.0, 10.0));
    assert_eq!(tree.root.children[1].rect, Rect::new(20.0, 0.0, 10.0, 10.0));
    assert_eq!(tree.find_key(ElementKey::new(1)).unwrap().rect.x, 20.0);

    let stats = engine.stats();
    assert_eq!(stats.recomputes, 2);
    assert_eq!(stats.cache_hits, 0);
    assert_eq!(stats.node_count, 3);
    assert_eq!(stats.nodes_rebuilt, 3);
    assert_eq!(stats.nodes_reused, 3);
    assert_eq!(stats.nodes_updated, 0);
}

#[test]
fn keyed_insertion_and_removal_reuse_existing_nodes() {
    let viewport = Size::new(100.0, 100.0);
    let mut ui = Element::row()
        .child(Element::container().key(1u64).width(10.0).height(10.0))
        .child(Element::container().key(2u64).width(20.0).height(10.0));
    let mut engine = LayoutEngine::new();
    let _ = engine.layout(&ui, viewport);
    assert_eq!(engine.stats().node_count, 3);

    ui.children
        .insert(0, Element::container().key(3u64).width(30.0).height(10.0));
    let tree = engine.layout(&ui, viewport);

    assert_eq!(tree.root.children.len(), 3);
    assert_eq!(tree.root.children[0].key, Some(ElementKey::new(3)));
    assert_eq!(tree.root.children[1].key, Some(ElementKey::new(1)));
    assert_eq!(tree.root.children[2].key, Some(ElementKey::new(2)));
    assert_eq!(tree.root.children[1].rect.x, 30.0);
    assert_eq!(tree.root.children[2].rect.x, 40.0);
    assert_eq!(engine.stats().nodes_rebuilt, 4);
    assert_eq!(engine.stats().node_count, 4);

    ui.children
        .retain(|child| child.key != Some(ElementKey::new(1)));
    let tree = engine.layout(&ui, viewport);

    assert_eq!(tree.root.children.len(), 2);
    assert_eq!(tree.root.children[0].key, Some(ElementKey::new(3)));
    assert_eq!(tree.root.children[1].key, Some(ElementKey::new(2)));
    assert_eq!(tree.root.children[1].rect.x, 30.0);
    assert_eq!(engine.stats().nodes_rebuilt, 4);
    assert_eq!(engine.stats().node_count, 3);
}

#[test]
fn keyed_kind_change_rebuilds_only_the_changed_subtree() {
    let viewport = Size::new(100.0, 100.0);
    let mut ui = Element::row()
        .child(Element::container().key(1u64).width(10.0).height(10.0))
        .child(Element::container().key(2u64).width(20.0).height(10.0));
    let mut engine = LayoutEngine::new();
    let _ = engine.layout(&ui, viewport);
    assert_eq!(engine.stats().nodes_rebuilt, 3);

    ui.children[0] = Element::column()
        .key(1u64)
        .width(10.0)
        .height(10.0)
        .child(Element::container().size(4.0, 4.0));
    let tree = engine.layout(&ui, viewport);

    let changed = tree.find_key(ElementKey::new(1)).unwrap();
    assert_eq!(changed.children.len(), 1);
    assert_eq!(changed.children[0].rect.width, 4.0);
    assert_eq!(tree.find_key(ElementKey::new(2)).unwrap().rect.width, 20.0);
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 2);
    assert_eq!(stats.node_count, 4);
    assert_eq!(stats.nodes_rebuilt, 5);
}

#[test]
fn mixed_keyed_and_unkeyed_children_survive_a_swap() {
    let viewport = Size::new(100.0, 100.0);
    let mut ui = Element::row()
        .child(Element::container().key(1u64).width(10.0).height(10.0))
        .child(Element::container().width(20.0).height(10.0));
    let mut engine = LayoutEngine::new();
    let _ = engine.layout(&ui, viewport);

    ui.children.swap(0, 1);
    let tree = engine.layout(&ui, viewport);

    assert_eq!(tree.root.children[0].key, None);
    assert_eq!(tree.root.children[0].rect.width, 20.0);
    assert_eq!(tree.root.children[1].key, Some(ElementKey::new(1)));
    assert_eq!(tree.root.children[1].rect.width, 10.0);
    assert_eq!(engine.stats().recomputes, 2);
    assert_eq!(engine.stats().nodes_rebuilt, 3);
}

#[test]
fn mixed_lists_match_keyed_children_by_key_and_unkeyed_by_order() {
    let viewport = Size::new(100.0, 100.0);
    let mut ui = Element::row()
        .child(Element::container().key(1u64).width(10.0).height(10.0))
        .child(Element::column().width(20.0).height(10.0));
    let mut engine = LayoutEngine::new();
    let _ = engine.layout(&ui, viewport);
    assert_eq!(engine.stats().nodes_rebuilt, 3);

    ui.children.swap(0, 1);
    let tree = engine.layout(&ui, viewport);

    // The keyed child keeps its node across the swap and the unkeyed child
    // keeps the one unkeyed slot, so nothing is rebuilt. Positional matching
    // would pair the container with the column and rebuild every child.
    assert_eq!(tree.root.children[0].key, None);
    assert_eq!(tree.root.children[0].rect.width, 20.0);
    assert_eq!(tree.root.children[1].key, Some(ElementKey::new(1)));
    assert_eq!(tree.root.children[1].rect.width, 10.0);
    assert_eq!(engine.stats().nodes_rebuilt, 3);
}

#[test]
fn key_change_rebuilds_output_without_recomputing() {
    let viewport = Size::new(100.0, 100.0);
    let mut ui = Element::row().child(Element::container().width(20.0).height(10.0));
    let mut engine = LayoutEngine::new();
    let _ = engine.layout(&ui, viewport);
    assert_eq!(engine.stats().node_count, 2);

    ui.children[0].key = Some(ElementKey::new(7));
    let tree = engine.layout(&ui, viewport);

    assert_eq!(tree.root.children[0].key, Some(ElementKey::new(7)));
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 1);
    assert_eq!(stats.output_rebuilds, 1);
    assert_eq!(stats.cache_hits, 0);
    assert_eq!(stats.nodes_rebuilt, 2);
    assert_eq!(stats.node_count, 2);

    let _ = engine.layout(&ui, viewport);
    let stats = engine.stats();
    assert_eq!(stats.output_rebuilds, 1);
    assert_eq!(stats.cache_hits, 1);
}

#[test]
fn mixed_keyed_list_with_unkeyed_separator_reuses_all_keyed_nodes() {
    let viewport = Size::new(200.0, 2000.0);
    let mut engine = LayoutEngine::new();
    let mut list = Element::column();
    for i in 1..=50u64 {
        list = list.child(Element::container().key(i).height(20.0));
    }
    let _ = engine.layout(&list, viewport);
    assert_eq!(engine.stats().nodes_rebuilt, 51);

    // Insert an unkeyed separator in the middle: all 50 keyed items must be reused!
    list.children.insert(25, Element::container().height(2.0));
    let tree = engine.layout(&list, viewport);
    assert_eq!(tree.root.children.len(), 51);
    assert_eq!(
        engine.stats().nodes_rebuilt,
        52,
        "only the 1 new unkeyed separator should be built; all 50 keyed items stay reused"
    );
}

#[test]
fn duplicate_sibling_keys_fall_back_to_position() {
    let viewport = Size::new(100.0, 100.0);
    let mut ui = Element::row()
        .child(Element::container().key(1u64).width(10.0).height(10.0))
        .child(Element::container().key(1u64).width(20.0).height(10.0));
    let mut engine = LayoutEngine::new();
    let _ = engine.layout(&ui, viewport);

    ui.children.swap(0, 1);
    let tree = engine.layout(&ui, viewport);

    assert_eq!(tree.root.children[0].key, Some(ElementKey::new(1)));
    assert_eq!(tree.root.children[0].rect.width, 20.0);
    assert_eq!(tree.root.children[1].rect.width, 10.0);
    assert_eq!(engine.stats().recomputes, 2);
    assert_eq!(engine.stats().nodes_rebuilt, 3);
}

#[test]
fn popup_anchor_change_rebuilds_output_without_recomputing_layout() {
    let mut ui = Element::container().child(Element::container().size(20.0, 10.0).popup(
        Rect::new(10.0, 10.0, 10.0, 10.0),
        Rect::new(0.0, 0.0, 100.0, 100.0),
        PopupPlacement::default(),
    ));
    let viewport = Size::new(100.0, 100.0);
    let mut engine = LayoutEngine::new();

    let before = engine.layout(&ui, viewport).root.children[0].rect;
    ui.children[0].style.popup.as_mut().unwrap().anchor = Rect::new(50.0, 40.0, 10.0, 10.0);
    let after = engine.layout(&ui, viewport).root.children[0].rect;

    assert_eq!(before, Rect::new(10.0, 24.0, 20.0, 10.0));
    assert_eq!(after, Rect::new(50.0, 54.0, 20.0, 10.0));
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 1);
    assert_eq!(stats.output_rebuilds, 1);
    assert_eq!(stats.cache_hits, 0);
    assert_eq!(stats.nodes_updated, 0);
}

#[test]
fn transform_origin_rebuilds_output_geometry_without_recomputing_layout() {
    let mut ui = Element::container().child(
        Element::container()
            .size(100.0, 40.0)
            .scale(0.5)
            .child(Element::container().size(10.0, 10.0)),
    );
    let viewport = Size::new(200.0, 200.0);
    let mut engine = LayoutEngine::new();

    let before = engine.layout(&ui, viewport).root.children[0].rect;
    ui.children[0].style.transform_origin = TransformOrigin::CENTER;
    let tree = engine.layout(&ui, viewport);
    let after = tree.root.children[0].rect;

    assert_eq!(before, Rect::new(0.0, 0.0, 50.0, 20.0));
    assert_eq!(after, Rect::new(25.0, 10.0, 50.0, 20.0));
    let stats = engine.stats();
    assert_eq!(stats.recomputes, 1);
    assert_eq!(stats.output_rebuilds, 1);
    assert_eq!(stats.cache_hits, 0);
}
