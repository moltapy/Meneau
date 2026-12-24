//! Cross-layer acceptance probes use the same components and receipts as native windows.
#![forbid(unsafe_code)]
use meneau::{
    kernel::*,
    render::CpuRenderer,
    text::CosmicTextEngine,
    view::{Region, ViewBuilder},
    widgets::{VirtualListSource, project_rows},
};
fn committed(k: &mut Kernel) -> CommittedFrame {
    let f = k.prepare_frame().unwrap();
    assert!(k.acknowledge_frame(f.token));
    f
}
fn window(key: u64) -> Kernel {
    Kernel::new(WindowKey(key), Size::new(360., 240.))
}
fn panel(k: &mut Kernel) -> [NodeId; 3] {
    let mut a = DescriptionArena::default();
    let children = [1, 2, 3].map(|i| {
        let mut d = NodeDesc::new(WidgetKind::Button);
        d.key = Some(i);
        d.style.size = taffy::Size {
            width: taffy::Dimension::length(90.),
            height: taffy::Dimension::length(44.),
        };
        d.props.fill = Color::WHITE;
        d.props.hover = Some(Color::BLACK);
        d.region = Some((RegionId(i), DataVersion(0)));
        a.push(d, [])
    });
    let root = a.push(NodeDesc::new(WidgetKind::Container), children);
    let root = k.project(&a, root, false).unwrap();
    committed(k);
    k.node(root)
        .unwrap()
        .children
        .as_slice()
        .try_into()
        .unwrap()
}
#[test]
fn hover_and_retried_damage_match_full_reference() {
    let mut k = window(1);
    let ids = panel(&mut k);
    let mut engine = CosmicTextEngine::new();
    let mut cpu = CpuRenderer::new(360, 240).unwrap();
    let mut visible = cpu
        .render(&k.scene(), &mut engine)
        .unwrap()
        .pixels()
        .to_vec();
    k.hover(Some(ids[0]));
    let dropped = k.prepare_frame().unwrap();
    assert!(k.retry_frame(dropped.token));
    k.hover(Some(ids[1]));
    let f = committed(&mut k);
    assert_eq!(f.damage.bounds(), Some(Rect::new(0., 0., 180., 44.)));
    let full = cpu.render(&k.scene(), &mut engine).unwrap();
    for rect in f.damage.rectangles() {
        for y in rect.y as usize..rect.bottom() as usize {
            let start = (y * 360 + rect.x as usize) * 4;
            let end = (y * 360 + rect.right() as usize) * 4;
            visible[start..end].copy_from_slice(&full.pixels()[start..end]);
        }
    }
    assert_eq!(visible.as_slice(), full.pixels());
    assert!(committed(&mut k).damage.is_none());
    for i in 0..600 {
        k.hover(Some(ids[i % 3]));
        let d = committed(&mut k).trace.diagnostics;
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
    }
    println!("600 hover transitions, 0 projections, 0 layouts, retry pixel delta 0");
}
#[test]
fn synchronized_regions_do_not_project_other_documents() {
    for key in [1, 2] {
        let mut k = window(key);
        let ids = panel(&mut k);
        for v in 1..=120 {
            for (index, id) in ids.into_iter().enumerate() {
                let version = if index == 0 { v } else { 0 };
                k.project_region(
                    id,
                    RegionId(index as u64 + 1),
                    Some(DataVersion(version)),
                    false,
                    |a| {
                        assert_eq!(index, 0);
                        let mut d = NodeDesc::new(WidgetKind::Button);
                        d.key = Some(1);
                        d.props.text = format!("revision {v}").into();
                        a.push(d, [])
                    },
                )
                .unwrap();
            }
            let d = committed(&mut k).trace.diagnostics;
            assert_eq!(d.regions_reprojected, 1);
            assert_eq!(
                d.regions.iter().map(|r| r.projected).collect::<Vec<_>>(),
                [true, false, false]
            );
        }
    }
    println!("240 document projections, 480 skipped regions");
}
#[test]
fn preview_lifetime_does_not_replace_main_nodes() {
    let mut k = window(1);
    let ids = panel(&mut k);
    k.set_focus(Some(ids[1]));
    committed(&mut k);
    let snapshot = |k: &Kernel| {
        let root = k.root().unwrap();
        std::iter::once(root)
            .chain(k.node(root).unwrap().children.iter().copied())
            .map(|id| {
                let n = k.node(id).unwrap();
                (id, n.semantic, n.mount)
            })
            .collect::<Vec<_>>()
    };
    let original = snapshot(&k);
    for _ in 0..100 {
        let mut other = window(2);
        panel(&mut other);
        assert!(other.node(ids[0]).is_none());
        drop(other);
        assert_eq!(panel(&mut k), ids);
        assert_eq!(k.focus(), Some(ids[1]));
        assert_eq!(snapshot(&k), original);
    }
    println!("100 preview cycles, 0 identity or focus changes");
}
struct Rows;
impl VirtualListSource<()> for Rows {
    fn row_count(&self) -> usize {
        100_000
    }
    fn item_key(&self, i: usize) -> u64 {
        i as u64
    }
    fn summary(&self, i: usize) -> Option<String> {
        (i < self.row_count()).then(|| format!("row {i}"))
    }
    fn project_item(&self, i: usize, ui: &mut ViewBuilder<'_, ()>) -> Node {
        ui.keyed_button(self.item_key(i), &self.summary(i).unwrap(), ())
    }
}
#[test]
fn virtual_table_is_bounded() {
    let mut k = window(1);
    let mut region = Region::<()>::new(RegionId(1), None);
    let mut high = 0;
    for first in (0..100_000).step_by(40).chain([99_999]) {
        let id = region
            .project(&mut k, Some(DataVersion(first as u64)), |ui| {
                let rows = project_rows(&Rows, ui, first, 40, 3);
                ui.stack(true, rows)
            })
            .unwrap();
        committed(&mut k);
        let n = k.node(id).unwrap().children.len();
        assert_eq!(k.node_count(), 1 + n);
        high = high.max(n);
        assert!(n <= 46);
    }
    assert_eq!(high, 46);
    println!("100000 rows, peak {high} active rows");
}

