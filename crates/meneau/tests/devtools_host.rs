#![cfg(all(feature = "window", feature = "ui-testing"))]

use meneau::{PresentationOutcome, prelude::*, window::WindowView};
use std::{cell::Cell, rc::Rc};

struct Keys(FocusId, Rc<Cell<u32>>);
impl View for Keys {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div()
            .size_full()
            .bg(Color::WHITE)
            .track_focus(self.0)
            .on_key_down(ui.action_with(|this, _, _| this.1.set(this.1.get() + 1)))
            .into_node()
    }
}
fn fixture() -> (WindowHost, Rc<Cell<u32>>, CosmicTextEngine) {
    let mut app = AppContext::new();
    let presses = Rc::new(Cell::new(0));
    let mut window = WindowContext::new(Size::new(800., 500.), 1.);
    let id = FocusId::new();
    window.focus(id);
    let root = AnyView::from_view(app.new_entity(|_| Keys(id, presses.clone())));
    let mut host = WindowHost::new(app, window, root, false);
    // Exercise the native host's normal font initialization. Headless
    // TestSession uses a separate deterministic mask rasterizer.
    let mut fonts = CosmicTextEngine::new();
    host.prepare(&mut fonts).unwrap();
    host.presentation_outcome(PresentationOutcome::Presented {
        damage: Damage::Full,
    });
    (host, presses, fonts)
}
fn key(n: u8, modifiers: Modifiers, repeat: bool) -> InputEvent {
    InputEvent::Key {
        key: InputKey::Function(n),
        modifiers,
        state: KeyState::Pressed,
        repeat,
    }
}

#[cfg(not(feature = "devtools"))]
#[test]
fn default_build_passes_f12_to_business() {
    let (mut host, presses, mut fonts) = fixture();
    host.input_batch(InputBatchId(1), key(12, Modifiers::NONE, false), &mut fonts)
        .unwrap();
    assert_eq!(presses.get(), 1);
}

#[cfg(feature = "devtools")]
#[test]
fn modified_rebound_and_disabled_f12_reach_business() {
    let (mut host, presses, mut fonts) = fixture();
    for (i, mods) in [
        Modifiers {
            shift: true,
            ..Modifiers::NONE
        },
        Modifiers {
            control: true,
            ..Modifiers::NONE
        },
    ]
    .into_iter()
    .enumerate()
    {
        host.input_batch(InputBatchId(i as u64), key(12, mods, false), &mut fonts)
            .unwrap();
    }
    assert!(!host.inspector_visible());
    host.set_inspector_shortcut(Some(KeyChord::unmodified(InputKey::Function(8))));
    host.input(
        WindowInput::from_platform(key(12, Modifiers::NONE, false)),
        &mut fonts,
    )
    .unwrap();
    host.input(
        WindowInput::from_platform(key(8, Modifiers::NONE, false)),
        &mut fonts,
    )
    .unwrap();
    assert!(host.inspector_visible());
    host.set_inspector_shortcut(None);
    host.input_batch(InputBatchId(3), key(12, Modifiers::NONE, false), &mut fonts)
        .unwrap();
    assert_eq!(presses.get(), 4);
}

