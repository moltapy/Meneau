use meneau_core::prelude::*;

#[test]
fn column_stacks_with_padding_and_gap() {
    let ui = Element::column()
        .padding(10.0)
        .gap(5.0)
        .child(Element::container().height(20.0))
        .child(Element::container().height(30.0));

    let tree = layout(&ui, Size::new(200.0, 200.0));

    assert_eq!(tree.root.rect, Rect::new(0.0, 0.0, 200.0, 200.0));
    assert_eq!(tree.root.children.len(), 2);
    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(10.0, 10.0, 180.0, 20.0)
    );
    assert_eq!(
        tree.root.children[1].rect,
        Rect::new(10.0, 35.0, 180.0, 30.0)
    );
}

#[test]
fn row_distributes_flex_space() {
    let ui = Element::row()
        .padding(10.0)
        .gap(4.0)
        .child(Element::container().width(20.0).height(10.0))
        .child(Element::spacer().flex_grow(1.0).height(10.0));

    let tree = layout(&ui, Size::new(200.0, 100.0));

    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(10.0, 10.0, 20.0, 10.0)
    );
    assert_eq!(
        tree.root.children[1].rect,
        Rect::new(34.0, 10.0, 156.0, 10.0)
    );
}

#[test]
fn flex_is_shared_by_weight() {
    let ui = Element::row()
        .child(Element::spacer().flex_grow(1.0))
        .child(Element::spacer().flex_grow(2.0));

    let tree = layout(&ui, Size::new(300.0, 100.0));

    assert!((tree.root.children[0].rect.width - 100.0).abs() < 0.001);
    assert!((tree.root.children[1].rect.width - 200.0).abs() < 0.001);
    assert_eq!(tree.root.children[0].rect.height, 100.0);
    assert_eq!(tree.root.children[1].rect.height, 100.0);
}

#[test]
fn flex_items_shrink_by_default() {
    let ui = Element::row()
        .child(Element::container().width(80.0).height(10.0))
        .child(Element::container().width(80.0).height(10.0));

    let tree = layout(&ui, Size::new(100.0, 20.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 50.0, 10.0));
    assert_eq!(tree.root.children[1].rect, Rect::new(50.0, 0.0, 50.0, 10.0));
}

#[test]
fn zero_flex_shrink_preserves_the_main_size() {
    let ui = Element::row()
        .child(
            Element::container()
                .width(80.0)
                .height(10.0)
                .flex_shrink(0.0),
        )
        .child(Element::container().width(80.0).height(10.0));

    let tree = layout(&ui, Size::new(100.0, 20.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 80.0, 10.0));
    assert_eq!(tree.root.children[1].rect, Rect::new(80.0, 0.0, 20.0, 10.0));
}

#[test]
fn container_overlays_children_and_respects_explicit_size() {
    let ui = Element::container()
        .padding(10.0)
        .child(Element::container().width(40.0).height(20.0))
        .child(Element::container());

    let tree = layout(&ui, Size::new(100.0, 100.0));

    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(10.0, 10.0, 40.0, 20.0)
    );
    assert_eq!(
        tree.root.children[1].rect,
        Rect::new(10.0, 10.0, 80.0, 80.0)
    );
}

#[test]
fn relative_insets_offset_without_affecting_flow() {
    let ui = Element::column()
        .size(100.0, 100.0)
        .child(Element::container().size(20.0, 10.0).inset(Insets::new(
            Some(7.0),
            None,
            None,
            Some(5.0),
        )))
        .child(Element::container().size(20.0, 10.0));

    let tree = layout(&ui, Size::new(100.0, 100.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(5.0, 7.0, 20.0, 10.0));
    assert_eq!(tree.root.children[1].rect, Rect::new(0.0, 10.0, 20.0, 10.0));
}

#[test]
fn absolute_children_leave_flow_and_fill_the_containing_block() {
    let ui = Element::column()
        .size(200.0, 100.0)
        .child(Element::container().height(20.0))
        .child(Element::container().absolute().inset(0.0));

    let tree = layout(&ui, Size::new(200.0, 100.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 200.0, 20.0));
    assert_eq!(
        tree.root.children[1].rect,
        Rect::new(0.0, 0.0, 200.0, 100.0)
    );
}

#[test]
fn absolute_children_fill_a_container_overlay_cell() {
    let ui = Element::container()
        .size(100.0, 80.0)
        .child(Element::container().size(20.0, 20.0))
        .child(Element::container().absolute().inset(0.0));

    let tree = layout(&ui, Size::new(100.0, 80.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 20.0, 20.0));
    assert_eq!(tree.root.children[1].rect, Rect::new(0.0, 0.0, 100.0, 80.0));
}

#[test]
fn absolute_insets_use_the_parent_padding_box() {
    let ui = Element::column()
        .size(200.0, 100.0)
        .padding(10.0)
        .child(Element::container().absolute().inset(0.0));

    let tree = layout(&ui, Size::new(200.0, 100.0));

    // The parent's padding box includes its padding area. Without a border,
    // inset 0 therefore covers the whole 200x100 border box rather than the
    // 180x80 content box.
    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(0.0, 0.0, 200.0, 100.0)
    );
}