#[test]
fn application_controls_and_typography() {
    use meneau::{
        core::{BoxShadow, LinearGradient},
        prelude::{Icon, WidgetExt},
        theme::Theme,
    };
    let mut k = window(1);
    let mut region = Region::new(RegionId(1), None);
    for theme in [Theme::light(), Theme::dark()] {
        region.set_theme(theme);
        let root = region
            .project(&mut k, Some(DataVersion(1)), |ui| {
                let button = ui
                    .button("Play all")
                    .icon(Icon::Play)
                    .height(40)
                    .padding_x(20)
                    .rounded_full()
                    .primary()
                    .pressed_bg(Color::BLACK)
                    .on_click(7);
                let line = ui
                    .rich_text()
                    .font_size(16)
                    .span("let ", Color::rgb(255, 0, 0))
                    .span("x", Color::rgb(0, 255, 0))
                    .build();
                let off = ui.button("Off").disabled(true).on_click(8);
                ui.row([button, line, off]).center().build()
            })
            .unwrap();
        committed(&mut k);
        let ids = k.node(root).unwrap().children.clone();
        let b = ids[0];
        let rect = k.node(b).unwrap().bounds;
        assert_eq!(rect.height, 40.);
        assert!(rect.width > 60.);
        assert_eq!(k.props(b).unwrap().fill, theme.accent);
        assert!(k.scene().iter_commands().any(
            |c| matches!(c,core::SceneCommand::FillPath{color,..} if *color==theme.on_accent)
        ));
        let icon = k.node(b).unwrap().children[0];
        let artwork = k.node(icon).unwrap().bounds;
        let point = Point::new(
            artwork.x + artwork.width * 0.5,
            artwork.y + artwork.height * 0.5,
        );
        assert_eq!(k.hit_test(point), Some(icon));
        assert_eq!(k.press(point), Some(b));
        let click = k.release(point).unwrap();
        assert_eq!(region.take_action(&k, &click), Some(7));
        let label = k.node(b).unwrap().children[1];
        let l = k.node(label).unwrap().bounds;
        let pt = Point::new(l.x + 2., l.y + 3.);
        assert_eq!(k.press(pt), Some(b));
        let d = committed(&mut k).trace.diagnostics;
        assert_eq!((d.layout_passes, d.regions_reprojected), (0, 0));
        assert!(k.scene().iter_commands().any(|cmd| matches!(
            cmd,
            core::SceneCommand::FillRect {
                color: Color::BLACK,
                radius: [20., 20.],
                ..
            }
        )));
        let click = k.release(pt).unwrap();
        assert_eq!(region.take_action(&k, &click), Some(7));
        assert_eq!(k.key(&core::InputKey::Space, false).unwrap().target, b);
        let q = accesskit::ActionRequest {
            action: accesskit::Action::Click,
            target_tree: accesskit::TreeId::ROOT,
            target_node: accesskit::NodeId(k.node(b).unwrap().semantic.0.get()),
            data: None,
        };
        let delivery = k.accessibility_action(&q).unwrap();
        assert_eq!(region.take_action(&k, &delivery), Some(7));
        let off = k.node(ids[2]).unwrap().bounds;
        assert!(k.press(Point::new(off.x + 2., off.y + 3.)).is_none());
        assert!(!k.set_focus(Some(ids[2])));
        committed(&mut k);
        let scene = k.scene();
        let text = scene
            .texts()
            .iter()
            .find(|r| r.text.as_ref() == "let x")
            .unwrap();
        assert_eq!(text.spans.len(), 2);
        assert_eq!(text.spans[1].range, 4..5);
        assert!(k.semantic_snapshot().contains("Play all"));
        let mut fonts = CosmicTextEngine::new();
        for scale in [1., 1.5, 2.] {
            let im = meneau::render::retained_image(
                &k.scene().into_scaled(scale),
                (360. * scale) as u16,
                (240. * scale) as u16,
                &mut fonts,
            )
            .unwrap();
            assert!(
                im.pixels()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[0] > 220 && p[1] < 20 && p[3] > 80)
            );
            assert!(
                im.pixels()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[1] > 220 && p[0] < 20 && p[3] > 80)
            );
        }
    }
    let mut fonts = CosmicTextEngine::new();
    let root = region
        .project(&mut k, None, |ui| {
            let a = ui
                .text("Cafe\u{301} 🧑‍💻 long text")
                .width(46)
                .ellipsis()
                .build();
            let b = ui
                .button("OK")
                .gradient(
                    LinearGradient::new(Point::new(0., 0.), Point::new(1., 0.))
                        .with_stop(0., Color::BLACK)
                        .with_stop(1., Color::WHITE),
                )
                .shadow(BoxShadow::new(Color::BLACK, Point::new(0., 3.), 4., 0.))
                .build();
            let c = ui.slider(0.5).name("Volume").on_change(10);
            ui.column([a, b, c]).build()
        })
        .unwrap();
    committed(&mut k);
    let scene = k.scene();
    assert!(scene.texts()[0].text.ends_with('…'));
    assert!(!scene.texts()[0].text.ends_with("e…"));
    assert!(k.semantic_snapshot().contains("long text"));
    let _ = meneau::render::retained_image(&scene, 360, 240, &mut fonts).unwrap();
    let range = k.node(root).unwrap().children[2];
    let rect = k.node(range).unwrap().bounds;
    assert_eq!(
        k.slider_fraction(range, Point::new(rect.x + rect.width / 2., rect.y)),
        Some(0.5)
    );
    assert!(k.set_slider_fraction(range, 0.25));
    let d = committed(&mut k).trace.diagnostics;
    assert_eq!(
        (
            d.regions_reprojected,
            d.layout_passes,
            d.paint_slots_patched
        ),
        (0, 0, 1)
    );
}

