use meneau_core::{
    Color, CommittedScene, Corners, Damage, Edges, ImageData, ImageFit, LinearGradient, PaintEdit,
    PaintValue, Point, Rect, Scene, SceneCommand, SceneCopyScope, SceneTextRun,
};
use meneau_render::{GpuRenderer, Image, RenderLayer, Renderer, RepaintReason};
use meneau_text::CosmicTextEngine;

#[derive(Clone, Copy)]
struct State {
    alpha: f32,
    fill: Color,
    stroke: Color,
    other: Color,
}

fn build(state: State) -> Scene {
    let mut s = Scene::new();
    let b = Rect::new(9.5, 7.75, 32.25, 24.);
    let radii = Corners::new(2., 8., 5., 0.);
    s.push_clip(Rect::new(3., 2., 47., 35.));
    s.push(SceneCommand::PushOpacity { alpha: state.alpha });
    s.push(SceneCommand::ShadowRect {
        rect: b,
        color: Color::rgba(4, 7, 60, 110),
        radius: [3.; 2],
        offset: Point::new(1., 1.),
        blur: 3.,
        spread: 1.,
    });
    s.push_rounded_clip(Rect::new(8., 7., 35., 30.), radii);
    s.push(SceneCommand::FillCornersRect {
        rect: b,
        color: state.fill,
        radii,
    });
    s.push(SceneCommand::PushOpacity { alpha: 0.5 });
    s.push_gradient(
        b,
        [4.; 2],
        LinearGradient::new(Point::new(0., 0.), Point::new(1., 0.))
            .with_stop(0., Color::WHITE)
            .with_stop(1., Color::TRANSPARENT),
    );
    s.push_image(
        Rect::new(21., 12., 10., 9.),
        [1.; 2],
        ImageData::from_rgba8(1, 1, [255, 0, 180, 180]).unwrap(),
        ImageFit::Fill,
    );
    s.push(SceneCommand::StrokeEdgesRect {
        rect: b,
        color: state.stroke,
        widths: Edges::new(2., 1., 3., 1.),
        radii,
    });
    let mut run = SceneTextRun::new(b, "Live", Color::BLACK);
    run.font_size = 10.;
    run.line_height = 12.;
    s.push_text(run);
    s.push(SceneCommand::PopOpacity);
    s.pop_clip();
    s.push(SceneCommand::PopOpacity);
    s.pop_clip();
    s.push(SceneCommand::FillRect {
        rect: Rect::new(83.75, 25.25, 14., 17.),
        radius: [3., 5.],
        color: state.other,
    });
    s.push(SceneCommand::StrokeRect {
        rect: Rect::new(87., 29., 14., 13.),
        radius: [1.; 2],
        color: state.stroke,
        width: 1.,
    });
    s
}

fn compare(incremental: &Image, reference: &Image, scale: f32, step: usize) -> (usize, u8) {
    assert_eq!(incremental.pixels().len(), reference.pixels().len());
    let mut mismatched_pixels = 0;
    let mut maximum_channel_error = 0;
    for (a, b) in incremental
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(reference.pixels().as_chunks::<4>().0)
    {
        if a != b {
            mismatched_pixels += 1;
            for (x, y) in a.iter().zip(b) {
                maximum_channel_error = maximum_channel_error.max(x.abs_diff(*y));
            }
        }
    }
    assert_eq!(
        (mismatched_pixels, maximum_channel_error),
        (0, 0),
        "scale {scale}, step {step}"
    );
    (mismatched_pixels, maximum_channel_error)
}

