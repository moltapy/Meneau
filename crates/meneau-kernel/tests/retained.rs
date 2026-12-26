use meneau_kernel::*;
fn window() -> Kernel {
    Kernel::new(WindowKey(1), Size::new(640., 360.))
}
fn desc(kind: WidgetKind, k: u64) -> NodeDesc {
    let mut d = NodeDesc::new(kind);
    d.key = Some(k);
    d.style.size = taffy::Size {
        width: taffy::Dimension::length(40.),
        height: taffy::Dimension::length(20.),
    };
    d.props.fill = Color::WHITE;
    d.props.hover = Some(Color::BLACK);
    d.props.action = Some(k);
    d
}
fn install(k: &mut Kernel, keys: &[u64], kind: WidgetKind) -> NodeId {
    let mut a = DescriptionArena::default();
    let children = keys
        .iter()
        .map(|&x| a.push(desc(kind, x), []))
        .collect::<Vec<_>>();
    let mut d = NodeDesc::new(WidgetKind::Container);
    d.style.size = taffy::Size {
        width: taffy::Dimension::length(640.),
        height: taffy::Dimension::length(360.),
    };
    let root = a.push(d, children);
    k.project(&a, root, false).unwrap()
}
fn commit(k: &mut Kernel) -> CommittedFrame {
    let f = k.prepare_frame().unwrap();
    assert!(k.acknowledge_frame(f.token));
    f
}
#[test]
fn composed_primitives_keep_canvas_order_resources_and_window_identity() {
    use meneau_kernel::core::{Scene, SceneCommand, SceneTextRun};
    let mut k = window();
    let root = install(&mut k, &[1, 2], WidgetKind::Button);
    commit(&mut k);
    let a = k.child_by_key(root, 1).unwrap();
    let b = k.child_by_key(root, 2).unwrap();
    let mut other = window();
    let foreign = install(&mut other, &[1], WidgetKind::Button);
    commit(&mut other);
    let mut art = Scene::new();
    art.push_clip(Rect::new(0., 0., 100., 100.));
    let text = art.push_text(SceneTextRun::new(
        Rect::new(0., 0., 10., 10.),
        "X",
        Color::WHITE,
    ));
    art.pop_clip();
    let out = k.compose(&art, &[(1, a), (1, foreign), (2, b), (9, a)]);
    assert!(matches!(
        out.commands(),
        [
            SceneCommand::PushClip { .. },
            SceneCommand::FillRect { .. },
            SceneCommand::Text { .. },
            SceneCommand::FillRect { .. },
            SceneCommand::PopClip
        ]
    ));
    assert_eq!(out.text(text), art.text(text));
    assert_eq!(art.len(), 3);
    install(&mut k, &[1], WidgetKind::Button);
    commit(&mut k);
    assert_eq!(art, k.compose(&art, &[(0, b)]));
}