#[test]
fn field_layout_and_height_cache() {
    use meneau::editor::{Motion, RawByteOffset as Byte, TextBuffer};
    use meneau::widgets::{RowHeights, TextArea};
    let mut b = TextBuffer::new(DocumentId(1), "ab\r\n界e\u{301}x".into());
    b.navigate(Motion::Last, false);
    b.navigate(Motion::Left, true);
    let measure = |t: &str| meneau::text::grapheme_indices(t).count() as f32 * 10.;
    let field = TextArea::new(&b, Rect::new(0., 0., 20., 60.), 20.);
    let layout = field.layout(measure);
    assert_eq!(layout.rows.len(), 3);
    assert_eq!(layout.rows[1].text, "界e\u{301}");
    assert!(layout.rows[2].selection.is_some());
    assert_eq!(
        layout.hit(Point::new(0., 25.), |_, _| Byte(0)),
        Some(Byte(4))
    );
    let mut k = window(1);
    let mut region = Region::<()>::new(RegionId(1), None);
    let id = region
        .project(&mut k, None, |ui| field.build(ui, &layout, 1))
        .unwrap();
    k.set_focus(Some(id));
    k.set_caret(id, layout.caret);
    committed(&mut k);
    assert_eq!(k.press(Point::new(4., 8.)), Some(id));
    let mut cache = RowHeights::default();
    cache.sync(3, 1, |i| [12., 24., 18.][i]);
    assert_eq!(cache.visible(12., 24.), 1..2);
    cache.sync(4, 1, |i| {
        assert_eq!(i, 3);
        10.
    });
    cache.sync(4, 1, |_| unreachable!());
    assert_eq!(cache.total(), 64.);
    cache.invalidate_from(2);
    cache.sync(3, 1, |_| 8.);
    assert_eq!(cache.total(), 44.);
}

