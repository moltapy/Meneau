use std::sync::{Arc, LazyLock};

use meneau_core::{
    BlendMode, BoxShadow, Color, ConicGradient, Corners, Damage, Edges, ImageData, ImageFit,
    LinearGradient, Point, QuarterTurn, RadialGradient, Rect, Scene, SceneCommand, SceneTextRun,
    Size, TextStyleSpan,
};
use meneau_render::{CpuRenderer, GpuRenderer, Image, RenderLayer, Renderer};
use meneau_text::{
    CosmicTextEngine, FontWeight, GlyphContent, GlyphImage, GlyphRasterizer, LineLayout,
    ShapedGlyph, ShapedLine, TextEngine, TextError, TextStyle,
};
use meneau_ui::runtime::{IntoNode, div};
use parking_lot::Mutex;

fn push_shaped_line(
    scene: &mut Scene,
    line: &ShapedLine,
    origin: Point,
    color: Color,
    rotation: QuarterTurn,
    pivot: Option<Point>,
) {
    let text: Arc<str> = Arc::from("x");
    let layout = LineLayout::single(Arc::clone(&text), 0, 0, 1.0, Arc::new(line.clone()));
    let mut run = SceneTextRun::new(
        Rect::new(
            origin.x,
            origin.y,
            line.width.max(1.0),
            line.line_height.max(1.0),
        ),
        text,
        color,
    );
    run.layout = Some(layout);
    run.font_size = line.style.font_size;
    run.line_height = line.line_height;
    run.weight = line.style.weight.value();
    run.italic = line.style.italic;
    run.letter_spacing = line.style.letter_spacing;
    run.rotation = rotation;
    run.pivot = pivot;
    scene.push_text(run);
}

static FONTS: LazyLock<Mutex<CosmicTextEngine>> =
    LazyLock::new(|| Mutex::new(CosmicTextEngine::new()));

// Creating several GPU contexts at once crashes the AMD OpenGL driver used by
// some CI machines. Serialize tests and create one device for all of them;
// each test still gets a fresh renderer, atlas, and target.
static GPU_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static GPU_DEVICE: LazyLock<Mutex<Option<(wgpu::Device, wgpu::Queue)>>> =
    LazyLock::new(|| Mutex::new(None));

const WHITE: Color = Color::rgb(255, 255, 255);
const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);
const GREEN: Color = Color::rgb(0, 128, 0);

struct SolidColorRasterizer;

impl GlyphRasterizer for SolidColorRasterizer {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        GlyphImage::new(
            2,
            2,
            0,
            0,
            meneau_text::GlyphContent::Color,
            [255, 0, 0, 255].repeat(4),
        )
    }
}

struct GrayColorRasterizer;

impl GlyphRasterizer for GrayColorRasterizer {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        GlyphImage::new(
            2,
            2,
            0,
            0,
            meneau_text::GlyphContent::Color,
            [128, 128, 128, 255].repeat(4),
        )
    }
}

struct CheckerMaskRasterizer;

impl GlyphRasterizer for CheckerMaskRasterizer {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        GlyphImage::new(2, 2, 0, 0, GlyphContent::Mask, vec![255, 0, 0, 255])
    }
}

fn fixed_text_line(fonts: &mut CosmicTextEngine) -> ShapedLine {
    let mut line = fonts.shape_line("A", &TextStyle::default()).unwrap();
    let font = line.glyphs[0].font;
    line.style.font_size = 2.0;
    line.width = 2.0;
    line.ascent = 0.0;
    line.descent = 2.0;
    line.line_height = 2.0;
    line.glyphs = vec![ShapedGlyph {
        font,
        glyph_id: 0,
        font_size: 2.0,
        start: 0,
        end: 1,
        x: 0.0,
        y: 0.0,
        width: 2.0,
        rtl: false,
        level: 0,
        fake_italic: false,
    }];
    line
}

#[derive(Default)]
struct PhaseMaskRasterizer {
    phase: Option<f32>,
}

impl GlyphRasterizer for PhaseMaskRasterizer {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        GlyphImage::new(1, 1, 0, 0, GlyphContent::Mask, vec![255])
    }

    fn rasterize_subpixel(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
        subpixel_x: f32,
    ) -> Result<GlyphImage, TextError> {
        self.phase = Some(subpixel_x);
        let alpha = if (subpixel_x - 0.5).abs() < 0.01 {
            255
        } else {
            0
        };
        GlyphImage::new(1, 1, 0, 0, GlyphContent::Mask, vec![alpha])
    }
}

struct UnusedRasterizer;

impl GlyphRasterizer for UnusedRasterizer {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        panic!("this test does not render text")
    }
}

/// Returns the shared GPU device used by the render tests.
///
/// The tests fail instead of skipping when no adapter is available. A machine
/// without a hardware GPU still has to provide a software adapter, which
/// `GpuRenderer::new` requests as a fallback, so a missing adapter means
/// the environment is broken rather than merely slow.
fn shared_device() -> (wgpu::Device, wgpu::Queue) {
    let mut shared = GPU_DEVICE.lock();
    if shared.is_none() {
        let gpu = GpuRenderer::new(wgpu::TextureFormat::Rgba8Unorm, 1, 1).unwrap_or_else(|error| {
            panic!("no GPU adapter is available for the render tests: {error}")
        });
        *shared = Some((gpu.device().clone(), gpu.queue().clone()));
    }
    let (device, queue) = shared.as_ref().expect("the shared device was just created");
    (device.clone(), queue.clone())
}

fn renderer(width: u32, height: u32) -> Renderer {
    let (device, queue) = shared_device();
    Renderer::new_with_device(device, queue, width, height).unwrap_or_else(|error| {
        panic!("failed to create a {width}x{height} render target: {error}")
    })
}

/// Renders `scene` into a target with `format` and returns one pixel.
///
/// The target belongs to the test and is read back after the render, so a
/// test can compare how the target format changes the composite. The
/// returned bytes are the stored bytes, without unpremultiplying.
fn render_pixel(format: wgpu::TextureFormat, scene: &Scene, x: u32, y: u32) -> [u8; 4] {
    const WIDTH: u32 = 16;
    const HEIGHT: u32 = 16;

    let (device, queue) = shared_device();
    let mut gpu =
        GpuRenderer::new_with_device(device.clone(), queue.clone(), format, WIDTH, HEIGHT)
            .unwrap_or_else(|error| panic!("failed to create a {format:?} render target: {error}"));
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("meneau test target"),
        size: wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut rasterizer = UnusedRasterizer;
    gpu.render(&view, scene, &mut rasterizer).unwrap();

    let unpadded_row = WIDTH * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_row = unpadded_row.div_ceil(align) * align;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("meneau test readback"),
        size: (padded_row as u64) * (HEIGHT as u64),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("meneau test readback encoder"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row),
                rows_per_image: Some(HEIGHT),
            },
        },
        wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("the readback completes");
    receiver
        .recv()
        .expect("the readback sends a result")
        .expect("the readback succeeds");
    let mapped = slice.get_mapped_range().expect("the buffer is mapped");
    let offset = (y as usize * padded_row as usize) + (x as usize * 4);
    let pixel = [
        mapped[offset],
        mapped[offset + 1],
        mapped[offset + 2],
        mapped[offset + 3],
    ];
    drop(mapped);
    buffer.unmap();
    pixel
}

struct SceneView<F>(F);

impl<F: Fn() -> meneau_ui::runtime::Node + 'static> meneau_ui::runtime::View for SceneView<F> {
    fn view(&self, _: &meneau_ui::runtime::Ui<Self>) -> meneau_ui::runtime::Node {
        (self.0)()
    }
}

fn paint_scene(
    width: u32,
    height: u32,
    build: impl Fn() -> meneau_ui::runtime::Node + 'static,
) -> Scene {
    use meneau_ui::runtime::{AnyView, AppContext, MonospaceEstimateMeasurer, WindowContext};
    let mut app = AppContext::new();
    let root = AnyView::from_view(app.new_entity(|_| SceneView(build)));
    let mut window = WindowContext::new(Size::new(width as f32, height as f32), 1.0);
    window.render_root(&root, &mut app, &mut MonospaceEstimateMeasurer)
}

fn assert_pixel(image: &Image, x: u32, y: u32, expected: [u8; 4]) {
    let actual = image
        .pixel(x, y)
        .unwrap_or_else(|| panic!("pixel ({x}, {y}) is outside the image"));
    assert_eq!(actual, expected, "pixel ({x}, {y})");
}

/// Asserts that one pixel is within two steps of the expected value.
///
/// Composited colors can round to a neighbouring step, so a tolerance keeps
/// the assertion about the composite rather than about the rounding.
fn assert_close(image: &Image, x: u32, y: u32, expected: [u8; 4]) {
    let actual = image
        .pixel(x, y)
        .unwrap_or_else(|| panic!("pixel ({x}, {y}) is outside the image"));
    for channel in 0..4 {
        assert!(
            actual[channel].abs_diff(expected[channel]) <= 2,
            "pixel ({x}, {y}) channel {channel}: {actual:?}, expected about {expected:?}"
        );
    }
}

#[test]
fn paints_rectangles_in_scene_order() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 64);
    let scene = paint_scene(64, 64, || {
        div()
            .w(64.0)
            .h(64.0)
            .bg(WHITE)
            .child(div().w(16.0).h(16.0).bg(RED))
            .into_node()
    });
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 8, 8, [255, 0, 0, 255]);
    assert_pixel(&image, 40, 40, [255, 255, 255, 255]);
}

#[test]
fn border_strokes_only_the_inside_ring() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let scene = paint_scene(32, 32, || {
        div()
            .w(32.0)
            .h(32.0)
            .rounded(8.0)
            .border(4.0, WHITE)
            .into_node()
    });
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 0, 16, [255, 255, 255, 255]);
    assert_pixel(&image, 16, 0, [255, 255, 255, 255]);
    assert_pixel(&image, 16, 16, [0, 0, 0, 0]);
    assert_pixel(&image, 4, 16, [0, 0, 0, 0]);
}

#[test]
fn gradient_interpolates_between_stops_and_follows_radius() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 64);
    let mut scene = Scene::new();
    scene.push_gradient(
        Rect::new(0.0, 0.0, 64.0, 64.0),
        [12.0; 2],
        LinearGradient::new(Point::new(0.0, 0.0), Point::new(1.0, 0.0))
            .with_stop(0.0, RED)
            .with_stop(1.0, BLUE),
    );
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    let left = image.pixel(1, 32).unwrap();
    let right = image.pixel(62, 32).unwrap();
    let middle = image.pixel(32, 32).unwrap();
    assert!(left[0] > 220 && left[2] < 40, "left: {left:?}");
    assert!(right[2] > 220 && right[0] < 40, "right: {right:?}");
    assert!(
        middle[0] > 80 && middle[0] < 180 && middle[2] > 80 && middle[2] < 180,
        "middle: {middle:?}"
    );
    assert_pixel(&image, 0, 0, [0, 0, 0, 0]);
    assert_eq!(middle[3], 255);
}

#[test]
fn gradient_and_fill_keep_scene_order() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 16);
    let mut scene = Scene::new();
    scene.push_gradient(
        Rect::new(0.0, 0.0, 32.0, 16.0),
        [0.0; 2],
        LinearGradient::new(Point::new(0.0, 0.0), Point::new(1.0, 0.0))
            .with_stop(0.0, RED)
            .with_stop(1.0, BLUE),
    );
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(8.0, 0.0, 16.0, 16.0),
        color: GREEN,
        radius: [0.0; 2],
    });
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 16, 8, [0, 128, 0, 255]);
    let left = image.pixel(4, 8).unwrap();
    let right = image.pixel(28, 8).unwrap();
    assert!(left[0] > 180 && left[1] < 40, "left: {left:?}");
    assert!(right[2] > 180 && right[0] < 40, "right: {right:?}");
}

fn red_blue_image() -> ImageData {
    ImageData::from_rgba8(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).expect("image")
}

#[test]
fn image_samples_source_and_clips_to_radius() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 16);
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 32.0, 16.0),
        [8.0; 2],
        red_blue_image(),
        ImageFit::Fill,
    );
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    let left = image.pixel(4, 8).unwrap();
    let right = image.pixel(27, 8).unwrap();
    assert!(left[0] > 245 && left[2] < 10, "left: {left:?}");
    assert!(right[2] > 245 && right[0] < 10, "right: {right:?}");
    assert_pixel(&image, 0, 0, [0, 0, 0, 0]);
}

