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
        ui.button(self.item_key(i), &self.summary(i).unwrap(), ())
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
