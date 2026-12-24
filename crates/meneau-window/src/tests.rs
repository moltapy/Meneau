use super::*;
use accesskit::{Action, TreeId};
use meneau_core::{
    A11yAction, A11yActionKind, A11yNode, A11yTree, A11yTreeUpdate, A11yValueRange,
    AccessibilityLive, AccessibilityRole, Color, ElementId, LinearGradient, Point, QuarterTurn,
    Rect, Scene, SceneCommand, SceneTextRun, ScrollDirection, ScrollUnit,
};
use meneau_text::{CosmicTextEngine, TextError};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{
    DeviceEvent as WinitDeviceEvent, ElementState, MouseButton, MouseScrollDelta, TouchPhase,
};
use winit::keyboard::{Key as WinitKey, NamedKey as WinitNamedKey};
use winit::window::CursorIcon as WinitCursorIcon;

use crate::accessibility::{
    convert_accessibility_action, convert_role, to_accesskit_node, to_tree_update,
};
use crate::damage::{DamageTracker, diff_scene};
use crate::gpu::{
    AdapterAttempt, adapter_attempts, check_surface_size, clear_color, select_format,
    select_present_mode,
};
use crate::input::{
    TouchPointers, convert_cursor_icon, convert_device_event, convert_key, convert_modifiers,
    convert_pointer_button, convert_scroll, convert_system_color_scheme, direct_input, direct_text,
    earliest_deadline, ime_allowed_after, keyboard_input, normalized_pressure, pointer_contact,
    pointer_inside_window, pointer_position, redraw_is_suppressed, touch_pointer_id,
    unknown_position_event,
};
use crate::options::resize_inner_bounds_px;
use crate::window_state::frame_pacing_for_rate;
#[cfg(windows)]
use crate::window_state::next_paint_estimate;

struct MinimalView {
    scene: meneau_core::Scene,
}

impl WindowView for MinimalView {
    fn resize(
        &mut self,
        _viewport: Viewport,
        _fonts: &mut CosmicTextEngine,
    ) -> Result<(), TextError> {
        Ok(())
    }

    fn frame(&mut self) -> Frame<'_> {
        Frame::new(&self.scene)
    }
}

#[test]
fn a_single_window_run_reports_a_second_window_instead_of_panicking() {
    let mut factory = single_window_factory(MinimalView {
        scene: meneau_core::Scene::new(),
    });
    let options = WindowOptions::default();
    assert!(factory(0, &options).is_ok());
    assert!(matches!(
        factory(1, &options),
        Err(WindowError::SingleWindow)
    ));
}

#[test]
fn the_frame_pacing_follows_the_reported_refresh_rate() {
    assert_eq!(
        frame_pacing_for_rate(Some(60_000)),
        Duration::from_millis(15)
    );
    assert_eq!(
        frame_pacing_for_rate(Some(144_000)),
        Duration::from_nanos(6_250_000)
    );
    // A monitor that reports no rate falls back to 60 Hz.
    assert_eq!(frame_pacing_for_rate(None), Duration::from_millis(15));
    assert_eq!(frame_pacing_for_rate(Some(0)), Duration::from_millis(15));
}

#[test]
fn maps_platform_themes_to_system_color_schemes() {
    assert_eq!(
        convert_system_color_scheme(winit::window::Theme::Dark),
        SystemColorScheme::Dark
    );
    assert_eq!(
        convert_system_color_scheme(winit::window::Theme::Light),
        SystemColorScheme::Light
    );
}

#[test]
fn frame_reports_application_measured_phases() {
    let scene = meneau_core::Scene::new();
    let frame = Frame::new(&scene)
        .with_layout_time(Duration::from_micros(120))
        .with_paint_time(Duration::from_micros(240));
    assert_eq!(frame.layout, Some(Duration::from_micros(120)));
    assert_eq!(frame.paint, Some(Duration::from_micros(240)));
    assert_eq!(frame.damage, Damage::Full);
}

#[test]
fn frame_stats_format_as_stable_json() {
    let stats = FrameStats {
        frame: 7,
        width: 800,
        height: 600,
        input_to_present: Some(Duration::from_micros(1_500)),
        since_last_frame: None,
        prepare: Duration::from_micros(250),
        acquire: Duration::ZERO,
        build: Duration::from_millis(1),
        layout: Some(Duration::from_micros(400)),
        paint: Some(Duration::from_micros(600)),
        encode: Duration::from_millis(2),
        present: Duration::from_millis(3),
        total: Duration::from_millis(7),
        scene_commands: 5,
        update: Duration::ZERO,
        gpu_encode: Duration::from_millis(2),
        scene_text_runs: 2,
        render: {
            let mut render = RenderStats::default();
            render.rects = 3;
            render.glyphs = 4;
            render.draw_calls = 2;
            render.damage_rects = 1;
            render.damage_pixels = 480_000;
            render.atlas_uploads = 6;
            render.instance_upload_bytes = 128;
            render.atlas_upload_bytes = 256;
            render.glyph_cache_hits = 7;
            render.atlas_entries = 12;
            render.atlas_pixels = 8_192;
            render.atlas_capacity_pixels = 4_194_304;
            render
        },
    };
    assert_eq!(
        stats.to_json(),
        concat!(
            r#"{"frame":7,"width":800,"height":600,"#,
            r#""input_to_present_ms":1.500,"since_last_frame_ms":null,"#,
            r#""update_ms":0.000,"gpu_encode_ms":2.000,"#,
            r#""scene_text_runs":2,"#,
            r#""prepare_ms":0.250,"acquire_ms":0.000,"#,
            r#""build_ms":1.000,"layout_ms":0.400,"paint_ms":0.600,"#,
            r#""encode_ms":2.000,"#,
            r#""present_ms":3.000,"total_ms":7.000,"#,
            r#""scene_commands":5,"#,
            r#""render":{"rects":3,"glyphs":4,"#,
            r#""draw_calls":2,"damage_rects":1,"#,
            r#""damage_pixels":480000,"atlas_uploads":6,"#,
            r#""instance_upload_bytes":128,"atlas_upload_bytes":256,"#,
            r#""glyph_cache_hits":7,"#,
            r#""atlas_entries":12,"atlas_pixels":8192,"#,
            r#""atlas_capacity_pixels":4194304}}"#,
        )
    );
}

fn capabilities(formats: Vec<wgpu::TextureFormat>) -> wgpu::SurfaceCapabilities {
    wgpu::SurfaceCapabilities {
        formats,
        format_capabilities: Vec::new(),
        present_modes: vec![wgpu::PresentMode::Fifo],
        alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
        usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
    }
}

#[test]
fn present_mode_prefers_vsync_and_falls_back() {
    assert_eq!(
        select_present_mode(&capabilities(Vec::new()), WindowPresentMode::Vsync),
        wgpu::PresentMode::Fifo
    );
    let mut caps = capabilities(Vec::new());
    caps.present_modes = vec![wgpu::PresentMode::Mailbox, wgpu::PresentMode::Immediate];
    assert_eq!(
        select_present_mode(&caps, WindowPresentMode::Vsync),
        wgpu::PresentMode::Mailbox
    );
    assert_eq!(
        select_present_mode(&caps, WindowPresentMode::LowLatency),
        wgpu::PresentMode::Mailbox
    );
    assert_eq!(
        select_present_mode(&caps, WindowPresentMode::Immediate),
        wgpu::PresentMode::Immediate
    );
}

#[test]
fn window_options_select_present_mode() {
    assert_eq!(
        WindowOptions::default().present_mode,
        WindowPresentMode::Vsync
    );
    assert_eq!(
        WindowOptions::default()
            .with_present_mode(WindowPresentMode::Immediate)
            .present_mode,
        WindowPresentMode::Immediate
    );
}

#[test]
fn viewport_reports_logical_size() {
    let viewport = Viewport {
        width: 1650,
        height: 1080,
        scale_factor: 1.5,
    };
    assert_eq!(viewport.logical_size(), (1100.0, 720.0));
}

#[test]
fn the_clear_color_is_linear_on_an_srgb_target() {
    let color = clear_color(wgpu::TextureFormat::Rgba8UnormSrgb, [128, 128, 128]);
    assert!(
        (color.r - 0.215_86).abs() < 1e-4,
        "srgb clear color = {color:?}"
    );
    let color = clear_color(wgpu::TextureFormat::Rgba8Unorm, [128, 128, 128]);
    assert!(
        (color.r - 128.0 / 255.0).abs() < 1e-6,
        "encoded clear color = {color:?}"
    );
}

#[test]
fn prefers_bgra8_unorm_over_srgb() {
    let caps = capabilities(vec![
        wgpu::TextureFormat::Bgra8UnormSrgb,
        wgpu::TextureFormat::Bgra8Unorm,
    ]);
    assert_eq!(
        select_format(&caps, false),
        Some(wgpu::TextureFormat::Bgra8Unorm)
    );
}

#[test]
fn falls_back_to_srgb_on_srgb_only_surfaces() {
    let caps = capabilities(vec![wgpu::TextureFormat::Bgra8UnormSrgb]);
    assert_eq!(
        select_format(&caps, false),
        Some(wgpu::TextureFormat::Bgra8UnormSrgb)
    );
}

#[test]
fn prefers_8bit_srgb_over_hdr_float_fallback() {
    let caps = capabilities(vec![
        wgpu::TextureFormat::Rgba16Float,
        wgpu::TextureFormat::Bgra8UnormSrgb,
    ]);
    assert_eq!(
        select_format(&caps, false),
        Some(wgpu::TextureFormat::Bgra8UnormSrgb)
    );
}

#[test]
fn accepts_any_non_srgb_format_as_fallback() {
    let caps = capabilities(vec![wgpu::TextureFormat::Rgba16Float]);
    assert_eq!(
        select_format(&caps, false),
        Some(wgpu::TextureFormat::Rgba16Float)
    );
}

#[test]
fn prefers_srgb_when_requested() {
    let caps = capabilities(vec![
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Bgra8UnormSrgb,
    ]);
    assert_eq!(
        select_format(&caps, true),
        Some(wgpu::TextureFormat::Bgra8UnormSrgb)
    );
    assert_eq!(
        select_format(&caps, false),
        Some(wgpu::TextureFormat::Bgra8Unorm)
    );
}

#[test]
fn falls_back_to_gamma_on_gamma_only_surfaces_when_srgb_is_requested() {
    let caps = capabilities(vec![wgpu::TextureFormat::Bgra8Unorm]);
    assert_eq!(
        select_format(&caps, true),
        Some(wgpu::TextureFormat::Bgra8Unorm)
    );
}

#[test]
fn returns_none_when_surface_exposes_no_formats() {
    let caps = capabilities(Vec::new());
    assert_eq!(select_format(&caps, false), None);
    assert_eq!(select_format(&caps, true), None);
}

#[test]
fn window_options_request_srgb_explicitly() {
    assert!(!WindowOptions::default().srgb);
    assert!(WindowOptions::default().with_srgb(true).srgb);
}