#[test]
fn image_contain_leaves_transparent_letterboxing() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(20, 20);
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 20.0, 20.0),
        [0.0; 2],
        red_blue_image(),
        ImageFit::Contain,
    );
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_eq!(image.pixel(10, 2).unwrap()[3], 0);
    assert_eq!(image.pixel(10, 18).unwrap()[3], 0);
    assert_eq!(image.pixel(10, 10).unwrap()[3], 255);
}

#[test]
fn image_and_fill_keep_scene_order() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(20, 10);
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 20.0, 10.0),
        [0.0; 2],
        red_blue_image(),
        ImageFit::Fill,
    );
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(5.0, 0.0, 10.0, 10.0),
        color: GREEN,
        radius: [0.0; 2],
    });
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 10, 5, [0, 128, 0, 255]);
    let left = image.pixel(2, 5).unwrap();
    assert!(left[0] > 245, "left: {left:?}");
}

#[test]
fn image_inside_opacity_group_uses_cached_texture() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(10, 10);
    let mut scene = Scene::new();
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push_image(
        Rect::new(0.0, 0.0, 10.0, 10.0),
        [0.0; 2],
        red_blue_image(),
        ImageFit::Fill,
    );
    scene.push(SceneCommand::PopOpacity);
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    let alpha = image.pixel(2, 5).unwrap()[3];
    assert!(alpha.abs_diff(128) <= 2, "alpha: {alpha}");
    let corner = image.pixel(0, 0).unwrap();
    assert!(corner[3].abs_diff(128) <= 2, "corner: {corner:?}");
}

#[test]
fn replacing_image_content_updates_the_texture() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(4, 4);
    let mut rasterizer = UnusedRasterizer;

    let mut first = Scene::new();
    first.push_image(
        Rect::new(0.0, 0.0, 4.0, 4.0),
        [0.0; 2],
        red_blue_image(),
        ImageFit::Fill,
    );
    let rendered = renderer.render(&first, &mut rasterizer).unwrap();
    let left = rendered.pixel(0, 2).unwrap();
    assert!(left[0] > 245, "left: {left:?}");

    let mut second = Scene::new();
    second.push_image(
        Rect::new(0.0, 0.0, 4.0, 4.0),
        [0.0; 2],
        ImageData::from_rgba8(1, 1, vec![0, 255, 0, 255]).unwrap(),
        ImageFit::Fill,
    );
    let rendered = renderer.render(&second, &mut rasterizer).unwrap();
    assert_pixel(&rendered, 2, 2, [0, 255, 0, 255]);
}

/// Returns a solid image of the given size.
fn solid_image(width: u32, height: u32, color: [u8; 4]) -> ImageData {
    let pixels = vec![color; (width * height) as usize]
        .into_iter()
        .flatten()
        .collect::<Vec<u8>>();
    ImageData::from_rgba8(width, height, pixels).expect("a solid image")
}

#[test]
fn the_image_cache_finds_every_image() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(24, 16);
    let mut rasterizer = UnusedRasterizer;
    // The red image is drawn twice from two independent copies of the same
    // content, so the second copy has to find the texture of the first.
    let red = solid_image(2, 2, [255, 0, 0, 255]);
    let red_copy = solid_image(2, 2, [255, 0, 0, 255]);
    let blue = solid_image(2, 2, [0, 0, 255, 255]);

    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 8.0, 16.0),
        [0.0; 2],
        red.clone(),
        ImageFit::Fill,
    );
    scene.push_image(
        Rect::new(8.0, 0.0, 8.0, 16.0),
        [0.0; 2],
        red_copy,
        ImageFit::Fill,
    );
    scene.push_image(
        Rect::new(16.0, 0.0, 8.0, 16.0),
        [0.0; 2],
        blue.clone(),
        ImageFit::Fill,
    );

    // The same scene in a later frame looks the textures up again.
    for _ in 0..2 {
        let image = renderer.render(&scene, &mut rasterizer).unwrap();
        assert_pixel(&image, 2, 8, [255, 0, 0, 255]);
        assert_pixel(&image, 10, 8, [255, 0, 0, 255]);
        assert_pixel(&image, 18, 8, [0, 0, 255, 255]);
    }
}

#[test]
fn the_image_cache_survives_an_eviction() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 16);
    let mut rasterizer = UnusedRasterizer;
    // Four images of 16 MiB fill the 64 MiB budget of the cache, so the
    // next frame evicts the oldest one.
    let images: Vec<ImageData> = (0..4)
        .map(|index| {
            let value = 40 + index * 20;
            solid_image(2048, 2048, [value, value, value, 255])
        })
        .collect();

    let mut scene = Scene::new();
    for (index, image) in images.iter().enumerate() {
        scene.push_image(
            Rect::new((index * 6) as f32, 0.0, 6.0, 16.0),
            [0.0; 2],
            image.clone(),
            ImageFit::Fill,
        );
    }
    let first = renderer.render(&scene, &mut rasterizer).unwrap();
    assert_pixel(&first, 3, 8, [40, 40, 40, 255]);
    assert_pixel(&first, 21, 8, [100, 100, 100, 255]);

    // Uploading one more image evicts the oldest one and moves the
    // texture that stayed into the freed slot.
    let extra = solid_image(2048, 2048, [200, 200, 200, 255]);
    let mut second = Scene::new();
    second.push_image(
        Rect::new(0.0, 0.0, 32.0, 16.0),
        [0.0; 2],
        extra,
        ImageFit::Fill,
    );
    let image = renderer.render(&second, &mut rasterizer).unwrap();
    assert_pixel(&image, 16, 8, [200, 200, 200, 255]);

    // The images that survived the eviction are still found by the index,
    // including the one that moved into a freed slot.
    let mut third = Scene::new();
    third.push_image(
        Rect::new(0.0, 0.0, 16.0, 16.0),
        [0.0; 2],
        images[2].clone(),
        ImageFit::Fill,
    );
    third.push_image(
        Rect::new(16.0, 0.0, 16.0, 16.0),
        [0.0; 2],
        images[3].clone(),
        ImageFit::Fill,
    );
    let image = renderer.render(&third, &mut rasterizer).unwrap();
    assert_pixel(&image, 8, 8, [80, 80, 80, 255]);
    assert_pixel(&image, 24, 8, [100, 100, 100, 255]);
}

#[test]
fn shadow_is_offset_behind_the_box() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(24, 24);
    let scene = paint_scene(24, 24, || {
        div()
            .w(24.0)
            .h(24.0)
            .child(div().w(8.0).h(8.0).bg(RED).shadow(BoxShadow::new(
                WHITE,
                Point::new(4.0, 0.0),
                0.0,
                0.0,
            )))
            .into_node()
    });
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 3, 4, [255, 0, 0, 255]);
    assert_pixel(&image, 4, 4, [255, 0, 0, 255]);
    assert_pixel(&image, 9, 4, [255, 255, 255, 255]);
    assert_pixel(&image, 11, 4, [255, 255, 255, 255]);
    assert_pixel(&image, 12, 4, [0, 0, 0, 0]);
}

#[test]
fn shadow_composites_inside_an_opacity_group() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let mut scene = Scene::new();
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::ShadowRect {
        rect: Rect::new(2.0, 2.0, 8.0, 8.0),
        color: WHITE,
        radius: [0.0, 0.0],
        offset: Point::ZERO,
        blur: 0.0,
        spread: 0.0,
    });
    scene.push(SceneCommand::PopOpacity);
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();
    let alpha = image.pixel(6, 6).unwrap()[3];
    assert!(
        alpha.abs_diff(128) <= 1,
        "expected half-alpha shadow, got {alpha}"
    );
    assert_eq!(image.pixel(0, 0).unwrap()[3], 0);
}

#[test]
fn later_scene_commands_paint_over_earlier_ones() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let scene = paint_scene(32, 32, || {
        div()
            .w(32.0)
            .h(32.0)
            .bg(RED)
            .child(div().w(8.0).h(8.0).bg(BLUE))
            .into_node()
    });
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 4, 4, [0, 0, 255, 255]);
    assert_pixel(&image, 24, 24, [255, 0, 0, 255]);
}

#[test]
fn rounded_rectangles_have_transparent_corners() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 64);
    let scene = paint_scene(64, 64, || {
        div()
            .w(64.0)
            .h(64.0)
            .p(10.0)
            .bg(WHITE)
            .child(div().w(40.0).h(40.0).bg(RED).rounded(20.0))
            .into_node()
    });
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 10, 10, [255, 255, 255, 255]);
    assert_pixel(&image, 30, 30, [255, 0, 0, 255]);
}

#[test]
fn elliptical_corners_follow_each_axis_independently() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(20, 20);
    let mut rasterizer = UnusedRasterizer;
    let mut render = |radius| {
        let mut scene = Scene::new();
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 20.0, 20.0),
            color: WHITE,
            radius,
        });
        renderer.render(&scene, &mut rasterizer).unwrap()
    };
    let wide = render([10.0, 2.0]);
    let tall = render([2.0, 10.0]);

    assert_eq!(wide.pixel(0, 0).unwrap()[3], 0);
    for y in 0..20 {
        for x in 0..20 {
            let a = wide.pixel(x, y).unwrap()[3];
            let b = tall.pixel(y, x).unwrap()[3];
            assert!(
                a.abs_diff(b) <= 2,
                "wide({x}, {y}) = {a}, tall({y}, {x}) = {b}"
            );
        }
    }
}

#[test]
fn renders_shaped_text_into_the_image() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(128, 48);
    let mut scene = Scene::new();
    let mut fonts = FONTS.lock();
    let line = fonts.shape_line("Meneau", &TextStyle::default()).unwrap();
    push_shaped_line(
        &mut scene,
        &line,
        Point::new(8.0, 8.0),
        Color::BLACK,
        QuarterTurn::None,
        None,
    );

    let image = renderer.render(&scene, &mut *fonts).unwrap();

    let dark_pixels = (0..image.height())
        .flat_map(|y| (0..image.width()).map(move |x| (x, y)))
        .filter(|&(x, y)| image.pixel(x, y).unwrap()[3] > 0)
        .count();
    assert!(
        dark_pixels > 20,
        "expected visible text, got {dark_pixels} pixels"
    );
}

#[test]
fn samples_mask_glyphs_on_exact_texels() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let style = TextStyle::default();
    let mut fonts = FONTS.lock();
    let mut line = fonts.shape_line("A", &style).unwrap();
    let mut glyph = line.glyphs[0];
    glyph.x = 0.0;
    glyph.y = 0.0;
    glyph.width = 2.0;
    line.glyphs = vec![glyph];
    line.width = 2.0;
    line.ascent = 8.0;
    line.descent = 2.0;
    line.line_height = 10.0;
    let mut scene = Scene::new();
    push_shaped_line(
        &mut scene,
        &line,
        Point::new(8.0, 8.0),
        Color::WHITE,
        QuarterTurn::None,
        None,
    );
    let mut rasterizer = CheckerMaskRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 8, 16, [255, 255, 255, 255]);
    assert_pixel(&image, 9, 16, [0, 0, 0, 0]);
    assert_pixel(&image, 8, 17, [0, 0, 0, 0]);
    assert_pixel(&image, 9, 17, [255, 255, 255, 255]);
}

#[test]
fn quarter_turned_text_rotates_glyph_quads() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(12, 12);
    let mut fonts = FONTS.lock();
    let line = fixed_text_line(&mut fonts);
    drop(fonts);
    let pivot = Point::new(4.0, 4.0);
    let cases = [
        (QuarterTurn::Clockwise90, [(7, 0), (6, 1)], [(6, 0), (7, 1)]),
        (
            QuarterTurn::Clockwise180,
            [(7, 7), (6, 6)],
            [(6, 7), (7, 6)],
        ),
        (
            QuarterTurn::Clockwise270,
            [(0, 7), (1, 6)],
            [(1, 7), (0, 6)],
        ),
    ];
    let mut rasterizer = CheckerMaskRasterizer;
    for (rotation, filled, empty) in cases {
        let mut scene = Scene::new();
        push_shaped_line(
            &mut scene,
            &line,
            Point::ZERO,
            Color::WHITE,
            rotation,
            Some(pivot),
        );
        let image = renderer.render(&scene, &mut rasterizer).unwrap();
        for (x, y) in filled {
            assert_pixel(&image, x, y, [255, 255, 255, 255]);
        }
        for (x, y) in empty {
            assert_pixel(&image, x, y, [0, 0, 0, 0]);
        }
    }
}