#[test]
fn localized_text_patch_requires_fixed_geometry() {
    use meneau::widgets::WidgetExt;
    let mut k = window(4);
    let mut r = Region::<()>::new(RegionId(2), None);
    let root = r
        .project(&mut k, None, |ui| {
            let a = ui
                .text("00:00")
                .key(7)
                .at(Rect::new(0., 0., 60., 22.))
                .build();
            let b = ui.text("value").key(9).build();
            ui.row([a, b]).build()
        })
        .unwrap();
    committed(&mut k);
    let id = k.child_by_key(root, 7).unwrap();
    assert!(!k.set_fixed_text(k.child_by_key(root, 9).unwrap(), "x"));
    assert!(k.set_fixed_text(id, "00:01"));
    let d = committed(&mut k).trace.diagnostics;
    assert_eq!(
        (d.nodes_reconciled, d.nodes_laid_out, d.paint_slots_patched),
        (0, 0, 1)
    );
    assert!(k.semantic_snapshot().contains("00:01"));
    assert!(k.scene().texts().iter().any(|v| v.text.as_ref() == "00:01"));
}

#[cfg(all(feature = "devtools", feature = "window", any(windows, unix)))]
#[test]
#[ignore = "requires an interactive desktop"]
fn external_timeline_presents_production_sample() {
    use std::{process::Command, time::Duration};
    let name = format!("frames-{}", std::process::id());
    let server = meneau::desktop::ipc::Server::listen(&name, 10).unwrap();
    let mut k = window(3);
    let buttons = panel(&mut k);
    k.hover(Some(buttons[1]));
    k.resize(Size::new(366., 240.));
    let frame = committed(&mut k);
    server.observe_workspace(&k, &frame.trace);
    let mut child = Command::new(env!("CARGO_BIN_EXE_meneau-inspector"))
        .args([name.as_str(), "--smoke", "--tree"])
        .spawn()
        .unwrap();
    for _ in 0..200 {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("inspector did not present a sample");
}

#[test]
fn nested_layout_local_theme_and_interruptible_motion() {
    use meneau::{
        theme::{Metrics, Theme},
        widgets::{Icon, WidgetExt},
    };
    use std::{cell::Cell, rc::Rc, time::Duration};
    struct Clock(Rc<Cell<u64>>);
    impl KernelClock for Clock {
        fn elapsed(&self) -> Duration {
            Duration::from_millis(self.0.get())
        }
    }
    let time = Rc::new(Cell::new(0));
    let mut k = window(1);
    k.set_clock(Clock(time.clone()));
    let mut region = Region::<u64>::new(RegionId(2), None);
    let mut theme = Theme::light();
    theme.metrics = Metrics::COMPACT;
    theme.metrics.motion_ms = 100;
    theme.toggle();
    assert_eq!(theme.metrics.height, 28);
    region.set_theme(theme);
    let root = region
        .project(&mut k, None, |ui| {
            ui.column([
                ui.row([
                    ui.icon(Icon::Check, 14, Color::WHITE).build(),
                    ui.text("Title").bold().build(),
                    ui.spacer(),
                    ui.button("Go")
                        .key(3)
                        .fill(Color::BLACK)
                        .hover_bg(Color::WHITE)
                        .transition()
                        .on_click(3),
                ])
                .key(1)
                .align_center()
                .full_width()
                .build(),
                ui.themed(Theme::light(), |local| {
                    local
                        .grid(2, [local.text("A").build(), local.text("B").build()])
                        .key(2)
                        .build()
                }),
            ])
            .width(340)
            .padding(10)
            .gap(8)
            .background(ui.theme().background)
            .build()
        })
        .unwrap();
    committed(&mut k);
    let row = k.child_by_key(root, 1).unwrap();
    let id = k.child_by_key(row, 3).unwrap();
    let b = k.node(id).unwrap().bounds;
    assert_eq!(b.height, 28.);
    assert!(b.x > 190.);
    let grid = k.child_by_key(root, 2).unwrap();
    let cols = &k.node(grid).unwrap().children;
    assert_eq!(k.props(cols[0]).unwrap().ink, Theme::light().text);
    assert!(k.node(cols[1]).unwrap().bounds.x > 150.);
    k.hover(Some(id));
    committed(&mut k);
    assert!(k.has_transitions());
    time.set(50);
    let d = committed(&mut k).trace.diagnostics;
    assert_eq!(
        (
            d.paint_slots_patched,
            d.layout_passes,
            d.regions_reprojected
        ),
        (1, 0, 0)
    );
    assert!(k.scene().iter_commands().any(
        |c| matches!(c,core::SceneCommand::FillRect{color,rect,..} if *rect==b && color.r==128)
    ));
    k.hover(None);
    committed(&mut k);
    time.set(150);
    committed(&mut k);
    assert!(!k.has_transitions());
    assert!(k.scene().iter_commands().any(|c|matches!(c,core::SceneCommand::FillRect{color,rect,..} if *rect==b && *color==Color::BLACK)));
}

#[test]
fn bounded_shared_images_keep_live_scenes_valid() {
    use meneau::widgets::{ImageCache, WidgetExt};
    let mut cache = ImageCache::new(8);
    let image = |c| core::ImageData::from_rgba8(1, 1, vec![c, 0, 0, 255]).unwrap();
    assert!(cache.insert(1, image(12)));
    assert!(cache.insert(2, image(33)));
    let handle = cache.get(&1).unwrap();
    assert!(cache.insert(3, image(75)));
    assert!(cache.get(&2).is_none());
    assert_eq!(cache.bytes(), 8);
    let mut k = window(1);
    let mut region = Region::<()>::new(RegionId(1), None);
    region
        .project(&mut k, None, |ui| {
            ui.image(&handle, core::ImageFit::Cover)
                .width(18)
                .height(18)
                .rounded(9)
                .build()
        })
        .unwrap();
    committed(&mut k);
    cache.remove(&1);
    assert_eq!(k.scene().images()[0].pixel(0, 0), Some([12, 0, 0, 255]));
}

#[test]
fn controlled_forms_keyboard_modal_and_accesskit_agree() {
    use accesskit::Role;
    use meneau::{core::InputKey, widgets::WidgetExt};
    let mut k = window(1);
    let mut region = Region::<u8>::new(RegionId(1), None);
    let mut project = |k: &mut Kernel, open: bool| {
        region
            .project(k, None, |ui| {
                let mut children = vec![
                    ui.tabs([
                        ui.tab("One", true).on_click(1),
                        ui.tab("Two", false).disabled(true).on_click(2),
                        ui.tab("Three", false).on_click(3),
                    ])
                    .build(),
                    ui.checkbox("Save", true).on_click(4),
                    ui.progress(1.2).name("Copy").build(),
                    ui.row([ui.switch("Blocked", true).on_click(5)])
                        .disabled(true)
                        .build(),
                ];
                if open {
                    children.push(
                        ui.dialog("Options", [ui.button("Dismiss").on_click(6)])
                            .at(Rect::new(140., 60., 160., 100.))
                            .on_dismiss(7),
                    );
                }
                ui.column(children).width(360).height(240).build()
            })
            .unwrap();
        committed(k)
    };
    let frame = project(&mut k, false);
    let nodes = &frame.accessibility.nodes;
    assert!(
        nodes
            .iter()
            .any(|(_, n)| n.role() == Role::CheckBox
                && n.toggled() == Some(accesskit::Toggled::True))
    );
    assert!(
        nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Tab && n.is_selected() == Some(true))
    );
    assert!(
        nodes
            .iter()
            .any(|(_, n)| n.role() == Role::ProgressIndicator && n.numeric_value() == Some(1.))
    );
    k.key(&InputKey::Tab, false);
    let one = k.focus().unwrap();
    let third = k.key(&InputKey::ArrowRight, false).unwrap().target;
    assert_ne!(one, third);
    assert_eq!(k.key(&InputKey::ArrowRight, false).unwrap().target, one);
    k.key(&InputKey::Tab, false);
    let opener = k.focus().unwrap();
    let disabled = k.node(k.root().unwrap()).unwrap().children[3];
    assert!(!k.set_focus(Some(k.node(disabled).unwrap().children[0])));
    project(&mut k, true);
    assert!(!k.set_focus(Some(opener)));
    assert_eq!(k.press(Point::new(12., 12.)), None);
    let inside = k.focus().unwrap();
    k.key(&InputKey::Tab, false);
    assert_eq!(k.key(&InputKey::Enter, false).unwrap().target, inside);
    assert!(k.begin_ime(k.node(inside).unwrap().mount));
    assert!(k.key(&InputKey::Escape, false).is_none());
    assert!(k.take_ime_reset());
    assert!(k.key(&InputKey::Escape, false).unwrap().action.is_some());
    project(&mut k, false);
    assert_eq!(k.focus(), Some(opener));
}