#[test]
fn absolute_insets_anchor_a_fixed_size() {
    let ui = Element::column().size(200.0, 100.0).child(
        Element::container()
            .absolute()
            .inset(Insets::new(Some(10.0), None, None, Some(20.0)))
            .size(30.0, 40.0),
    );

    let tree = layout(&ui, Size::new(200.0, 100.0));

    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(20.0, 10.0, 30.0, 40.0)
    );
}

#[test]
fn fixed_size_includes_padding_border_box() {
    let ui = Element::row().child(
        Element::container()
            .size(100.0, 50.0)
            .padding(10.0)
            .child(Element::container()),
    );

    let tree = layout(&ui, Size::new(200.0, 100.0));
    let panel = &tree.root.children[0];

    assert_eq!(panel.rect, Rect::new(0.0, 0.0, 100.0, 50.0));
    assert_eq!(panel.children[0].rect, Rect::new(10.0, 10.0, 80.0, 30.0));
}

#[test]
fn nested_flex_panes_fill_the_remaining_space() {
    let ui = Element::column()
        .padding(10.0)
        .gap(8.0)
        .child(Element::row().height(40.0))
        .child(
            Element::row()
                .flex_grow(1.0)
                .gap(8.0)
                .child(Element::column().width(180.0).flex_shrink(0.0))
                .child(Element::column().flex_grow(1.0)),
        )
        .child(Element::row().height(30.0));

    let tree = layout(&ui, Size::new(800.0, 600.0));
    let header = tree.root.children[0].rect;
    let body = &tree.root.children[1];
    let sidebar = body.children[0].rect;
    let main = body.children[1].rect;
    let footer = tree.root.children[2].rect;

    assert_eq!(header, Rect::new(10.0, 10.0, 780.0, 40.0));
    assert_eq!(body.rect, Rect::new(10.0, 58.0, 780.0, 494.0));
    assert_eq!(sidebar, Rect::new(10.0, 58.0, 180.0, 494.0));
    assert_eq!(main, Rect::new(198.0, 58.0, 592.0, 494.0));
    assert_eq!(footer, Rect::new(10.0, 560.0, 780.0, 30.0));
}

#[test]
fn intrinsic_size_matches_content() {
    let ui = Element::column()
        .padding(10.0)
        .gap(5.0)
        .child(Element::container().width(20.0).height(10.0))
        .child(Element::container().width(30.0).height(15.0));

    assert_eq!(intrinsic_size(&ui), Size::new(50.0, 50.0));
}

#[test]
fn intrinsic_size_uses_flexbox_rules() {
    let ui = Element::row()
        .padding(10.0)
        .gap(5.0)
        .child(Element::container().width(20.0).height(10.0))
        .child(Element::container().width(30.0).height(15.0));

    assert_eq!(intrinsic_size(&ui), Size::new(75.0, 35.0));
}

#[test]
fn intrinsic_size_fits_overlay_children() {
    let ui = Element::container()
        .padding(10.0)
        .child(Element::container().width(40.0).height(20.0))
        .child(Element::container().width(30.0).height(15.0));

    assert_eq!(intrinsic_size(&ui), Size::new(60.0, 40.0));
}

#[test]
fn geometry_helpers_are_half_open() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);

    assert!(rect.contains(10.0, 20.0));
    assert!(rect.contains(39.999, 59.999));
    assert!(!rect.contains(40.0, 20.0));
    assert!(!rect.contains(10.0, 60.0));
    assert_eq!(rect.right(), 40.0);
    assert_eq!(rect.bottom(), 60.0);
    assert_eq!(
        rect.inset(Edges::all(5.0)),
        Rect::new(15.0, 25.0, 20.0, 30.0)
    );
}