#[test]
fn every_platform_feature_matches_current_platform() {
    for feature in [
        PlatformFeature::SnapLayouts,
        PlatformFeature::UndecoratedShadow,
        PlatformFeature::CustomResize,
    ] {
        assert_eq!(feature.is_supported(), cfg!(windows), "{feature:?}");
    }
    assert_eq!(
        PlatformFeature::BackgroundColor.is_supported(),
        cfg!(any(windows, target_os = "macos"))
    );
    assert_eq!(
        PlatformFeature::UnifiedTitlebar.is_supported(),
        cfg!(target_os = "macos")
    );
}

#[test]
fn windows_only_options_are_reported_when_the_platform_ignores_them() {
    let mut options = WindowOptions::default();
    assert!(
        options.unsupported_options().is_empty(),
        "the default options ask for nothing the platform drops"
    );

    options.snap_layouts = true;
    // The shadow is drawn behind a borderless window, so the window has
    // to drop its native frame to get one.
    options.decorations = false;
    options.undecorated_shadow = true;
    options.background = Some([0, 0, 0]);
    options.custom_resize = true;
    let unsupported = options.unsupported_options();
    if cfg!(windows) {
        assert!(unsupported.is_empty(), "Windows implements all of them");
    } else if cfg!(target_os = "macos") {
        assert_eq!(
            unsupported,
            vec![
                PlatformFeature::SnapLayouts,
                PlatformFeature::UndecoratedShadow,
                PlatformFeature::CustomResize,
            ]
        );
    } else {
        assert_eq!(
            unsupported,
            vec![
                PlatformFeature::SnapLayouts,
                PlatformFeature::UndecoratedShadow,
                PlatformFeature::BackgroundColor,
                PlatformFeature::CustomResize,
            ]
        );
    }
}

#[test]
fn the_shadow_is_reported_when_the_window_keeps_its_frame() {
    let decorated = WindowOptions::new("app")
        .with_decorations(true)
        .with_undecorated_shadow(true);
    assert!(
        decorated
            .unsupported_options()
            .contains(&PlatformFeature::UndecoratedShadow),
        "the native frame already casts a shadow"
    );

    let borderless = WindowOptions::new("app")
        .with_decorations(false)
        .with_undecorated_shadow(true);
    assert_eq!(
        borderless
            .unsupported_options()
            .contains(&PlatformFeature::UndecoratedShadow),
        !PlatformFeature::UndecoratedShadow.is_supported(),
        "a borderless window gets the shadow on the platforms that draw one"
    );
}
#[test]
fn the_custom_resize_is_reported_when_the_window_cannot_be_resized() {
    let fixed = WindowOptions::new("app")
        .with_custom_resize(true)
        .with_resizable(false);
    assert!(
        fixed
            .unsupported_options()
            .contains(&PlatformFeature::CustomResize),
        "the resize path drives a border a fixed window does not have"
    );

    let resizable = WindowOptions::new("app")
        .with_custom_resize(true)
        .with_resizable(true);
    assert_eq!(
        resizable
            .unsupported_options()
            .contains(&PlatformFeature::CustomResize),
        !PlatformFeature::CustomResize.is_supported(),
        "a resizable window keeps the resize path where the platform has one"
    );
}

#[test]
fn the_custom_resize_bounds_follow_the_window_options() {
    // The drag clamps to the size the window was opened with, not to a
    // minimum of the resize path's own.
    assert_eq!(
        resize_inner_bounds_px(Some((320, 240)), None, 1.0),
        ((320, 240), (i32::MAX, i32::MAX))
    );
    assert_eq!(
        resize_inner_bounds_px(Some((320, 240)), None, 2.0),
        ((640, 480), (i32::MAX, i32::MAX)),
        "a logical minimum is scaled by the live window DPI"
    );

    // `min_size: None` allows arbitrarily small windows, so the drag gets no
    // minimum of its own and stops at the smallest rectangle a window can
    // commit.
    assert_eq!(resize_inner_bounds_px(None, None, 1.0).0, (1, 1));
    assert_eq!(resize_inner_bounds_px(None, None, 2.0).0, (1, 1));

    // A maximum is a logical length like the minimum.
    assert_eq!(
        resize_inner_bounds_px(None, Some((800, 600)), 2.0).1,
        (1600, 1200)
    );

    // A scale factor the platform reports as unusable falls back to 1.0.
    assert_eq!(
        resize_inner_bounds_px(Some((120, 90)), None, 0.0).0,
        (120, 90)
    );
    assert_eq!(
        resize_inner_bounds_px(Some((120, 90)), None, f64::NAN).0,
        (120, 90)
    );
}

#[test]
fn accepts_4k_surfaces_when_the_device_allows_them() {
    assert!(check_surface_size(3840, 2160, 8192).is_ok());
    assert!(check_surface_size(7680, 4320, 16384).is_ok());
}

#[test]
fn accepts_a_surface_at_the_exact_dimension_limit() {
    assert!(check_surface_size(2048, 2048, 2048).is_ok());
}

#[test]
fn rejects_a_surface_before_configure_can_panic() {
    let error = check_surface_size(2560, 1369, 2048).unwrap_err();
    assert!(matches!(
        error,
        WindowError::SurfaceTooLarge {
            width: 2560,
            height: 1369,
            max_texture_dimension: 2048,
        }
    ));
    let message = error.to_string();
    assert!(message.contains("2560x1369"), "{message}");
    assert!(message.contains("2048"), "{message}");
}

#[test]
fn windows_tries_hardware_directx_12_before_other_backends() {
    let attempts = adapter_attempts(None, true);
    assert_eq!(
        attempts,
        vec![
            AdapterAttempt {
                backends: wgpu::Backends::DX12,
                allow_software: false,
            },
            AdapterAttempt {
                backends: wgpu::Backends::default(),
                allow_software: false,
            },
            AdapterAttempt {
                backends: wgpu::Backends::default(),
                allow_software: true,
            },
        ]
    );
}

#[test]
fn other_platforms_keep_the_default_backend_order() {
    let attempts = adapter_attempts(None, false);
    assert_eq!(
        attempts,
        vec![
            AdapterAttempt {
                backends: wgpu::Backends::default(),
                allow_software: false,
            },
            AdapterAttempt {
                backends: wgpu::Backends::default(),
                allow_software: true,
            },
        ]
    );
}

#[test]
fn an_explicit_backend_is_the_only_one_tried() {
    for windows in [true, false] {
        let attempts = adapter_attempts(Some(wgpu::Backends::VULKAN), windows);
        assert!(
            attempts
                .iter()
                .all(|attempt| attempt.backends == wgpu::Backends::VULKAN),
            "an explicit choice must not be overridden: {attempts:?}"
        );
        // Hardware first, then the software fallback on the same backend.
        assert_eq!(
            attempts
                .iter()
                .map(|attempt| attempt.allow_software)
                .collect::<Vec<_>>(),
            vec![false, true]
        );
    }
}

#[cfg(windows)]
#[test]
fn paint_estimate_follows_slow_frames_and_forgets_them_gradually() {
    let fast = Duration::from_millis(6);
    let slow = Duration::from_millis(12);

    // A slower frame raises the estimate at once.
    assert_eq!(next_paint_estimate(fast, slow), slow);
    // One fast frame afterwards barely lowers it.
    let after_one = next_paint_estimate(slow, fast);
    assert!(after_one < slow && after_one > Duration::from_millis(10));
    // It never drops below what the frames actually take.
    let mut estimate = slow;
    for _ in 0..100 {
        estimate = next_paint_estimate(estimate, fast);
    }
    assert_eq!(estimate, fast);
}

#[test]
fn maps_named_keys_and_keeps_the_real_character() {
    assert_eq!(
        convert_key(&WinitKey::Named(WinitNamedKey::PageDown)),
        Some(InputKey::PageDown)
    );
    assert_eq!(
        convert_key(&WinitKey::Named(WinitNamedKey::Escape)),
        Some(InputKey::Escape)
    );
    assert_eq!(
        convert_key(&WinitKey::Character("A".into())),
        Some(InputKey::Character('A')),
        "the character keeps the case the keyboard layout produced"
    );
    assert_eq!(
        convert_key(&WinitKey::Character("a".into())),
        Some(InputKey::Character('a'))
    );
    assert_eq!(
        convert_key(&WinitKey::Character("ab".into())),
        None,
        "multi-character text is not a shortcut"
    );
    assert_eq!(
        convert_key(&WinitKey::Named(WinitNamedKey::F12)),
        Some(InputKey::Function(12))
    );
    assert_eq!(
        convert_key(&WinitKey::Named(WinitNamedKey::F35)),
        Some(InputKey::Function(35))
    );
}

#[test]
fn a_whole_word_key_still_inserts_its_text() {
    // A platform that sends a whole word as one key, such as the macOS
    // keyboard with a modifier that produces several characters at
    // once, has no single key to report. The text it carries still
    // reaches the view.
    let input = keyboard_input(
        &WinitKey::Character("ae".into()),
        Some("ae"),
        ElementState::Pressed,
        Modifiers::NONE,
        false,
    );
    assert_eq!(
        input.text.as_deref(),
        Some("ae"),
        "the text of a whole word is inserted"
    );
    assert!(input.key.is_none(), "a whole word is not a shortcut");
}

#[test]
fn a_single_character_key_reports_its_text_and_its_key() {
    let input = keyboard_input(
        &WinitKey::Character("a".into()),
        Some("a"),
        ElementState::Pressed,
        Modifiers::NONE,
        false,
    );
    assert_eq!(input.text.as_deref(), Some("a"));
    assert_eq!(input.key, Some(InputKey::Character('a')));
}

#[test]
fn repeats_get_fresh_batches_and_altgr_retains_direct_text() {
    let press = || {
        keyboard_input(
            &WinitKey::Character("@".into()),
            Some("@"),
            ElementState::Pressed,
            Modifiers {
                control: true,
                alt: true,
                ..Modifiers::NONE
            },
            false,
        )
    };
    let a = press();
    let b = press();
    assert_ne!(a.batch, b.batch);
    assert_eq!(a.key, Some(InputKey::Character('@')));
    assert_eq!(a.text.as_deref(), Some("@"));
    assert_eq!(b.text, a.text);
}

#[test]
fn a_released_key_inserts_no_text() {
    let input = keyboard_input(
        &WinitKey::Character("a".into()),
        Some("a"),
        ElementState::Released,
        Modifiers::NONE,
        false,
    );
    assert!(input.text.is_none());
    assert_eq!(input.key, Some(InputKey::Character('a')));
}

#[test]
fn a_command_key_inserts_no_text() {
    let input = keyboard_input(
        &WinitKey::Character("c".into()),
        Some("c"),
        ElementState::Pressed,
        Modifiers::CONTROL,
        false,
    );
    assert!(input.text.is_none(), "the shortcut owns the key");
    assert_eq!(input.key, Some(InputKey::Character('c')));
}