#[test]
fn workspace_only_requests_visible_rows_and_active_documents() {
    use meneau::core::identity::PaneId;
    use meneau::{
        editor::{DocumentId, TextBuffer},
        view::{Axis, DockOp, PaneGraph, TabId},
        widgets::{CodeEditor, WidgetExt, dock},
    };
    let mut graph = PaneGraph::single(PaneId(1), TabId(1));
    graph
        .apply(DockOp::SplitPane(
            PaneId(1),
            Axis::Horizontal,
            PaneId(2),
            PaneId(3),
            TabId(2),
        ))
        .unwrap();
    let mut k = window(1);
    let doc = TextBuffer::new(DocumentId(1), "abc\r\n猫🐈\r\nx".into());
    let mut projected = vec![];
    let mut cells = vec![];
    let mut region = Region::<DockOp>::new(RegionId(1), None);
    let vp = k.viewport();
    region
        .project(&mut k, None, |ui| {
            dock(
                ui,
                &graph,
                vp,
                |tab| format!("Tab {}", tab.0),
                |op| op,
                |_, tab| {
                    if tab == TabId(1) {
                        let tree = ui
                            .tree_view(99..101, |i| {
                                ui.tree_item("Folder", 1, Some(i == 99), false)
                                    .key(i as u64)
                                    .on_click(DockOp::ActivateTab(PaneId(1), tab))
                            })
                            .build();
                        let grid = ui
                            .data_grid(
                                2,
                                90000..90003,
                                |i| i as u64,
                                |i, c| {
                                    cells.push((i, c));
                                    ui.text("cell").build()
                                },
                            )
                            .build();
                        ui.column([tree, grid]).build()
                    } else {
                        CodeEditor::new(&doc, 1..4)
                            .metrics(20., 5)
                            .build(ui, |i, start, line| {
                                projected.push((i, start.0, line.to_owned()));
                                ui.text(line).build()
                            })
                    }
                },
            )
            .unwrap()
        })
        .unwrap();
    committed(&mut k);
    assert_eq!(cells.len(), 6);
    assert_eq!(cells[0], (90000, 0));
    assert_eq!(
        projected,
        [(1, 5, "猫".to_owned()), (2, 14, "x".to_owned())]
    );
    assert!(k.node_count() < 50);
    let root = k.node(k.root().unwrap()).unwrap();
    assert_eq!(k.node(root.children[1]).unwrap().bounds.x, 180.);
}

