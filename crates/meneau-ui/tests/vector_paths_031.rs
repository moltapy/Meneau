//! Integration tests for 0.3.1 vector `Path`, `PathBuilder`, `StrokeStyle`,
//! `Painter` vector primitives, `PathRasterCache` window reuse, and all 32 built-in `Icon`s.

use std::f32::consts::{FRAC_PI_2, PI};

use meneau_core::{
    AccessibilityRole, Color, Corners, ImageData, Point, Rect, Scene, SceneCommand, Size, px,
};
use meneau_ui::runtime::*;

const ALL_ICONS: [Icon; 32] = [
    Icon::Check,
    Icon::Close,
    Icon::Plus,
    Icon::Minus,
    Icon::ChevronLeft,
    Icon::ChevronRight,
    Icon::ChevronUp,
    Icon::ChevronDown,
    Icon::ArrowLeft,
    Icon::ArrowRight,
    Icon::ArrowUp,
    Icon::ArrowDown,
    Icon::Search,
    Icon::Folder,
    Icon::File,
    Icon::Save,
    Icon::Copy,
    Icon::Trash,
    Icon::Edit,
    Icon::Settings,
    Icon::Menu,
    Icon::MoreHorizontal,
    Icon::MoreVertical,
    Icon::Refresh,
    Icon::Info,
    Icon::Warning,
    Icon::Error,
    Icon::Success,
    Icon::Eye,
    Icon::EyeOff,
    Icon::Play,
    Icon::Pause,
];

