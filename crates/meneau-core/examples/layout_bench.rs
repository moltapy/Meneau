//! Measures stateless versus retained layout on a 1,000-element tree.

use std::hint::black_box;
use std::time::{Duration, Instant};

use meneau_core::prelude::*;

const ROWS: usize = 25;
const CELLS: usize = 40;

fn main() {
    let mut ui = build_ui();
    let viewport = Size::new(1400.0, 900.0);
    let viewport_label = format!("{}x{}", viewport.width, viewport.height);
    let elements = count_nodes(&ui);

    let mut engine = LayoutEngine::new();
    for _ in 0..5 {
        black_box(layout(&ui, viewport));
        black_box(engine.layout(&ui, viewport));
        engine.clear();
    }
    engine.clear();

    let stateless_layout = measure(100, || {
        black_box(layout(&ui, viewport));
    });
    let retained_layout = measure(1000, || {
        black_box(engine.layout(&ui, viewport));
    });

    let mut tall = false;
    let incremental = measure(100, || {
        tall = !tall;
        ui.children[0].children[0].style.height = Length::px(if tall { 17.0 } else { 16.0 });
        black_box(engine.layout(&ui, viewport));
    });

    let stats = engine.stats();
    println!("meneau layout benchmark · {elements} elements · {viewport_label}");
    println!();
    println!("{:<28} {:>10} {:>10}", "operation", "p50", "p99");
    print_row("stateless layout", &stateless_layout);
    print_row("retained layout (cached)", &retained_layout);
    print_row("one leaf change", &incremental);
    println!();
    println!(
        "retained passes={} recomputes={} cache_hits={} output_rebuilds={} nodes_reused={} nodes_rebuilt={} nodes_updated={} node_count={}",
        stats.passes,
        stats.recomputes,
        stats.cache_hits,
        stats.output_rebuilds,
        stats.nodes_reused,
        stats.nodes_rebuilt,
        stats.nodes_updated,
        stats.node_count
    );
}

fn build_ui() -> Element {
    let rows = (0..ROWS).map(|row| {
        let cells = (0..CELLS).map(|cell| {
            let mut node = Element::container().width(18.0).height(16.0);
            if (row + cell) % 7 == 0 {
                node = node.flex_grow(1.0);
            }
            node
        });
        Element::row()
            .height(24.0)
            .padding(Edges::symmetric(4.0, 4.0))
            .gap(2.0)
            .with_children(cells)
    });
    Element::column().padding(8.0).gap(2.0).with_children(rows)
}

fn count_nodes(element: &Element) -> usize {
    if element.kind == ElementKind::Spacer {
        return 1;
    }
    1 + element.children.iter().map(count_nodes).sum::<usize>()
}

fn measure(iterations: usize, mut operation: impl FnMut()) -> Vec<Duration> {
    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        operation();
        samples.push(start.elapsed());
    }
    samples
}

fn print_row(label: &str, samples: &[Duration]) {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let p50 = percentile(&sorted, 50);
    let p99 = percentile(&sorted, 99);
    println!(
        "{:<28} {:>9.2}µs {:>9.2}µs",
        label,
        p50.as_secs_f64() * 1_000_000.0,
        p99.as_secs_f64() * 1_000_000.0
    );
}

fn percentile(samples: &[Duration], percentile: usize) -> Duration {
    let index = (samples.len() * percentile / 100).min(samples.len() - 1);
    samples[index]
}