#[cfg(feature = "devtools")]
#[test]
fn inspected_geometry_and_chrome_counters_exclude_payloads() {
    use meneau::devtools::{Detail, Timeline};
    let mut k = window(42);
    let buttons = panel(&mut k);
    k.set_focus(Some(buttons[0]));
    let mut t = committed(&mut k).trace;
    t.diagnostics.full_damage_reason = Some("sensitive message".into());
    let d = Detail::capture(&k, &t).unwrap();
    assert_eq!(d.damage, 4);
    assert_eq!(d.nodes[0].rect, [0, 0, 90, 44]);
    assert_eq!(d.owners[0], Some(d.nodes[0].id));
    assert!(d.nodes[0].paint);
    assert!(Detail::capture(&window(43), &t).is_none());
    let mut log = Timeline::new(1);
    log.observe(&t);
    let trace = log.chrome_trace().unwrap();
    assert!(trace.contains("traceEvents"));
    assert!(!trace.contains("sensitive message"));
    let mut later = t.clone();
    later.frame_id += 1;
    later.diagnostics.timestamp_us = t.diagnostics.timestamp_us + 100;
    later
        .diagnostics
        .viewports
        .push(meneau::core::ViewportTiming {
            frame: t.frame_id,
            viewport: 3,
            generation: 2,
            cpu_us: 8,
            gpu_ns: Some(5536),
        });
    log.observe(&later);
    assert!(!log.chrome_trace().unwrap().contains("Viewport 3"));
    let mut log = Timeline::new(2);
    log.observe(&t);
    log.observe(&later);
    let events: serde_json::Value = serde_json::from_str(&log.chrome_trace().unwrap()).unwrap();
    let sample = &events["traceEvents"][2];
    assert_eq!(sample["ts"], t.diagnostics.timestamp_us);
    assert_eq!(sample["args"]["gpu"], 5.536);
}