fn render_canvas_scene(
    viewport: Size,
    scale_factor: f32,
    draw: impl Fn(&CanvasInfo, &mut Painter<'_>) + 'static,
) -> (WindowContext, AppContext, Scene) {
    struct Host<F>(Size, F);
    impl<F: Fn(&CanvasInfo, &mut Painter<'_>) + Clone + 'static> View for Host<F> {
        fn view(&self, _ui: &Ui<'_, Self>) -> Node {
            canvas(self.0, self.1.clone())
        }
    }

    let draw_rc = std::rc::Rc::new(draw);
    let mut cx = AppContext::new();
    let entity = cx.new_entity(move |_| {
        let d = std::rc::Rc::clone(&draw_rc);
        Host(viewport, move |info: &CanvasInfo, p: &mut Painter<'_>| {
            d(info, p)
        })
    });
    let root = AnyView::from_view(entity);
    let mut window = WindowContext::new(viewport, scale_factor);
    let scene = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    (window, cx, scene)
}

fn collect_scene_images(scene: &Scene) -> Vec<(Rect, ImageData)> {
    let mut out = Vec::new();
    for cmd in scene.commands() {
        if let SceneCommand::ImageRect { rect, image, .. } = cmd
            && let Some(data) = scene.image(*image)
        {
            out.push((*rect, data.clone()));
        }
    }
    out
}

/// Alpha-composites all `ImageRect`s in `scene` covering `logical_pt` at `scale_factor`,
/// preserving exact straight-alpha `[r, g, b, a]` when only one non-transparent layer hits.
fn sample_scene_at(scene: &Scene, logical_pt: Point, scale_factor: f32) -> [u8; 4] {
    let mut dst: Option<[u8; 4]> = None;
    for (rect, img) in collect_scene_images(scene) {
        if !rect.contains(logical_pt.x, logical_pt.y) {
            continue;
        }
        let px_x = ((logical_pt.x - rect.x) * scale_factor).floor();
        let px_y = ((logical_pt.y - rect.y) * scale_factor).floor();
        if px_x >= 0.0
            && px_y >= 0.0
            && let Some(src) = img.pixel(px_x as u32, px_y as u32)
        {
            if src[3] == 0 {
                continue;
            }
            if src[3] == 255 || dst.is_none() {
                dst = Some(src);
            } else if let Some(prev) = dst {
                let sa = f32::from(src[3]) / 255.0;
                let da = f32::from(prev[3]) / 255.0;
                let out_a = sa + da * (1.0 - sa);
                if out_a <= 1e-6 {
                    dst = None;
                } else {
                    let blend = |sc: u8, dc: u8| -> u8 {
                        let num = f32::from(sc) * sa + f32::from(dc) * da * (1.0 - sa);
                        (num / out_a).round().clamp(0.0, 255.0) as u8
                    };
                    dst = Some([
                        blend(src[0], prev[0]),
                        blend(src[1], prev[1]),
                        blend(src[2], prev[2]),
                        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
                    ]);
                }
            }
        }
    }
    dst.unwrap_or([0, 0, 0, 0])
}

#[test]
fn triangles_and_concave_polygons_rasterize_expected_interior_and_notch() {
    let (_, _, scene) = render_canvas_scene(Size::new(160.0, 100.0), 1.0, |_, p| {
        // Solid triangle on the left.
        p.fill_polygon(
            &[
                Point::new(10.0, 80.0),
                Point::new(40.0, 20.0),
                Point::new(70.0, 80.0),
            ],
            Color::rgb(220, 60, 60),
        );
        // Concave L-shaped polygon on the right: notch in [115..145, 20..50].
        p.fill_polygon(
            &[
                Point::new(90.0, 20.0),
                Point::new(110.0, 20.0),
                Point::new(110.0, 55.0),
                Point::new(145.0, 55.0),
                Point::new(145.0, 80.0),
                Point::new(90.0, 80.0),
            ],
            Color::rgb(60, 180, 90),
        );
    });

    assert_eq!(
        sample_scene_at(&scene, Point::new(40.0, 60.0), 1.0),
        [220, 60, 60, 255]
    );
    assert_eq!(
        sample_scene_at(&scene, Point::new(15.0, 25.0), 1.0),
        [0, 0, 0, 0]
    );

    // Vertical arm and horizontal base of the L are filled, while the concave notch is empty.
    assert_eq!(
        sample_scene_at(&scene, Point::new(100.0, 35.0), 1.0),
        [60, 180, 90, 255]
    );
    assert_eq!(
        sample_scene_at(&scene, Point::new(130.0, 70.0), 1.0),
        [60, 180, 90, 255]
    );
    assert_eq!(
        sample_scene_at(&scene, Point::new(130.0, 35.0), 1.0),
        [0, 0, 0, 0]
    );
}

#[test]
fn self_intersecting_pentagram_distinguishes_nonzero_and_evenodd_fill_rules() {
    fn pentagram(center: Point, radius: f32) -> Path {
        let mut b = Path::builder();
        // Step by 2 vertices around a regular 5-gon so the center has winding count 2.
        for step in 0..5 {
            let idx = (step * 2) % 5;
            let angle = -FRAC_PI_2 + (idx as f32) * (2.0 * PI / 5.0);
            let pt = Point::new(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            );
            if step == 0 {
                b.move_to(pt);
            } else {
                b.line_to(pt);
            }
        }
        b.close();
        b.build()
    }

    let star_left = pentagram(Point::new(45.0, 45.0), 34.0);
    let star_right = pentagram(Point::new(135.0, 45.0), 34.0);

    let (_, _, scene) = render_canvas_scene(Size::new(180.0, 90.0), 1.0, move |_, p| {
        p.fill_path(&star_left, Color::rgb(80, 140, 255), FillRule::NonZero);
        p.fill_path(&star_right, Color::rgb(80, 140, 255), FillRule::EvenOdd);
    });

    // Center has winding number 2: filled under NonZero, hollow under EvenOdd.
    assert_eq!(
        sample_scene_at(&scene, Point::new(45.0, 45.0), 1.0),
        [80, 140, 255, 255]
    );
    assert_eq!(
        sample_scene_at(&scene, Point::new(135.0, 45.0), 1.0),
        [0, 0, 0, 0]
    );
}

#[test]
fn quad_and_cubic_bezier_bounds_capture_exact_extrema_and_stroke_cleanly() {
    // Quadratic Bezier: endpoints at y=50, control at y=10 => apex at t=0.5 is y=30.0.
    let mut qb = Path::builder();
    qb.move_to(Point::new(10.0, 50.0))
        .quad_to(Point::new(50.0, 10.0), Point::new(90.0, 50.0));
    let quad = qb.try_build().expect("valid quad path");
    let q_bounds = quad.bounds().expect("non-empty bounds");
    assert!((q_bounds.x - 10.0).abs() < 1e-4);
    assert!((q_bounds.y - 30.0).abs() < 1e-4);
    assert!((q_bounds.width - 80.0).abs() < 1e-4);
    assert!((q_bounds.height - 20.0).abs() < 1e-4);

    // Cubic S-curve whose interior extrema extend outside endpoints y=50 but well inside [0, 100].
    let mut cb = Path::builder();
    let p0 = Point::new(10.0, 50.0);
    let p1 = Point::new(35.0, 0.0);
    let p2 = Point::new(65.0, 100.0);
    let p3 = Point::new(90.0, 50.0);
    cb.move_to(p0).cubic_to(p1, p2, p3);
    let cubic = cb.try_build().expect("valid cubic path");
    let c_bounds = cubic.bounds().expect("cubic bounds");
    assert!(c_bounds.y > 10.0 && c_bounds.y < 36.0);
    assert!(c_bounds.bottom() > 64.0 && c_bounds.bottom() < 90.0);

    // Sample points along the cubic curve and confirm every point lies within `c_bounds`.
    for i in 0..=64 {
        let t = (i as f32) / 64.0;
        let mt = 1.0 - t;
        let x = mt * mt * mt * p0.x
            + 3.0 * mt * mt * t * p1.x
            + 3.0 * mt * t * t * p2.x
            + t * t * t * p3.x;
        let y = mt * mt * mt * p0.y
            + 3.0 * mt * mt * t * p1.y
            + 3.0 * mt * t * t * p2.y
            + t * t * t * p3.y;
        assert!(x >= c_bounds.x - 1e-3 && x <= c_bounds.right() + 1e-3);
        assert!(y >= c_bounds.y - 1e-3 && y <= c_bounds.bottom() + 1e-3);
    }

    let (_, _, scene) = render_canvas_scene(Size::new(100.0, 100.0), 1.0, move |_, p| {
        p.stroke_path(
            &quad,
            StrokeStyle::new(4.0).cap(LineCap::Round),
            Color::WHITE,
        );
        p.stroke_path(&cubic, 3.0, Color::rgb(255, 180, 40));
    });
    // Quadratic apex at (50, 30) must be painted.
    assert!(sample_scene_at(&scene, Point::new(50.0, 30.0), 1.0)[3] > 200);
}

#[test]
fn positive_and_negative_sweep_arcs_and_circles_obey_screen_clockwise_direction() {
    let mut cw_builder = Path::builder();
    cw_builder.arc(Point::new(40.0, 40.0), 24.0, 0.0, FRAC_PI_2);
    let cw_arc = cw_builder.try_build().expect("cw arc");

    let mut ccw_builder = Path::builder();
    ccw_builder.arc(Point::new(40.0, 40.0), 24.0, 0.0, -FRAC_PI_2);
    let ccw_arc = ccw_builder.try_build().expect("ccw arc");

    // Huge finite sweep must stay bounded and have exact circle bounds.
    let mut huge_sweep = Path::builder();
    huge_sweep.arc(Point::new(40.0, 40.0), 20.0, 0.0, 10_000.0);
    let bounded_arc = huge_sweep.try_build().expect("bounded huge sweep");
    let b = bounded_arc.bounds().expect("arc bounds");
    assert!((b.x - 20.0).abs() < 1e-3 && (b.y - 20.0).abs() < 1e-3);
    assert!((b.width - 40.0).abs() < 1e-3 && (b.height - 40.0).abs() < 1e-3);

    let (_, _, cw_scene) = render_canvas_scene(Size::new(80.0, 80.0), 1.0, move |_, p| {
        p.stroke_path(&cw_arc, 5.0, Color::WHITE);
    });
    let (_, _, ccw_scene) = render_canvas_scene(Size::new(80.0, 80.0), 1.0, move |_, p| {
        p.stroke_path(&ccw_arc, 5.0, Color::WHITE);
    });

    // At 45 degrees: bottom-right is (40 + 17, 40 + 17) = (57, 57), top-right is (57, 23).
    assert!(sample_scene_at(&cw_scene, Point::new(57.0, 57.0), 1.0)[3] > 180);
    assert_eq!(
        sample_scene_at(&cw_scene, Point::new(57.0, 23.0), 1.0)[3],
        0
    );

    assert!(sample_scene_at(&ccw_scene, Point::new(57.0, 23.0), 1.0)[3] > 180);
    assert_eq!(
        sample_scene_at(&ccw_scene, Point::new(57.0, 57.0), 1.0)[3],
        0
    );

    // Circle & rect primitives produce seamless filled coverage.
    let (_, _, circle_scene) = render_canvas_scene(Size::new(80.0, 80.0), 1.0, |_, p| {
        p.fill_circle(Point::new(40.0, 40.0), 18.0, Color::rgb(40, 200, 180));
    });
    assert_eq!(
        sample_scene_at(&circle_scene, Point::new(40.0, 40.0), 1.0),
        [40, 200, 180, 255]
    );
}

#[test]
fn line_caps_and_line_joins_render_distinct_endpoint_and_corner_profiles() {
    let (_, _, cap_scene) = render_canvas_scene(Size::new(100.0, 100.0), 1.0, |_, p| {
        p.draw_line(
            Point::new(20.0, 20.0),
            Point::new(60.0, 20.0),
            StrokeStyle::new(16.0).cap(LineCap::Butt),
            Color::WHITE,
        );
        p.draw_line(
            Point::new(20.0, 50.0),
            Point::new(60.0, 50.0),
            StrokeStyle::new(16.0).cap(LineCap::Round),
            Color::WHITE,
        );
        p.draw_line(
            Point::new(20.0, 80.0),
            Point::new(60.0, 80.0),
            StrokeStyle::new(16.0).cap(LineCap::Square),
            Color::WHITE,
        );
    });

    // Past x=60 (at x=65): Butt is 0, while Round and Square extend to x=68.
    assert_eq!(
        sample_scene_at(&cap_scene, Point::new(65.0, 20.0), 1.0)[3],
        0
    );
    assert!(sample_scene_at(&cap_scene, Point::new(65.0, 50.0), 1.0)[3] > 200);
    assert!(sample_scene_at(&cap_scene, Point::new(65.0, 80.0), 1.0)[3] > 200);
    // At corner (67, y - 7): Square cap corner is filled, Round cap corner is outside circle!
    assert!(
        sample_scene_at(&cap_scene, Point::new(66.5, 73.5), 1.0)[3]
            > sample_scene_at(&cap_scene, Point::new(66.5, 43.5), 1.0)[3]
    );

    let (_, _, join_scene) = render_canvas_scene(Size::new(260.0, 90.0), 1.0, |_, p| {
        // 90-degree corners at y=30 with stroke width 16 (radius=8):
        // Miter sharp tip reaches y = 30 - 8*sqrt(2) ≈ 18.69, whereas Bevel (or Miter with limit 1.2 < sqrt(2)) cuts flat at y ≈ 24.34.
        let pts_miter = [
            Point::new(15.0, 50.0),
            Point::new(35.0, 30.0),
            Point::new(55.0, 50.0),
        ];
        let pts_bevel = [
            Point::new(95.0, 50.0),
            Point::new(115.0, 30.0),
            Point::new(135.0, 50.0),
        ];
        let pts_clamped = [
            Point::new(175.0, 50.0),
            Point::new(195.0, 30.0),
            Point::new(215.0, 50.0),
        ];
        p.stroke_polyline(
            &pts_miter,
            StrokeStyle::new(16.0)
                .join(LineJoin::Miter)
                .miter_limit(4.0),
            Color::WHITE,
        );
        p.stroke_polyline(
            &pts_bevel,
            StrokeStyle::new(16.0).join(LineJoin::Bevel),
            Color::WHITE,
        );
        p.stroke_polyline(
            &pts_clamped,
            StrokeStyle::new(16.0)
                .join(LineJoin::Miter)
                .miter_limit(1.2),
            Color::WHITE,
        );
    });

    assert!(sample_scene_at(&join_scene, Point::new(35.0, 21.0), 1.0)[3] > 200);
    assert_eq!(
        sample_scene_at(&join_scene, Point::new(115.0, 21.0), 1.0)[3],
        0
    );
    assert_eq!(
        sample_scene_at(&join_scene, Point::new(195.0, 21.0), 1.0)[3],
        0
    );
}

#[test]
fn translucent_paths_keep_straight_alpha_srgb_and_compose_with_clips_and_opacity() {
    let color = Color::rgba(200, 100, 50, 128);
    let (_, _, scene) = render_canvas_scene(Size::new(80.0, 80.0), 1.0, move |info, p| {
        p.with_opacity(0.5, |p| {
            p.with_rounded_clip(info.bounds, Corners::all(10.0), |p| {
                p.fill_circle(Point::new(40.0, 40.0), 22.0, color);
            });
        });
    });

    let images = collect_scene_images(&scene);
    assert_eq!(images.len(), 1);
    let (_, img) = &images[0];

    let mut saw_full_interior = false;
    let mut saw_antialiased_edge = false;
    let mut saw_transparent_zero = false;

    for &px in img.pixels().as_chunks::<4>().0 {
        if px[3] == 0 {
            // Transparent pixels must be normalized to [0, 0, 0, 0].
            assert_eq!(px, [0, 0, 0, 0]);
            saw_transparent_zero = true;
        } else {
            // Straight-alpha rule: RGB channels MUST NEVER be premultiplied by alpha!
            assert_eq!(px[0], 200);
            assert_eq!(px[1], 100);
            assert_eq!(px[2], 50);
            assert!(px[3] <= 128);
            if px[3] == 128 {
                saw_full_interior = true;
            } else {
                saw_antialiased_edge = true;
            }
        }
    }

    assert!(saw_full_interior);
    assert!(saw_antialiased_edge);
    assert!(saw_transparent_zero);
    assert!(
        scene
            .commands()
            .iter()
            .any(|c| matches!(c, SceneCommand::PushOpacity { .. }))
    );
    assert!(
        scene
            .commands()
            .iter()
            .any(|c| matches!(c, SceneCommand::PushRoundedClip { .. }))
    );
}

#[test]
fn non_integer_dpi_and_canvas_surface_parity_match_identically() {
    struct VectorSurface;
    impl Surface for VectorSurface {
        type State = ();
        type Prepared = Rect;

        fn prepare(&self, _: &mut (), cx: &mut SurfaceContext<'_>) -> Result<Rect, SurfaceError> {
            assert_eq!(cx.scale_factor(), 1.5);
            Ok(cx.bounds())
        }

        fn draw(&self, bounds: &Rect, painter: &mut Painter<'_>) -> Result<(), SurfaceError> {
            assert_eq!(painter.scale_factor(), 1.5);
            let mut b = Path::builder();
            b.rect(Rect::new(bounds.x + 7.0, bounds.y + 11.0, 20.0, 14.0));
            painter.fill_path(&b.build(), Color::rgb(90, 170, 250), FillRule::NonZero);
            Ok(())
        }
    }

    struct SurfaceHost;
    impl View for SurfaceHost {
        fn view(&self, _ui: &Ui<'_, Self>) -> Node {
            surface("vec-surface", VectorSurface)
                .size(Size::new(60.0, 50.0))
                .clip()
                .into_node()
        }
    }

    let mut surf_cx = AppContext::new();
    let surf_root = AnyView::from_view(surf_cx.new_entity(|_| SurfaceHost));
    let mut surf_win = WindowContext::new(Size::new(60.0, 50.0), 1.5);
    let surf_scene = surf_win.render_root(&surf_root, &mut surf_cx, &mut MonospaceEstimateMeasurer);

    let (_, _, canvas_scene) = render_canvas_scene(Size::new(60.0, 50.0), 1.5, |info, p| {
        assert_eq!(p.scale_factor(), 1.5);
        let mut b = Path::builder();
        b.rect(Rect::new(
            info.bounds.x + 7.0,
            info.bounds.y + 11.0,
            20.0,
            14.0,
        ));
        p.fill_path(&b.build(), Color::rgb(90, 170, 250), FillRule::NonZero);
    });

    let surf_imgs = collect_scene_images(&surf_scene);
    let canvas_imgs = collect_scene_images(&canvas_scene);
    assert_eq!(surf_imgs.len(), 1);
    assert_eq!(canvas_imgs.len(), 1);
    assert_eq!(surf_imgs[0].0, canvas_imgs[0].0);
    assert_eq!(surf_imgs[0].1, canvas_imgs[0].1);

    // Physical texture dimensions must map 1:1 with dest_rect * 1.5 without secondary scaling.
    let (dest, img) = &canvas_imgs[0];
    assert!((dest.width * 1.5 - img.width() as f32).abs() < 1e-3);
    assert!((dest.height * 1.5 - img.height() as f32).abs() < 1e-3);
}

#[test]
fn large_path_tiling_produces_no_boundary_seams_across_512px_tile_edges() {
    let height = if cfg!(miri) { 24.0 } else { 96.0 };
    let (_, _, scene) = render_canvas_scene(Size::new(620.0, height + 16.0), 1.0, move |_, p| {
        let mut b = Path::builder();
        b.rect(Rect::new(4.0, 4.0, 600.0, height));
        p.fill_path(&b.build(), Color::rgb(45, 195, 135), FillRule::NonZero);
    });

    // Check every pixel across the 512px physical tile boundary (`x = 505..=525`).
    let sample_y = 4.0 + height * 0.5;
    for x in 505..=525 {
        assert_eq!(
            sample_scene_at(&scene, Point::new(x as f32 + 0.5, sample_y), 1.0),
            [45, 195, 135, 255],
            "unexpected seam at x={x}"
        );
    }
}

#[test]
fn malformed_and_extreme_inputs_degrade_or_error_cleanly_without_panics() {
    // 1. Strict `try_build` errors.
    let mut nan_b = Path::builder();
    nan_b
        .move_to(Point::new(f32::NAN, 0.0))
        .line_to(Point::new(10.0, 10.0));
    assert_eq!(nan_b.try_build(), Err(PathError::NonFiniteValue));

    let mut inf_b = Path::builder();
    inf_b.move_to(Point::new(0.0, 0.0)).cubic_to(
        Point::new(1.0, f32::INFINITY),
        Point::ZERO,
        Point::new(5.0, 5.0),
    );
    assert_eq!(inf_b.try_build(), Err(PathError::NonFiniteValue));

    let mut neg_circle = Path::builder();
    neg_circle.circle(Point::new(10.0, 10.0), -2.0);
    assert_eq!(neg_circle.try_build(), Err(PathError::NegativeRadius));

    let mut neg_arc = Path::builder();
    neg_arc.arc(Point::new(10.0, 10.0), -1.0, 0.0, 1.0);
    assert_eq!(neg_arc.try_build(), Err(PathError::NegativeRadius));

    let mut orphan_line = Path::builder();
    orphan_line.line_to(Point::new(10.0, 10.0));
    assert_eq!(orphan_line.try_build(), Err(PathError::InvalidContour));

    let mut neg_rect = Path::builder();
    neg_rect.rect(Rect::new(0.0, 0.0, -5.0, 10.0));
    assert_eq!(neg_rect.try_build(), Err(PathError::InvalidContour));

    if !cfg!(miri) {
        let mut over = Path::builder();
        over.move_to(Point::ZERO);
        for i in 0..65_540 {
            over.line_to(Point::new((i % 97) as f32, (i % 89) as f32));
        }
        assert_eq!(
            over.try_build(),
            Err(PathError::TooManyCommands { limit: 65_536 })
        );
    }

    // 2. Non-strict `build()` drops invalid subpaths while preserving valid ones.
    let mut mixed = Path::builder();
    mixed
        .move_to(Point::new(f32::NAN, 5.0))
        .line_to(Point::new(20.0, 20.0))
        .rect(Rect::new(10.0, 10.0, 20.0, 20.0))
        .circle(Point::new(5.0, 5.0), -10.0);
    let recovered = mixed.build();
    assert!(!recovered.is_empty());
    assert_eq!(recovered.bounds(), Some(Rect::new(10.0, 10.0, 20.0, 20.0)));

    // 3. Painter graceful handling of empty, degenerate, offscreen, huge-coordinate, and extreme-DPI draws.
    let empty_path = Path::builder().build();
    assert!(empty_path.is_empty());
    assert_eq!(empty_path.bounds(), None);

    let (_, _, scene) = render_canvas_scene(Size::new(100.0, 60.0), 1.0, move |_, p| {
        p.fill_path(&empty_path, Color::WHITE, FillRule::NonZero);
        p.stroke_path(&recovered, 0.0, Color::WHITE);
        p.stroke_path(&recovered, -3.0, Color::WHITE);
        p.stroke_path(&recovered, f32::NAN, Color::WHITE);
        p.fill_polygon(&[Point::new(10.0, 10.0)], Color::WHITE);
        p.stroke_polyline(&[Point::new(10.0, 10.0)], 2.0, Color::WHITE);
        // Duplicate points in polyline must not panic.
        p.stroke_polyline(
            &[
                Point::new(10.0, 15.0),
                Point::new(10.0, 15.0),
                Point::new(30.0, 15.0),
            ],
            4.0,
            Color::rgb(255, 255, 255),
        );
        // Completely offscreen huge logical coordinates allocate 0 pixels.
        let mut offscreen = Path::builder();
        offscreen.rect(Rect::new(1.0e9, 1.0e9, 50_000.0, 50_000.0));
        p.fill_path(&offscreen.build(), Color::WHITE, FillRule::NonZero);

        // Line spanning huge coordinates (-1e8 .. +1e8) crossing the 100x60 viewport at y=40!
        p.draw_line(
            Point::new(-1.0e8, 40.0),
            Point::new(1.0e8, 40.0),
            6.0,
            Color::rgb(50, 220, 100),
        );
    });

    // Both the duplicate-point polyline at y=15 and the clipped huge line at y=40 rendered cleanly!
    assert_eq!(
        sample_scene_at(&scene, Point::new(20.0, 15.0), 1.0),
        [255, 255, 255, 255]
    );
    assert_eq!(
        sample_scene_at(&scene, Point::new(50.0, 40.0), 1.0),
        [50, 220, 100, 255]
    );

    // Extreme DPI exceeding the 4,194,304 single-raster pixel budget degrades safely without panic.
    let (_, _, over_dpi_scene) = render_canvas_scene(Size::new(200.0, 200.0), 50_000.0, |_, p| {
        p.fill_circle(Point::new(100.0, 100.0), 80.0, Color::WHITE);
    });
    assert!(collect_scene_images(&over_dpi_scene).is_empty());
}

#[test]
fn window_cache_reuses_integer_device_translations_and_survives_window_drop() {
    fn badge_path(ox: f32, oy: f32) -> Path {
        let mut b = Path::builder();
        b.move_to(Point::new(ox, oy))
            .line_to(Point::new(ox + 20.0, oy))
            .line_to(Point::new(ox + 10.0, oy + 18.0))
            .close();
        b.build()
    }

    struct CacheHost;
    impl View for CacheHost {
        fn view(&self, _ui: &Ui<'_, Self>) -> Node {
            canvas(Size::new(220.0, 100.0), |_, p| {
                // At 1.5x scale:
                // (10.0, 12.0) -> (15.0, 18.0) device px
                // (50.0, 32.0) -> (75.0, 48.0) device px (exact +60, +30 integer device translation!)
                // (91.0, 12.0) -> (136.5, 18.0) device px (+0.5 subpixel phase shift!)
                let a = badge_path(10.0, 12.0);
                let b = badge_path(50.0, 32.0);
                let c = badge_path(91.0, 12.0);
                p.fill_path(&a, Color::rgb(240, 180, 60), FillRule::NonZero);
                p.fill_path(&b, Color::rgb(240, 180, 60), FillRule::NonZero);
                p.fill_path(&c, Color::rgb(240, 180, 60), FillRule::NonZero);
                p.fill_path(&a, Color::rgb(60, 180, 240), FillRule::NonZero);
            })
        }
    }

    let mut cx = AppContext::new();
    let root = AnyView::from_view(cx.new_entity(|_| CacheHost));
    let mut window = WindowContext::new(Size::new(220.0, 100.0), 1.5);
    let scene1 = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    let imgs1 = collect_scene_images(&scene1);
    assert_eq!(imgs1.len(), 4);

    // Integer device-pixel translation reuses the exact same cached `ImageData` Arc!
    assert_eq!(imgs1[0].1.cache_id(), imgs1[1].1.cache_id());
    // Subpixel shift (+0.5 device px) and different Color each get distinct `ImageData`.
    assert_ne!(imgs1[0].1.cache_id(), imgs1[2].1.cache_id());
    assert_ne!(imgs1[0].1.cache_id(), imgs1[3].1.cache_id());

    // Changing DPI scale factor to 2.0 produces fresh 2.0x rasters without stale 1.5x reuse.
    window.set_viewport(Size::new(220.0, 100.0), 2.0);
    let scene2 = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    let imgs2 = collect_scene_images(&scene2);
    assert_ne!(imgs1[0].1.cache_id(), imgs2[0].1.cache_id());
    assert!(imgs2[0].1.width() > imgs1[0].1.width());

    // Dropping `WindowContext` releases its cache while previously committed `Scene` keeps its Arc pixels alive.
    drop(window);
    assert!(!imgs1[0].1.pixels().is_empty());
}

#[test]
fn all_32_builtin_icons_and_icon_element_render_reactive_colors_and_a11y() {
    assert_eq!(ALL_ICONS.len(), 32);

    // 1. Every single `Icon` variant renders non-empty straight-alpha pixels via `Painter::draw_icon`.
    let count = if cfg!(miri) { 8 } else { ALL_ICONS.len() };
    for &kind in &ALL_ICONS[..count] {
        let (_, _, scene) = render_canvas_scene(Size::new(32.0, 32.0), 1.0, move |_, p| {
            p.draw_icon(
                kind,
                Rect::new(4.0, 4.0, 24.0, 24.0),
                Color::rgb(70, 150, 250),
            );
        });
        let imgs = collect_scene_images(&scene);
        assert!(
            !imgs.is_empty(),
            "Icon::{kind:?} emitted no rasterized images"
        );
        let has_colored_pixel = imgs.iter().any(|(_, img)| {
            img.pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[0] == 70 && px[1] == 150 && px[2] == 250 && px[3] > 0)
        });
        assert!(has_colored_pixel, "Icon::{kind:?} had no visible pixels");
    }

    // Also compile- and render-verify all 32 `icon(kind)` elements in a flex grid (even under Miri!).
    struct IconGallery {
        tint: Signal<Color>,
    }
    impl View for IconGallery {
        fn view(&self, _ui: &Ui<'_, Self>) -> Node {
            let mut row = div().flex_row().gap(2.0);
            let slice = if cfg!(miri) {
                &ALL_ICONS[..4]
            } else {
                &ALL_ICONS[..]
            };
            for &kind in slice {
                row = row.child(
                    icon(kind)
                        .size(px(18.0))
                        .stroke_width(1.75)
                        .color(self.tint.clone()),
                );
            }
            // One labeled status icon to verify optional accessibility_label.
            row.child(
                icon(Icon::Warning)
                    .size(20.0)
                    .accessibility_label("Storage warning"),
            )
            .into_node()
        }
    }

    let mut cx = AppContext::new();
    let tint = cx.signal(Color::rgb(20, 180, 120));
    let tint_handle = tint.clone();
    let root = AnyView::from_view(cx.new_entity(move |_| IconGallery { tint: tint_handle }));
    let mut window = WindowContext::new(Size::new(900.0, 60.0), 1.0);
    let scene_initial = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);

    // Decorative icons do not create focusable stops; labeled icon exposes its semantic label.
    assert_eq!(window.focus_next(), None);
    let a11y = window.accessibility().expect("a11y tree");
    let warning_node = a11y
        .root
        .iter()
        .find(|n| n.label.as_deref() == Some("Storage warning"))
        .expect("labeled icon semantic node");
    assert_eq!(warning_node.role, AccessibilityRole::Label);
    assert!(!warning_node.focusable);

    let initial_imgs = collect_scene_images(&scene_initial);
    assert!(initial_imgs.iter().any(|(_, img)| {
        img.pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] == 20 && px[1] == 180 && px[2] == 120 && px[3] > 0)
    }));

    // Updating the reactive `Signal<Color>` repaints the icons with the new color!
    tint.set(Color::rgb(230, 75, 95), &mut cx);
    let scene_updated = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    let updated_imgs = collect_scene_images(&scene_updated);
    assert!(updated_imgs.iter().any(|(_, img)| {
        img.pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] == 230 && px[1] == 75 && px[2] == 95 && px[3] > 0)
    }));
}