#[test]
fn maps_editing_keys() {
    assert_eq!(
        convert_key(&WinitKey::Named(WinitNamedKey::ArrowLeft)),
        Some(InputKey::ArrowLeft)
    );
    assert_eq!(
        convert_key(&WinitKey::Named(WinitNamedKey::ArrowRight)),
        Some(InputKey::ArrowRight)
    );
    assert_eq!(
        convert_key(&WinitKey::Named(WinitNamedKey::Backspace)),
        Some(InputKey::Backspace)
    );
    assert_eq!(
        convert_key(&WinitKey::Named(WinitNamedKey::Delete)),
        Some(InputKey::Delete)
    );
}

#[test]
fn direct_text_drops_commands_and_keeps_printable_text() {
    assert_eq!(direct_text("a"), Some("a".to_owned()));
    assert_eq!(direct_text(" "), Some(" ".to_owned()));
    assert_eq!(direct_text("你好"), Some("你好".to_owned()));
    assert_eq!(direct_text("\r"), None);
    assert_eq!(direct_text("\t"), None);
    assert_eq!(direct_text("a\rb"), Some("ab".to_owned()));
}

#[test]
fn command_modifiers_never_produce_inserted_text() {
    let text = Some("c");
    assert_eq!(direct_input(text, Modifiers::CONTROL, false), None);
    assert_eq!(direct_input(text, Modifiers::META, false), None);
    assert_eq!(
        direct_input(
            text,
            Modifiers {
                control: true,
                alt: true,
                ..Modifiers::NONE
            },
            false
        ),
        Some("c".to_owned())
    );
    assert_eq!(
        direct_input(text, Modifiers::SHIFT, false),
        Some("c".to_owned())
    );
    assert_eq!(
        direct_input(text, Modifiers::CONTROL, true),
        None,
        "IME composition owns the key"
    );
}

#[test]
fn maps_focus_keys() {
    assert_eq!(
        convert_key(&WinitKey::Named(WinitNamedKey::Tab)),
        Some(InputKey::Tab)
    );
    assert_eq!(
        convert_key(&WinitKey::Named(WinitNamedKey::Enter)),
        Some(InputKey::Enter)
    );
    assert_eq!(
        convert_key(&WinitKey::Named(WinitNamedKey::Space)),
        Some(InputKey::Space)
    );
}

#[test]
fn maps_modifier_state() {
    let mut state = winit::keyboard::ModifiersState::empty();
    state.insert(winit::keyboard::ModifiersState::CONTROL);
    state.insert(winit::keyboard::ModifiersState::SHIFT);
    let modifiers = convert_modifiers(state);
    assert!(modifiers.control);
    assert!(modifiers.shift);
    assert!(!modifiers.alt);
    assert!(!modifiers.meta);
}

#[test]
fn normalizes_pointer_pressure_and_rejects_non_finite_values() {
    use winit::event::Force;

    assert_eq!(normalized_pressure(Force::Normalized(0.5)), Some(0.5));
    assert_eq!(normalized_pressure(Force::Normalized(1.5)), Some(1.0));
    assert_eq!(normalized_pressure(Force::Normalized(-0.25)), Some(0.0));
    assert_eq!(normalized_pressure(Force::Normalized(f64::NAN)), None);
    assert_eq!(
        normalized_pressure(Force::Calibrated {
            force: 1.0,
            max_possible_force: 0.0,
            altitude_angle: None,
        }),
        None
    );
}

#[test]
fn pointer_contact_keeps_pressure_and_ignores_oversized_pointer_ids() {
    let touch = winit::event::Touch {
        device_id: winit::event::DeviceId::dummy(),
        phase: TouchPhase::Started,
        location: winit::dpi::PhysicalPosition::new(10.0, 20.0),
        force: Some(winit::event::Force::Normalized(0.25)),
        id: u64::MAX,
    };
    let contact = pointer_contact(&touch);
    assert_eq!(contact.pressure, Some(0.25));
    assert_eq!(contact.tilt, None);
}

#[test]
fn maps_pointer_buttons() {
    assert_eq!(
        convert_pointer_button(MouseButton::Left),
        PointerButton::Left
    );
    assert_eq!(
        convert_pointer_button(MouseButton::Right),
        PointerButton::Right
    );
    assert_eq!(
        convert_pointer_button(MouseButton::Middle),
        PointerButton::Middle
    );
    assert_eq!(
        convert_pointer_button(MouseButton::Other(42)),
        PointerButton::Other(42)
    );
}

#[test]
fn window_options_default_to_native_decorations() {
    let options = WindowOptions::new("probe");
    assert!(options.decorations);
    assert!(!options.clone().with_decorations(false).decorations);
    assert!(!options.undecorated_shadow);
    assert!(
        WindowOptions::default()
            .with_undecorated_shadow(true)
            .undecorated_shadow
    );
}

#[test]
fn resize_directions_map_to_platform_edges() {
    assert_eq!(
        winit::window::ResizeDirection::from(WindowResizeDirection::NorthWest),
        winit::window::ResizeDirection::NorthWest
    );
    assert_eq!(
        winit::window::ResizeDirection::from(WindowResizeDirection::East),
        winit::window::ResizeDirection::East
    );
}

#[test]
fn the_wake_deadline_is_the_earlier_one() {
    let first = Instant::now();
    let second = first + Duration::from_millis(10);
    assert_eq!(earliest_deadline(None, first), Some(first));
    assert_eq!(earliest_deadline(Some(second), first), Some(first));
    assert_eq!(earliest_deadline(Some(first), second), Some(first));
}

#[test]
fn suppressed_redraws_cover_occlusion_and_minimization() {
    assert!(redraw_is_suppressed(true, Some(false)));
    assert!(redraw_is_suppressed(false, Some(true)));
    assert!(redraw_is_suppressed(true, Some(true)));
    assert!(!redraw_is_suppressed(false, Some(false)));
    assert!(!redraw_is_suppressed(false, None));
}

#[test]
fn touch_ids_do_not_alias_the_mouse_pointer() {
    assert_ne!(touch_pointer_id(0), PointerId::MOUSE);
    assert_ne!(touch_pointer_id(1), PointerId::MOUSE);
    assert_eq!(touch_pointer_id(7).get(), 8);
    assert_eq!(touch_pointer_id(u64::MAX).get(), u64::MAX);
}

#[test]
fn touch_pointers_track_multiple_contacts_and_ignore_duplicates() {
    let mut touches = TouchPointers::default();

    assert!(touches.start(1));
    assert!(!touches.start(1));
    assert!(touches.start(2));
    assert!(touches.is_active(1));
    assert!(touches.is_active(2));

    assert!(!touches.end(3));
    assert!(touches.end(1));
    assert!(!touches.is_active(1));
    assert!(touches.is_active(2));

    assert_eq!(touches.cancel_all(), vec![2]);
    assert!(!touches.is_active(2));
    assert!(touches.cancel_all().is_empty());
}

#[test]
fn converts_pointer_position_to_layout_pixels() {
    assert_eq!(
        pointer_position(PhysicalPosition::new(12.5, 40.0)),
        Point::new(12.5, 40.0)
    );
}

#[test]
fn pointer_inside_uses_half_open_client_bounds() {
    let size = PhysicalSize::new(800, 600);
    assert!(pointer_inside_window(Point::ZERO, size));
    assert!(pointer_inside_window(Point::new(799.5, 599.5), size));
    assert!(!pointer_inside_window(Point::new(800.0, 10.0), size));
    assert!(!pointer_inside_window(Point::new(10.0, 600.0), size));
    assert!(!pointer_inside_window(Point::new(-1.0, 10.0), size));
    assert!(!pointer_inside_window(Point::new(f32::NAN, 10.0), size));
}

#[test]
fn maps_cursor_icons() {
    assert_eq!(
        convert_cursor_icon(CursorIcon::Default),
        WinitCursorIcon::Default
    );
    assert_eq!(
        convert_cursor_icon(CursorIcon::Pointer),
        WinitCursorIcon::Pointer
    );
    assert_eq!(convert_cursor_icon(CursorIcon::Text), WinitCursorIcon::Text);
    assert_eq!(
        convert_cursor_icon(CursorIcon::ResizeHorizontal),
        WinitCursorIcon::EwResize
    );
    assert_eq!(
        convert_cursor_icon(CursorIcon::ResizeVertical),
        WinitCursorIcon::NsResize
    );
    assert_eq!(
        convert_cursor_icon(CursorIcon::NotAllowed),
        WinitCursorIcon::NotAllowed
    );
}

#[test]
fn maps_splitter_accessibility_role() {
    assert_eq!(
        convert_role(AccessibilityRole::Splitter),
        accesskit::Role::Splitter
    );
}

#[test]
fn maps_tab_accessibility_roles() {
    assert_eq!(
        convert_role(AccessibilityRole::TabList),
        accesskit::Role::TabList
    );
    assert_eq!(convert_role(AccessibilityRole::Tab), accesskit::Role::Tab);
}

#[test]
fn maps_tooltip_accessibility_role() {
    assert_eq!(
        convert_role(AccessibilityRole::Tooltip),
        accesskit::Role::Tooltip
    );
}

#[test]
fn maps_toast_accessibility_roles() {
    assert_eq!(
        convert_role(AccessibilityRole::Status),
        accesskit::Role::Status
    );
    assert_eq!(
        convert_role(AccessibilityRole::Alert),
        accesskit::Role::Alert
    );
}

#[test]
fn maps_expanded_control_accessibility_roles() {
    assert_eq!(
        convert_role(AccessibilityRole::RadioButton),
        accesskit::Role::RadioButton
    );
    assert_eq!(
        convert_role(AccessibilityRole::Switch),
        accesskit::Role::Switch
    );
    assert_eq!(
        convert_role(AccessibilityRole::Slider),
        accesskit::Role::Slider
    );
    assert_eq!(
        convert_role(AccessibilityRole::ProgressIndicator),
        accesskit::Role::ProgressIndicator
    );
    assert_eq!(
        convert_role(AccessibilityRole::ComboBox),
        accesskit::Role::ComboBox
    );
    assert_eq!(
        convert_role(AccessibilityRole::SpinButton),
        accesskit::Role::SpinButton
    );
    assert_eq!(
        convert_role(AccessibilityRole::MenuBar),
        accesskit::Role::MenuBar
    );
    assert_eq!(
        convert_role(AccessibilityRole::TabPanel),
        accesskit::Role::TabPanel
    );
    assert_eq!(
        convert_role(AccessibilityRole::ScrollBar),
        accesskit::Role::ScrollBar
    );
    assert_eq!(convert_role(AccessibilityRole::Grid), accesskit::Role::Grid);
    assert_eq!(convert_role(AccessibilityRole::Row), accesskit::Role::Row);
    assert_eq!(
        convert_role(AccessibilityRole::MultilineTextInput),
        accesskit::Role::MultilineTextInput,
    );
    assert_eq!(
        convert_role(AccessibilityRole::ColumnHeader),
        accesskit::Role::ColumnHeader,
    );
    assert_eq!(
        convert_role(AccessibilityRole::GridCell),
        accesskit::Role::GridCell,
    );
    assert_eq!(
        convert_role(AccessibilityRole::Toolbar),
        accesskit::Role::Toolbar
    );
    assert_eq!(
        convert_role(AccessibilityRole::Heading),
        accesskit::Role::Heading
    );
    assert_eq!(
        convert_role(AccessibilityRole::Image),
        accesskit::Role::Image
    );
    assert_eq!(convert_role(AccessibilityRole::Link), accesskit::Role::Link);
}

