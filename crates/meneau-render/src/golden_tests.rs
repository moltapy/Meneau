//! Golden verification for the GPU backend.
//!
//! The CPU backend is locked by the committed `insta` snapshots in
//! [`crate::software::snapshot_tests`]. This module renders the same scenes
//! with the GPU backend and compares every pixel against those committed
//! frames, so a GPU-only regression fails on the real reference frames
//! instead of only on the small hand-built scenes of `tests/headless.rs`.
//!
//! The comparison reads the golden files from disk rather than re-rendering
//! them with the CPU backend, so the GPU has to reproduce the frame that is
//! committed rather than whatever the CPU produces in the same run. A change
//! that moves both backends at once therefore still fails here until the
//! golden is deliberately updated.
//!
//! The comparison is tolerant by one step. A GPU rounds coverage and the
//! UNORM conversion differently than a CPU rasterizer does, so a pixel may
//! land one step away from the golden; anything beyond that is a difference
//! in what the two backends draw.

use std::sync::LazyLock;

use meneau_core::Scene;
use meneau_theme::Theme;
use parking_lot::Mutex;

use meneau_text::GlyphRasterizer;

use crate::software::snapshot_tests::{
    FixedSceneRasterizer, cpu_frame_scene, elliptical_frame_scene, primitives_frame_scene,
    themed_frame_scene,
};
use crate::software::tests::MaskRasterizer;
use crate::{GpuRenderer, Image, Renderer};

// Creating several GPU contexts at once crashes the AMD OpenGL driver used by
// some CI machines and can corrupt heaps on DX12 when racing `tests::*`.
// Share `tests::GPU_TEST_LOCK` to serialize every GPU unit test in this crate
// and reuse one device for all golden frames.
static GPU_DEVICE: LazyLock<Mutex<Option<(wgpu::Device, wgpu::Queue)>>> =
    LazyLock::new(|| Mutex::new(None));

fn lock_gpu() -> std::sync::MutexGuard<'static, ()> {
    crate::tests::GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// The largest per-channel difference the GPU may show against a golden.
///
/// Both backends round coverage and the UNORM conversion, and the last step
/// of that rounding can land on either side of the CPU value.
const TOLERANCE: u8 = 1;

/// Returns the shared GPU device used by the golden tests.
///
/// The tests fail instead of skipping when no adapter is available, for the
/// same reason the headless tests do: a machine without a hardware GPU still
/// has to provide a software adapter, so a missing adapter means the
/// environment is broken rather than merely slow.
fn shared_device() -> (wgpu::Device, wgpu::Queue) {
    let mut shared = GPU_DEVICE.lock();
    if shared.is_none() {
        let gpu = GpuRenderer::new(wgpu::TextureFormat::Rgba8Unorm, 1, 1).unwrap_or_else(|error| {
            panic!("no GPU adapter is available for the golden tests: {error}")
        });
        *shared = Some((gpu.device().clone(), gpu.queue().clone()));
    }
    let (device, queue) = shared.as_ref().expect("the shared device was just created");
    (device.clone(), queue.clone())
}

/// Renders `scene` with the GPU backend into a `width` by `height` image.
///
/// The headless renderer always targets `Rgba8Unorm`, which is the encoded
/// space the CPU backend composites in by default, so the two images are
/// directly comparable.
fn gpu_image(width: u32, height: u32, scene: &Scene) -> Image {
    gpu_image_with(width, height, scene, &mut MaskRasterizer)
}

/// Renders `scene` with the GPU backend and the given glyph rasterizer.
///
/// The goldens that contain text need the rasterizer that drew the golden.
/// `MaskRasterizer` shapes nothing, so it would leave the text out of the
/// frame and the comparison would report a difference that is not a backend
/// difference at all.
fn gpu_image_with(
    width: u32,
    height: u32,
    scene: &Scene,
    rasterizer: &mut dyn GlyphRasterizer,
) -> Image {
    let (device, queue) = shared_device();
    let mut renderer = Renderer::new_with_device(device, queue, width, height)
        .unwrap_or_else(|error| panic!("failed to create a {width}x{height} GPU target: {error}"));
    renderer
        .render(scene, rasterizer)
        .unwrap_or_else(|error| panic!("the GPU failed to render the scene: {error}"))
}