#[test]
fn rectangle_intersection_is_half_open() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);

    assert_eq!(
        rect.intersect(Rect::new(25.0, 10.0, 30.0, 30.0)),
        Rect::new(25.0, 20.0, 15.0, 20.0)
    );
    assert_eq!(
        rect.intersect(Rect::new(40.0, 20.0, 10.0, 10.0)),
        Rect::new(40.0, 20.0, 0.0, 10.0)
    );
    assert!(
        rect.intersect(Rect::new(100.0, 100.0, 10.0, 10.0))
            .is_empty()
    );
}

#[test]
fn layout_finds_nodes_by_id() {
    let ui = Element::column()
        .child(Element::container())
        .child(Element::row().child(Element::spacer()));

    let tree = layout(&ui, Size::new(100.0, 100.0));
    let first_child = tree.root.children[0].id;
    let grandchild = tree.root.children[1].children[0].id;

    assert_eq!(
        tree.find(ElementId::ROOT).expect("root node").id,
        ElementId::ROOT
    );
    assert_eq!(
        tree.find(first_child).expect("first child").rect,
        tree.root.children[0].rect
    );
    assert_eq!(tree.find(grandchild).expect("grandchild").id, grandchild);
}

#[test]
fn percentages_resolve_against_the_parent_content_box() {
    let ui = Element::row()
        .size(200.0, 100.0)
        .child(Element::container().width_percent(0.5).height_percent(0.25));

    let tree = layout(&ui, Size::new(200.0, 100.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 100.0, 25.0));
}

#[test]
fn min_and_max_constraints_clamp_percentage_sizes() {
    let ui = Element::row().size(200.0, 100.0).child(
        Element::container()
            .width_percent(0.9)
            .height(10.0)
            .min_width(80.0)
            .max_width(120.0),
    );

    let tree = layout(&ui, Size::new(200.0, 100.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 120.0, 10.0));
}

#[test]
fn min_height_can_raise_an_intrinsic_size() {
    let ui = Element::row()
        .size(200.0, 100.0)
        .align_items(AlignItems::Start)
        .child(Element::container().width(10.0).min_height(30.0));

    let tree = layout(&ui, Size::new(200.0, 100.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 10.0, 30.0));
}

#[test]
fn justify_content_distributes_free_space() {
    fn xs(justify: JustifyContent) -> Vec<f32> {
        let ui = Element::row()
            .size(100.0, 10.0)
            .gap(5.0)
            .justify_content(justify)
            .child(Element::container().size(10.0, 10.0))
            .child(Element::container().size(10.0, 10.0))
            .child(Element::container().size(10.0, 10.0));

        let tree = layout(&ui, Size::new(100.0, 10.0));
        tree.root
            .children
            .iter()
            .map(|child| child.rect.x)
            .collect()
    }

    assert_eq!(xs(JustifyContent::Start), vec![0.0, 15.0, 30.0]);
    assert_eq!(xs(JustifyContent::Center), vec![30.0, 45.0, 60.0]);
    assert_eq!(xs(JustifyContent::End), vec![60.0, 75.0, 90.0]);
    assert_eq!(xs(JustifyContent::SpaceBetween), vec![0.0, 45.0, 90.0]);
}

#[test]
fn align_items_and_align_self_position_on_the_cross_axis() {
    let ui = Element::row()
        .size(100.0, 50.0)
        .align_items(AlignItems::Center)
        .child(Element::container().size(10.0, 10.0))
        .child(
            Element::container()
                .size(10.0, 10.0)
                .align_self(AlignSelf::End),
        );

    let tree = layout(&ui, Size::new(100.0, 50.0));

    assert_eq!(tree.root.children[0].rect.y, 20.0);
    assert_eq!(tree.root.children[1].rect.y, 40.0);
}

