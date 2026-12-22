use meneau_core::{Color, Rect, Scene, SceneCommand};
use meneau_render::CpuRenderer;
use meneau_text::CosmicTextEngine;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut scene = Scene::new();
    for (x, width, color) in [
        (0., 64., Color::rgb(20, 22, 27)),
        (16., 32., Color::rgb(48, 108, 220)),
    ] {
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(x, 0., width, 32.),
            color,
            radius: [0.; 2],
        });
    }
    let mut cpu = CpuRenderer::new(64, 32)?;
    let image = cpu.render(&scene, &mut CosmicTextEngine::new())?;
    assert_eq!(image.pixel(32, 16), Some([48, 108, 220, 255]));
    assert_eq!(image.pixel(8, 16), Some([20, 22, 27, 255]));
    Ok(())
}