/// Reads a committed golden frame from the CPU snapshot directory.
///
/// `insta` names a snapshot file after the crate, the module path of the
/// test that wrote it, and the snapshot name. Only the last part is
/// repeated here: the directory is searched for the one file that ends with
/// the snapshot name, so the lookup does not depend on where the snapshot
/// test lives. An ambiguous or missing golden is reported as an error.
fn read_golden(name: &str) -> Result<Vec<u8>, String> {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("snapshots");
    let suffix = format!("__{name}");
    let entries = std::fs::read_dir(&directory).map_err(|error| {
        format!(
            "the golden directory {} is unreadable: {error}",
            directory.display()
        )
    })?;
    let mut found: Vec<std::path::PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            format!(
                "the golden directory {} is unreadable: {error}",
                directory.display()
            )
        })?;
        if entry.file_name().to_string_lossy().ends_with(&suffix) {
            found.push(entry.path());
        }
    }
    match found.len() {
        0 => Err(format!(
            "the golden {name} is missing from {}",
            directory.display()
        )),
        1 => std::fs::read(&found[0]).map_err(|error| {
            format!(
                "the golden {name} is unreadable at {}: {error}",
                found[0].display()
            )
        }),
        count => Err(format!(
            "the golden {name} is ambiguous: {count} files in {} end with it",
            directory.display()
        )),
    }
}

/// Skips the whitespace and the comments in front of the next header field.
fn skip_blanks(bytes: &[u8], cursor: &mut usize) {
    loop {
        while *cursor < bytes.len() && bytes[*cursor].is_ascii_whitespace() {
            *cursor += 1;
        }
        if *cursor < bytes.len() && bytes[*cursor] == b'#' {
            while *cursor < bytes.len() && bytes[*cursor] != b'\n' {
                *cursor += 1;
            }
            continue;
        }
        return;
    }
}

/// Reads the next field of a PPM header.
fn read_field<'a>(bytes: &'a [u8], cursor: &mut usize, name: &str) -> Result<&'a str, String> {
    skip_blanks(bytes, cursor);
    let start = *cursor;
    while *cursor < bytes.len() && !bytes[*cursor].is_ascii_whitespace() && bytes[*cursor] != b'#' {
        *cursor += 1;
    }
    if start == *cursor {
        return Err(format!("{name} has no more header fields"));
    }
    std::str::from_utf8(&bytes[start..*cursor])
        .map_err(|error| format!("{name} has an unreadable header field: {error}"))
}

/// Reads a number from the PPM header.
fn read_number(bytes: &[u8], cursor: &mut usize, name: &str) -> Result<u32, String> {
    let field = read_field(bytes, cursor, name)?;
    field
        .parse::<u32>()
        .map_err(|error| format!("{name} has an unreadable header field {field:?}: {error}"))
}

/// Splits a binary PPM into its size and its RGB bytes.
///
/// The parser accepts the forms a PPM file may take: comments, any
/// whitespace between the header fields, and a `\r\n` line ending. A
/// malformed file is reported as an error instead of panicking, so a broken
/// golden fails with a message instead of a backtrace.
fn parse_ppm<'a>(bytes: &'a [u8], name: &str) -> Result<(u32, u32, &'a [u8]), String> {
    let mut cursor = 0usize;
    let magic = read_field(bytes, &mut cursor, name)?;
    if magic != "P6" {
        return Err(format!("{name} is not a binary PPM"));
    }
    let width = read_number(bytes, &mut cursor, name)?;
    let height = read_number(bytes, &mut cursor, name)?;
    let maximum = read_number(bytes, &mut cursor, name)?;
    if maximum != 255 {
        return Err(format!("{name} is not an 8 bit PPM"));
    }
    // A single whitespace byte separates the header from the pixels. A
    // `\r\n` pair counts as one line ending.
    if cursor < bytes.len() && bytes[cursor] == b'\r' {
        cursor += 1;
        if cursor < bytes.len() && bytes[cursor] == b'\n' {
            cursor += 1;
        }
    } else if cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    let pixels = &bytes[cursor..];
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|value| value.checked_mul(3))
        .ok_or_else(|| format!("{name} has a size that does not fit in memory"))?;
    if pixels.len() != expected {
        return Err(format!(
            "{name} holds {} pixel bytes but {width}x{height} needs {expected}",
            pixels.len()
        ));
    }
    Ok((width, height, pixels))
}