#[test]
fn incremental_damage_matches_independent_full_render() {
    let gpu =
        GpuRenderer::new(wgpu::TextureFormat::Rgba8Unorm, 1, 1).expect("GPU adapter required");
    let renderer = |samples| {
        Renderer::new_with_device_and_samples(
            gpu.device().clone(),
            gpu.queue().clone(),
            256,
            128,
            samples,
        )
        .unwrap()
    };
    let mut incremental = renderer(1);
    let mut reference = renderer(1);
    let mut fonts = CosmicTextEngine::new();
    let mut seed = 0x31ef_0298u32;
    let mut state = State {
        alpha: 1.,
        fill: Color::BLACK,
        stroke: Color::BLACK,
        other: Color::WHITE,
    };
    let mut mismatched_pixels = 0;
    let mut maximum_channel_error = 0;
    for scale in [1., 1.25, 1.5, 2.] {
        let mut c = CommittedScene::new(build(state));
        let mut mirror = CommittedScene::physical(c.scene(), scale);
        incremental.render(mirror.scene(), &mut fonts).unwrap();
        for step in 0..25 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let [r, g, b, a] = seed.to_le_bytes();
            state.alpha = [0., 0.5, 1., 1., 1.][step % 5];
            state.fill = Color::rgba(r, g, b, a);
            state.stroke = Color::rgb(g, b, r);
            state.other = if step % 2 == 0 {
                Color::TRANSPARENT
            } else {
                Color::rgba(b, r, g, 174)
            };
            let scope = SceneCopyScope::begin();
            let patch = c
                .prepare_patch(
                    [
                        (1, PaintValue::Opacity(state.alpha)),
                        (4, PaintValue::Background(state.fill)),
                        (8, PaintValue::BorderColor(state.stroke)),
                        (14, PaintValue::Background(state.other)),
                        (15, PaintValue::BorderColor(state.stroke)),
                    ]
                    .map(|(i, value)| PaintEdit {
                        slot: c.slot(i).unwrap(),
                        value,
                    }),
                )
                .unwrap();
            let _ = c.apply_patch(patch.clone()).unwrap();
            let damage = mirror.apply_logical_patch(&patch).unwrap();
            assert!(damage.rectangles().len() >= 2);
            let (a, stats) = incremental
                .render_layers_damage(&[RenderLayer::new(mirror.scene())], &damage, &mut fonts)
                .unwrap();
            assert!(stats.damage_pixels > 0 && stats.damage_pixels < 256 * 128);
            assert!(stats.damage_rects >= 2);
            assert_eq!(stats.repaint_reason, None);
            let copies = scope.finish();
            assert_eq!(copies.scene_bytes_copied, 0);
            assert_eq!(copies.whole_scene_scale_calls, 0);
            let b = reference
                .render(&build(state).into_scaled(scale), &mut fonts)
                .unwrap();
            let (count, delta) = compare(&a, &b, scale, step);
            mismatched_pixels += count;
            maximum_channel_error = maximum_channel_error.max(delta);
        }
    }
    let scene = build(state);
    let layers = [RenderLayer::new(&scene)];
    let small = Damage::rect(Rect::new(3., 4., 7., 8.));
    incremental.resize(173, 97).unwrap();
    let (image, stats) = incremental
        .render_layers_damage(&layers, &small, &mut fonts)
        .unwrap();
    assert_eq!(stats.repaint_reason, Some(RepaintReason::TargetNotReady));
    assert_eq!(stats.damage_pixels, 173 * 97);
    reference.resize(173, 97).unwrap();
    let (count, delta) = compare(
        &image,
        &reference.render(&build(state), &mut fonts).unwrap(),
        1.,
        100,
    );
    let (_, stats) = incremental
        .render_layers_damage(
            &layers,
            &Damage::rect(Rect::new(0., 0., 160., 80.)),
            &mut fonts,
        )
        .unwrap();
    assert_eq!(stats.repaint_reason, Some(RepaintReason::DamageThreshold));
    let mut msaa = renderer(4);
    msaa.render(&scene, &mut fonts).unwrap();
    let (_, stats) = msaa
        .render_layers_damage(&layers, &small, &mut fonts)
        .unwrap();
    assert_eq!(stats.repaint_reason, Some(RepaintReason::Multisampling));
    assert_eq!(stats.damage_pixels, 256 * 128);
    mismatched_pixels += count;
    maximum_channel_error = maximum_channel_error.max(delta);
    println!(
        "M2_GPU_PARITY mismatched_pixels={mismatched_pixels} maximum_channel_error={maximum_channel_error}"
    );
}

#[test]
fn composed_scene_damage_matches_full_gpu_pixels() {
    let mut retained = Renderer::new(256, 128).unwrap();
    let mut full = Renderer::new(256, 128).unwrap();
    let mut fonts = CosmicTextEngine::new();
    let mut state = State {
        alpha: 1.,
        fill: Color::BLACK,
        stroke: Color::BLACK,
        other: Color::WHITE,
    };
    let mut old = build(state);
    retained.render(&old, &mut fonts).unwrap();
    assert!(build(state).damage_since(&old).is_none());
    for step in 0..5 {
        state.alpha = if step == 0 { 0.6 } else { 1. };
        state.fill = Color::rgb(80, 30, 128);
        let mut scene = build(state);
        if step == 2 || step == 3 {
            scene.push(SceneCommand::FillRect {
                rect: Rect::new(200., 40., 2., 16.),
                color: if step == 2 {
                    Color::WHITE
                } else {
                    Color::BLACK
                },
                radius: [0.; 2],
            });
        }
        let damage = scene.damage_since(&old);
        let (image, stats) = retained
            .render_layers_damage(&[RenderLayer::new(&scene)], &damage, &mut fonts)
            .unwrap();
        let reference = full.render(&scene, &mut fonts).unwrap();
        compare(&image, &reference, 1., step);
        assert!(stats.damage_pixels > 0 && stats.damage_pixels < 256 * 128);
        eprintln!("frame {step}: {} / 32768 pixels", stats.damage_pixels);
        old = scene;
    }
    let mut changed = old.clone();
    changed.push_clip(Rect::new(20., 20., 10., 10.));
    changed.pop_clip();
    assert!(changed.damage_since(&old).is_full());
}