#[test]
fn snaps_fractional_baselines_to_physical_pixels() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let style = TextStyle::default();
    let mut fonts = FONTS.lock();
    let mut line = fonts.shape_line("A", &style).unwrap();
    let mut glyph = line.glyphs[0];
    glyph.x = 0.0;
    glyph.y = 0.0;
    glyph.width = 2.0;
    line.glyphs = vec![glyph];
    line.width = 2.0;
    line.ascent = 8.0;
    line.descent = 2.0;
    line.line_height = 10.0;
    let mut scene = Scene::new();
    push_shaped_line(
        &mut scene,
        &line,
        Point::new(8.0, 8.6),
        Color::WHITE,
        QuarterTurn::None,
        None,
    );
    let mut rasterizer = CheckerMaskRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    // The baseline rounds from 16.6 to 17; the quad remains pixel-aligned.
    assert_pixel(&image, 8, 17, [255, 255, 255, 255]);
    assert_pixel(&image, 9, 17, [0, 0, 0, 0]);
    assert_pixel(&image, 8, 18, [0, 0, 0, 0]);
    assert_pixel(&image, 9, 18, [255, 255, 255, 255]);
}

#[test]
fn rasterizes_fractional_advances_at_quantized_subpixel_phases() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let style = TextStyle::default();
    let mut fonts = FONTS.lock();
    let mut line = fonts.shape_line("A", &style).unwrap();
    let mut glyph = line.glyphs[0];
    glyph.x = 0.5;
    glyph.y = 0.0;
    glyph.width = 1.0;
    line.glyphs = vec![glyph];
    line.width = 1.5;
    line.ascent = 8.0;
    line.descent = 2.0;
    line.line_height = 10.0;
    let mut scene = Scene::new();
    push_shaped_line(
        &mut scene,
        &line,
        Point::new(8.0, 8.0),
        Color::WHITE,
        QuarterTurn::None,
        None,
    );
    let mut rasterizer = PhaseMaskRasterizer::default();

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    // Pen x = 8.5: the glyph is rasterized at phase 0.5 but its quad stays on
    // pixel 8, so nearest sampling sees the phase-specific mask without
    // resampling it between texels.
    assert_eq!(rasterizer.phase, Some(0.5));
    assert_pixel(&image, 8, 16, [255, 255, 255, 255]);
    assert_pixel(&image, 9, 16, [0, 0, 0, 0]);
}

#[test]
fn later_layer_rectangles_cover_earlier_layer_text() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 32);
    let mut fonts = FONTS.lock();
    let line = fonts.shape_line("M", &TextStyle::default()).unwrap();
    let mut lower_scene = Scene::new();
    push_shaped_line(
        &mut lower_scene,
        &line,
        Point::new(8.0, 8.0),
        Color::BLACK,
        QuarterTurn::None,
        None,
    );
    let mut upper_scene = Scene::new();
    upper_scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 32.0),
        color: BLUE,
        radius: [0.0, 0.0],
    });
    let layers = [
        RenderLayer::new(&lower_scene),
        RenderLayer::new(&upper_scene),
    ];
    let mut rasterizer = SolidColorRasterizer;

    let image = renderer.render_layers(&layers, &mut rasterizer).unwrap();

    for y in 0..image.height() {
        for x in 0..image.width() {
            let pixel = image.pixel(x, y).unwrap();
            assert_eq!(pixel[0], 0, "earlier text leaked through at ({x}, {y})");
            assert_eq!(pixel[1], 0, "earlier text leaked through at ({x}, {y})");
            assert_eq!(pixel[2], 255, "expected the upper blue layer at ({x}, {y})");
            assert_eq!(pixel[3], 255);
        }
    }
}

#[test]
fn renders_text_inside_its_line_box() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(160, 48);
    let mut scene = Scene::new();
    let mut fonts = FONTS.lock();
    let line = fonts.shape_line("Meneau", &TextStyle::default()).unwrap();
    let origin = Point::new(8.0, 8.0);
    push_shaped_line(
        &mut scene,
        &line,
        origin,
        Color::BLACK,
        QuarterTurn::None,
        None,
    );

    let image = renderer.render(&scene, &mut *fonts).unwrap();

    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for y in 0..image.height() {
        for x in 0..image.width() {
            if image.pixel(x, y).unwrap()[3] > 0 {
                let (min_x, min_y, max_x, max_y) = bounds.unwrap_or((x, y, x, y));
                bounds = Some((min_x.min(x), min_y.min(y), max_x.max(x), max_y.max(y)));
            }
        }
    }
    let (min_x, min_y, max_x, max_y) = bounds.expect("expected visible text");
    assert!(min_x >= origin.x as u32, "text starts left of its origin");
    assert!(min_y >= origin.y as u32, "text starts above its line box");
    assert!(
        max_y <= origin.y as u32 + line.style.line_height.ceil() as u32 + 1,
        "text descends below its line box: {max_y} > {}",
        origin.y as u32 + line.style.line_height.ceil() as u32
    );
    assert!(
        max_x <= origin.x as u32 + line.width.ceil() as u32 + 2,
        "text extends beyond its shaped width"
    );
}

#[test]
fn paints_color_glyphs_with_their_own_color() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 48);
    let mut scene = Scene::new();
    let mut fonts = FONTS.lock();
    let line = fonts.shape_line("A", &TextStyle::default()).unwrap();
    push_shaped_line(
        &mut scene,
        &line,
        Point::new(8.0, 8.0),
        Color::BLACK,
        QuarterTurn::None,
        None,
    );
    let mut rasterizer = SolidColorRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    let glyph = &line.glyphs[0];
    let x = (8.0 + glyph.x).round() as u32;
    let y = ((8.0 + line.ascent).round() + glyph.y).round() as u32;
    assert_eq!(image.pixel(x, y), Some([255, 0, 0, 255]));
}

#[test]
fn reuses_cached_glyphs_across_frames() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(160, 48);
    let mut scene = Scene::new();
    let mut fonts = FONTS.lock();
    let line = fonts.shape_line("Meneau", &TextStyle::default()).unwrap();
    push_shaped_line(
        &mut scene,
        &line,
        Point::new(8.0, 8.0),
        Color::BLACK,
        QuarterTurn::None,
        None,
    );

    let first = renderer.render(&scene, &mut *fonts).unwrap();
    let second = renderer.render(&scene, &mut *fonts).unwrap();

    assert_eq!(first, second);
}

#[test]
fn resize_discards_the_previous_frame() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let scene = paint_scene(32, 32, || div().w(32.0).h(32.0).bg(WHITE).into_node());
    let mut rasterizer = UnusedRasterizer;
    renderer.render(&scene, &mut rasterizer).unwrap();

    renderer.resize(16, 24).unwrap();
    let image = renderer.render(&Scene::new(), &mut rasterizer).unwrap();

    assert_eq!((image.width(), image.height()), (16, 24));
    assert_pixel(&image, 8, 8, [0, 0, 0, 0]);
}

#[test]
fn empty_scene_is_transparent() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&Scene::new(), &mut rasterizer).unwrap();

    assert_pixel(&image, 8, 8, [0, 0, 0, 0]);
}

#[test]
fn clips_rectangles_with_scene_clip_commands() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 64);
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: WHITE,
        radius: [0.0, 0.0],
    });
    scene.push_clip(Rect::new(0.0, 0.0, 32.0, 64.0));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    scene.pop_clip();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(48.0, 48.0, 8.0, 8.0),
        color: BLUE,
        radius: [0.0, 0.0],
    });
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 16, 16, [255, 0, 0, 255]);
    assert_pixel(&image, 48, 16, [255, 255, 255, 255]);
    assert_pixel(&image, 52, 52, [0, 0, 255, 255]);
}

#[test]
fn nested_clips_intersect_and_pop_restores_the_parent() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 64);
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: WHITE,
        radius: [0.0, 0.0],
    });
    scene.push_clip(Rect::new(8.0, 0.0, 40.0, 64.0));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    scene.push_clip(Rect::new(16.0, 0.0, 16.0, 64.0));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: BLUE,
        radius: [0.0, 0.0],
    });
    scene.pop_clip();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(40.0, 0.0, 8.0, 8.0),
        color: Color::rgb(0, 128, 0),
        radius: [0.0, 0.0],
    });
    scene.pop_clip();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(56.0, 0.0, 8.0, 8.0),
        color: BLUE,
        radius: [0.0, 0.0],
    });
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 0, 8, [255, 255, 255, 255]);
    assert_pixel(&image, 8, 8, [255, 0, 0, 255]);
    assert_pixel(&image, 20, 20, [0, 0, 255, 255]);
    assert_pixel(&image, 40, 4, [0, 128, 0, 255]);
    assert_pixel(&image, 40, 20, [255, 0, 0, 255]);
    assert_pixel(&image, 60, 4, [0, 0, 255, 255]);
    assert_pixel(&image, 60, 36, [255, 255, 255, 255]);
}

#[test]
fn empty_clip_skips_fill_and_pop_restores_the_target() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        color: WHITE,
        radius: [0.0, 0.0],
    });
    // An unmatched pop is a no-op at the target level.
    scene.pop_clip();
    scene.push_clip(Rect::new(16.0, 16.0, 0.0, 16.0));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    scene.pop_clip();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 8.0, 8.0),
        color: BLUE,
        radius: [0.0, 0.0],
    });
    let mut rasterizer = UnusedRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 20, 20, [255, 255, 255, 255]);
    assert_pixel(&image, 4, 4, [0, 0, 255, 255]);
}

#[test]
fn culls_rectangles_outside_the_active_clip() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let mut scene = Scene::new();
    scene.push_clip(Rect::new(0.0, 0.0, 8.0, 8.0));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(16.0, 16.0, 8.0, 8.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    scene.pop_clip();
    let mut rasterizer = UnusedRasterizer;

    let (image, stats) = renderer
        .render_layers_with_stats(&[RenderLayer::new(&scene)], &mut rasterizer)
        .unwrap();

    assert_eq!(stats.rects, 0, "{stats:?}");
    assert_pixel(&image, 20, 20, [0, 0, 0, 0]);
}

#[test]
fn culls_glyphs_outside_their_item_clip() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 32);
    let mut scene = Scene::new();
    let mut fonts = FONTS.lock();
    let line = fonts.shape_line("A", &TextStyle::default()).unwrap();
    scene.push_clip(Rect::new(0.0, 0.0, 8.0, 32.0));
    push_shaped_line(
        &mut scene,
        &line,
        Point::new(32.0, 8.0),
        Color::BLACK,
        QuarterTurn::None,
        None,
    );
    scene.pop_clip();
    let mut rasterizer = SolidColorRasterizer;

    let (_, stats) = renderer.render_with_stats(&scene, &mut rasterizer).unwrap();

    assert_eq!(stats.glyphs, 0, "{stats:?}");
}

#[test]
fn partial_damage_culls_primitives_outside_the_damage_bounds() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 32);
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 32.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(40.0, 8.0, 8.0, 8.0),
        color: BLUE,
        radius: [0.0, 0.0],
    });
    let mut rasterizer = UnusedRasterizer;
    renderer
        .render_layers(&[RenderLayer::new(&scene)], &mut rasterizer)
        .unwrap();

    let (_, stats) = renderer
        .render_layers_damage(
            &[RenderLayer::new(&scene)],
            &Damage::rect(Rect::new(0.0, 0.0, 8.0, 8.0)),
            &mut rasterizer,
        )
        .unwrap();

    assert_eq!(
        stats.rects, 1,
        "only the background intersects damage: {stats:?}"
    );
}

#[test]
fn opacity_groups_repaint_only_the_damaged_region() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let mut background = Scene::new();
    background.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    renderer.render(&background, &mut UnusedRasterizer).unwrap();

    let mut overlay = Scene::new();
    overlay.push(SceneCommand::PushOpacity { alpha: 0.5 });
    overlay.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: BLUE,
        radius: [0.0, 0.0],
    });
    overlay.push(SceneCommand::PopOpacity);
    let (image, stats) = renderer
        .render_layers_damage(
            &[RenderLayer::new(&overlay)],
            &Damage::rect(Rect::new(0.0, 0.0, 8.0, 8.0)),
            &mut UnusedRasterizer,
        )
        .unwrap();

    assert_eq!(stats.damage_pixels, 8 * 8, "{stats:?}");
    // Only the overlay layer is submitted, so the damaged corner holds the
    // blue group over the cleared target. The layer stores premultiplied blue
    // with an alpha of 0.5, which an 8-bit unorm texture holds as 128, so the
    // composited alpha sits on a half step and either neighbour is correct.
    assert_close(&image, 4, 4, [0, 0, 255, 128]);
    // The rest of the target still holds the previous frame.
    assert_pixel(&image, 12, 12, [255, 0, 0, 255]);
}