#[test]
fn disabled_ancestor_cancels_capture_ime_and_focus() {
    use meneau::widgets::WidgetExt;
    let mut k = window(45);
    let mut region = Region::<()>::new(RegionId(2), None);
    let mut project = |k: &mut Kernel, disabled| {
        region
            .project(k, None, |ui| {
                ui.row([ui.panel().editor().width(120).height(36).build()])
                    .disabled(disabled)
                    .build()
            })
            .unwrap();
        committed(k)
    };
    project(&mut k, false);
    let field = k.press(Point::new(5., 5.)).unwrap();
    let mount = k.node(field).unwrap().mount;
    assert!(k.begin_ime(mount));
    let f = project(&mut k, true);
    assert!(f.accessibility.nodes.iter().all(|(_, n)| n.is_disabled()));
    assert!(k.take_ime_reset());
    assert!(!k.take_ime_reset());
    assert!(!k.finish_ime(mount));
    assert!(k.focus().is_none() && k.capture().is_none());
    assert!(k.press(Point::new(5., 5.)).is_none());
}

#[test]
fn paged_grid_projects_only_visible_rows_and_routes_stable_actions() {
    use accesskit::{Role, SortDirection};
    use meneau::{
        core::InputKey,
        widgets::{GridAction, GridSort, WidgetExt},
    };
    let mut k = window(48);
    let mut region = Region::<GridAction>::new(RegionId(8), None);
    let mut visits = vec![];
    region
        .project(&mut k, None, |ui| {
            ui.table(&["Name", "Lines"], 100_000)
                .page(90_000, 3)
                .sorted(GridSort::default())
                .selected(Some(10))
                .build(
                    |i| (i - 90_000 + 10) as u64,
                    |r, c| {
                        visits.push((r, c));
                        ui.text("item").build()
                    },
                    |a| a,
                )
        })
        .unwrap();
    let f = committed(&mut k);
    assert_eq!(visits.len(), 6);
    assert_eq!(visits[0], (90_000, 0));
    let a = &f.accessibility.nodes;
    assert!(
        a.iter()
            .any(|(_, n)| n.role() == Role::Grid && n.row_count() == Some(100_001))
    );
    assert!(a.iter().any(|(_, n)| n.role() == Role::Row
        && n.row_index() == Some(90_001)
        && n.is_selected() == Some(true)));
    assert!(a.iter().any(|(_, n)| n.role() == Role::ColumnHeader
        && n.sort_direction() == Some(SortDirection::Ascending)));
    k.key(&InputKey::Tab, false);
    let click = k.key(&InputKey::Enter, false).unwrap();
    assert_eq!(
        region.take_action(&k, &click),
        Some(GridAction::Sort(GridSort {
            column: 0,
            descending: true
        }))
    );
    k.key(&InputKey::Tab, false);
    let first = k.focus().unwrap();
    k.key(&InputKey::ArrowDown, false);
    let click = k.key(&InputKey::Space, false).unwrap();
    assert_eq!(region.take_action(&k, &click), Some(GridAction::Select(11)));
    let n = k.node(first).unwrap();
    let cell = k.node(n.children[1]).unwrap();
    let p = Point::new(cell.bounds.x + 2., cell.bounds.y + 2.);
    assert_eq!(k.press(p), Some(first));
    let click = k.release(p).unwrap();
    assert_eq!(region.take_action(&k, &click), Some(GridAction::Select(10)));
    k.key(&InputKey::Tab, false);
    let click = k.key(&InputKey::Enter, false).unwrap();
    assert_eq!(
        region.take_action(&k, &click),
        Some(GridAction::Page(89_997))
    );
}