#[test]
fn maps_radio_group_accessibility_role() {
    assert_eq!(
        convert_role(AccessibilityRole::RadioGroup),
        accesskit::Role::RadioGroup
    );
}

/// A slider node with a value and a numeric range.
fn slider_node(value: &str, range: Option<A11yValueRange>) -> A11yNode {
    let mut node = A11yNode::new(
        ElementId::from_raw(1),
        AccessibilityRole::Slider,
        Rect::new(0.0, 0.0, 10.0, 10.0),
    );
    node.label = Some("Volume".to_owned());
    node.value = Some(value.to_owned());
    node.value_range = range;
    node.focusable = true;
    node.clickable = true;
    node
}

#[test]
fn publishes_the_value_range_to_the_platform() {
    let node = slider_node("40", Some(A11yValueRange::stepped(0.0, 100.0, 5.0)));
    let accessible = to_accesskit_node(&node);
    assert_eq!(accessible.numeric_value(), Some(40.0));
    assert_eq!(accessible.min_numeric_value(), Some(0.0));
    assert_eq!(accessible.max_numeric_value(), Some(100.0));
    assert_eq!(accessible.numeric_value_step(), Some(5.0));
}

#[test]
fn a_value_that_is_not_a_number_keeps_the_text_and_the_range() {
    let node = slider_node("40%", Some(A11yValueRange::new(0.0, 100.0)));
    let accessible = to_accesskit_node(&node);
    assert_eq!(accessible.value(), Some("40%"));
    assert_eq!(
        accessible.numeric_value(),
        None,
        "a value that is not a number has no numeric form"
    );
    assert_eq!(accessible.min_numeric_value(), Some(0.0));
    assert_eq!(accessible.max_numeric_value(), Some(100.0));
    assert_eq!(
        accessible.numeric_value_step(),
        None,
        "a continuous range has no step"
    );
}

#[test]
fn progress_indicator_exposes_display_and_numeric_value_without_set_value() {
    let mut node = A11yNode::new(
        ElementId::from_raw(1),
        AccessibilityRole::ProgressIndicator,
        Rect::new(0.0, 0.0, 120.0, 12.0),
    );
    node.label = Some("Upload".to_owned());
    node.value = Some("50%".to_owned());
    node.numeric_value = Some(0.5);
    node.value_range = Some(A11yValueRange::new(0.0, 1.0));

    let accessible = to_accesskit_node(&node);
    assert_eq!(accessible.role(), accesskit::Role::ProgressIndicator);
    assert_eq!(accessible.value(), Some("50%"));
    assert_eq!(accessible.numeric_value(), Some(0.5));
    assert_eq!(accessible.min_numeric_value(), Some(0.0));
    assert_eq!(accessible.max_numeric_value(), Some(1.0));
    assert!(!accessible.supports_action(Action::SetValue));
    assert!(!accessible.supports_action(Action::Increment));
    assert!(!accessible.supports_action(Action::Decrement));
}

#[test]
fn slider_with_value_range_advertises_step_and_set_value_actions() {
    let mut node = slider_node("50", Some(A11yValueRange::new(0.0, 100.0)));
    let accessible = to_accesskit_node(&node);
    assert!(accessible.supports_action(Action::Increment));
    assert!(accessible.supports_action(Action::Decrement));
    assert!(accessible.supports_action(Action::SetValue));

    node.disabled = true;
    let disabled = to_accesskit_node(&node);
    assert!(!disabled.supports_action(Action::Increment));
    assert!(!disabled.supports_action(Action::Decrement));
    assert!(!disabled.supports_action(Action::SetValue));
}

#[test]
fn maps_device_events() {
    assert_eq!(
        convert_device_event(WinitDeviceEvent::Added),
        Some(DeviceEvent::Added)
    );
    assert_eq!(
        convert_device_event(WinitDeviceEvent::Removed),
        Some(DeviceEvent::Removed)
    );
    assert_eq!(
        convert_device_event(WinitDeviceEvent::MouseMotion { delta: (1.0, 2.0) }),
        None,
        "raw motion is not forwarded"
    );
}

#[test]
fn a_mouse_press_without_a_known_position_is_cancelled_instead_of_dropped() {
    let event = unknown_position_event(PointerId::MOUSE);
    assert_eq!(
        event,
        PointerEvent::Cancelled {
            pointer_id: PointerId::MOUSE
        }
    );
    assert_eq!(
        event.position(),
        None,
        "a cancelled pointer carries no position"
    );
}

#[test]
fn radio_switch_and_link_expose_click() {
    for role in [
        AccessibilityRole::RadioButton,
        AccessibilityRole::Switch,
        AccessibilityRole::Link,
    ] {
        let mut node = A11yNode::new(
            ElementId::from_raw(1),
            role,
            Rect::new(0.0, 0.0, 10.0, 10.0),
        );
        node.label = Some("Control".to_owned());
        node.focusable = true;
        node.clickable = true;
        let accessible = to_accesskit_node(&node);
        assert!(accessible.supports_action(Action::Click));
        assert!(accessible.supports_action(Action::Focus));
    }
}

fn a11y_node(id: u64, role: AccessibilityRole, rect: Rect) -> A11yNode {
    A11yNode::new(ElementId::from_raw(id), role, rect)
}

#[test]
fn partial_updates_omit_tree_info_and_unchanged_nodes() {
    let first = ElementId::from_raw(1);
    let second = ElementId::from_raw(2);
    let make_tree = |focus: ElementId| {
        let mut b1 = a11y_node(
            1,
            AccessibilityRole::Button,
            Rect::new(0.0, 0.0, 120.0, 24.0),
        );
        b1.label = Some("First".to_owned());
        b1.focusable = true;
        b1.clickable = true;
        b1.focused = focus == first;
        let mut b2 = a11y_node(
            2,
            AccessibilityRole::Button,
            Rect::new(0.0, 24.0, 120.0, 24.0),
        );
        b2.label = Some("Second".to_owned());
        b2.focusable = true;
        b2.clickable = true;
        b2.focused = focus == second;
        let mut root = a11y_node(
            0,
            AccessibilityRole::Window,
            Rect::new(0.0, 0.0, 120.0, 60.0),
        );
        root.label = Some("App".to_owned());
        root.children = vec![b1, b2];
        A11yTree { root, focus }
    };

    let before = make_tree(first);
    let after = make_tree(second);

    let diff = after.diff(&before).expect("focus changed");
    let update = to_tree_update(&diff);
    assert!(update.tree.is_none());
    assert!(update.nodes.is_empty());
    assert_eq!(update.focus, accesskit::NodeId::from(second.get()));
}

#[test]
fn maps_menu_accessibility_roles() {
    assert_eq!(convert_role(AccessibilityRole::Menu), accesskit::Role::Menu);
    assert_eq!(
        convert_role(AccessibilityRole::MenuItem),
        accesskit::Role::MenuItem
    );

    let mut item = A11yNode::new(
        ElementId::from_raw(1),
        AccessibilityRole::MenuItem,
        Rect::new(0.0, 0.0, 100.0, 24.0),
    );
    item.label = Some("Open".to_owned());
    item.focusable = true;
    item.clickable = true;
    item.checked = Some(true);
    let node = to_accesskit_node(&item);
    assert_eq!(node.role(), accesskit::Role::MenuItem);
    assert!(node.supports_action(Action::Click));
    assert!(node.supports_action(Action::Focus));
    assert_eq!(node.toggled(), Some(accesskit::Toggled::True));
}

#[test]
fn maps_live_regions_to_accesskit_urgency() {
    for (live, expected) in [
        (None, None),
        (Some(AccessibilityLive::Off), Some(accesskit::Live::Off)),
        (
            Some(AccessibilityLive::Polite),
            Some(accesskit::Live::Polite),
        ),
        (
            Some(AccessibilityLive::Assertive),
            Some(accesskit::Live::Assertive),
        ),
    ] {
        let mut node = A11yNode::new(
            ElementId::from_raw(1),
            AccessibilityRole::Label,
            Rect::new(0.0, 0.0, 100.0, 20.0),
        );
        node.label = Some("Saved".to_owned());
        node.clickable = true;
        node.live = live;
        assert_eq!(
            to_accesskit_node(&node).live(),
            expected,
            "unset urgency must stay absent so AccessKit inherits the ancestor"
        );
    }
}

#[test]
fn maps_tree_roles_and_expanded_state() {
    assert_eq!(convert_role(AccessibilityRole::Tree), accesskit::Role::Tree);
    assert_eq!(
        convert_role(AccessibilityRole::TreeItem),
        accesskit::Role::TreeItem
    );

    let mut item = A11yNode::new(
        ElementId::from_raw(2),
        AccessibilityRole::TreeItem,
        Rect::new(0.0, 0.0, 100.0, 24.0),
    );
    item.label = Some("src".to_owned());
    item.focusable = true;
    item.clickable = true;
    item.selected = true;
    item.expanded = Some(true);
    let node = to_accesskit_node(&item);
    assert_eq!(node.role(), accesskit::Role::TreeItem);
    assert_eq!(node.label(), Some("src"));
    assert_eq!(node.is_expanded(), Some(true));
    assert_eq!(node.is_selected(), Some(true));
    assert!(node.supports_action(Action::Click));
    assert!(node.supports_action(Action::Focus));
}

#[test]
fn converts_scroll_to_logical_units() {
    assert_eq!(
        convert_scroll(MouseScrollDelta::LineDelta(1.0, -2.0), 1.5),
        ScrollDelta::Lines { x: 1.0, y: -2.0 }
    );
    assert_eq!(
        convert_scroll(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(300.0, -150.0)),
            1.5
        ),
        ScrollDelta::Pixels {
            x: 200.0,
            y: -100.0
        }
    );
}

#[test]
fn a_platform_disabled_ime_is_recorded_as_off() {
    // The platform can disable IME without the window asking, so the event
    // is the authority on whether IME is on. Recording the disable lets the
    // window ask for IME again when the view still wants it.
    assert!(!ime_allowed_after(&ImeEvent::Disabled, true));
    assert!(!ime_allowed_after(&ImeEvent::Disabled, false));
    assert!(ime_allowed_after(&ImeEvent::Enabled, true));
    assert!(
        ime_allowed_after(&ImeEvent::Commit("a".to_owned()), true),
        "committed text does not change whether IME is on"
    );
}