#[test]
fn clips_glyphs_to_their_item_rectangle() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 48);
    let mut scene = Scene::new();
    let mut fonts = FONTS.lock();
    let line = fonts.shape_line("A", &TextStyle::default()).unwrap();
    scene.push_clip(Rect::new(0.0, 0.0, 9.0, 48.0));
    push_shaped_line(
        &mut scene,
        &line,
        Point::new(8.0, 8.0),
        Color::BLACK,
        QuarterTurn::None,
        None,
    );
    scene.pop_clip();
    let mut rasterizer = SolidColorRasterizer;

    let image = renderer.render(&scene, &mut rasterizer).unwrap();

    let mut painted = 0;
    let mut max_x = 0;
    for y in 0..image.height() {
        for x in 0..image.width() {
            if image.pixel(x, y).unwrap()[3] > 0 {
                painted += 1;
                max_x = max_x.max(x);
            }
        }
    }
    assert!(painted > 0, "expected visible text");
    assert!(max_x < 9, "glyph escaped its clip at x = {max_x}");
}

#[test]
fn opacity_group_composites_overlapping_fills_once() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let mut scene = Scene::new();
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: BLUE,
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::PopOpacity);

    let image = renderer
        .render_layers(&[RenderLayer::new(&scene)], &mut UnusedRasterizer)
        .unwrap();
    // The group contains opaque blue over red, so the isolated group is blue.
    // Compositing that group at 50% yields premultiplied blue with alpha 128,
    // not a per-fill blend that would leave red visible. The alpha of the
    // group sits on a half step of the 8-bit layer, so the rounding of the
    // stored byte is not asserted.
    assert_close(&image, 8, 8, [0, 0, 255, 128]);
}

#[test]
fn nested_opacity_groups_compose_multiplicatively() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let mut scene = Scene::new();
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::PopOpacity);
    scene.push(SceneCommand::PopOpacity);

    let image = renderer
        .render_layers(&[RenderLayer::new(&scene)], &mut UnusedRasterizer)
        .unwrap();
    // Half of a half is a quarter, which an 8-bit layer stores as 64.
    assert_close(&image, 8, 8, [255, 0, 0, 64]);
}

#[test]
fn opacity_group_respects_the_enclosing_clip() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let mut scene = Scene::new();
    scene.push_clip(Rect::new(0.0, 0.0, 8.0, 16.0));
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::PopOpacity);
    scene.pop_clip();

    let image = renderer
        .render_layers(&[RenderLayer::new(&scene)], &mut UnusedRasterizer)
        .unwrap();
    assert_close(&image, 4, 8, [255, 0, 0, 128]);
    assert_pixel(&image, 12, 8, [0, 0, 0, 0]);
}

#[test]
fn opacity_groups_do_not_force_a_full_repaint() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let mut background = Scene::new();
    background.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    renderer
        .render_layers(&[RenderLayer::new(&background)], &mut UnusedRasterizer)
        .unwrap();

    let mut overlay = Scene::new();
    overlay.push(SceneCommand::PushOpacity { alpha: 0.5 });
    overlay.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: BLUE,
        radius: [0.0, 0.0],
    });
    overlay.push(SceneCommand::PopOpacity);
    let (image, stats) = renderer
        .render_layers_damage(
            &[RenderLayer::new(&background), RenderLayer::new(&overlay)],
            &Damage::rect(Rect::new(0.0, 0.0, 8.0, 8.0)),
            &mut UnusedRasterizer,
        )
        .unwrap();

    assert_eq!(stats.damage_pixels, 8 * 8, "{stats:?}");
    // Only the damaged corner is recomposited. Half of the blue over the red
    // background leaves 127.5 in red and in blue: the two channels hold the
    // same float value, so asserting different bytes for them would be
    // self-contradictory.
    assert_close(&image, 4, 4, [128, 0, 128, 255]);
    // The untouched half keeps the previous red frame.
    assert_pixel(&image, 12, 12, [255, 0, 0, 255]);
}

#[test]
fn unbalanced_opacity_groups_are_rejected() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let mut scene = Scene::new();
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    let result = renderer.render_layers(&[RenderLayer::new(&scene)], &mut UnusedRasterizer);

    assert!(matches!(
        result,
        Err(meneau_render::RenderError::UnbalancedOpacity)
    ));
}

#[test]
fn partial_damage_clears_and_repaints_only_listed_regions() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 64);
    let mut first_scene = Scene::new();
    first_scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    let image = renderer
        .render_layers(&[RenderLayer::new(&first_scene)], &mut UnusedRasterizer)
        .unwrap();
    assert_pixel(&image, 0, 0, [255, 0, 0, 255]);
    assert_pixel(&image, 32, 32, [255, 0, 0, 255]);

    let mut second_scene = Scene::new();
    second_scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 8.0, 8.0),
        color: BLUE,
        radius: [0.0, 0.0],
    });
    second_scene.push(SceneCommand::FillRect {
        rect: Rect::new(40.0, 40.0, 8.0, 8.0),
        color: GREEN,
        radius: [0.0, 0.0],
    });
    let damage = Damage::rects([
        Rect::new(0.0, 0.0, 16.0, 16.0),
        Rect::new(40.0, 40.0, 16.0, 16.0),
    ]);
    let (image, stats) = renderer
        .render_layers_damage(
            &[RenderLayer::new(&second_scene)],
            &damage,
            &mut UnusedRasterizer,
        )
        .unwrap();

    assert_pixel(&image, 2, 2, [0, 0, 255, 255]);
    assert_pixel(&image, 12, 12, [0, 0, 0, 0]);
    assert_pixel(&image, 32, 32, [255, 0, 0, 255]);
    assert_pixel(&image, 44, 44, [0, 128, 0, 255]);
    assert_eq!(stats.damage_rects, 2, "{stats:?}");
    assert_eq!(stats.damage_pixels, 512, "{stats:?}");
    assert_eq!(stats.draw_calls, 2, "one draw per region per batch");
}

#[test]
fn damage_none_reuses_the_previous_frame() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    let image = renderer
        .render_layers(&[RenderLayer::new(&scene)], &mut UnusedRasterizer)
        .unwrap();
    assert_pixel(&image, 16, 16, [255, 0, 0, 255]);

    let empty = Scene::new();
    let (image, stats) = renderer
        .render_layers_damage(
            &[RenderLayer::new(&empty)],
            &Damage::None,
            &mut UnusedRasterizer,
        )
        .unwrap();
    assert_pixel(&image, 16, 16, [255, 0, 0, 255]);
    assert_eq!(stats.damage_rects, 0, "{stats:?}");
    assert_eq!(stats.damage_pixels, 0, "{stats:?}");
    assert_eq!(stats.draw_calls, 0, "{stats:?}");
}

#[test]
fn first_partial_render_forces_a_full_repaint() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        color: RED,
        radius: [0.0, 0.0],
    });
    let (image, stats) = renderer
        .render_layers_damage(
            &[RenderLayer::new(&scene)],
            &Damage::None,
            &mut UnusedRasterizer,
        )
        .unwrap();
    assert_pixel(&image, 16, 16, [255, 0, 0, 255]);
    assert_eq!(stats.damage_rects, 1, "{stats:?}");
    assert_eq!(stats.damage_pixels, 1024, "{stats:?}");
}

#[test]
fn blit_copies_retained_contents_to_a_new_target() {
    let _gpu = GPU_LOCK.lock();
    let (device, queue) = shared_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let size = 64;
    let source = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("meneau blit test source"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let pixels = [BLUE_RGBA; 64 * 64].concat();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &source,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size * 4),
            rows_per_image: Some(size),
        },
        wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
    );
    let source_view = source.create_view(&wgpu::TextureViewDescriptor::default());
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("meneau blit test target"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let gpu =
        GpuRenderer::new_with_device(device.clone(), queue.clone(), format, size, size).unwrap();

    gpu.blit(&source_view, &target_view).unwrap();
    let pixels = read_texture(&device, &queue, &target, size, size);
    assert_eq!(&pixels[..4], &BLUE_RGBA);
    let last = ((size * size - 1) * 4) as usize;
    assert_eq!(&pixels[last..last + 4], &BLUE_RGBA);
}

const BLUE_RGBA: [u8; 4] = [0, 0, 255, 255];

fn read_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let unpadded_row = width * 4;
    let padded_row = unpadded_row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
        * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("meneau blit test readback"),
        size: u64::from(padded_row) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("meneau blit test readback encoder"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    receiver.recv().unwrap().unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut pixels = vec![0u8; (unpadded_row * height) as usize];
    for row in 0..height as usize {
        let source_start = row * padded_row as usize;
        let destination_start = row * unpadded_row as usize;
        pixels[destination_start..destination_start + unpadded_row as usize]
            .copy_from_slice(&mapped[source_start..source_start + unpadded_row as usize]);
    }
    drop(mapped);
    buffer.unmap();
    pixels
}

#[test]
fn only_changed_instance_spans_are_uploaded() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 64);
    let make_scene = |last: Color| {
        paint_scene(64, 64, move || {
            div()
                .w(64.0)
                .h(64.0)
                .bg(WHITE)
                .child(div().w(16.0).h(16.0).bg(RED))
                .child(div().w(16.0).h(16.0).bg(GREEN))
                .child(div().w(16.0).h(16.0).bg(BLUE))
                .child(div().w(16.0).h(16.0).bg(last))
                .into_node()
        })
    };
    let scene = make_scene(RED);
    let mut rasterizer = UnusedRasterizer;
    let (_, first) = renderer.render_with_stats(&scene, &mut rasterizer).unwrap();
    let (_, identical) = renderer.render_with_stats(&scene, &mut rasterizer).unwrap();
    assert!(first.instance_upload_bytes > 0);
    assert_eq!(
        identical.instance_upload_bytes, 0,
        "an identical frame should reuse the uploaded instance buffers"
    );

    let changed = make_scene(BLUE);
    let (_, partial) = renderer
        .render_with_stats(&changed, &mut rasterizer)
        .unwrap();
    assert!(partial.instance_upload_bytes > 0);
    assert!(
        partial.instance_upload_bytes < first.instance_upload_bytes,
        "only the changed suffix should upload: {} vs {}",
        partial.instance_upload_bytes,
        first.instance_upload_bytes
    );
}