#[test]
fn flex_wrap_places_overflowing_children_on_the_next_line() {
    let ui = Element::row()
        .size(130.0, 100.0)
        .align_items(AlignItems::Start)
        .align_content(AlignContent::Start)
        .flex_wrap(FlexWrap::Wrap)
        .child(Element::container().size(60.0, 20.0))
        .child(Element::container().size(60.0, 20.0))
        .child(Element::container().size(60.0, 20.0));

    let tree = layout(&ui, Size::new(130.0, 100.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 60.0, 20.0));
    assert_eq!(tree.root.children[1].rect, Rect::new(60.0, 0.0, 60.0, 20.0));
    assert_eq!(tree.root.children[2].rect, Rect::new(0.0, 20.0, 60.0, 20.0));
}

#[test]
fn aspect_ratio_derives_the_missing_axis() {
    let ui = Element::row()
        .size(200.0, 100.0)
        .align_items(AlignItems::Start)
        .child(Element::container().width(80.0).aspect_ratio(2.0));

    let tree = layout(&ui, Size::new(200.0, 100.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 80.0, 40.0));
}

#[test]
fn percentage_insets_anchor_an_absolute_child() {
    let ui = Element::column().size(200.0, 100.0).child(
        Element::container()
            .absolute()
            .inset(Insets::percent(0.25, 0.0, 0.0, 0.5))
            .size(20.0, 10.0),
    );

    let tree = layout(&ui, Size::new(200.0, 100.0));

    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(100.0, 25.0, 20.0, 10.0)
    );
}

#[test]
fn grid_columns_support_fixed_and_fractional_tracks() {
    let ui = Element::grid()
        .size(300.0, 100.0)
        .gap(10.0)
        .grid_template_columns([GridTrack::px(100.0), GridTrack::fr(1.0)])
        .child(Element::container().height(20.0))
        .child(Element::container().height(20.0));

    let tree = layout(&ui, Size::new(300.0, 100.0));

    assert_eq!(tree.root.children[0].rect.x, 0.0);
    assert_eq!(tree.root.children[0].rect.width, 100.0);
    assert_eq!(tree.root.children[1].rect.x, 110.0);
    assert_eq!(tree.root.children[1].rect.width, 190.0);
}

#[test]
fn grid_explicit_placement_uses_one_based_lines() {
    let ui = Element::grid()
        .size(200.0, 100.0)
        .grid_template_columns([GridTrack::px(100.0), GridTrack::px(100.0)])
        .grid_template_rows([GridTrack::px(50.0), GridTrack::px(50.0)])
        .child(Element::container().size(20.0, 20.0).grid_placement(2, 1));

    let tree = layout(&ui, Size::new(200.0, 100.0));

    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(100.0, 0.0, 20.0, 20.0)
    );
}

#[test]
fn grid_items_can_span_tracks() {
    let ui = Element::grid()
        .size(300.0, 100.0)
        .grid_template_columns([
            GridTrack::px(100.0),
            GridTrack::px(100.0),
            GridTrack::px(100.0),
        ])
        .child(
            Element::container()
                .height(20.0)
                .grid_column(GridLine::span(2)),
        );

    let tree = layout(&ui, Size::new(300.0, 100.0));

    assert_eq!(tree.root.children[0].rect.width, 200.0);
}

#[test]
fn grid_auto_flow_can_fill_columns() {
    let ui = Element::grid()
        .size(200.0, 100.0)
        .grid_template_columns([GridTrack::fr(1.0), GridTrack::fr(1.0)])
        .grid_template_rows([GridTrack::fr(1.0)])
        .grid_auto_flow(GridAutoFlow::Column)
        .child(Element::container().size(20.0, 20.0))
        .child(Element::container().size(20.0, 20.0));

    let tree = layout(&ui, Size::new(200.0, 100.0));

    assert_eq!(tree.root.children[0].rect.y, 0.0);
    assert_eq!(tree.root.children[1].rect.y, 0.0);
    assert_eq!(tree.root.children[1].rect.x, 100.0);
}

#[test]
fn grid_justify_self_centers_an_item_in_its_cell() {
    let ui = Element::grid()
        .size(100.0, 50.0)
        .grid_template_columns([GridTrack::fr(1.0)])
        .align_items(AlignItems::Start)
        .justify_items(JustifyItems::Start)
        .child(
            Element::container()
                .size(20.0, 10.0)
                .justify_self(AlignSelf::Center),
        );

    let tree = layout(&ui, Size::new(100.0, 50.0));

    assert_eq!(tree.root.children[0].rect.x, 40.0);
}