#[cfg(feature = "devtools")]
#[test]
fn f12_toggles_once_and_removal_covers_changed_pixels() {
    let (mut host, presses, mut fonts) = fixture();
    let mut cpu = meneau_render::CpuRenderer::new(800, 500).unwrap();
    cpu.render_layers(&host.frame().layers, &mut fonts).unwrap();
    let baseline = cpu.image();
    let original = host.frame().layers[0].scene.clone();
    for repeat in [false, true] {
        host.input_batch(
            InputBatchId(4),
            key(12, Modifiers::NONE, repeat),
            &mut fonts,
        )
        .unwrap();
    }
    assert!(host.inspector_visible());
    assert!(host.needs_redraw());
    host.prepare(&mut fonts).unwrap();
    assert_eq!(host.frame().layers.len(), 2);
    assert!(host.frame().layers[0].scene.draws_same(&original));
    assert!(host.last_frame_report().unwrap().damage.is_none());
    assert_eq!(host.last_frame_report().unwrap().scene_bytes_copied, 0);
    cpu.render_layers(&host.frame().layers, &mut fonts).unwrap();
    let overlaid = cpu.image();
    assert!(baseline != overlaid);
    let damage = host.frame().damage;
    host.presentation_outcome(PresentationOutcome::Presented { damage });
    assert!(!host.needs_redraw());
    host.input_batch(InputBatchId(5), key(12, Modifiers::NONE, false), &mut fonts)
        .unwrap();
    host.prepare(&mut fonts).unwrap();
    let frame = host.frame();
    assert_eq!(frame.layers.len(), 1);
    let damage = frame.damage;
    assert!(!damage.is_none() && !damage.is_full());
    cpu.render_layers(&frame.layers, &mut fonts).unwrap();
    let restored = cpu.image();
    for (i, (before, after)) in baseline
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(overlaid.pixels().as_chunks::<4>().0)
        .enumerate()
    {
        if before != after {
            let x = (i % 800) as f32;
            let y = (i / 800) as f32;
            assert!(
                damage
                    .rectangles()
                    .iter()
                    .any(|r| x >= r.x && x < r.right() && y >= r.y && y < r.bottom())
            );
        }
    }
    assert!(baseline == restored);
    assert_eq!(presses.get(), 0);
}

#[cfg(feature = "devtools")]
#[test]
fn overlay_does_not_pollute_business_scene() {
    let (mut host, _, mut fonts) = fixture();
    let original = host.frame().layers[0].scene.clone();
    host.input_batch(
        InputBatchId(10),
        key(12, Modifiers::NONE, false),
        &mut fonts,
    )
    .unwrap();
    host.prepare(&mut fonts).unwrap();
    assert_eq!(host.frame().layers.len(), 2);
    assert!(host.frame().layers[0].scene.draws_same(&original));
}

#[cfg(feature = "devtools")]
#[test]
fn overlay_does_not_self_invalidate() {
    let (mut host, _, mut fonts) = fixture();
    host.input_batch(
        InputBatchId(11),
        key(12, Modifiers::NONE, false),
        &mut fonts,
    )
    .unwrap();
    host.prepare(&mut fonts).unwrap();
    let damage = host.frame().damage;
    host.presentation_outcome(PresentationOutcome::Presented { damage });
    assert!(!host.needs_redraw());
}

#[cfg(feature = "devtools")]
#[test]
fn overlay_removal_restores_pixels() {
    f12_toggles_once_and_removal_covers_changed_pixels();
}

#[cfg(feature = "devtools")]
#[test]
fn navigation_displays_differences_without_dispatching_business_input() {
    let (mut host, presses, mut fonts) = fixture();
    for (i, key) in [
        InputKey::Function(12),
        InputKey::Home,
        InputKey::Enter,
        InputKey::ArrowLeft,
        InputKey::ArrowRight,
        InputKey::End,
        InputKey::Escape,
        InputKey::Escape,
    ]
    .into_iter()
    .enumerate()
    {
        host.input_batch(
            InputBatchId(i as u64),
            InputEvent::Key {
                key,
                modifiers: Modifiers::NONE,
                state: KeyState::Pressed,
                repeat: false,
            },
            &mut fonts,
        )
        .unwrap();
        host.prepare(&mut fonts).unwrap();
        assert_eq!(host.inspector_visible(), i < 7);
        if (2..6).contains(&i) {
            assert!(
                host.frame().layers[1]
                    .scene
                    .texts()
                    .iter()
                    .any(|run| run.text.contains("SceneCommand") && run.text.contains("A11yTree"))
            );
        }
        let damage = host.frame().damage;
        host.presentation_outcome(PresentationOutcome::Presented { damage });
    }
    assert_eq!(presses.get(), 0);
}