#[test]
fn srgb_targets_receive_linearized_scene_colors() {
    let _gpu = GPU_LOCK.lock();
    let (device, queue) = shared_device();
    let size = 4;
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("meneau srgb target"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut gpu =
        GpuRenderer::new_with_device(device.clone(), queue.clone(), format, size, size).unwrap();
    let scene = paint_scene(size, size, move || {
        div()
            .w(size as f32)
            .h(size as f32)
            .bg(Color::rgb(128, 128, 128))
            .into_node()
    });
    gpu.render(&target_view, &scene, &mut UnusedRasterizer)
        .unwrap();

    let pixels = read_texture(&device, &queue, &target, size, size);
    for channel in &pixels[..3] {
        assert!(
            channel.abs_diff(128) <= 1,
            "sRGB round-trip should preserve mid gray, got {pixels:?}"
        );
    }
    assert_eq!(pixels[3], 255);
}

#[test]
fn srgb_targets_decode_color_glyphs_before_blending() {
    let _gpu = GPU_LOCK.lock();
    let (device, queue) = shared_device();
    let size = 24;
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("meneau srgb color glyph target"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut gpu =
        GpuRenderer::new_with_device(device.clone(), queue.clone(), format, size, size).unwrap();
    let mut fonts = FONTS.lock();
    let line = fonts.shape_line("A", &TextStyle::default()).unwrap();
    let mut scene = Scene::new();
    push_shaped_line(
        &mut scene,
        &line,
        Point::new(4.0, 4.0),
        WHITE,
        QuarterTurn::None,
        None,
    );
    gpu.render(&target_view, &scene, &mut GrayColorRasterizer)
        .unwrap();

    let pixels = read_texture(&device, &queue, &target, size, size);
    let mut opaque = 0;
    for pixel in pixels.as_chunks::<4>().0 {
        if pixel[3] == 0 {
            continue;
        }
        opaque += 1;
        for channel in &pixel[..3] {
            assert!(
                channel.abs_diff(128) <= 2,
                "color glyph should preserve mid gray, got {pixel:?}"
            );
        }
    }
    assert!(opaque > 0, "test glyph did not produce any pixels");
}

/// A color glyph whose straight color is dim red at half coverage.
///
/// The straight value is deliberately not the glyph's rendered brightness:
/// a renderer that treats straight color as premultiplied renders it roughly
/// twice as bright as the authored color.
struct TranslucentColorRasterizer;

impl GlyphRasterizer for TranslucentColorRasterizer {
    fn rasterize(
        &mut self,
        _glyph: &ShapedGlyph,
        _weight: FontWeight,
    ) -> Result<GlyphImage, TextError> {
        GlyphImage::new(
            2,
            2,
            0,
            0,
            meneau_text::GlyphContent::Color,
            [64, 0, 0, 128].repeat(4),
        )
    }
}

#[test]
fn translucent_color_glyphs_blend_as_straight_sources() {
    let _gpu = GPU_LOCK.lock();
    let scene = paint_scene(32, 32, || div().w(32.0).h(32.0).bg(WHITE).into_node());
    let mut fonts = FONTS.lock();
    let line = fonts.shape_line("A", &TextStyle::default()).unwrap();
    let mut scene_with_text = scene.clone();
    push_shaped_line(
        &mut scene_with_text,
        &line,
        Point::new(4.0, 4.0),
        Color::BLACK,
        QuarterTurn::None,
        None,
    );

    let with_glyph = renderer(32, 32)
        .render(&scene_with_text, &mut TranslucentColorRasterizer)
        .unwrap();
    let without_glyph = renderer(32, 32)
        .render(&scene, &mut UnusedRasterizer)
        .unwrap();

    // The glyph is straight (64, 0, 0) at alpha 128 over opaque white, so a
    // correct composite is 0.5 * glyph + 0.5 * white. Treating the straight
    // color as premultiplied would raise the red channel to about 191.
    let mut checked = 0;
    for y in 0..32u32 {
        for x in 0..32u32 {
            let glyph_pixel = with_glyph.pixel(x, y).unwrap();
            if glyph_pixel == without_glyph.pixel(x, y).unwrap() {
                continue;
            }
            checked += 1;
            assert!(
                glyph_pixel[0].abs_diff(159) <= 2
                    && glyph_pixel[1].abs_diff(127) <= 2
                    && glyph_pixel[2].abs_diff(127) <= 2,
                "color glyph pixel ({x}, {y}) = {glyph_pixel:?}, expected about (159, 127, 127)"
            );
        }
    }
    assert!(checked > 0, "the color glyph produced no pixels");
}

#[test]
fn opacity_groups_honor_partial_damage() {
    let _gpu = GPU_LOCK.lock();
    let mut rasterizer = UnusedRasterizer;

    // The first scene paints a marker far away from the translucent group.
    let first_scene = paint_scene(32, 32, || {
        div()
            .flex_col()
            .w(32.0)
            .h(32.0)
            .bg(WHITE)
            .child(div().w(16.0).h(16.0).opacity(0.5).bg(RED))
            .child(div().w(4.0).h(4.0).bg(GREEN))
            .into_node()
    });
    // The second scene changes only the translucent group.
    let second_scene = paint_scene(32, 32, || {
        div()
            .flex_col()
            .w(32.0)
            .h(32.0)
            .bg(WHITE)
            .child(div().w(16.0).h(16.0).opacity(0.5).bg(BLUE))
            .into_node()
    });

    // Partial repaint: only the group changed, so only its rectangle is
    // damaged. The marker outside that rectangle must survive.
    let mut partial = renderer(32, 32);
    partial
        .render_layers_damage(
            &[RenderLayer::new(&first_scene)],
            &Damage::Full,
            &mut rasterizer,
        )
        .unwrap();
    let (partial_image, partial_stats) = partial
        .render_layers_damage(
            &[RenderLayer::new(&second_scene)],
            &Damage::rect(Rect::new(0.0, 0.0, 16.0, 16.0)),
            &mut rasterizer,
        )
        .unwrap();

    // A full repaint of the same scene is the reference for the damaged
    // region.
    let mut full = renderer(32, 32);
    let (full_image, _) = full
        .render_layers_damage(
            &[RenderLayer::new(&second_scene)],
            &Damage::Full,
            &mut rasterizer,
        )
        .unwrap();

    assert_eq!(
        partial_image.pixel(2, 18),
        Some([0, 128, 0, 255]),
        "a partial repaint must not clear pixels outside the damage region"
    );
    for y in 0..16u32 {
        for x in 0..16u32 {
            assert_eq!(
                partial_image.pixel(x, y),
                full_image.pixel(x, y),
                "partial repaint differs from a full repaint at ({x}, {y})"
            );
        }
    }
    assert_eq!(
        partial_stats.damage_pixels,
        16 * 16,
        "the opacity group forced a larger repaint than requested: {partial_stats:?}"
    );
}

#[test]
fn reports_frame_work_and_atlas_reuse() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 48);
    let mut scene = paint_scene(64, 48, || {
        div()
            .w(64.0)
            .h(48.0)
            .bg(WHITE)
            .child(div().w(8.0).h(8.0).bg(RED))
            .into_node()
    });
    let mut fonts = FONTS.lock();
    let line = fonts.shape_line("M", &TextStyle::default()).unwrap();
    push_shaped_line(
        &mut scene,
        &line,
        Point::new(8.0, 8.0),
        Color::BLACK,
        QuarterTurn::None,
        None,
    );

    let (_, first) = renderer.render_with_stats(&scene, &mut *fonts).unwrap();
    assert_eq!(first.rects, 2);
    assert_eq!(first.glyphs, 1);
    assert_eq!(first.draw_calls, 2);
    assert_eq!(first.atlas_uploads, 1, "{first:?}");
    assert!(first.atlas_upload_bytes > 0, "{first:?}");

    let (_, second) = renderer.render_with_stats(&scene, &mut *fonts).unwrap();
    assert_eq!(second.rects, first.rects);
    assert_eq!(second.glyphs, first.glyphs);
    assert_eq!(second.draw_calls, first.draw_calls);
    assert_eq!(second.atlas_uploads, 0, "{second:?}");
    assert_eq!(second.atlas_upload_bytes, 0, "{second:?}");
    assert_eq!(second.glyph_cache_hits, 1, "{second:?}");
}

#[test]
fn the_cpu_and_gpu_backends_render_the_same_scene() {
    // The rendering contract promises that both backends agree on a scene.
    // The CPU backend composites in the encoded space, which is the space a
    // non-sRGB target uses, so the two images must match.
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(4.0, 4.0, 12.0, 12.0),
        color: Color::rgba(255, 0, 0, 128),
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(8.0, 8.0, 8.0, 8.0),
        color: Color::rgba(0, 0, 255, 200),
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PopOpacity);

    let mut rasterizer = UnusedRasterizer;
    let mut cpu = CpuRenderer::new(32, 32).unwrap();
    let cpu_image = cpu.render(&scene, &mut rasterizer).unwrap();
    let mut gpu = renderer(32, 32);
    let gpu_image = gpu.render(&scene, &mut rasterizer).unwrap();

    for y in 0..32u32 {
        for x in 0..32u32 {
            let cpu_pixel = cpu_image.pixel(x, y).unwrap();
            let gpu_pixel = gpu_image.pixel(x, y).unwrap();
            for channel in 0..4 {
                assert!(
                    cpu_pixel[channel].abs_diff(gpu_pixel[channel]) <= 1,
                    "pixel ({x}, {y}) channel {channel}: cpu {cpu_pixel:?} gpu {gpu_pixel:?}"
                );
            }
        }
    }
}

/// The CPU backend gathers the glyph texels of a rotated run.
///
/// The GPU backend rotates the glyph quad and samples the atlas once per
/// destination pixel. The CPU backend used to scatter the source texels
/// onto their rotated positions instead, which gave a pixel a different
/// texel whenever the pivot did not land on a texel center, so the two
/// backends drew different images.
#[test]
fn the_cpu_and_gpu_agree_on_rotated_text() {
    let _gpu = GPU_LOCK.lock();
    let mut fonts = FONTS.lock();
    let line = fixed_text_line(&mut fonts);
    drop(fonts);
    let mut rasterizer = CheckerMaskRasterizer;
    let mut cpu = CpuRenderer::new(12, 12).unwrap();
    let mut gpu = renderer(12, 12);
    for rotation in [
        QuarterTurn::Clockwise90,
        QuarterTurn::Clockwise180,
        QuarterTurn::Clockwise270,
    ] {
        // Non-integral pivots that keep every destination pixel center away
        // from exact integer texel seams (`px ± py = k + 0.5` for 90°/270°
        // and `2*px` or `2*py = k + 0.5` for 180°): with nearest sampling on a
        // 1-texel checkerboard, a 1 ULP barycentric difference across GPU
        // drivers (such as DX12 WARP vs Vulkan Lavapipe) flips `floor()` across
        // an exact seam.
        for pivot in [
            Point::new(4.0, 4.0),
            Point::new(4.125, 4.1875),
            Point::new(4.6875, 4.375),
        ] {
            let mut scene = Scene::new();
            push_shaped_line(
                &mut scene,
                &line,
                Point::ZERO,
                Color::WHITE,
                rotation,
                Some(pivot),
            );
            let cpu_image = cpu.render(&scene, &mut rasterizer).unwrap();
            let gpu_image = gpu.render(&scene, &mut rasterizer).unwrap();

            for y in 0..12u32 {
                for x in 0..12u32 {
                    let cpu_pixel = cpu_image.pixel(x, y).unwrap();
                    let gpu_pixel = gpu_image.pixel(x, y).unwrap();
                    for channel in 0..4 {
                        assert!(
                            cpu_pixel[channel].abs_diff(gpu_pixel[channel]) <= 1,
                            "{rotation:?} about {pivot:?} pixel ({x}, {y}) channel {channel}: cpu {cpu_pixel:?} gpu {gpu_pixel:?}"
                        );
                    }
                }
            }
        }
    }
}

/// Builds a scene with a group that holds a nested group and a sibling
/// group, each with a different alpha.
fn nested_group_scene() -> Scene {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PushOpacity { alpha: 0.25 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: Color::BLACK,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(2.0, 2.0, 8.0, 8.0),
        color: RED,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PopOpacity);
    scene.push(SceneCommand::PopOpacity);
    scene.push(SceneCommand::PushOpacity { alpha: 0.75 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(16.0, 0.0, 16.0, 16.0),
        color: BLUE,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PopOpacity);
    scene
}

/// Builds a scene with `count` sibling groups over a white background.
fn sibling_group_scene(count: u32) -> Scene {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    for _ in 0..count {
        scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 32.0, 32.0),
            color: Color::BLACK,
            radius: [0.0; 2],
        });
        scene.push(SceneCommand::PopOpacity);
    }
    scene
}

#[test]
fn every_opacity_group_reads_its_own_alpha() {
    // Each group reads its alpha from its own slot of the shared uniform
    // buffer, so a mixed-up slot would show the wrong alpha.
    let _gpu = GPU_LOCK.lock();
    let mut gpu = renderer(32, 32);
    let scene = nested_group_scene();
    let image = gpu.render(&scene, &mut UnusedRasterizer).unwrap();

    // Inside the nested group: 0.5 red inside 0.25 black over white.
    assert_close(&image, 8, 8, [223, 191, 191, 255]);
    // Inside the outer group but outside the nested one.
    assert_close(&image, 14, 14, [191, 191, 191, 255]);
    // Inside the sibling group with the other alpha.
    assert_close(&image, 24, 8, [64, 64, 255, 255]);
}

#[test]
fn the_cpu_and_gpu_agree_on_nested_groups() {
    let _gpu = GPU_LOCK.lock();
    let scene = nested_group_scene();
    let mut cpu = CpuRenderer::new(32, 32).unwrap();
    let cpu_image = cpu.render(&scene, &mut UnusedRasterizer).unwrap();
    let mut gpu = renderer(32, 32);
    let gpu_image = gpu.render(&scene, &mut UnusedRasterizer).unwrap();

    for y in 0..32u32 {
        for x in 0..32u32 {
            let cpu_pixel = cpu_image.pixel(x, y).unwrap();
            let gpu_pixel = gpu_image.pixel(x, y).unwrap();
            for channel in 0..4 {
                assert!(
                    cpu_pixel[channel].abs_diff(gpu_pixel[channel]) <= 1,
                    "pixel ({x}, {y}) channel {channel}: cpu {cpu_pixel:?} gpu {gpu_pixel:?}"
                );
            }
        }
    }
}