#[test]
fn maps_semantic_tree_to_accesskit_update() {
    let button_id = ElementId::from_raw(1);
    let mut button = a11y_node(
        1,
        AccessibilityRole::Button,
        Rect::new(0.0, 0.0, 120.0, 24.0),
    );
    button.label = Some("Open".to_owned());
    button.description = Some("Open the selected file".to_owned());
    button.focusable = true;
    button.clickable = true;
    button.focused = true;
    let mut root = a11y_node(
        0,
        AccessibilityRole::Window,
        Rect::new(0.0, 0.0, 120.0, 40.0),
    );
    root.label = Some("App".to_owned());
    root.children = vec![button];
    let tree = A11yTree {
        root,
        focus: button_id,
    };
    let update = to_tree_update(&A11yTreeUpdate::full(&tree));

    assert_eq!(update.nodes.len(), 2);
    assert_eq!(
        update.tree.as_ref().unwrap().root,
        accesskit::NodeId::from(0)
    );
    assert_eq!(update.focus, accesskit::NodeId::from(button_id.get()));

    let root = update
        .nodes
        .iter()
        .find(|(id, _)| *id == accesskit::NodeId::from(0))
        .map(|(_, node)| node)
        .expect("root node");
    assert_eq!(root.role(), accesskit::Role::Window);
    assert_eq!(root.label(), Some("App"));

    let button = update
        .nodes
        .iter()
        .find(|(id, _)| *id == accesskit::NodeId::from(button_id.get()))
        .map(|(_, node)| node)
        .expect("button node");
    assert_eq!(button.role(), accesskit::Role::Button);
    assert_eq!(button.label(), Some("Open"));
    assert_eq!(button.description(), Some("Open the selected file"));
    assert!(button.supports_action(Action::Click));
    assert!(button.supports_action(Action::Focus));
    let bounds = button.bounds().expect("bounds");
    assert_eq!(bounds.x0, 0.0);
    assert_eq!(bounds.y0, 0.0);
    assert_eq!(bounds.x1, 120.0);
    assert_eq!(bounds.y1, 24.0);
}

#[test]
fn checkbox_role_exposes_toggled_state_and_click() {
    let mut checkbox = a11y_node(
        1,
        AccessibilityRole::CheckBox,
        Rect::new(0.0, 0.0, 120.0, 24.0),
    );
    checkbox.label = Some("Dim background".to_owned());
    checkbox.checked = Some(true);
    checkbox.focusable = true;
    checkbox.clickable = true;
    let mut root = a11y_node(
        0,
        AccessibilityRole::Group,
        Rect::new(0.0, 0.0, 120.0, 40.0),
    );
    root.children = vec![checkbox];
    let tree = A11yTree {
        root,
        focus: ElementId::from_raw(0),
    };
    let node = tree
        .find(ElementId::from_raw(1))
        .expect("checkbox is present");
    let node = to_accesskit_node(node);
    assert_eq!(node.role(), accesskit::Role::CheckBox);
    assert_eq!(node.toggled(), Some(accesskit::Toggled::True));
    assert!(node.supports_action(Action::Click));
    assert!(node.supports_action(Action::Focus));
}

#[test]
fn spin_button_role_exposes_value_and_step_actions() {
    let mut spin = a11y_node(
        1,
        AccessibilityRole::SpinButton,
        Rect::new(0.0, 0.0, 120.0, 28.0),
    );
    spin.label = Some("Zoom".to_owned());
    spin.value = Some("125".to_owned());
    spin.focusable = true;
    let mut root = a11y_node(
        0,
        AccessibilityRole::Group,
        Rect::new(0.0, 0.0, 120.0, 28.0),
    );
    root.children = vec![spin];
    let tree = A11yTree {
        root,
        focus: ElementId::from_raw(0),
    };
    let node = tree
        .find(ElementId::from_raw(1))
        .expect("spin button is present");
    let node = to_accesskit_node(node);
    assert_eq!(node.role(), accesskit::Role::SpinButton);
    assert_eq!(node.label(), Some("Zoom"));
    assert_eq!(node.value(), Some("125"));
    assert!(node.supports_action(Action::Increment));
    assert!(node.supports_action(Action::Decrement));
    assert!(node.supports_action(Action::Focus));
}

#[test]
fn dialog_modal_flag_is_opt_in() {
    let mut popover = a11y_node(
        1,
        AccessibilityRole::Dialog,
        Rect::new(0.0, 0.0, 120.0, 40.0),
    );
    popover.label = Some("Popover".to_owned());
    let mut quick = a11y_node(
        2,
        AccessibilityRole::Dialog,
        Rect::new(0.0, 40.0, 120.0, 40.0),
    );
    quick.label = Some("Quick actions".to_owned());
    quick.modal = true;
    let mut root = a11y_node(
        0,
        AccessibilityRole::Group,
        Rect::new(0.0, 0.0, 120.0, 80.0),
    );
    root.children = vec![popover, quick];
    let tree = A11yTree {
        root,
        focus: ElementId::from_raw(0),
    };
    let non_modal = to_accesskit_node(
        tree.find(ElementId::from_raw(1))
            .expect("non-modal dialog is present"),
    );
    assert_eq!(non_modal.role(), accesskit::Role::Dialog);
    assert!(!non_modal.is_modal());

    let modal = to_accesskit_node(
        tree.find(ElementId::from_raw(2))
            .expect("modal dialog is present"),
    );
    assert_eq!(modal.role(), accesskit::Role::Dialog);
    assert!(modal.is_modal());
}

#[test]
fn accessibility_translates_expand_collapse_and_numeric_value_actions() {
    use accesskit::{Action, ActionData, ActionRequest, NodeId, TreeId};

    let mut folder = a11y_node(
        1,
        AccessibilityRole::TreeItem,
        Rect::new(0.0, 0.0, 120.0, 24.0),
    );
    folder.label = Some("Folder".to_owned());
    folder.expanded = Some(false);
    let mut vol = a11y_node(
        2,
        AccessibilityRole::Slider,
        Rect::new(0.0, 24.0, 120.0, 24.0),
    );
    vol.label = Some("Volume".to_owned());
    vol.value = Some("50".to_owned());
    vol.value_range = Some(A11yValueRange::new(0.0, 100.0));
    let mut root = a11y_node(
        0,
        AccessibilityRole::Group,
        Rect::new(0.0, 0.0, 120.0, 48.0),
    );
    root.children = vec![folder, vol];
    let tree = A11yTree {
        root,
        focus: ElementId::from_raw(0),
    };
    let item = to_accesskit_node(tree.find(ElementId::from_raw(1)).expect("item"));
    assert!(item.supports_action(Action::Expand));
    assert!(item.supports_action(Action::Collapse));

    let slider = to_accesskit_node(tree.find(ElementId::from_raw(2)).expect("slider"));
    assert!(slider.supports_action(Action::SetValue));

    let expand = convert_accessibility_action(&ActionRequest {
        action: Action::Expand,
        target_tree: TreeId::ROOT,
        target_node: NodeId::from(1u64),
        data: None,
    })
    .expect("expand action");
    assert_eq!(expand.kind, A11yActionKind::Expand);

    let collapse = convert_accessibility_action(&ActionRequest {
        action: Action::Collapse,
        target_tree: TreeId::ROOT,
        target_node: NodeId::from(1u64),
        data: None,
    })
    .expect("collapse action");
    assert_eq!(collapse.kind, A11yActionKind::Collapse);

    let text = convert_accessibility_action(&ActionRequest {
        action: Action::SetValue,
        target_tree: TreeId::ROOT,
        target_node: NodeId::from(3u64),
        data: Some(ActionData::Value("hello".into())),
    })
    .expect("text replacement");
    assert_eq!(text.kind, A11yActionKind::SetValue("hello".into()));
    let set_num = convert_accessibility_action(&ActionRequest {
        action: Action::SetValue,
        target_tree: TreeId::ROOT,
        target_node: NodeId::from(2u64),
        data: Some(ActionData::NumericValue(75.0)),
    })
    .expect("numeric set value");
    assert_eq!(
        set_num.kind,
        A11yActionKind::SetNumericValue { value: 75.0 }
    );
}

#[test]
fn window_options_configure_desktop_window_attributes() {
    let opts = WindowOptions::new("Overlay")
        .with_size(640, 480)
        .with_position(100, 80)
        .with_min_size(200, 150)
        .with_max_size(1920, 1080)
        .with_resizable(false)
        .with_transparent(true)
        .with_always_on_top(true);
    assert_eq!(opts.position, Some(meneau_core::DesktopPoint(100, 80)));
    assert_eq!(opts.min_size, Some((200, 150)));
    assert_eq!(opts.max_size, Some((1920, 1080)));
    assert!(!opts.resizable);
    assert!(opts.transparent);
    assert!(opts.always_on_top);
}

#[test]
fn label_role_exposes_its_text_as_value() {
    let mut status = a11y_node(
        1,
        AccessibilityRole::Label,
        Rect::new(0.0, 0.0, 120.0, 20.0),
    );
    status.label = Some("Status bar".to_owned());
    let mut root = a11y_node(
        0,
        AccessibilityRole::Group,
        Rect::new(0.0, 0.0, 120.0, 40.0),
    );
    root.children = vec![status];
    let tree = A11yTree {
        root,
        focus: ElementId::from_raw(0),
    };
    let node = tree
        .find(ElementId::from_raw(1))
        .expect("status label is present");
    let node = to_accesskit_node(node);
    assert_eq!(node.label(), Some("Status bar"));
    assert_eq!(node.value(), Some("Status bar"));
}

#[test]
fn scroll_metadata_exposes_ranges_and_actions() {
    let scroll = A11yScroll::new(10.0, 0.0, 100.0, 40.0, 0.0, 500.0);
    let mut editor = a11y_node(
        1,
        AccessibilityRole::ScrollView,
        Rect::new(0.0, 0.0, 120.0, 40.0),
    );
    editor.label = Some("Editor".to_owned());
    editor.scroll = Some(scroll);
    let mut root = a11y_node(
        0,
        AccessibilityRole::Group,
        Rect::new(0.0, 0.0, 120.0, 40.0),
    );
    root.children = vec![editor];
    let tree = A11yTree {
        root,
        focus: ElementId::from_raw(0),
    };
    let node = tree
        .find(ElementId::from_raw(1))
        .expect("scroll view is present");
    let node = to_accesskit_node(node);
    assert_eq!(node.scroll_x(), Some(10.0));
    assert_eq!(node.scroll_x_min(), Some(0.0));
    assert_eq!(node.scroll_x_max(), Some(100.0));
    assert_eq!(node.scroll_y(), Some(40.0));
    assert_eq!(node.scroll_y_max(), Some(500.0));
    assert!(node.supports_action(Action::ScrollLeft));
    assert!(node.supports_action(Action::ScrollRight));
    assert!(node.supports_action(Action::ScrollUp));
    assert!(node.supports_action(Action::ScrollDown));
    assert!(node.supports_action(Action::SetScrollOffset));
}

