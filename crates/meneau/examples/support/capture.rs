//! Keep captures on the same composition path as a presented WindowHost frame.
use meneau::{prelude::*, window::WindowView};
use meneau_render::CpuRenderer;
use std::{error::Error, fs, path::Path};

pub fn save(
    host: &mut WindowHost,
    fonts: &mut CosmicTextEngine,
    size: (u32, u32),
    dir: &Path,
    name: &str,
    metadata: &str,
) -> Result<(), Box<dyn Error>> {
    let (width, height) = size;
    let mut cpu = CpuRenderer::new(width, height)?;
    cpu.render_layers(&host.frame().layers, fonts)?;
    let mut data = format!("P6\n{width} {height}\n255\n").into_bytes();
    for pixel in cpu.image().pixels().as_chunks::<4>().0 {
        data.extend_from_slice(&pixel[..3]);
    }
    fs::create_dir_all(dir)?;
    fs::write(dir.join(format!("{name}.ppm")), data)?;
    fs::write(dir.join(format!("{name}.json")), metadata)?;
    Ok(())
}