/// Checks that `image` reproduces the committed golden `name`.
///
/// Both golden scenes paint an opaque background over the whole frame, so
/// every pixel has to be opaque; a translucent pixel would mean the backends
/// disagree about coverage even when their straight colors match.
///
/// Returns the largest per-channel difference between the two images.
fn assert_matches_golden(name: &str, image: &Image) -> Result<u8, String> {
    let bytes = read_golden(name)?;
    let (width, height, golden) = parse_ppm(&bytes, name)?;
    if (image.width(), image.height()) != (width, height) {
        return Err(format!(
            "{name} has a different size: the golden is {width}x{height}, the frame is {}x{}",
            image.width(),
            image.height()
        ));
    }

    let mut worst = 0u8;
    let mut worst_at = (0u32, 0u32, 0usize, [0u8; 4], [0u8; 3]);
    for y in 0..height {
        for x in 0..width {
            let pixel = image
                .pixel(x, y)
                .ok_or_else(|| format!("{name} pixel ({x}, {y}) is outside the frame"))?;
            if pixel[3] != 255 {
                return Err(format!("{name} pixel ({x}, {y}) is not opaque"));
            }
            let offset = ((y as usize * width as usize) + x as usize) * 3;
            let expected = [golden[offset], golden[offset + 1], golden[offset + 2]];
            for channel in 0..3 {
                let difference = pixel[channel].abs_diff(expected[channel]);
                if difference > worst {
                    worst = difference;
                    worst_at = (x, y, channel, pixel, expected);
                }
            }
        }
    }

    let (x, y, channel, pixel, expected) = worst_at;
    if worst > TOLERANCE {
        return Err(format!(
            "{name}: the GPU differs from the golden by {worst} in channel {channel} at ({x}, {y}): gpu {pixel:?}, golden rgb {expected:?}"
        ));
    }
    Ok(worst)
}

#[test]
fn the_gpu_backend_reproduces_the_cpu_frame_golden() -> Result<(), String> {
    let _gpu = lock_gpu();
    let scene = cpu_frame_scene();
    let image = gpu_image(12, 12, &scene);
    assert_matches_golden("cpu_frame.snap.ppm", &image)?;
    Ok(())
}

#[test]
fn the_gpu_backend_reproduces_the_themed_dpi_goldens() -> Result<(), String> {
    let _gpu = lock_gpu();
    for (scale_label, scale) in [("100", 1.0), ("125", 1.25), ("150", 1.5), ("200", 2.0)] {
        for (mode_label, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
            let (scene, width, height) = themed_frame_scene(scale, &theme);
            let image = gpu_image(width, height, &scene);
            let name = format!("dpi_{scale_label}_{mode_label}.snap.ppm");
            assert_matches_golden(&name, &image)?;
        }
    }
    Ok(())
}

#[test]
fn the_gpu_backend_reproduces_the_primitives_golden() -> Result<(), String> {
    let _gpu = lock_gpu();
    let scene = primitives_frame_scene();
    let mut rasterizer = FixedSceneRasterizer::new();
    let image = gpu_image_with(96, 64, &scene, &mut rasterizer);
    assert_matches_golden("primitives_frame.snap.ppm", &image)?;
    Ok(())
}

#[test]
fn the_gpu_backend_reproduces_the_elliptical_golden() -> Result<(), String> {
    let _gpu = lock_gpu();
    let scene = elliptical_frame_scene();
    let image = gpu_image(24, 16, &scene);
    assert_matches_golden("elliptical_frame.snap.ppm", &image)?;
    Ok(())
}