#[test]
fn a_scroll_node_without_overflow_has_no_scroll_actions() {
    let mut short = a11y_node(
        1,
        AccessibilityRole::ScrollView,
        Rect::new(0.0, 0.0, 120.0, 40.0),
    );
    short.label = Some("Short".to_owned());
    short.scroll = Some(A11yScroll::default());
    let mut root = a11y_node(
        0,
        AccessibilityRole::Group,
        Rect::new(0.0, 0.0, 120.0, 40.0),
    );
    root.children = vec![short];
    let tree = A11yTree {
        root,
        focus: ElementId::from_raw(0),
    };
    let node = tree
        .find(ElementId::from_raw(1))
        .expect("scroll view is present");
    let node = to_accesskit_node(node);
    assert_eq!(node.scroll_x(), Some(0.0));
    assert_eq!(node.scroll_y(), Some(0.0));
    assert!(!node.supports_action(Action::ScrollLeft));
    assert!(!node.supports_action(Action::ScrollDown));
    assert!(!node.supports_action(Action::SetScrollOffset));
}

#[test]
fn accesskit_step_requests_convert_to_core_actions() {
    let increment = convert_accessibility_action(&accesskit::ActionRequest {
        action: Action::Increment,
        target_tree: TreeId::ROOT,
        target_node: accesskit::NodeId(5),
        data: None,
    });
    assert_eq!(
        increment,
        Some(A11yAction {
            target: ElementId::from_raw(5),
            kind: A11yActionKind::Increment,
        })
    );

    let decrement = convert_accessibility_action(&accesskit::ActionRequest {
        action: Action::Decrement,
        target_tree: TreeId::ROOT,
        target_node: accesskit::NodeId(5),
        data: None,
    });
    assert_eq!(
        decrement,
        Some(A11yAction {
            target: ElementId::from_raw(5),
            kind: A11yActionKind::Decrement,
        })
    );
}

#[test]
fn accesskit_scroll_requests_convert_to_core_actions() {
    let down = convert_accessibility_action(&accesskit::ActionRequest {
        action: Action::ScrollDown,
        target_tree: TreeId::ROOT,
        target_node: accesskit::NodeId(3),
        data: Some(accesskit::ActionData::ScrollUnit(
            accesskit::ScrollUnit::Page,
        )),
    });
    assert_eq!(
        down,
        Some(A11yAction {
            target: ElementId::from_raw(3),
            kind: A11yActionKind::Scroll {
                direction: ScrollDirection::Down,
                unit: ScrollUnit::Page,
            },
        })
    );

    let offset = convert_accessibility_action(&accesskit::ActionRequest {
        action: Action::SetScrollOffset,
        target_tree: TreeId::ROOT,
        target_node: accesskit::NodeId(4),
        data: Some(accesskit::ActionData::SetScrollOffset(accesskit::Point {
            x: 12.0,
            y: 34.0,
        })),
    });
    assert_eq!(
        offset,
        Some(A11yAction {
            target: ElementId::from_raw(4),
            kind: A11yActionKind::SetScrollOffset {
                position: Point::new(12.0, 34.0),
            },
        })
    );

    assert_eq!(
        convert_accessibility_action(&accesskit::ActionRequest {
            action: Action::SetScrollOffset,
            target_tree: TreeId::ROOT,
            target_node: accesskit::NodeId(4),
            data: None,
        }),
        None
    );
}

fn fill_scene(rect: Rect, color: Color) -> Scene {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect,
        color,
        radius: [0.0, 0.0],
    });
    scene
}

fn stroke_scene(rect: Rect, color: Color, width: f32) -> Scene {
    let mut scene = Scene::new();
    scene.push(SceneCommand::StrokeRect {
        rect,
        color,
        radius: [4.0, 4.0],
        width,
    });
    scene
}

fn scene_text(bounds: Rect, text: &str, color: Color) -> SceneTextRun {
    let mut run = SceneTextRun::new(bounds, text, color);
    run.font_size = 14.0;
    run.line_height = 12.0;
    run
}

#[test]
fn identical_scenes_have_no_automatic_damage() {
    let scene = fill_scene(Rect::new(10.0, 20.0, 30.0, 40.0), Color::BLACK);
    assert_eq!(diff_scene(&scene, &scene), Damage::None);
}

#[test]
fn moved_fill_damages_old_and_new_bounds() {
    let old = fill_scene(Rect::new(10.0, 20.0, 30.0, 40.0), Color::BLACK);
    let new = fill_scene(Rect::new(50.0, 20.0, 30.0, 40.0), Color::BLACK);
    assert_eq!(
        diff_scene(&old, &new),
        Damage::rects([
            Rect::new(10.0, 20.0, 30.0, 40.0),
            Rect::new(50.0, 20.0, 30.0, 40.0),
        ])
    );
}

#[test]
fn color_only_change_damages_the_same_bounds_once() {
    let old = fill_scene(Rect::new(10.0, 20.0, 30.0, 40.0), Color::BLACK);
    let new = fill_scene(Rect::new(10.0, 20.0, 30.0, 40.0), Color::WHITE);
    assert_eq!(
        diff_scene(&old, &new),
        Damage::rect(Rect::new(10.0, 20.0, 30.0, 40.0))
    );
}

#[test]
fn stroke_changes_damage_the_stroked_bounds() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let old = stroke_scene(rect, Color::BLACK, 1.0);
    let new = stroke_scene(rect, Color::WHITE, 2.0);
    assert_eq!(diff_scene(&old, &new), Damage::rect(rect));
}

fn gradient_scene(rect: Rect, target: Color) -> Scene {
    let mut scene = Scene::new();
    scene.push_gradient(
        rect,
        [4.0, 4.0],
        LinearGradient::new(Point::new(0.0, 0.0), Point::new(1.0, 0.0))
            .with_stop(0.0, Color::BLACK)
            .with_stop(1.0, target),
    );
    scene
}

#[test]
fn gradient_edits_damage_the_painted_box() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let old = gradient_scene(rect, Color::WHITE);
    let new = gradient_scene(rect, Color::rgb(255, 0, 0));
    assert_eq!(diff_scene(&old, &new), Damage::rect(rect));
}

#[test]
fn changed_gradient_definition_damages_even_with_equal_commands() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let old = gradient_scene(rect, Color::WHITE);
    let new = gradient_scene(rect, Color::rgb(0, 0, 255));
    assert_eq!(old.commands().len(), new.commands().len());
    assert!(
        old.commands()
            .iter()
            .zip(new.commands())
            .all(|(old, new)| old.same_slot(new)),
        "the commands still name the same asset slot"
    );
    assert_ne!(old.gradients(), new.gradients());
    assert_eq!(diff_scene(&old, &new), Damage::rect(rect));
}

#[test]
fn scenes_that_differ_only_in_a_stored_gradient_are_not_equal() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let old = gradient_scene(rect, Color::WHITE);
    let new = gradient_scene(rect, Color::rgb(0, 0, 255));
    assert_ne!(
        old, new,
        "the scenes draw different gradients, so they are not the same scene"
    );
    assert!(!old.draws_same(&new));
    assert!(
        old.commands()
            .iter()
            .zip(new.commands())
            .all(|(old, new)| old.same_slot(new)),
        "the commands still name the same asset slot"
    );
    assert_eq!(diff_scene(&old, &new), Damage::rect(rect));
}

#[test]
fn identical_gradient_frames_do_not_damage() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let old = gradient_scene(rect, Color::WHITE);
    let new = gradient_scene(rect, Color::WHITE);
    assert_eq!(old, new);
    assert_eq!(diff_scene(&old, &new), Damage::None);
}

#[test]
fn moved_gradient_damages_old_and_new_bounds() {
    let old_rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let new_rect = Rect::new(50.0, 20.0, 30.0, 40.0);
    let old = gradient_scene(old_rect, Color::WHITE);
    let new = gradient_scene(new_rect, Color::WHITE);
    assert_eq!(diff_scene(&old, &new), Damage::rects([old_rect, new_rect]));
}

fn opacity_scene(alpha: f32, inner: Color) -> Scene {
    let mut scene = Scene::new();
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 40.0, 40.0),
        color: Color::WHITE,
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::PushOpacity { alpha });
    scene.push(SceneCommand::FillRect {
        rect: Rect::new(4.0, 4.0, 12.0, 12.0),
        color: inner,
        radius: [0.0, 0.0],
    });
    scene.push(SceneCommand::PopOpacity);
    scene
}

#[test]
fn a_changed_group_alpha_damages_only_the_group_contents() {
    let old = opacity_scene(0.5, Color::BLACK);
    let new = opacity_scene(0.75, Color::BLACK);
    assert_eq!(
        diff_scene(&old, &new),
        Damage::rect(Rect::new(4.0, 4.0, 12.0, 12.0))
    );
}

#[test]
fn a_changed_fill_inside_a_group_damages_only_that_fill() {
    let old = opacity_scene(0.5, Color::BLACK);
    let new = opacity_scene(0.5, Color::rgb(255, 0, 0));
    let damage = diff_scene(&old, &new);
    assert_eq!(damage, Damage::rect(Rect::new(4.0, 4.0, 12.0, 12.0)));
}

#[test]
fn a_removed_group_damages_its_old_contents() {
    let old = opacity_scene(0.5, Color::BLACK);
    let mut new = Scene::new();
    new.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 40.0, 40.0),
        color: Color::WHITE,
        radius: [0.0, 0.0],
    });
    let damage = diff_scene(&old, &new);
    assert_eq!(damage, Damage::rect(Rect::new(4.0, 4.0, 12.0, 12.0)));
}

fn image_scene(rect: Rect, color: [u8; 4]) -> Scene {
    use meneau_core::ImageFit;

    let mut scene = Scene::new();
    scene.push_image(
        rect,
        [4.0, 4.0],
        meneau_core::ImageData::from_rgba8(1, 1, color).expect("image"),
        ImageFit::Fill,
    );
    scene
}

#[test]
fn image_edits_damage_the_painted_box() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let old = image_scene(rect, [255, 0, 0, 255]);
    let new = image_scene(rect, [0, 0, 255, 255]);
    assert_eq!(diff_scene(&old, &new), Damage::rect(rect));
}

#[test]
fn changed_image_definition_damages_even_with_equal_commands() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let old = image_scene(rect, [255, 0, 0, 255]);
    let new = image_scene(rect, [0, 0, 255, 255]);
    assert_eq!(old.commands().len(), new.commands().len());
    assert!(
        old.commands()
            .iter()
            .zip(new.commands())
            .all(|(old, new)| old.same_slot(new)),
        "the commands still name the same asset slot"
    );
    assert_ne!(old.images(), new.images());
    assert_eq!(diff_scene(&old, &new), Damage::rect(rect));
}

#[test]
fn scenes_that_differ_only_in_a_stored_image_are_not_equal() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let old = image_scene(rect, [255, 0, 0, 255]);
    let new = image_scene(rect, [0, 0, 255, 255]);
    assert_ne!(
        old, new,
        "the scenes draw different images, so they are not the same scene"
    );
    assert!(!old.draws_same(&new));
    assert!(
        old.commands()
            .iter()
            .zip(new.commands())
            .all(|(old, new)| old.same_slot(new)),
        "the commands still name the same asset slot"
    );
    assert_eq!(diff_scene(&old, &new), Damage::rect(rect));
}