#[test]
fn keyed_reorder_and_remount() {
    let mut k = window();
    let root = install(&mut k, &[1, 2, 3, 4], WidgetKind::Button);
    commit(&mut k);
    let id = k.node(root).unwrap().children[1];
    let n = k.node(id).unwrap();
    let saved = (n.mount, n.semantic);
    assert_eq!(k.press(Point::new(45., 5.)), Some(id));
    assert!(k.begin_ime(saved.0));
    install(&mut k, &[1, 3, 2, 4], WidgetKind::Button);
    let f = commit(&mut k);
    assert_eq!(k.node(root).unwrap().children[2], id);
    assert_eq!(k.resolve(saved.1), Some(id));
    assert_eq!(k.node(id).unwrap().mount, saved.0);
    assert_eq!(k.capture(), Some(id));
    assert_eq!(k.focus(), Some(id));
    assert_eq!(f.accessibility.focus.0, saved.1.0.get());
    assert_eq!(k.node(id).unwrap().bounds.x, 80.);
    install(&mut k, &[1, 3, 2, 4], WidgetKind::Text);
    let f = commit(&mut k);
    assert!(f.removed.contains(&saved.1));
    assert!(k.node(id).is_none());
    assert!(k.resolve(saved.1).is_none());
    assert_eq!(k.focus(), Some(root));
    assert!(k.capture().is_none());
    assert!(!k.finish_ime(saved.0));
    assert_eq!(k.deliver(saved.0), None);
    let mut other = window();
    let r = install(&mut other, &[1, 2, 3, 4], WidgetKind::Button);
    assert_ne!(root, r);
    assert!(other.node(root).is_none());
    assert!(!other.is_mount_alive(saved.0));
}
#[test]
fn unchanged_hover_does_not_request_frames_or_accumulate_transactions() {
    let mut k = window();
    let root = install(&mut k, &[1], WidgetKind::Button);
    let id = k.node(root).unwrap().children[0];
    commit(&mut k);
    assert!(!k.has_pending_changes());
    k.hover(Some(id));
    assert!(k.has_pending_changes());
    commit(&mut k);
    for _ in 0..10_000 {
        k.hover(Some(id));
    }
    assert!(!k.has_pending_changes());
    assert!(commit(&mut k).trace.diagnostics.transactions.is_empty());
    k.hover(None);
    assert!(k.has_pending_changes());
    let frame = k.prepare_frame().unwrap();
    assert!(k.retry_frame(frame.token));
    assert!(k.has_pending_changes());
    commit(&mut k);
    assert!(!k.has_pending_changes());
    k.request_accessibility_snapshot();
    assert!(k.has_pending_changes());
}
#[test]
fn hover_focus_and_intervening_damage() {
    let mut k = window();
    let root = install(&mut k, &[1, 2, 3, 4], WidgetKind::Button);
    let first = commit(&mut k);
    assert!(first.damage.is_full());
    let ids = k.node(root).unwrap().children.clone();
    k.hover(Some(ids[0]));
    let f = k.prepare_frame().unwrap();
    assert!(!f.damage.is_full());
    assert!(!k.acknowledge_frame(first.token));
    assert!(k.prepare_frame().is_none());
    k.hover(Some(ids[1]));
    k.set_focus(Some(ids[1]));
    assert!(k.retry_frame(f.token));
    assert!(!k.retry_frame(f.token));
    assert_eq!(k.presented(), 1);
    let next = commit(&mut k);
    let d = &next.trace.diagnostics;
    assert_eq!(
        (
            d.regions_reprojected,
            d.nodes_reconciled,
            d.nodes_laid_out,
            d.layout_passes,
            d.paint_slots_patched
        ),
        (0, 0, 0, 0, 2)
    );
    assert_eq!(next.damage.bounds(), Some(Rect::new(0., 0., 80., 20.)));
    assert!(next.accessibility.nodes.is_empty());
    assert!(commit(&mut k).damage.is_none());
}
#[test]
fn duplicate_keys_are_atomic_and_versions_skip_build() {
    let mut k = window();
    let root = install(&mut k, &[1], WidgetKind::Button);
    commit(&mut k);
    let id = k.node(root).unwrap().children[0];
    let mut a = DescriptionArena::default();
    let x = a.push(desc(WidgetKind::Button, 2), []);
    let y = a.push(desc(WidgetKind::Button, 2), []);
    let bad = a.push(NodeDesc::new(WidgetKind::Container), [x, y]);
    assert_eq!(
        k.project(&a, bad, false),
        Err(ProjectionError::DuplicateKey)
    );
    assert!(k.node(id).is_some());
    k.project_region(id, RegionId(1), Some(DataVersion(1)), false, |a| {
        a.push(desc(WidgetKind::Button, 1), [])
    })
    .unwrap();
    commit(&mut k);
    k.project_region(
        id,
        RegionId(1),
        Some(DataVersion(1)),
        false,
        |_| unreachable!(),
    )
    .unwrap();
    let d = commit(&mut k).trace.diagnostics;
    assert_eq!(d.nodes_reconciled, 0);
    assert!(!d.regions[0].projected);
}
#[test]
fn route_selection_and_viewport_updates() {
    let mut k = window();
    let root = install(&mut k, &[1], WidgetKind::Editor);
    commit(&mut k);
    let id = k.node(root).unwrap().children[0];
    let target_node = accesskit::NodeId::from(k.node(id).unwrap().semantic.0.get());
    let p = accesskit::TextPosition {
        node: target_node,
        character_index: 0,
    };
    let request = accesskit::ActionRequest {
        target_node,
        target_tree: accesskit::TreeId::ROOT,
        action: accesskit::Action::SetTextSelection,
        data: Some(accesskit::ActionData::SetTextSelection(
            accesskit::TextSelection {
                anchor: p,
                focus: p,
            },
        )),
    };
    assert_eq!(k.accessibility_action(&request).unwrap().target, id);
    install(&mut k, &[1], WidgetKind::Viewport);
    commit(&mut k);
    assert!(k.accessibility_action(&request).is_none());
    let id = k.node(root).unwrap().children[0];
    for _ in 0..20 {
        assert!(k.mark_viewport_dirty(id));
    }
    let d = commit(&mut k).trace.diagnostics;
    assert_eq!(d.transactions.len(), 1);
    assert_eq!(d.paint_slots_patched, 1);
    assert_eq!(d.regions_reprojected, 0);
}

