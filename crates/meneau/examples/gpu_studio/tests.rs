use super::*;
use meneau::{
    render::{CpuRenderer, Renderer},
    text::CosmicTextEngine,
};
#[test]
fn bounded_notifier() {
    let h = ViewportHandle::default();
    assert!(h.request_frame());
    for _ in 0..10_000 {
        assert!(!h.request_frame())
    }
    assert!(h.take_frame());
    assert!(!h.take_frame());
}
#[test]
fn vector_scale_and_software_pixels() {
    let mut s = Scene::new();
    let mut p = BezPath::new();
    p.move_to((3., 3.));
    p.line_to((43., 3.));
    p.line_to((3., 43.));
    p.close_path();
    let path = s.add_path(p);
    s.push(Cmd::FillPath {
        path,
        color: ACCENT,
    });
    s.push(Cmd::StrokePath {
        path,
        color: INK,
        width: 2.,
    });
    let scaled = s.scale(2.);
    assert!(scaled.path(path).is_none());
    let mut cpu = CpuRenderer::new(100, 100).unwrap();
    let image = cpu.render(&scaled, &mut CosmicTextEngine::new()).unwrap();
    assert_eq!(image.pixel(28, 28), Some([89, 218, 193, 255]));
    assert_eq!(image.pixel(6, 18), Some([221, 235, 244, 255]));
    assert_eq!(image.pixel(89, 89), Some([0; 4]));
}
#[test]
#[ignore = "requires a graphics adapter"]
fn viewport_composition_and_recovery() {
    let mut app = Studio::new(false, false).unwrap();
    let mut fonts = CosmicTextEngine::new();
    let mut kernels = [
        Kernel::new(WindowKey(1), Size::new(640., 380.)),
        Kernel::new(WindowKey(2), Size::new(600., 360.)),
    ];
    for k in &mut kernels {
        app.project(k).unwrap();
        let token = k.prepare_frame().unwrap().token;
        k.acknowledge_frame(token);
        let p = app.panels.get_mut(&k.window()).unwrap();
        let id = p.id.unwrap();
        assert_eq!(k.press(Point::new(36., 34.)), Some(id));
        assert_eq!(
            k.local_point(id, Point::new(36., 34.)),
            Some(Point::new(24., 22.))
        );
        assert_eq!(k.capture(), Some(id));
        k.release(Point::new(720., 430.));
        assert!(k.capture().is_none());
        p.menu = true;
        p.tip = true;
        p.ime = "输入".into();
        p.title = "Unsaved edits".into();
        p.mesh.angle = 1.234;
    }
    for generation in 1..=2 {
        for k in &mut kernels {
            let dim = k.viewport().scale(1.5);
            let mut renderer = Renderer::new_with_device(
                app.device.device.clone(),
                app.device.queue.clone(),
                dim.width as u32,
                dim.height as u32,
            )
            .unwrap();
            app.project(k).unwrap();
            let token = k.prepare_frame().unwrap().token;
            let mut scene = k.scene();
            app.compose(k, renderer.compositor_mut(), &mut scene, 1.5)
                .unwrap();
            let image = renderer
                .render(&scene.into_scaled(1.5), &mut fonts)
                .unwrap();
            let px = |x: f32, y: f32| image.pixel((x * 1.5) as u32, (y * 1.5) as u32).unwrap();
            let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(i, j)| i.abs_diff(j) <= 1);
            assert!(
                near(px(13., 13.), [28, 37, 51, 255]),
                "corner {:?}",
                px(13., 13.)
            );
            assert!(
                near(px(40., 210.), [15, 28, 41, 255]),
                "viewport {:?}",
                px(40., 210.)
            );
            assert!(
                near(px(82., 46.), [242, 246, 249, 255]),
                "menu {:?}",
                px(82., 46.)
            );
            assert!(
                near(px(162., 144.), [89, 218, 193, 255]),
                "composition {:?}",
                px(162., 144.)
            );
            assert!(near(px(70., k.viewport().height - 56.), [28, 37, 51, 255]));
            let p = &app.panels[&k.window()];
            let center = k.node(p.id.unwrap()).unwrap().bounds;
            assert!(
                px(
                    center.x + center.width * 0.5,
                    center.y + center.height * 0.5
                )[1] > 45
            );
            assert_eq!(p.mesh.generation, Some(DeviceGeneration(generation)));
            assert_eq!(p.mesh.losses, generation as usize - 1);
            assert_eq!(p.title, "Unsaved edits");
            assert!(p.mesh.angle > 1.23);
            k.acknowledge_frame(token);
            let calls = p.calls;
            for _ in 0..240 {
                assert!(app.animate(k));
                let f = k.prepare_frame().unwrap();
                assert_eq!(f.trace.diagnostics.regions_reprojected, 0);
                assert_eq!(f.trace.diagnostics.nodes_laid_out, 0);
                assert!(k.acknowledge_frame(f.token));
            }
            assert_eq!(app.panels[&k.window()].calls, calls);
        }
        if generation == 1 {
            app.recover().unwrap()
        }
    }
}

#[test]
fn explicit_window_positions_accept_negative_desktop_coordinates() {
    let positions = placement("100,80;-2100,90").expect("two desktop positions");
    assert!(matches!(
        positions.as_slice(),
        [
            WindowCommand(_, WindowKey(1), NativeAction::Position(100, 80)),
            WindowCommand(_, WindowKey(2), NativeAction::Position(-2100, 90))
        ]
    ));
    for value in ["0,0", "0,0;1,2;3,4", "1,2;-3,", "0,0;2147483648,0"] {
        assert!(placement(value).is_err());
    }
}