#[test]
fn grid_percentage_tracks_resolve_against_the_content_box() {
    let ui = Element::grid()
        .size(200.0, 100.0)
        .grid_template_columns([GridTrack::percent(0.25), GridTrack::fr(1.0)])
        .child(Element::container().height(10.0))
        .child(Element::container().height(10.0));

    let tree = layout(&ui, Size::new(200.0, 100.0));

    assert_eq!(tree.root.children[0].rect.width, 50.0);
    assert_eq!(tree.root.children[1].rect.width, 150.0);
}

#[test]
fn scale_resizes_a_subtree_without_reflowing_siblings() {
    let ui = Element::column().size(200.0, 200.0).child(
        Element::container()
            .size(50.0, 40.0)
            .scale(2.0)
            .child(Element::container().size(10.0, 5.0).scale(2.0)),
    );
    let ui = ui.child(Element::container().size(50.0, 20.0));

    let tree = layout(&ui, Size::new(200.0, 200.0));
    let scaled = &tree.root.children[0];
    let nested = &scaled.children[0];

    assert_eq!(scaled.rect, Rect::new(0.0, 0.0, 100.0, 80.0));
    assert_eq!(scaled.scale, Point::splat(2.0));
    assert_eq!(nested.rect, Rect::new(0.0, 0.0, 40.0, 20.0));
    assert_eq!(nested.scale, Point::splat(4.0));
    assert_eq!(tree.root.children[1].rect.y, 40.0);

    let root_scaled = Element::container()
        .size(200.0, 100.0)
        .scale(3.0)
        .child(Element::container().size(10.0, 10.0));
    let tree = layout(&root_scaled, Size::new(200.0, 100.0));
    assert_eq!(tree.root.rect, Rect::new(0.0, 0.0, 200.0, 100.0));
    assert_eq!(tree.root.scale, Point::splat(1.0));
    assert_eq!(tree.root.children[0].rect.width, 10.0);

    let mut invalid = Element::container()
        .size(50.0, 40.0)
        .child(Element::container().size(10.0, 5.0));
    invalid.style.scale = Point::new(f32::NAN, f32::INFINITY);
    let parent = Element::column().child(invalid);
    let tree = layout(&parent, Size::new(200.0, 100.0));
    assert_eq!(tree.root.children[0].rect.width, 50.0);
    assert_eq!(tree.root.children[0].rect.height, 40.0);
    assert_eq!(tree.root.children[0].scale, Point::splat(1.0));
}

#[test]
fn non_uniform_scale_resizes_each_axis_and_composes_through_children() {
    let ui = Element::column().size(200.0, 200.0).child(
        Element::container()
            .size(100.0, 40.0)
            .scale_xy(2.0, 0.5)
            .child(Element::container().size(10.0, 5.0).scale_xy(0.5, 3.0)),
    );
    let ui = ui.child(Element::container().size(50.0, 20.0));

    let tree = layout(&ui, Size::new(200.0, 200.0));
    let scaled = &tree.root.children[0];
    let nested = &scaled.children[0];

    assert_eq!(scaled.rect, Rect::new(0.0, 0.0, 200.0, 20.0));
    assert_eq!(scaled.scale, Point::new(2.0, 0.5));
    assert_eq!(nested.rect, Rect::new(0.0, 0.0, 10.0, 7.5));
    assert_eq!(nested.scale, Point::new(1.0, 1.5));
    assert_eq!(tree.root.children[1].rect.y, 40.0);
}

#[test]
fn non_uniform_scale_uses_the_transform_origin_per_axis() {
    let ui = Element::container().size(200.0, 200.0).child(
        Element::container()
            .size(100.0, 40.0)
            .scale_xy(2.0, 0.5)
            .transform_origin(TransformOrigin::CENTER),
    );
    let tree = layout(&ui, Size::new(200.0, 200.0));

    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(-50.0, 10.0, 200.0, 20.0)
    );
    assert_eq!(tree.root.children[0].scale, Point::new(2.0, 0.5));
}

#[test]
fn non_uniform_parent_scale_scales_child_translation_per_axis() {
    let ui = Element::container().size(100.0, 100.0).child(
        Element::container()
            .size(100.0, 100.0)
            .scale_xy(2.0, 0.5)
            .child(
                Element::container()
                    .size(10.0, 10.0)
                    .translate(Point::new(5.0, 5.0)),
            ),
    );
    let tree = layout(&ui, Size::new(100.0, 100.0));
    let child = &tree.root.children[0].children[0];

    assert_eq!(child.rect, Rect::new(10.0, 2.5, 20.0, 5.0));
    assert_eq!(child.scale, Point::new(2.0, 0.5));
}