#[test]
fn identical_image_frames_do_not_damage() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let old = image_scene(rect, [255, 0, 0, 255]);
    let new = image_scene(rect, [255, 0, 0, 255]);
    assert_eq!(old, new);
    assert_eq!(diff_scene(&old, &new), Damage::None);
}

#[test]
fn moved_image_damages_old_and_new_bounds() {
    let old_rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let new_rect = Rect::new(50.0, 20.0, 30.0, 40.0);
    let old = image_scene(old_rect, [255, 0, 0, 255]);
    let new = image_scene(new_rect, [255, 0, 0, 255]);
    assert_eq!(diff_scene(&old, &new), Damage::rects([old_rect, new_rect]));
}

#[test]
fn shadow_changes_damage_the_offset_blurred_bounds() {
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    let command = |blur| SceneCommand::ShadowRect {
        rect,
        color: Color::WHITE,
        radius: [4.0, 4.0],
        offset: Point::new(5.0, -5.0),
        blur,
        spread: 2.0,
    };
    let mut old = Scene::new();
    old.push(command(4.0));
    let mut new = Scene::new();
    new.push(command(8.0));
    assert_eq!(
        diff_scene(&old, &new),
        Damage::rects([
            Rect::new(9.0, 9.0, 42.0, 52.0),
            Rect::new(5.0, 5.0, 50.0, 60.0),
        ])
    );
}

#[test]
fn clip_changes_damage_old_and_new_clip_bounds() {
    let mut old = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    old.push_clip(Rect::new(0.0, 0.0, 5.0, 5.0));
    old.pop_clip();
    let mut new = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    new.push_clip(Rect::new(0.0, 0.0, 6.0, 5.0));
    new.pop_clip();
    assert_eq!(
        diff_scene(&old, &new),
        Damage::rects([Rect::new(0.0, 0.0, 5.0, 5.0), Rect::new(0.0, 0.0, 6.0, 5.0),])
    );
}

#[test]
fn appended_fill_produces_partial_damage() {
    let old = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    let mut new = old.clone();
    new.push(SceneCommand::FillRect {
        rect: Rect::new(20.0, 0.0, 5.0, 5.0),
        color: Color::WHITE,
        radius: [0.0, 0.0],
    });
    assert_eq!(
        diff_scene(&old, &new),
        Damage::rect(Rect::new(20.0, 0.0, 5.0, 5.0))
    );
}

fn multi_fill_scene(rects: &[Rect]) -> Scene {
    let mut scene = Scene::new();
    for rect in rects {
        scene.push(SceneCommand::FillRect {
            rect: *rect,
            color: Color::BLACK,
            radius: [0.0, 0.0],
        });
    }
    scene
}

#[test]
fn inserted_fill_in_the_middle_damages_only_the_new_bounds() {
    let a = Rect::new(0.0, 0.0, 10.0, 10.0);
    let b = Rect::new(20.0, 0.0, 10.0, 10.0);
    let c = Rect::new(40.0, 0.0, 10.0, 10.0);
    let old = multi_fill_scene(&[a, c]);
    let new = multi_fill_scene(&[a, b, c]);
    assert_eq!(diff_scene(&old, &new), Damage::rect(b));
}

#[test]
fn removed_fill_in_the_middle_damages_only_the_old_bounds() {
    let a = Rect::new(0.0, 0.0, 10.0, 10.0);
    let b = Rect::new(20.0, 0.0, 10.0, 10.0);
    let c = Rect::new(40.0, 0.0, 10.0, 10.0);
    let old = multi_fill_scene(&[a, b, c]);
    let new = multi_fill_scene(&[a, c]);
    assert_eq!(diff_scene(&old, &new), Damage::rect(b));
}

#[test]
fn reordered_fills_damage_every_moved_bounds() {
    let a = Rect::new(0.0, 0.0, 10.0, 10.0);
    let b = Rect::new(20.0, 0.0, 10.0, 10.0);
    let old = multi_fill_scene(&[a, b]);
    let new = multi_fill_scene(&[b, a]);
    assert_eq!(diff_scene(&old, &new), Damage::rects([a, b]));
}

#[test]
fn clip_structure_changes_still_force_a_full_repaint() {
    let mut old = Scene::new();
    old.push(SceneCommand::PushClip {
        rect: Rect::new(0.0, 0.0, 5.0, 5.0),
    });
    old.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        color: Color::BLACK,
        radius: [0.0, 0.0],
    });
    old.push(SceneCommand::PopClip);

    let mut new = Scene::new();
    new.push(SceneCommand::PushClip {
        rect: Rect::new(0.0, 0.0, 6.0, 5.0),
    });
    new.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        color: Color::WHITE,
        radius: [0.0, 0.0],
    });
    new.push(SceneCommand::PopClip);

    assert_eq!(diff_scene(&old, &new), Damage::Full);
}

#[test]
fn inserted_clip_commands_still_force_a_full_repaint() {
    let old = multi_fill_scene(&[Rect::new(0.0, 0.0, 10.0, 10.0)]);
    let mut new = Scene::new();
    new.push(SceneCommand::PushClip {
        rect: Rect::new(0.0, 0.0, 5.0, 5.0),
    });
    new.push(SceneCommand::FillRect {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        color: Color::BLACK,
        radius: [0.0, 0.0],
    });
    new.push(SceneCommand::PopClip);
    assert_eq!(diff_scene(&old, &new), Damage::Full);
}

#[test]
fn automatic_damage_requires_a_previous_frame() {
    let scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    let frame = Frame::layered(vec![RenderLayer::new(&scene)]);
    assert_eq!(DamageTracker::default().diff(&frame), Damage::Full);
}

#[test]
fn unchanged_text_keeps_scene_damage_partial() {
    let run = scene_text(Rect::new(0.0, 0.0, 20.0, 12.0), "a", Color::WHITE);
    let mut old_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    old_scene.push_text(run.clone());
    let mut new_scene = fill_scene(Rect::new(20.0, 0.0, 10.0, 10.0), Color::BLACK);
    new_scene.push_text(run);
    let old_frame = Frame::layered(vec![RenderLayer::new(&old_scene)]);
    let new_frame = Frame::layered(vec![RenderLayer::new(&new_scene)]);

    let mut tracker = DamageTracker::default();
    tracker.update(&old_frame);
    assert_eq!(
        tracker.diff(&new_frame),
        Damage::rects([
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Rect::new(20.0, 0.0, 10.0, 10.0),
        ])
    );
}

#[test]
fn text_change_damages_old_and_new_line_bounds() {
    let mut old_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    old_scene.push_text(scene_text(
        Rect::new(0.0, 0.0, 20.0, 12.0),
        "a",
        Color::WHITE,
    ));
    let mut new_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    new_scene.push_text(scene_text(
        Rect::new(0.0, 0.0, 21.0, 12.0),
        "a",
        Color::WHITE,
    ));
    let old_frame = Frame::layered(vec![RenderLayer::new(&old_scene)]);
    let new_frame = Frame::layered(vec![RenderLayer::new(&new_scene)]);

    let mut tracker = DamageTracker::default();
    tracker.update(&old_frame);
    assert_eq!(
        tracker.diff(&new_frame),
        Damage::rects([
            Rect::new(-14.0, -14.0, 48.0, 40.0),
            Rect::new(-14.0, -14.0, 49.0, 40.0),
        ])
    );
}

#[test]
fn text_rotation_change_damages_old_and_rotated_bounds() {
    let mut old_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    let mut old_run = scene_text(Rect::new(0.0, 0.0, 20.0, 12.0), "a", Color::WHITE);
    old_run.pivot = Some(Point::ZERO);
    old_scene.push_text(old_run.clone());
    let mut new_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    let mut new_run = old_run;
    new_run.rotation = QuarterTurn::Clockwise90;
    new_scene.push_text(new_run);
    let old_frame = Frame::layered(vec![RenderLayer::new(&old_scene)]);
    let new_frame = Frame::layered(vec![RenderLayer::new(&new_scene)]);

    let mut tracker = DamageTracker::default();
    tracker.update(&old_frame);
    assert_eq!(
        tracker.diff(&new_frame),
        Damage::rects([
            Rect::new(-14.0, -14.0, 48.0, 40.0),
            Rect::new(-26.0, -14.0, 40.0, 48.0),
        ])
    );
}

#[test]
fn text_origin_change_damages_old_and_new_line_bounds() {
    let mut old_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    old_scene.push_text(scene_text(
        Rect::new(0.0, 0.0, 20.0, 12.0),
        "a",
        Color::WHITE,
    ));
    let mut new_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    new_scene.push_text(scene_text(
        Rect::new(1.0, 0.0, 20.0, 12.0),
        "a",
        Color::WHITE,
    ));
    let old_frame = Frame::layered(vec![RenderLayer::new(&old_scene)]);
    let new_frame = Frame::layered(vec![RenderLayer::new(&new_scene)]);

    let mut tracker = DamageTracker::default();
    tracker.update(&old_frame);
    assert_eq!(
        tracker.diff(&new_frame),
        Damage::rects([
            Rect::new(-14.0, -14.0, 48.0, 40.0),
            Rect::new(-13.0, -14.0, 48.0, 40.0),
        ])
    );
}

#[test]
fn text_color_change_damages_the_same_bounds_once() {
    let mut old_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    old_scene.push_text(scene_text(
        Rect::new(0.0, 0.0, 20.0, 12.0),
        "a",
        Color::WHITE,
    ));
    let mut new_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    new_scene.push_text(scene_text(
        Rect::new(0.0, 0.0, 20.0, 12.0),
        "a",
        Color::BLACK,
    ));
    let old_frame = Frame::layered(vec![RenderLayer::new(&old_scene)]);
    let new_frame = Frame::layered(vec![RenderLayer::new(&new_scene)]);

    let mut tracker = DamageTracker::default();
    tracker.update(&old_frame);
    assert_eq!(
        tracker.diff(&new_frame),
        Damage::rect(Rect::new(-14.0, -14.0, 48.0, 40.0))
    );
}

#[test]
fn text_clip_change_damages_the_clipped_bounds() {
    let run = scene_text(Rect::new(0.0, 0.0, 20.0, 12.0), "a", Color::WHITE);
    let mut old_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    old_scene.push_clip(Rect::new(0.0, 0.0, 5.0, 5.0));
    old_scene.push_text(run.clone());
    old_scene.pop_clip();
    let mut new_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    new_scene.push_clip(Rect::new(0.0, 0.0, 6.0, 5.0));
    new_scene.push_text(run);
    new_scene.pop_clip();
    let old_frame = Frame::layered(vec![RenderLayer::new(&old_scene)]);
    let new_frame = Frame::layered(vec![RenderLayer::new(&new_scene)]);

    let mut tracker = DamageTracker::default();
    tracker.update(&old_frame);
    assert_eq!(
        tracker.diff(&new_frame),
        Damage::rects([Rect::new(0.0, 0.0, 5.0, 5.0), Rect::new(0.0, 0.0, 6.0, 5.0),])
    );
}