#[test]
fn quantized_cache_key_collisions_rasterize_identically_in_any_draw_order() {
    // At scale 1.0, widths 10.499 and 10.501 differ in f32 across the 10.5 threshold
    // (`10.499 * 256.0 = 2687.744` vs `10.501 * 256.0 = 2688.256`), yet both round to
    // the exact same 1/256th physical-pixel `QuantVerb` coordinate (`2688`).
    fn rect_path(y: f32, width: f32) -> Path {
        let mut b = Path::builder();
        b.rect(Rect::new(4.0, y, width, 10.0));
        b.build()
    }

    let cold_a_path = rect_path(4.0, 10.499);
    let cold_b_path = rect_path(4.0, 10.501);
    assert_ne!(cold_a_path, cold_b_path);

    let color = Color::rgb(235, 110, 65);
    let (_, _, cold_a_scene) = render_canvas_scene(Size::new(40.0, 48.0), 1.0, move |_, p| {
        p.fill_path(&cold_a_path, color, FillRule::NonZero);
    });
    let (_, _, cold_b_scene) = render_canvas_scene(Size::new(40.0, 48.0), 1.0, move |_, p| {
        p.fill_path(&cold_b_path, color, FillRule::NonZero);
    });
    let cold_a_imgs = collect_scene_images(&cold_a_scene);
    let cold_b_imgs = collect_scene_images(&cold_b_scene);
    assert_eq!(cold_a_imgs.len(), 1);
    assert_eq!(cold_b_imgs.len(), 1);
    assert_eq!(cold_a_imgs[0].1, cold_b_imgs[0].1);

    // Draw A then B in one fresh window cache, and B then A in another fresh window cache.
    let (_, _, ab_scene) = render_canvas_scene(Size::new(40.0, 48.0), 1.0, move |_, p| {
        p.fill_path(&rect_path(4.0, 10.499), color, FillRule::NonZero);
        p.fill_path(&rect_path(24.0, 10.501), color, FillRule::NonZero);
    });
    let (_, _, ba_scene) = render_canvas_scene(Size::new(40.0, 48.0), 1.0, move |_, p| {
        p.fill_path(&rect_path(4.0, 10.501), color, FillRule::NonZero);
        p.fill_path(&rect_path(24.0, 10.499), color, FillRule::NonZero);
    });

    let ab_imgs = collect_scene_images(&ab_scene);
    let ba_imgs = collect_scene_images(&ba_scene);
    assert_eq!(ab_imgs.len(), 2);
    assert_eq!(ba_imgs.len(), 2);

    // Both draws hit the exact same cache entry in both draw orders and match cold-cache pixels.
    assert_eq!(ab_imgs[0].1.cache_id(), ab_imgs[1].1.cache_id());
    assert_eq!(ba_imgs[0].1.cache_id(), ba_imgs[1].1.cache_id());
    assert_eq!(ab_imgs[0].1, cold_a_imgs[0].1);
    assert_eq!(ba_imgs[0].1, cold_b_imgs[0].1);
    assert_eq!(ab_imgs[0].1, ba_imgs[0].1);
    assert_eq!(ab_imgs[1].1, ba_imgs[1].1);
}