#[test]
fn zero_scale_axis_collapses_only_that_axis() {
    let ui = Element::container().child(Element::container().size(100.0, 40.0).scale_xy(0.0, 2.0));
    let tree = layout(&ui, Size::new(200.0, 200.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 0.0, 80.0));
    assert_eq!(tree.root.children[0].scale, Point::new(0.0, 2.0));
}

#[test]
fn negative_scale_mirrors_each_axis_with_positive_sizes() {
    let ui = Element::container().size(100.0, 100.0).child(
        Element::container()
            .size(40.0, 20.0)
            .scale_xy(-1.0, 1.0)
            .child(Element::container().size(10.0, 10.0)),
    );
    let tree = layout(&ui, Size::new(100.0, 100.0));
    let parent = &tree.root.children[0];

    assert_eq!(parent.rect, Rect::new(-40.0, 0.0, 40.0, 20.0));
    assert_eq!(parent.scale, Point::new(-1.0, 1.0));
    assert_eq!(parent.children[0].rect, Rect::new(-10.0, 0.0, 10.0, 10.0));

    let vertical = Element::container()
        .size(100.0, 100.0)
        .child(Element::container().size(20.0, 40.0).scale_xy(1.0, -1.0));
    let tree = layout(&vertical, Size::new(100.0, 100.0));
    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(0.0, -40.0, 20.0, 40.0)
    );
    assert_eq!(tree.root.children[0].scale, Point::new(1.0, -1.0));
}

#[test]
fn negative_scale_mirrors_children_around_the_transform_origin() {
    let ui = Element::container().size(100.0, 100.0).child(
        Element::container()
            .size(40.0, 20.0)
            .scale_xy(-1.0, 1.0)
            .transform_origin(TransformOrigin::CENTER)
            .child(Element::container().size(10.0, 10.0)),
    );
    let tree = layout(&ui, Size::new(100.0, 100.0));
    let parent = &tree.root.children[0];

    assert_eq!(parent.rect, Rect::new(0.0, 0.0, 40.0, 20.0));
    assert_eq!(parent.scale, Point::new(-1.0, 1.0));
    assert_eq!(parent.children[0].rect, Rect::new(30.0, 0.0, 10.0, 10.0));
}

#[test]
fn quarter_turn_rotates_around_the_origin_without_reflowing_siblings() {
    let ui = Element::column()
        .size(200.0, 200.0)
        .child(
            Element::container()
                .size(100.0, 40.0)
                .rotate_quarter_turns(QuarterTurn::Clockwise90)
                .transform_origin(TransformOrigin::CENTER),
        )
        .child(Element::container().size(20.0, 20.0));

    let tree = layout(&ui, Size::new(200.0, 200.0));
    let rotated = &tree.root.children[0];

    assert_eq!(rotated.rect, Rect::new(30.0, -30.0, 40.0, 100.0));
    assert_eq!(rotated.rotation, QuarterTurn::Clockwise90);
    assert_eq!(rotated.scale, Point::splat(1.0));
    assert_eq!(tree.root.children[1].rect.y, 40.0);
}

#[test]
fn quarter_turn_composes_local_scale_and_child_geometry() {
    let ui = Element::container().size(200.0, 200.0).child(
        Element::container()
            .size(100.0, 40.0)
            .scale_xy(2.0, 1.0)
            .rotate_quarter_turns(QuarterTurn::Clockwise90)
            .transform_origin(TransformOrigin::CENTER)
            .translate(Point::new(10.0, 0.0))
            .child(Element::container().size(5.0, 5.0)),
    );

    let tree = layout(&ui, Size::new(200.0, 200.0));
    let parent = &tree.root.children[0];
    let child = &parent.children[0];

    assert_eq!(parent.rect, Rect::new(40.0, -80.0, 40.0, 200.0));
    assert_eq!(parent.scale, Point::new(2.0, 1.0));
    assert_eq!(parent.rotation, QuarterTurn::Clockwise90);
    assert_eq!(child.rect, Rect::new(75.0, -80.0, 5.0, 10.0));
    assert_eq!(child.scale, Point::new(2.0, 1.0));
    assert_eq!(child.rotation, QuarterTurn::Clockwise90);
}

