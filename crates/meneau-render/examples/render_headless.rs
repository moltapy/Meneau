//! Renders a small Meneau scene to an RGBA image and a PPM preview.

use meneau_core::{Color, Rect, Scene, SceneCommand, SceneTextRun};
use meneau_render::{Image, Renderer};
use meneau_text::CosmicTextEngine;
use std::fs;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let width = 720;
    let height = 420;

    let mut scene = Scene::new();
    let mut fill = |rect: Rect, color: Color, radius: f32| {
        scene.push(SceneCommand::FillRect {
            rect,
            color,
            radius: [radius, radius],
        });
    };
    fill(
        Rect::new(0.0, 0.0, width as f32, height as f32),
        Color::rgb(20, 22, 27),
        0.0,
    );
    fill(
        Rect::new(24.0, 24.0, 672.0, 56.0),
        Color::rgb(32, 35, 42),
        12.0,
    );
    fill(
        Rect::new(24.0, 96.0, 180.0, 300.0),
        Color::rgb(28, 31, 38),
        10.0,
    );
    fill(
        Rect::new(220.0, 96.0, 476.0, 300.0),
        Color::rgb(15, 17, 21),
        10.0,
    );

    let mut push_text = |text: &str, x: f32, y: f32, font_size: f32, line_height: f32, color| {
        let mut run = SceneTextRun::new(Rect::new(x, y, 460.0, line_height), text, color);
        run.font_size = font_size;
        run.line_height = line_height;
        scene.push_text(run);
    };
    push_text("Meneau", 44.0, 44.0, 20.0, 28.0, Color::rgb(235, 238, 245));
    push_text(
        "A headless frame from Scene",
        44.0,
        74.0,
        14.0,
        20.0,
        Color::rgb(150, 158, 172),
    );
    push_text(
        "fn main() { println!(\"hello\"); }",
        220.0,
        112.0,
        14.0,
        20.0,
        Color::rgb(180, 210, 255),
    );

    let mut fonts = CosmicTextEngine::new();
    let mut renderer = Renderer::new(width, height)?;
    let (image, stats) = renderer.render_with_stats(&scene, &mut fonts)?;

    let path = "target/meneau-headless.ppm";
    fs::write(path, ppm(&image))?;
    println!(
        "wrote {path}: {}x{}, scene commands={}, glyphs={}",
        image.width(),
        image.height(),
        scene.len(),
        stats.glyphs,
    );
    println!(
        "render: {} rects, {} glyphs, {} draws, atlas +{} ({} B), {} hits",
        stats.rects,
        stats.glyphs,
        stats.draw_calls,
        stats.atlas_uploads,
        stats.atlas_upload_bytes,
        stats.glyph_cache_hits
    );
    println!("checksum={:016x}", checksum(&image));
    Ok(())
}

fn ppm(image: &Image) -> Vec<u8> {
    let mut output = format!("P6\n{} {}\n255\n", image.width(), image.height()).into_bytes();
    let (pixels, remainder) = image.pixels().as_chunks::<4>();
    debug_assert!(remainder.is_empty());
    for pixel in pixels {
        output.extend_from_slice(&pixel[..3]);
    }
    output
}

fn checksum(image: &Image) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in image.pixels() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