#[test]
fn large_clipped_closed_stroke_preserves_closing_miter_join() {
    let dim = if cfg!(miri) { 180.0 } else { 600.0 };
    let viewport = Size::new(dim, dim);
    let color = Color::rgb(240, 90, 50);
    let style = StrokeStyle::new(12.0).join(LineJoin::Miter);

    // Spans multiple 512x512 physical tiles (at 600x600 viewport) and exceeds the 2048px
    // zeno fast-path coordinate threshold so tile (0, 0) clips via `flatten_and_clip_stroke`.
    let (_, _, large_scene) = render_canvas_scene(viewport, 1.0, move |_, p| {
        let mut b = Path::builder();
        b.rect(Rect::new(20.0, 20.0, 3000.0, 3000.0));
        p.stroke_path(&b.build(), style, color);
    });

    let (_, _, small_scene) = render_canvas_scene(Size::new(180.0, 180.0), 1.0, move |_, p| {
        let mut b = Path::builder();
        b.rect(Rect::new(20.0, 20.0, 120.0, 120.0));
        p.stroke_path(&b.build(), style, color);
    });

    let expected_opaque = [240, 90, 50, 255];
    for pt in [
        Point::new(15.0, 15.0),
        Point::new(16.0, 16.0),
        Point::new(18.0, 18.0),
    ] {
        let small_px = sample_scene_at(&small_scene, pt, 1.0);
        let large_px = sample_scene_at(&large_scene, pt, 1.0);
        assert_eq!(small_px, expected_opaque);
        assert_eq!(large_px, small_px);
    }
    assert_eq!(
        sample_scene_at(&large_scene, Point::new(12.0, 12.0), 1.0),
        [0, 0, 0, 0]
    );
}

