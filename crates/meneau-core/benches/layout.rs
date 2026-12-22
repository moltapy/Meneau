use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use meneau_core::{Element, Size, layout};

fn layout_ten_thousand_rows(c: &mut Criterion) {
    let row = Element::row()
        .height(20.0)
        .child(Element::spacer().width(24.0))
        .child(Element::spacer().width(120.0))
        .child(Element::spacer().flex_grow(1.0));
    let mut root = Element::column();
    for _ in 0..10_000 {
        root = root.child(row.clone());
    }
    c.bench_function("layout/10k-rows", |b| {
        b.iter(|| layout(black_box(&root), black_box(Size::new(1280.0, 800.0))));
    });
}

criterion_group!(benches, layout_ten_thousand_rows);
criterion_main!(benches);