/// A scene with a non-finite edge draws nothing on either backend.
///
/// The CPU backend drops a rectangle whose edge is not finite, so the GPU
/// backend has to drop it as well. A rectangle with a NaN edge is not empty,
/// so only an explicit finite check keeps it out of the frame.
#[test]
fn the_cpu_and_gpu_agree_on_a_non_finite_rect() {
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(f32::NAN, 0.0, 32.0, 32.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, f32::INFINITY, 32.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::StrokeRect {
        rect: Rect::new(0.0, f32::NAN, 32.0, 32.0),
        color: WHITE,
        radius: [0.0; 2],
        width: 2.0,
    });

    let mut rasterizer = UnusedRasterizer;
    let mut cpu = CpuRenderer::new(16, 16).unwrap();
    let cpu_image = cpu.render(&scene, &mut rasterizer).unwrap();
    let mut gpu = renderer(16, 16);
    let gpu_image = gpu.render(&scene, &mut rasterizer).unwrap();

    for y in 0..16u32 {
        for x in 0..16u32 {
            assert_eq!(
                cpu_image.pixel(x, y),
                Some([0, 0, 0, 0]),
                "the CPU painted ({x}, {y})"
            );
            assert_eq!(
                gpu_image.pixel(x, y),
                Some([0, 0, 0, 0]),
                "the GPU painted ({x}, {y})"
            );
        }
    }
}

#[test]
fn more_groups_than_before_rebuild_the_composite_bind_groups() {
    // The shared uniform buffer grows when a frame needs more slots, and
    // the bind groups that reference it are rebuilt with it.
    let _gpu = GPU_LOCK.lock();
    let mut gpu = renderer(32, 32);
    gpu.render(&sibling_group_scene(1), &mut UnusedRasterizer)
        .unwrap();
    let grown = gpu
        .render(&sibling_group_scene(3), &mut UnusedRasterizer)
        .unwrap();
    let again = gpu
        .render(&sibling_group_scene(3), &mut UnusedRasterizer)
        .unwrap();
    let fresh = renderer(32, 32)
        .render(&sibling_group_scene(3), &mut UnusedRasterizer)
        .unwrap();

    assert_eq!(grown, again, "the grown uniform buffer changed the result");
    assert_eq!(
        again, fresh,
        "the grown uniform buffer differs from a fresh one"
    );
}

#[test]
fn the_composite_pass_allocates_nothing_after_the_first_frame() {
    let _gpu = GPU_LOCK.lock();
    let mut gpu = renderer(32, 32);
    let scene = nested_group_scene();
    gpu.render(&scene, &mut UnusedRasterizer).unwrap();
    let uniforms = gpu.composite_uniform_allocations();
    let bind_groups = gpu.composite_bind_group_allocations();
    assert!(uniforms >= 1, "{uniforms}");
    assert!(bind_groups >= 1, "{bind_groups}");

    for _ in 0..8 {
        gpu.render(&scene, &mut UnusedRasterizer).unwrap();
        assert_eq!(gpu.composite_uniform_allocations(), uniforms);
        assert_eq!(gpu.composite_bind_group_allocations(), bind_groups);
    }
}

#[test]
fn opacity_group_layers_are_reused_across_frames() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(4.0, 4.0, 16.0, 16.0),
        color: RED,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PopOpacity);
    let mut rasterizer = UnusedRasterizer;

    // The first frame allocates the group layer.
    assert_eq!(renderer.opacity_layer_allocations(), 0);
    renderer.render(&scene, &mut rasterizer).unwrap();
    assert_eq!(renderer.opacity_layer_allocations(), 1);

    // Every later frame reuses it instead of allocating a new texture.
    for frame in 0..8 {
        renderer.render(&scene, &mut rasterizer).unwrap();
        assert_eq!(
            renderer.opacity_layer_allocations(),
            1,
            "frame {frame} allocated another layer"
        );
    }
}

#[test]
fn nested_opacity_group_layers_survive_a_resize() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(32, 32);
    let mut scene = Scene::new();
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(4.0, 4.0, 16.0, 16.0),
        color: RED,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PopOpacity);
    scene.push(SceneCommand::PopOpacity);
    let mut rasterizer = UnusedRasterizer;

    // Two nested groups need two layers.
    renderer.render(&scene, &mut rasterizer).unwrap();
    assert_eq!(renderer.opacity_layer_allocations(), 2);
    for _ in 0..4 {
        renderer.render(&scene, &mut rasterizer).unwrap();
        assert_eq!(renderer.opacity_layer_allocations(), 2);
    }

    // A resize drops the retained layers, because they have the old size.
    renderer.resize(16, 16).unwrap();
    renderer.render(&scene, &mut rasterizer).unwrap();
    assert_eq!(renderer.opacity_layer_allocations(), 4);
}

#[test]
fn nested_opacity_groups_repaint_only_the_damaged_region() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let mut background = Scene::new();
    background.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: RED,
        radius: [0.0; 2],
    });
    // The inner group is fully opaque in the first frame and half opaque in
    // the second, so the two composites differ.
    let overlay = |inner: f32| {
        let mut scene = Scene::new();
        scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
        scene.push(SceneCommand::PushOpacity { alpha: inner });
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 16.0, 16.0),
            color: BLUE,
            radius: [0.0; 2],
        });
        scene.push(SceneCommand::PopOpacity);
        scene.push(SceneCommand::PopOpacity);
        scene
    };

    renderer
        .render_layers(
            &[
                RenderLayer::new(&background),
                RenderLayer::new(&overlay(0.5)),
            ],
            &mut UnusedRasterizer,
        )
        .unwrap();
    let (image, stats) = renderer
        .render_layers_damage(
            &[
                RenderLayer::new(&background),
                RenderLayer::new(&overlay(1.0)),
            ],
            &Damage::rect(Rect::new(0.0, 0.0, 8.0, 8.0)),
            &mut UnusedRasterizer,
        )
        .unwrap();

    assert_eq!(stats.damage_pixels, 8 * 8, "{stats:?}");
    // The damaged corner carries the new composite: an opaque blue inner
    // group at half opacity over the red background. The undamaged half keeps
    // the previous frame, whose inner group was half opaque. The two differ
    // by 64 in the blue channel, so a tolerance of two still separates them.
    assert_close(&image, 4, 4, [128, 0, 127, 255]);
    assert_close(&image, 12, 12, [191, 0, 64, 255]);
}

#[test]
fn an_srgb_target_composites_an_opacity_group_in_linear_light() {
    // A mid gray at half group opacity over an opaque white background.
    // The encoded space blends the stored bytes: the group layer holds
    // premultiplied gray 128 at alpha 255, the composite multiplies it by
    // 0.5 into premultiplied 64 at alpha 128, and the source-over of that
    // onto white is 255 - 128 + 64, which is 191. The linear space decodes
    // the gray to 0.216 and the white to 1.0, blends to 0.608, and encodes
    // back to 205. A group that composited in the wrong space would land
    // somewhere else, which the fourteen step gap between the two
    // expectations detects.
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(4.0, 4.0, 8.0, 8.0),
        color: Color::rgb(128, 128, 128),
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PopOpacity);

    let encoded = render_pixel(wgpu::TextureFormat::Rgba8Unorm, &scene, 8, 8);
    let srgb = render_pixel(wgpu::TextureFormat::Rgba8UnormSrgb, &scene, 8, 8);
    // The encoded value sits on a rounding boundary of the 8-bit composite,
    // so it is compared with the two step tolerance the other composite
    // assertions use. The sRGB value is far enough away that the tolerance
    // still tells the two blending spaces apart.
    for channel in 0..3 {
        assert!(encoded[channel].abs_diff(191) <= 2, "encoded = {encoded:?}");
    }
    assert_eq!(encoded[3], 255, "encoded = {encoded:?}");
    assert!(
        srgb[0].abs_diff(encoded[0]) > 8,
        "encoded {encoded:?} and srgb {srgb:?} must differ"
    );
    assert_eq!(srgb, [205, 205, 205, 255], "srgb = {srgb:?}");
}

/// The CPU renderer reproduces the pixels of an sRGB GPU target.
///
/// The GPU backend composites in linear light when the target format is
/// sRGB. A CPU renderer that switches to linear light blends the same way,
/// so both backends report the same image for the same scene. The test
/// covers an opaque pixel, a translucent pixel, a pixel that only an
/// opacity group reaches, and a pixel nothing reaches.
#[test]
fn the_cpu_and_gpu_agree_on_an_srgb_target() {
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(2.0, 2.0, 4.0, 12.0),
        color: Color::rgba(128, 128, 128, 128),
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(8.0, 8.0, 4.0, 4.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PushOpacity { alpha: 0.5 });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(12.0, 0.0, 4.0, 4.0),
        color: Color::rgb(128, 128, 128),
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PopOpacity);

    let mut cpu = CpuRenderer::new(16, 16).unwrap().with_linear_colors(true);
    let cpu_image = cpu.render(&scene, &mut UnusedRasterizer).unwrap();

    for (x, y) in [(3, 8), (10, 10), (13, 2), (0, 0)] {
        let stored = render_pixel(wgpu::TextureFormat::Rgba8UnormSrgb, &scene, x, y);
        let cpu_pixel = cpu_image.pixel(x, y).unwrap();
        assert!(
            cpu_pixel[3].abs_diff(stored[3]) <= 1,
            "pixel ({x}, {y}) alpha: cpu {cpu_pixel:?} gpu {stored:?}"
        );
        // The color is compared in its premultiplied form. The hardware
        // rounds its sRGB conversion differently than the CPU does, and a
        // stored byte that differs by one grows into a larger difference
        // once the image divides it by a small alpha.
        for channel in 0..3 {
            let linear = meneau_core::srgb_to_linear(f32::from(cpu_pixel[channel]) / 255.0)
                * (f32::from(cpu_pixel[3]) / 255.0);
            let premultiplied = (meneau_core::linear_to_srgb(linear) * 255.0).round() as u32;
            assert!(
                premultiplied.abs_diff(u32::from(stored[channel])) <= 1,
                "pixel ({x}, {y}) channel {channel}: cpu {cpu_pixel:?} gpu {stored:?}"
            );
        }
    }

    // Where the frame is opaque, the two images are the same bytes.
    let stored = render_pixel(wgpu::TextureFormat::Rgba8UnormSrgb, &scene, 10, 10);
    assert_eq!(stored, [255, 255, 255, 255]);
    assert_eq!(cpu_image.pixel(10, 10), Some([255, 255, 255, 255]));
}

/// The gradient kinds and the blend modes have to reach the same pixels in
/// both backends.
///
/// The CPU backend composites in the encoded space, which is the space a
/// non-sRGB target uses, so the two images must match.
#[test]
fn the_cpu_and_gpu_backends_render_the_same_gradients_and_blends() {
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        color: Color::rgb(128, 128, 128),
        radius: [0.0; 2],
    });
    scene.push_gradient(
        Rect::new(0.0, 0.0, 16.0, 16.0),
        [0.0; 2],
        RadialGradient::new(Point::new(0.5, 0.5), Point::new(0.5, 0.5))
            .with_stop(0.0, RED)
            .with_stop(1.0, BLUE),
    );
    scene.push_gradient(
        Rect::new(16.0, 0.0, 16.0, 16.0),
        [0.0; 2],
        ConicGradient::new(Point::new(0.5, 0.5), 0.0)
            .with_stop(0.0, RED)
            .with_stop(0.25, Color::rgb(0, 255, 0))
            .with_stop(0.5, BLUE)
            .with_stop(0.75, Color::WHITE)
            .with_stop(1.0, RED),
    );
    scene.push(SceneCommand::PushBlend {
        mode: BlendMode::Multiply,
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 16.0, 16.0, 16.0),
        color: Color::rgb(128, 128, 128),
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PopBlend);
    scene.push(SceneCommand::PushBlend {
        mode: BlendMode::Screen,
    });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(16.0, 16.0, 16.0, 16.0),
        color: Color::rgb(128, 128, 128),
        radius: [0.0; 2],
    });
    scene.push(SceneCommand::PopBlend);

    let mut rasterizer = UnusedRasterizer;
    let mut cpu = CpuRenderer::new(32, 32).unwrap();
    let cpu_image = cpu.render(&scene, &mut rasterizer).unwrap();
    let mut gpu = renderer(32, 32);
    let gpu_image = gpu.render(&scene, &mut rasterizer).unwrap();

    for y in 0..32u32 {
        for x in 0..32u32 {
            let cpu_pixel = cpu_image.pixel(x, y).unwrap();
            let gpu_pixel = gpu_image.pixel(x, y).unwrap();
            for channel in 0..4 {
                assert!(
                    cpu_pixel[channel].abs_diff(gpu_pixel[channel]) <= 1,
                    "pixel ({x}, {y}) channel {channel}: cpu {cpu_pixel:?} gpu {gpu_pixel:?}"
                );
            }
        }
    }
}
/// Renders `scene` with both backends and asserts that every pixel agrees.
///
/// The CPU backend composites in the encoded space, which is the space a
/// non-sRGB target uses, so the two images must match within the one step the
/// UNORM conversion can differ by.
fn assert_backends_agree(
    width: u32,
    height: u32,
    scene: &Scene,
    rasterizer: &mut dyn GlyphRasterizer,
    label: &str,
) {
    let mut cpu = CpuRenderer::new(width, height).expect("CPU target");
    let cpu_image = cpu.render(scene, rasterizer).expect("CPU frame");
    let mut gpu = renderer(width, height);
    let gpu_image = gpu.render(scene, rasterizer).expect("GPU frame");
    for y in 0..height {
        for x in 0..width {
            let cpu_pixel = cpu_image.pixel(x, y).expect("inside the CPU image");
            let gpu_pixel = gpu_image.pixel(x, y).expect("inside the GPU image");
            assert!(
                cpu_pixel[3].abs_diff(gpu_pixel[3]) <= 1,
                "{label}: pixel ({x}, {y}) alpha: cpu {cpu_pixel:?} gpu {gpu_pixel:?}"
            );
            let cpu_alpha = f32::from(cpu_pixel[3]) / 255.0;
            let gpu_alpha = f32::from(gpu_pixel[3]) / 255.0;
            for channel in 0..3 {
                // Both images report straight alpha, and dividing a
                // premultiplied byte by a small alpha turns a one step
                // difference into a larger one. The comparison therefore runs
                // on the premultiplied value, which is what blending sees.
                let cpu = f32::from(cpu_pixel[channel]) / 255.0 * cpu_alpha;
                let gpu = f32::from(gpu_pixel[channel]) / 255.0 * gpu_alpha;
                assert!(
                    (cpu - gpu).abs() * 255.0 <= 1.5,
                    "{label}: pixel ({x}, {y}) channel {channel}: cpu {cpu_pixel:?} gpu {gpu_pixel:?}"
                );
            }
        }
    }
}