#[cfg(not(miri))]
#[test]
fn multiple_canvases_in_one_frame_share_uncached_pixel_budget_and_reset_next_frame() {
    struct MultiUncachedHost {
        tick: Signal<u32>,
    }

    impl View for MultiUncachedHost {
        fn view(&self, ui: &Ui<'_, Self>) -> Node {
            let _ = ui.get(&self.tick);
            // Each 1900x1900 path at 1.0x requires 3,610,000 pixels (<= 4,194,304 single-raster
            // limit, and 14.44 MiB RGBA8 > 2 MiB single-entry cache limit so each takes the
            // uncached per-frame budget path). Four canvases consume 14,440,000 <= 16,777,216
            // pixels; the fifth reaches 18,050,000 and must be skipped within the same frame.
            let draw_huge = |info: &meneau_ui::runtime::CanvasInfo, p: &mut Painter<'_>| {
                let mut b = Path::builder();
                b.rect(info.bounds);
                p.fill_path(&b.build(), Color::rgb(80, 160, 240), FillRule::NonZero);
            };
            div()
                .flex_col()
                .child(canvas(Size::new(1900.0, 1900.0), draw_huge))
                .child(canvas(Size::new(1900.0, 1900.0), draw_huge))
                .child(canvas(Size::new(1900.0, 1900.0), draw_huge))
                .child(canvas(Size::new(1900.0, 1900.0), draw_huge))
                .child(canvas(Size::new(1900.0, 1900.0), draw_huge))
                .into_node()
        }
    }

    let mut cx = AppContext::new();
    let tick = cx.signal(0_u32);
    let tick_for_view = tick.clone();
    let root = AnyView::from_view(cx.new_entity(move |_| MultiUncachedHost {
        tick: tick_for_view,
    }));
    let mut window = WindowContext::new(Size::new(2000.0, 10000.0), 1.0);

    let frame1 = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    assert_eq!(collect_scene_images(&frame1).len(), 4);

    // Next rebuild resets the window's per-frame uncached pixel allowance cleanly.
    tick.set(1, &mut cx);
    let frame2 = window.render_root(&root, &mut cx, &mut MonospaceEstimateMeasurer);
    assert_eq!(collect_scene_images(&frame2).len(), 4);
}