#[test]
fn quarter_turned_popup_keeps_its_rotated_extent() {
    let ui = Element::container().size(300.0, 200.0).child(
        Element::container()
            .size(25.0, 20.0)
            .rotate_quarter_turns(QuarterTurn::Clockwise90)
            .popup(
                Rect::new(100.0, 50.0, 20.0, 20.0),
                Rect::new(0.0, 0.0, 300.0, 200.0),
                PopupPlacement::default(),
            ),
    );
    let tree = layout(&ui, Size::new(300.0, 200.0));
    let popup = &tree.root.children[0];

    assert_eq!(popup.rect, Rect::new(100.0, 74.0, 20.0, 25.0));
    assert_eq!(popup.rotation, QuarterTurn::Clockwise90);
}

#[test]
fn mirrored_popup_keeps_the_placed_rectangle_positive() {
    let ui = Element::container().size(300.0, 200.0).child(
        Element::container()
            .size(25.0, 20.0)
            .scale_xy(-1.0, 1.0)
            .transform_origin(TransformOrigin::CENTER)
            .popup(
                Rect::new(100.0, 50.0, 20.0, 20.0),
                Rect::new(0.0, 0.0, 300.0, 200.0),
                PopupPlacement::default(),
            ),
    );
    let tree = layout(&ui, Size::new(300.0, 200.0));

    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(100.0, 74.0, 25.0, 20.0)
    );
    assert_eq!(tree.root.children[0].scale, Point::new(-1.0, 1.0));
}

#[test]
fn length_resolution_rejects_invalid_numbers() {
    assert_eq!(Length::Auto.resolve(100.0), None);
    assert_eq!(Length::percent(0.25).resolve(200.0), Some(50.0));
    assert_eq!(Length::px(f32::NAN).resolve(100.0), Some(0.0));
    assert_eq!(Length::px(-4.0).resolve(100.0), Some(0.0));
    assert_eq!(Length::percent(f32::INFINITY).resolve(100.0), Some(0.0));
    assert_eq!(Length::percent(0.5).resolve(-20.0), Some(0.0));
}

#[test]
fn popup_places_natural_size_without_reflowing_siblings() {
    let ui = Element::column()
        .size(300.0, 200.0)
        .child(
            Element::container()
                .size(50.0, 30.0)
                .child(Element::container().size(10.0, 10.0))
                .popup(
                    Rect::new(100.0, 50.0, 20.0, 20.0),
                    Rect::new(0.0, 0.0, 300.0, 200.0),
                    PopupPlacement::default(),
                ),
        )
        .child(Element::container().size(20.0, 10.0));

    let tree = layout(&ui, Size::new(300.0, 200.0));
    let popup = &tree.root.children[0];
    assert_eq!(popup.rect, Rect::new(100.0, 74.0, 50.0, 30.0));
    assert_eq!(popup.children[0].rect, Rect::new(100.0, 74.0, 10.0, 10.0));
    assert_eq!(tree.root.children[1].rect, Rect::new(0.0, 0.0, 20.0, 10.0));
}

#[test]
fn popup_flips_and_uses_scaled_size_for_placement() {
    let ui = Element::column().size(300.0, 200.0).child(
        Element::container().size(25.0, 20.0).scale(2.0).popup(
            Rect::new(250.0, 180.0, 20.0, 10.0),
            Rect::new(0.0, 0.0, 300.0, 200.0),
            PopupPlacement::default(),
        ),
    );
    let tree = layout(&ui, Size::new(300.0, 200.0));
    let popup = &tree.root.children[0];

    assert_eq!(popup.rect, Rect::new(242.0, 136.0, 50.0, 40.0));
    assert_eq!(popup.scale, Point::splat(2.0));
}

#[test]
fn popup_placement_accounts_for_a_scaled_ancestor() {
    let ui = Element::container().size(300.0, 200.0).child(
        Element::container().size(100.0, 100.0).scale(2.0).child(
            Element::container().size(20.0, 10.0).popup(
                Rect::new(100.0, 100.0, 10.0, 10.0),
                Rect::new(0.0, 0.0, 300.0, 200.0),
                PopupPlacement::default(),
            ),
        ),
    );
    let tree = layout(&ui, Size::new(300.0, 200.0));
    let popup = &tree.root.children[0].children[0];

    assert_eq!(popup.rect, Rect::new(100.0, 114.0, 40.0, 20.0));
    assert_eq!(popup.scale, Point::splat(2.0));
}