#[test]
fn removed_text_run_damages_its_bounds() {
    let mut old_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    old_scene.push_text(scene_text(
        Rect::new(0.0, 0.0, 20.0, 12.0),
        "a",
        Color::WHITE,
    ));
    let new_scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    let old_frame = Frame::layered(vec![RenderLayer::new(&old_scene)]);
    let new_frame = Frame::layered(vec![RenderLayer::new(&new_scene)]);

    let mut tracker = DamageTracker::default();
    tracker.update(&old_frame);
    assert_eq!(
        tracker.diff(&new_frame),
        Damage::rect(Rect::new(-14.0, -14.0, 48.0, 40.0))
    );
}

#[test]
fn layer_count_change_forces_full_damage() {
    let scene = fill_scene(Rect::new(0.0, 0.0, 10.0, 10.0), Color::BLACK);
    let old_frame = Frame::layered(vec![RenderLayer::new(&scene)]);
    let new_frame = Frame::layered(vec![RenderLayer::new(&scene), RenderLayer::new(&scene)]);

    let mut tracker = DamageTracker::default();
    tracker.update(&old_frame);
    assert_eq!(tracker.diff(&new_frame), Damage::Full);
}

#[test]
fn text_damage_matches_a_full_repaint() {
    use meneau_render::Renderer;

    let mut gpu = Renderer::new(240, 80)
        .unwrap_or_else(|error| panic!("no GPU adapter is available for this test: {error}"));
    let mut fonts = CosmicTextEngine::new();

    let make_scene = |text: &str| {
        let mut scene = Scene::new();
        scene.push(SceneCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 240.0, 80.0),
            color: Color::rgb(20, 24, 32),
            radius: [0.0, 0.0],
        });
        let mut run = SceneTextRun::new(Rect::new(16.0, 24.0, 100.0, 20.0), text, Color::WHITE);
        run.font_size = 14.0;
        run.line_height = 20.0;
        scene.push_text(run);
        scene
    };
    let old_scene = make_scene("Meneau");
    let new_scene = make_scene("M");

    let mut tracker = DamageTracker::default();
    let old_frame = Frame::layered(vec![RenderLayer::new(&old_scene)]);
    tracker.update(&old_frame);
    let new_frame = Frame::layered(vec![RenderLayer::new(&new_scene)]);
    let damage = tracker.diff(&new_frame);
    assert!(
        matches!(damage, Damage::Partial(_)),
        "text change must stay partial: {damage:?}"
    );

    let old_layers = [RenderLayer::new(&old_scene)];
    gpu.render_layers(&old_layers, &mut fonts).unwrap();
    let new_layers = [RenderLayer::new(&new_scene)];
    let (partial, _) = gpu
        .render_layers_damage(&new_layers, &damage, &mut fonts)
        .unwrap();
    let full = gpu.render_layers(&new_layers, &mut fonts).unwrap();

    assert_eq!(partial.width(), full.width());
    assert_eq!(partial.height(), full.height());
    for y in 0..full.height() {
        for x in 0..full.width() {
            assert_eq!(
                partial.pixel(x, y),
                full.pixel(x, y),
                "partial text damage differs from full repaint at ({x}, {y})"
            );
        }
    }
}

#[test]
fn g15_concurrent_posts_coalesce_and_rearm_while_draining() {
    use std::sync::atomic::AtomicUsize;
    let gate = UpdateWake::default();
    let queued = AtomicUsize::new(0);
    let events = AtomicUsize::new(0);
    let post = || {
        queued.fetch_add(1, Ordering::Release);
        if gate.arm() {
            events.fetch_add(1, Ordering::Relaxed);
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(post);
        }
    });
    assert_eq!(events.load(Ordering::Acquire), 1);
    gate.begin();
    assert_eq!(queued.swap(0, Ordering::AcqRel), 8);
    std::thread::scope(|scope| {
        scope.spawn(post);
    });
    assert_eq!(events.load(Ordering::Acquire), 2);
    assert!(
        !gate.arm(),
        "budget rearm coalesces with the concurrent producer"
    );
    gate.begin();
    assert_eq!(queued.load(Ordering::Acquire), 1);
    for (hidden, occluded, minimized, size) in [
        (true, false, Some(false), (1, 1)),
        (false, true, None, (1, 1)),
        (false, false, Some(true), (1, 1)),
        (false, false, None, (0, 1)),
        (false, false, None, (1, 0)),
    ] {
        assert!(!can_present(hidden, occluded, minimized, size));
    }
}

#[test]
fn g21_two_windows_share_one_generation_and_reject_late_losses() {
    use crate::{DeviceGeneration, RecoveryWindow};
    use std::cell::Cell;
    struct Slot {
        view_state: usize,
        ready: bool,
        device: Option<Arc<DeviceGeneration>>,
        attempts: Cell<usize>,
        fail: bool,
        events: Vec<bool>,
    }
    impl RecoveryWindow for Slot {
        type Device = Arc<DeviceGeneration>;
        type Resources = Arc<DeviceGeneration>;
        fn suspend(&mut self, _: DeviceLostReason, _: &str) {
            self.ready = false;
            self.device = None;
        }
        fn stage(
            &self,
            device: &mut Option<Self::Device>,
            generation: DeviceGeneration,
        ) -> Result<Self::Resources, WindowError> {
            assert!(!self.ready && self.device.is_none());
            self.attempts.set(self.attempts.get() + 1);
            if self.fail {
                return Err(WindowError::Device("injected".into()));
            }
            Ok(device.get_or_insert_with(|| Arc::new(generation)).clone())
        }
        fn finish(&mut self, _: DeviceGeneration, result: Result<Self::Resources, &str>) {
            self.events.push(result.is_ok());
            self.device = result.ok();
        }
    }
    let mut generation = DeviceGeneration(7);
    let old = generation;
    let mut device = Some(Arc::new(old));
    let mut slots = [41, 42].map(|view_state| Slot {
        view_state,
        ready: true,
        device: device.clone(),
        attempts: Cell::new(0),
        fail: false,
        events: vec![],
    });
    let loss =
        |g: &mut DeviceGeneration,
         device: &mut Option<Arc<DeviceGeneration>>,
         slots: &mut [Slot],
         lost| g.recover(device, slots, lost, DeviceLostReason::Unknown, "injected");
    loss(&mut generation, &mut device, &mut slots, old);
    assert_eq!(generation, DeviceGeneration(8));
    let scene = Scene::new();
    let frame = Frame::new(&scene).with_damage(Damage::None);
    for (i, slot) in slots.iter_mut().enumerate() {
        assert_eq!(slot.view_state, 41 + i);
        assert!(Arc::ptr_eq(
            slot.device.as_ref().unwrap(),
            device.as_ref().unwrap()
        ));
        assert!(
            frame
                .target_damage(slot.ready, &DamageTracker::default())
                .is_full()
        );
        slot.ready = true;
    }
    loss(&mut generation, &mut device, &mut slots, old);
    assert!(slots.iter().all(|s| s.attempts.get() == 1 && s.ready));
    slots[1].fail = true;
    let current = generation;
    loss(&mut generation, &mut device, &mut slots, current);
    assert!(device.is_none());
    assert!(slots.iter().all(|s| s.events == [true, false]
        && s.attempts.get() == 4
        && !s.ready
        && s.device.is_none()));
    let last = generation;
    loss(&mut generation, &mut device, &mut slots, last);
    assert_eq!(generation, last);
    for (index, slot) in slots.iter().enumerate() {
        assert_eq!(slot.view_state, 41 + index);
        assert_eq!(slot.events, [true, false]);
        assert_eq!(slot.attempts.get(), 4);
    }
}

#[test]
fn g13_native_pixel_scroll_and_lines_at_all_scales() {
    for os in [1., 1.25, 1.5, 2.] {
        for app in [0.8f32, 1., 1.5] {
            let convert = |delta| {
                WindowInput::from_platform(InputEvent::Scroll(convert_scroll(delta, os)))
                    .into_logical(os as f32, app)
            };
            let delta = convert(MouseScrollDelta::PixelDelta(PhysicalPosition::new(
                120., -60.,
            )));
            let InputEvent::Scroll(ScrollDelta::Pixels { x, y }) = delta else {
                panic!()
            };
            let effective = os as f32 * app;
            assert!((x * effective - 120.).abs() < 0.001 && (y * effective + 60.).abs() < 0.001);
            assert_eq!(
                convert(MouseScrollDelta::LineDelta(3., -2.)),
                InputEvent::Scroll(ScrollDelta::Lines { x: 3., y: -2. })
            );
        }
    }
}

#[test]
fn dialog_pick_alias_unifies_with_meneau_core_pick() {
    fn accepts_core_pick(
        p: meneau_core::Pick<std::path::PathBuf>,
    ) -> crate::dialog::Pick<std::path::PathBuf> {
        p
    }
    let sample: crate::dialog::Pick<std::path::PathBuf> = Ok(meneau_core::DialogOutcome::Cancelled);
    assert_eq!(accepts_core_pick(sample.clone()), sample);
}

#[test]
fn desktop_dialog_message_level_and_choices_map_cleanly() {
    use crate::dialog::{map_message_choices, map_message_level, map_message_result};
    use meneau_core::{DialogOutcome, MessageChoice, MessageChoices, MessageLevel};

    assert!(matches!(
        map_message_level(MessageLevel::Info),
        rfd::MessageLevel::Info
    ));
    assert!(matches!(
        map_message_level(MessageLevel::Warning),
        rfd::MessageLevel::Warning
    ));
    assert!(matches!(
        map_message_level(MessageLevel::Error),
        rfd::MessageLevel::Error
    ));

    assert!(matches!(
        map_message_choices(MessageChoices::Ok),
        rfd::MessageButtons::Ok
    ));
    assert!(matches!(
        map_message_choices(MessageChoices::OkCancel),
        rfd::MessageButtons::OkCancel
    ));
    assert!(matches!(
        map_message_choices(MessageChoices::YesNo),
        rfd::MessageButtons::YesNo
    ));
    assert!(matches!(
        map_message_choices(MessageChoices::YesNoCancel),
        rfd::MessageButtons::YesNoCancel
    ));

    assert_eq!(
        map_message_result(rfd::MessageDialogResult::Yes),
        DialogOutcome::Selected(MessageChoice::Yes)
    );
    assert_eq!(
        map_message_result(rfd::MessageDialogResult::No),
        DialogOutcome::Selected(MessageChoice::No)
    );
    assert_eq!(
        map_message_result(rfd::MessageDialogResult::Ok),
        DialogOutcome::Selected(MessageChoice::Ok)
    );
    assert_eq!(
        map_message_result(rfd::MessageDialogResult::Cancel),
        DialogOutcome::Cancelled
    );
}