/// A scene text run with every optional field at its default.
fn scene_text_run(bounds: Rect, text: &str) -> SceneTextRun {
    let mut run = SceneTextRun::new(bounds, text, Color::BLACK);
    run.font_size = 16.0;
    run
}

/// A fill between two instances of the same image stays under the second one.
///
/// The image coalescer merges two consecutive instances of one texture and
/// blend mode into a single draw call. It used to merge them across an
/// intervening fill as well, which moved the second image in front of the
/// fill because the merged batch is painted where the first image was.
#[test]
fn a_fill_between_two_images_stays_under_the_second_image() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let texture = solid_image(4, 4, [255, 0, 0, 255]);
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 16.0, 16.0),
        [0.0; 2],
        texture.clone(),
        ImageFit::Fill,
    );
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: BLUE,
        radius: [0.0; 2],
    });
    scene.push_image(
        Rect::new(0.0, 0.0, 16.0, 16.0),
        [0.0; 2],
        texture,
        ImageFit::Fill,
    );
    let mut rasterizer = UnusedRasterizer;

    let (image, stats) = renderer.render_with_stats(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 8, 8, [255, 0, 0, 255]);
    assert_eq!(
        stats.draw_calls, 3,
        "the fill splits the images into their own draw calls: {stats:?}"
    );
}

/// Two consecutive instances of one texture still share a single draw call.
#[test]
fn consecutive_images_share_one_draw_call() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let texture = solid_image(4, 4, [255, 0, 0, 255]);
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 8.0, 16.0),
        [0.0; 2],
        texture.clone(),
        ImageFit::Fill,
    );
    scene.push_image(
        Rect::new(8.0, 0.0, 8.0, 16.0),
        [0.0; 2],
        texture,
        ImageFit::Fill,
    );
    let mut rasterizer = UnusedRasterizer;

    let (image, stats) = renderer.render_with_stats(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 4, 8, [255, 0, 0, 255]);
    assert_pixel(&image, 12, 8, [255, 0, 0, 255]);
    assert_eq!(
        stats.draw_calls, 1,
        "consecutive instances of one texture coalesce: {stats:?}"
    );
}
/// A plain clip inside a rounded parent keeps the parent's rounded corner.
///
/// The clip stack used to keep one radius set: pushing a child clip inside a
/// rounded one zeroed the radii, so the parent stopped clipping its corners.
#[test]
fn a_nested_plain_clip_keeps_the_rounded_corners_of_its_parent() {
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    scene.push_rounded_clip(Rect::new(0.0, 0.0, 64.0, 64.0), Corners::all(20.0));
    scene.push_clip(Rect::new(2.0, 2.0, 60.0, 60.0));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.pop_clip();
    scene.pop_clip();
    let mut rasterizer = UnusedRasterizer;

    let mut gpu = renderer(64, 64);
    let image = gpu.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 2, 2, [0, 0, 0, 0]);
    assert_pixel(&image, 14, 14, [255, 255, 255, 255]);
    assert_pixel(&image, 32, 32, [255, 255, 255, 255]);
    assert_pixel(&image, 1, 32, [0, 0, 0, 0]);
    assert_backends_agree(
        64,
        64,
        &scene,
        &mut rasterizer,
        "a plain clip inside a rounded parent",
    );
}

/// Two nested rounded clips keep both arcs.
#[test]
fn two_nested_rounded_clips_keep_their_corners() {
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    scene.push_rounded_clip(Rect::new(0.0, 0.0, 64.0, 64.0), Corners::all(20.0));
    scene.push_rounded_clip(Rect::new(8.0, 8.0, 48.0, 48.0), Corners::all(16.0));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.pop_clip();
    scene.pop_clip();
    let mut rasterizer = UnusedRasterizer;

    let mut gpu = renderer(64, 64);
    let image = gpu.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 8, 8, [0, 0, 0, 0]);
    assert_pixel(&image, 20, 20, [255, 255, 255, 255]);
    assert_pixel(&image, 2, 2, [0, 0, 0, 0]);
    assert_pixel(&image, 4, 32, [0, 0, 0, 0]);
    assert_backends_agree(64, 64, &scene, &mut rasterizer, "two nested rounded clips");
}

/// A rounded clip on a child smaller than its parent stays rounded.
#[test]
fn a_rounded_clip_on_a_smaller_child_stays_rounded() {
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    scene.push_rounded_clip(Rect::new(0.0, 0.0, 64.0, 64.0), Corners::all(8.0));
    scene.push_rounded_clip(Rect::new(8.0, 8.0, 32.0, 32.0), Corners::all(12.0));
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.pop_clip();
    scene.pop_clip();
    let mut rasterizer = UnusedRasterizer;

    let mut gpu = renderer(64, 64);
    let image = gpu.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 8, 8, [0, 0, 0, 0]);
    assert_pixel(&image, 24, 24, [255, 255, 255, 255]);
    assert_pixel(&image, 9, 24, [255, 255, 255, 255]);
    assert_backends_agree(
        64,
        64,
        &scene,
        &mut rasterizer,
        "a rounded clip on a smaller child",
    );
}

/// A fill with one radius per corner reaches every corner on both backends.
#[test]
fn per_corner_radii_paint_the_same_corners_on_both_backends() {
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillCornersRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: Color::rgb(240, 80, 60),
        radii: Corners::new(20.0, 0.0, 20.0, 0.0),
    });
    let mut rasterizer = UnusedRasterizer;

    let mut gpu = renderer(64, 64);
    let image = gpu.render(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 1, 1, [0, 0, 0, 0]);
    assert_pixel(&image, 62, 62, [0, 0, 0, 0]);
    assert_pixel(&image, 62, 1, [240, 80, 60, 255]);
    assert_pixel(&image, 1, 62, [240, 80, 60, 255]);
    assert_backends_agree(64, 64, &scene, &mut rasterizer, "per-corner radii");
}

/// A border with one width per side strokes only that side on both backends.
#[test]
fn per_edge_borders_paint_the_same_edges_on_both_backends() {
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    scene.push(SceneCommand::StrokeEdgesRect {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        color: WHITE,
        widths: Edges::new(6.0, 0.0, 0.0, 0.0),
        radii: Corners::ZERO,
    });
    scene.push(SceneCommand::StrokeEdgesRect {
        rect: Rect::new(8.0, 8.0, 48.0, 48.0),
        color: RED,
        widths: Edges::new(4.0, 0.0, 0.0, 4.0),
        radii: Corners::all(12.0),
    });
    let mut rasterizer = UnusedRasterizer;

    let mut gpu = renderer(64, 64);
    let image = gpu.render(&scene, &mut rasterizer).unwrap();

    // A top-only border leaves the other three sides empty: the CPU backend
    // used to turn the widest side into a full outline.
    assert_pixel(&image, 32, 2, [255, 255, 255, 255]);
    assert_pixel(&image, 32, 32, [0, 0, 0, 0]);
    assert_pixel(&image, 2, 32, [0, 0, 0, 0]);
    assert_pixel(&image, 61, 32, [0, 0, 0, 0]);
    // The second border strokes the top and left sides with a rounded corner.
    assert_pixel(&image, 30, 10, [255, 0, 0, 255]);
    assert_pixel(&image, 10, 30, [255, 0, 0, 255]);
    assert_pixel(&image, 10, 10, [0, 0, 0, 0]);
    assert_backends_agree(64, 64, &scene, &mut rasterizer, "per-edge borders");
}

/// A coloured span reaches the same pixels on both backends.
#[test]
fn the_cpu_and_gpu_agree_on_a_text_run_with_a_coloured_span() {
    let _gpu = GPU_LOCK.lock();
    let mut fonts = FONTS.lock();
    let mut run = scene_text_run(Rect::new(0.0, 0.0, 64.0, 24.0), "abc");
    run.spans = vec![TextStyleSpan {
        range: 1..2,
        color: Some(RED),
        weight: None,
        italic: None,
        underline: None,
        strikethrough: None,
        background: None,
    }];
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 64.0, 24.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.push_text(run);

    let mut cpu = CpuRenderer::new(64, 24).unwrap();
    let cpu_image = cpu.render(&scene, &mut *fonts).unwrap();
    assert_backends_agree(64, 24, &scene, &mut *fonts, "a coloured span");

    // The span reached the CPU path: some pixel mixes red with less green and
    // blue, which a run painted in the base black cannot produce.
    let mut saw_span = false;
    for y in 0..24 {
        for x in 0..64 {
            let pixel = cpu_image.pixel(x, y).unwrap();
            if u16::from(pixel[0]) > u16::from(pixel[1]) + 20 {
                saw_span = true;
            }
        }
    }
    assert!(saw_span, "the CPU frame does not contain the red span");
}

/// A wrapped run breaks the same rows on both backends.
#[test]
fn the_cpu_and_gpu_agree_on_a_wrapped_text_run() {
    let _gpu = GPU_LOCK.lock();
    let mut fonts = FONTS.lock();
    let mut run = scene_text_run(Rect::new(0.0, 0.0, 40.0, 64.0), "wrap this run");
    run.wrap = true;
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 40.0, 64.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    scene.push_text(run);

    let mut cpu = CpuRenderer::new(40, 64).unwrap();
    let cpu_image = cpu.render(&scene, &mut *fonts).unwrap();
    assert_backends_agree(40, 64, &scene, &mut *fonts, "a wrapped run");

    // The run needs more than one row, so ink appears well below the first
    // line: the CPU backend used to paint one unwrapped line.
    let mut rows_with_ink = 0;
    for y in 0..64 {
        let mut ink = false;
        for x in 0..40 {
            if cpu_image.pixel(x, y).unwrap()[0] < 200 {
                ink = true;
            }
        }
        if ink {
            rows_with_ink += 1;
        }
    }
    assert!(
        rows_with_ink > 20,
        "the wrapped run should cover several rows, got {rows_with_ink}"
    );
}

/// Two images of one size with different pixels get their own textures.
///
/// The image cache keeps a 64-bit fingerprint of the pixels and trusts it on a
/// hit, so a texture is never shared between images that differ. This test
/// pins the discriminating half of that assumption: the same size alone does
/// not make two images the same.
#[test]
fn images_with_different_content_do_not_share_a_texture() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 8);
    let mut scene = Scene::new();
    scene.push_image(
        Rect::new(0.0, 0.0, 8.0, 8.0),
        [0.0; 2],
        solid_image(4, 4, [255, 0, 0, 255]),
        ImageFit::Fill,
    );
    scene.push_image(
        Rect::new(8.0, 0.0, 8.0, 8.0),
        [0.0; 2],
        solid_image(4, 4, [0, 255, 0, 255]),
        ImageFit::Fill,
    );
    let mut rasterizer = UnusedRasterizer;

    let (image, stats) = renderer.render_with_stats(&scene, &mut rasterizer).unwrap();

    assert_pixel(&image, 4, 4, [255, 0, 0, 255]);
    assert_pixel(&image, 12, 4, [0, 255, 0, 255]);
    assert_eq!(stats.rects, 2, "{stats:?}");
}

