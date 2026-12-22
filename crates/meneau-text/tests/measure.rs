use std::sync::Arc;

use meneau_config::TextConfig;
use meneau_core::{Element, Size, intrinsic_size, layout};
use meneau_text::{CosmicTextEngine, LineMeasure, TextEngine, TextStyle};

#[test]
fn line_measure_uses_shaped_geometry_and_padding() {
    let mut engine = CosmicTextEngine::new();
    let style = TextStyle::from_config(&TextConfig::code());
    let line = Arc::new(engine.shape_line("Meneau 42", &style).expect("shaped line"));
    let expected = line.size();
    assert!(expected.width > 0.0);
    assert_eq!(expected.height, style.line_height);

    let measurement = Arc::new(LineMeasure::new(Arc::clone(&line)));
    let ui = Element::column()
        .size(300.0, 100.0)
        .child(Element::row().child(Element::row().share_measure(measurement).padding(2.0)));

    let tree = layout(&ui, Size::new(300.0, 100.0));
    let chip = &tree.root.children[0].children[0];

    assert_eq!(chip.rect.width, expected.width + 4.0);
    assert_eq!(chip.rect.height, expected.height + 4.0);
}

#[test]
fn line_measure_supports_intrinsic_size_queries() {
    let mut engine = CosmicTextEngine::new();
    let style = TextStyle::from_config(&TextConfig::ui());
    let line = Arc::new(engine.shape_line("Measured", &style).expect("shaped line"));
    let expected = line.size();
    let measurement = Arc::new(LineMeasure::new(Arc::clone(&line)));

    let ui = Element::column()
        .padding(6.0)
        .child(Element::row().share_measure(measurement));

    assert_eq!(
        intrinsic_size(&ui),
        Size::new(expected.width + 12.0, expected.height + 12.0)
    );
}