#[test]
fn caret_and_region_positions() {
    let mut k = window();
    let root = install(&mut k, &[1, 2], WidgetKind::Editor);
    commit(&mut k);
    let id = k.node(root).unwrap().children[1];
    k.set_caret(id, Some(Rect::new(5., 2., 1., 14.)));
    commit(&mut k);
    k.tick_caret_blink(id);
    let f = commit(&mut k);
    assert_eq!(f.damage.bounds(), Some(Rect::new(45., 2., 1., 14.)));
    let d = f.trace.diagnostics;
    assert_eq!(
        (d.nodes_laid_out, d.text_measurements, d.regions_reprojected),
        (0, 0, 0)
    );
    let first = k.node(root).unwrap().children[0];
    k.project_region(first, RegionId(5), None, false, |a| {
        let mut d = desc(WidgetKind::Editor, 1);
        d.style.size.width = taffy::Dimension::length(60.);
        a.push(d, [])
    })
    .unwrap();
    let f = commit(&mut k);
    assert_eq!(f.trace.diagnostics.nodes_reconciled, 1);
    assert_eq!(k.node(id).unwrap().bounds.x, 60.);
    assert_eq!(f.accessibility.nodes.len(), 2);
    assert_eq!(
        k.project_region(first, RegionId(5), None, false, |a| a
            .push(desc(WidgetKind::Button, 2), [])),
        Err(ProjectionError::DuplicateKey)
    );
}
#[test]
fn scroll_updates_local_hits_and_semantics() {
    let mut k = window();
    let mut a = DescriptionArena::default();
    let mut d = desc(WidgetKind::Viewport, 1);
    d.style.flex_shrink = 0.;
    d.props.transform = core::kurbo::Affine::translate((3., 2.));
    let child = a.push(d, []);
    let root = a.push(desc(WidgetKind::Scroll, 2), [child]);
    let id = k.project(&a, root, false).unwrap();
    commit(&mut k);
    let target = k.node(id).unwrap().children[0];
    assert!(k.apply_scroll_delta(id, 6.));
    let f = commit(&mut k);
    assert_eq!(f.trace.diagnostics.layout_passes, 0);
    assert_eq!(k.hit_test(Point::new(6., 2.)), Some(target));
    assert_eq!(
        k.local_point(target, Point::new(6., 2.)),
        Some(Point::new(3., 6.))
    );
    assert_eq!(k.press(Point::new(6., 2.)), Some(target));
    assert!(k.release(Point::new(80., 90.)).is_none());
    assert_eq!(k.capture(), None);
}

#[test]
fn keyboard_navigation_and_cancel() {
    let mut k = window();
    let root = install(&mut k, &[1, 2, 3], WidgetKind::Button);
    commit(&mut k);
    let children = k.node(root).unwrap().children.clone();
    k.key(&core::InputKey::Tab, false);
    assert_eq!(k.focus(), Some(children[0]));
    k.key(&core::InputKey::Tab, true);
    assert_eq!(k.focus(), Some(children[2]));
    assert_eq!(
        k.key(&core::InputKey::Enter, false).unwrap().action,
        Some(3)
    );
    k.press(Point::new(1., 1.));
    k.key(&core::InputKey::Escape, false);
    assert!(k.capture().is_none());
    let d = commit(&mut k).trace.diagnostics;
    assert_eq!((d.nodes_reconciled, d.nodes_laid_out), (0, 0));
}

#[test]
fn decorative_text_and_press_resolve_the_same_owner() {
    for (action, disabled) in [(None, false), (Some(2), false), (None, true)] {
        let mut k = window();
        let mut a = DescriptionArena::default();
        let mut label = desc(WidgetKind::Text, 2);
        label.props.action = action;
        label.props.hover = None;
        let child = a.push(label, []);
        let mut button = desc(WidgetKind::Button, 1);
        button.props.disabled = disabled;
        let button = a.push(button, [child]);
        let root = k.project(&a, button, true).unwrap();
        commit(&mut k);
        let pt = Point::new(3., 3.);
        let leaf = k.node(root).unwrap().children[0];
        assert_eq!(k.hit_test(pt), Some(leaf));
        k.hover(Some(leaf));
        let f = commit(&mut k);
        assert_eq!(f.trace.diagnostics.layout_passes, 0);
        let hovered = k.scene().iter_commands().any(|cmd| {
            matches!(
                cmd,
                core::SceneCommand::FillRect {
                    color: Color::BLACK,
                    ..
                }
            )
        });
        assert_eq!(hovered, action.is_none() && !disabled);
        assert_eq!(
            k.press(pt),
            if disabled {
                None
            } else if action.is_some() {
                Some(leaf)
            } else {
                Some(root)
            }
        );
    }
}