/// An opacity group with an empty clip paints nothing and leaves no state.
///
/// The composite of a group whose scissor rectangle is empty is dropped. That
/// must not skip the rest of the draw sequence or leave the renderer pointing
/// at the group's layer on the next frame.
#[test]
fn an_opacity_group_with_an_empty_clip_paints_nothing() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(16, 16);
    let mut rasterizer = UnusedRasterizer;

    let mut empty = Scene::new();
    empty.push_clip(Rect::new(8.0, 8.0, 0.0, 0.0));
    empty.push(SceneCommand::PushOpacity { alpha: 0.5 });
    empty.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: RED,
        radius: [0.0; 2],
    });
    empty.push(SceneCommand::PopOpacity);
    empty.pop_clip();
    let image = renderer.render(&empty, &mut rasterizer).unwrap();
    for y in 0..16 {
        for x in 0..16 {
            assert_pixel(&image, x, y, [0, 0, 0, 0]);
        }
    }

    // The renderer is still usable and the next frame is complete.
    let mut full = Scene::new();
    full.push(SceneCommand::PushOpacity { alpha: 0.5 });
    full.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: BLUE,
        radius: [0.0; 2],
    });
    full.push(SceneCommand::PopOpacity);
    let image = renderer.render(&full, &mut rasterizer).unwrap();
    assert_close(&image, 8, 8, [0, 0, 255, 128]);
}

#[test]
fn transparent_base_scene_text_with_opaque_span_matches_on_both_backends() {
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    let mut run = SceneTextRun::new(
        Rect::new(4.0, 4.0, 56.0, 24.0),
        "AB",
        Color::rgba(0, 0, 0, 0),
    );
    run.font_size = 14.0;
    run.line_height = 18.0;
    run.spans = vec![TextStyleSpan {
        range: 1..2,
        color: Some(RED),
        background: None,
        weight: None,
        italic: None,
        underline: None,
        strikethrough: None,
    }];
    scene.push_text(run);
    let mut fonts = FONTS.lock();
    let mut cpu = CpuRenderer::new(64, 32).unwrap();
    let cpu_image = cpu.render(&scene, &mut *fonts).unwrap();
    let mut gpu = renderer(64, 32);
    let gpu_image = gpu.render(&scene, &mut *fonts).unwrap();
    drop(fonts);

    let mut painted = 0usize;
    for y in 0..32u32 {
        for x in 0..64u32 {
            let c = cpu_image.pixel(x, y).unwrap();
            let g = gpu_image.pixel(x, y).unwrap();
            if c[3] > 0 {
                painted += 1;
            }
            for ch in 0..4 {
                assert!(
                    c[ch].abs_diff(g[ch]) <= 1,
                    "pixel ({x}, {y}) ch {ch}: cpu {c:?} gpu {g:?}"
                );
            }
        }
    }
    assert!(
        painted > 0,
        "expected the opaque span to paint on both backends"
    );
}

#[test]
fn non_finite_scene_text_bounds_are_skipped_cleanly_on_both_backends() {
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    let mut run = SceneTextRun::new(Rect::new(0.0, 0.0, f32::INFINITY, 20.0), "hello", WHITE);
    run.font_size = 14.0;
    run.line_height = 18.0;
    run.wrap = true;
    scene.push_text(run);
    let mut fonts = FONTS.lock();
    let mut cpu = CpuRenderer::new(32, 32).unwrap();
    let cpu_image = cpu.render(&scene, &mut *fonts).unwrap();
    let mut gpu = renderer(32, 32);
    let gpu_image = gpu.render(&scene, &mut *fonts).unwrap();
    assert_eq!(cpu_image, gpu_image);
}

#[test]
fn darken_and_plus_lighter_match_between_cpu_and_gpu() {
    let _gpu = GPU_LOCK.lock();
    // 1. Darken with a transparent rect must leave the backdrop untouched on both backends.
    let mut darken_scene = Scene::new();
    darken_scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: WHITE,
        radius: [0.0; 2],
    });
    darken_scene.push(SceneCommand::PushBlend {
        mode: BlendMode::Darken,
    });
    darken_scene.push(SceneCommand::FillRect {
        rect: Rect::new(2.0, 2.0, 12.0, 12.0),
        color: Color::rgba(0, 0, 0, 0),
        radius: [0.0; 2],
    });
    darken_scene.push(SceneCommand::PopBlend);

    // 2. PlusLighter saturation followed by a translucent Normal overlay must clamp to 1.0 on CPU.
    let mut lighter_scene = Scene::new();
    lighter_scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: Color::rgb(204, 204, 204),
        radius: [0.0; 2],
    });
    lighter_scene.push(SceneCommand::PushBlend {
        mode: BlendMode::PlusLighter,
    });
    lighter_scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: Color::rgb(204, 204, 204),
        radius: [0.0; 2],
    });
    lighter_scene.push(SceneCommand::PopBlend);
    lighter_scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 16.0, 16.0),
        color: Color::rgba(0, 0, 0, 128),
        radius: [0.0; 2],
    });

    let mut rasterizer = UnusedRasterizer;
    let mut cpu = CpuRenderer::new(16, 16).unwrap();
    let mut gpu = renderer(16, 16);
    for (name, scene) in [("darken", darken_scene), ("plus_lighter", lighter_scene)] {
        let cpu_img = cpu.render(&scene, &mut rasterizer).unwrap();
        let gpu_img = gpu.render(&scene, &mut rasterizer).unwrap();
        let c = cpu_img.pixel(8, 8).unwrap();
        let g = gpu_img.pixel(8, 8).unwrap();
        for ch in 0..4 {
            assert!(
                c[ch].abs_diff(g[ch]) <= 1,
                "{name} ch {ch}: cpu {c:?} gpu {g:?}"
            );
        }
    }
}

#[test]
fn g14_wavy_decoration_preserves_retained_breaks_and_paints_on_both_backends() {
    let mut fonts = meneau_text::CosmicTextEngine::new();
    let mut run = scene_text_run(Rect::new(2., 2., 62., 90.), "one two three");
    let _guard = GPU_LOCK.lock();
    run.line_height = 22.;
    run.wrap = true;
    let style = meneau_text::TextStyle {
        font_size: run.font_size,
        line_height: run.line_height,
        ..Default::default()
    };
    let layout = fonts
        .layout_handle(run.text.clone(), 8, &style, Some(62.), run.direction, 1.25)
        .unwrap();
    run.layout = Some(layout.clone());
    let mut flat = Scene::new();
    flat.push_text(run.clone());
    run.decoration = meneau_core::TextDecoration::Wavy;
    let mut decorated = Scene::new();
    decorated.push_text(run);
    let decorated = decorated.scale(1.25);
    let flat = flat.scale(1.25);
    assert_eq!(decorated.texts()[0].layout.as_ref(), Some(&layout));
    assert_eq!(decorated.texts()[0].layout, flat.texts()[0].layout);
    let mut cpu = meneau_render::CpuRenderer::new(96, 120).unwrap();
    let mut gpu = meneau_render::Renderer::new(96, 120).unwrap();
    let misses = fonts.shape_cache_stats().misses;
    let a = cpu.render(&flat, &mut fonts).unwrap();
    let b = cpu.render(&decorated, &mut fonts).unwrap();
    assert!(a.pixels() != b.pixels());
    let a = gpu.render(&flat, &mut fonts).unwrap();
    let b = gpu.render(&decorated, &mut fonts).unwrap();
    assert!(a.pixels() != b.pixels());
    assert_eq!(misses, fonts.shape_cache_stats().misses);
}

#[test]
fn g18_direct_updates_preserve_click_listeners_and_match_pixels() {
    use meneau_core::{
        ClickCount, DevicePixels, DevicePoint, InputEvent, PointerButton, PointerContact,
        PointerEvent, PointerId,
    };
    use meneau_ui::runtime::{
        AnyView, AppContext, IntoNode, Node, Signal, Ui, View, WindowContext, div,
    };
    use std::{cell::Cell, rc::Rc};
    struct Bound {
        alpha: Signal<f32>,
        bg: Signal<Color>,
        clicks: Rc<Cell<u32>>,
    }
    impl View for Bound {
        fn view(&self, ui: &Ui<Self>) -> Node {
            div()
                .size_full()
                .opacity(self.alpha.clone())
                .bg(self.bg.clone())
                .border(2., RED)
                .border_color(self.bg.clone())
                .on_activate(ui.action(|this, _| this.clicks.set(this.clicks.get() + 1)))
                .into_node()
        }
    }
    let mut cx = AppContext::new();
    let mut win = WindowContext::new(Size::new(40., 40.), 1.);
    let alpha = cx.signal(1f32);
    let bg = cx.signal(Color::TRANSPARENT);
    let clicks = Rc::new(Cell::new(0));
    let root = AnyView::from_view(cx.new_entity(|_| Bound {
        alpha: alpha.clone(),
        bg: bg.clone(),
        clicks: clicks.clone(),
    }));
    let mut fonts = CosmicTextEngine::new();
    let mut cpu = CpuRenderer::new(40, 40).unwrap();
    let _ = win.render_root(&root, &mut cx, &mut fonts);
    for (value, color, expected) in [(0.5, RED, [255, 0, 0, 128]), (1., BLUE, [0, 0, 255, 255])] {
        alpha.set(value, &mut cx);
        bg.set(color, &mut cx);
        cx.clear_frame_dirty();
        let scene = win.render_root(&root, &mut cx, &mut fonts);
        let image = cpu.render(&scene, &mut fonts).unwrap();
        for x in [1, 20] {
            assert_eq!(
                image.pixel_at(DevicePoint(DevicePixels(x), DevicePixels(20))),
                Some(expected)
            );
        }
    }
    assert_eq!(win.layout_frames(), 1);
    let position = Point::new(20., 20.);
    for pointer in [
        PointerEvent::Pressed {
            position,
            pointer_id: PointerId::MOUSE,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
        PointerEvent::Released {
            position,
            pointer_id: PointerId::MOUSE,
            button: PointerButton::Left,
            click_count: ClickCount::SINGLE,
            contact: PointerContact::NONE,
        },
    ] {
        win.dispatch_input(InputEvent::Pointer(pointer), &mut cx);
    }
    assert_eq!(clicks.get(), 1);
}

#[test]
fn thin_strip_preserves_parent_arc() {
    let _gpu = GPU_LOCK.lock();
    let mut renderer = renderer(64, 64);
    let mut rasterizer = UnusedRasterizer;
    let mut scene = Scene::new();
    let rect = Rect::new(0., 0., 64., 64.);
    scene.push_rounded_clip(rect, Corners::all(20.));
    scene.push_clip(Rect::new(4., 4., 56., 3.));
    scene.push(SceneCommand::FillRect {
        rect,
        color: Color::rgb(255, 255, 255),
        radius: [0.; 2],
    });
    scene.pop_clip();
    scene.pop_clip();
    let image = renderer.render(&scene, &mut rasterizer).unwrap();
    assert_eq!(image.pixel(5, 4).unwrap(), [0; 4]);
    assert_eq!(image.pixel(32, 4).unwrap(), [255; 4]);
    assert_eq!(image.pixel(32, 7).unwrap(), [0; 4]);
}

#[test]
fn deep_clip_chains_grow_restore_and_reuse_storage() {
    let _gpu = GPU_LOCK.lock();
    let mut scene = Scene::new();
    let rect = Rect::new(0., 0., 64., 64.);
    scene.push_rounded_clip(rect, Corners::all(20.));
    for _ in 0..100 {
        scene.push_rounded_clip(rect, Corners::all(3.));
    }
    scene.push_clip(Rect::new(4., 4., 56., 3.));
    scene.push(SceneCommand::FillRect {
        rect,
        color: WHITE,
        radius: [0.; 2],
    });
    for _ in 0..102 {
        scene.pop_clip();
    }
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0., 0., 2., 2.),
        color: WHITE,
        radius: [0.; 2],
    });
    let mut gpu = renderer(64, 64);
    for _ in 0..2 {
        let image = gpu.render(&scene, &mut UnusedRasterizer).unwrap();
        assert_pixel(&image, 0, 0, [255; 4]);
        assert_pixel(&image, 5, 4, [0; 4]);
        assert_pixel(&image, 32, 4, [255; 4]);
    }
}
