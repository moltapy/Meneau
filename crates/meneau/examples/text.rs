use meneau::prelude::{Affinity, CosmicTextEngine, TextConfig, TextEngine, TextStyle};

fn main() {
    let mut engine = CosmicTextEngine::new();
    let config = TextConfig::code();
    let style = TextStyle::from_config(&config);

    for text in ["Meneau", "窗棂", "\tfn main() {}"] {
        let line = engine.shape_line(text, &style).expect("shaped line");
        let end = line.hit_test(text, line.width);
        println!(
            "{text:?}: width={:.2}, height={:.2}, glyphs={}, hit_end={:?}",
            line.width,
            line.line_height,
            line.glyphs.len(),
            end.byte
        );
    }

    let line = engine.shape_line("Meneau", &style).expect("shaped line");
    let caret = line
        .cursor_rect("Meneau", 3, Affinity::Before, 2.0)
        .expect("caret");
    println!("caret at byte 3: {caret:?}");
}