#[test]
fn root_popup_placement_is_ignored() {
    let ui = Element::container().size(200.0, 100.0).popup(
        Rect::new(150.0, 80.0, 10.0, 10.0),
        Rect::new(0.0, 0.0, 200.0, 100.0),
        PopupPlacement::default(),
    );
    let tree = layout(&ui, Size::new(200.0, 100.0));
    assert_eq!(tree.root.rect, Rect::new(0.0, 0.0, 200.0, 100.0));
}

#[test]
fn transform_origin_anchors_scaling_without_reflowing_siblings() {
    let ui = Element::column().size(200.0, 200.0).child(
        Element::container()
            .size(100.0, 40.0)
            .scale(0.5)
            .transform_origin(TransformOrigin::CENTER),
    );
    let ui = ui.child(Element::container().size(20.0, 20.0));

    let tree = layout(&ui, Size::new(200.0, 200.0));
    let scaled = &tree.root.children[0];

    assert_eq!(scaled.rect, Rect::new(25.0, 10.0, 50.0, 20.0));
    assert_eq!(scaled.scale, Point::splat(0.5));
    assert_eq!(tree.root.children[1].rect.y, 40.0);

    let bottom_right = Element::container().size(100.0, 40.0).child(
        Element::container()
            .size(100.0, 40.0)
            .scale(0.5)
            .transform_origin(TransformOrigin::new(1.0, 1.0)),
    );
    let tree = layout(&bottom_right, Size::new(100.0, 40.0));
    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(50.0, 20.0, 50.0, 20.0)
    );
}

#[test]
fn transform_origin_composes_through_nested_scales() {
    let ui = Element::container().size(100.0, 100.0).child(
        Element::container()
            .size(100.0, 100.0)
            .scale(0.5)
            .transform_origin(TransformOrigin::CENTER)
            .child(
                Element::container()
                    .size(20.0, 20.0)
                    .scale(2.0)
                    .transform_origin(TransformOrigin::CENTER),
            ),
    );
    let tree = layout(&ui, Size::new(100.0, 100.0));
    let parent = &tree.root.children[0];
    let child = &parent.children[0];

    assert_eq!(parent.rect, Rect::new(25.0, 25.0, 50.0, 50.0));
    assert_eq!(child.rect, Rect::new(20.0, 20.0, 20.0, 20.0));
    assert_eq!(child.scale, Point::splat(1.0));
}

#[test]
fn transform_origin_is_ignored_at_unit_scale_and_for_invalid_values() {
    let centered = Element::container().size(100.0, 40.0).child(
        Element::container()
            .size(100.0, 40.0)
            .transform_origin(TransformOrigin::CENTER),
    );
    let tree = layout(&centered, Size::new(100.0, 40.0));
    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 100.0, 40.0));

    let invalid = TransformOrigin::new(f32::NAN, f32::INFINITY);
    let invalid_element = Element::container().child(
        Element::container()
            .size(100.0, 40.0)
            .scale(2.0)
            .transform_origin(invalid),
    );
    let tree = layout(&invalid_element, Size::new(100.0, 40.0));
    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 0.0, 200.0, 80.0));
}

#[test]
fn a_non_finite_style_translation_leaves_the_subtree_finite() {
    let mut child = Element::container().size(20.0, 20.0);
    // The builder sanitizes, a direct field assignment does not.
    child.style.translate = Point::new(f32::NAN, 5.0);
    let ui = Element::container().size(100.0, 100.0).child(child);

    let tree = layout(&ui, Size::new(100.0, 100.0));

    assert_eq!(tree.root.children[0].rect, Rect::new(0.0, 5.0, 20.0, 20.0));
}

#[test]
fn transform_origin_composes_with_translation_and_parent_padding() {
    let ui = Element::container().padding(10.0).child(
        Element::container()
            .size(100.0, 40.0)
            .scale(0.5)
            .transform_origin(TransformOrigin::CENTER)
            .translate(Point::new(5.0, 5.0)),
    );
    let tree = layout(&ui, Size::new(200.0, 200.0));

    assert_eq!(
        tree.root.children[0].rect,
        Rect::new(40.0, 25.0, 50.0, 20.0)
    );
}