#[test]
fn tree_arrows_follow_hierarchy_and_toggle_only_when_needed() {
    use meneau::{core::InputKey, widgets::WidgetExt};
    let mut k = window(46);
    let mut region = Region::<usize>::new(RegionId(1), None);
    region
        .project(&mut k, None, |ui| {
            ui.tree_view(0..3, |i| {
                ui.tree_item(
                    "Entry",
                    i as u16,
                    [Some(true), Some(true), Some(false)][i],
                    false,
                )
                .on_click(i)
            })
            .build()
        })
        .unwrap();
    committed(&mut k);
    k.key(&InputKey::Tab, false);
    let root = k.focus();
    k.key(&InputKey::ArrowRight, false);
    let branch = k.focus();
    assert_ne!(branch, root);
    k.key(&InputKey::ArrowRight, false);
    let delivery = k.key(&InputKey::ArrowRight, false).unwrap();
    assert_eq!(region.take_action(&k, &delivery), Some(2));
    k.key(&InputKey::ArrowLeft, false);
    assert_eq!(k.focus(), branch);
    let delivery = k.key(&InputKey::ArrowLeft, false).unwrap();
    assert_eq!(region.take_action(&k, &delivery), Some(1));
}

mod widget_contracts;

#[cfg(feature = "ui-testing")]
#[path = "rich_text.rs"]
mod rich_text;
