//! Pointer normalization without window types in event consumers.
use meneau_core::ui_events::pointer::*;
use winit::event::{ElementState, MouseButton, WindowEvent};
/// Last pointer state for platforms with positionless button messages.
#[derive(Default)]
pub struct PointerAdapter(PointerState);
impl PointerAdapter {
    /// Translate one native pointer event to physical coordinates and scale.
    pub fn convert(&mut self, event: &WindowEvent, scale: f64) -> Option<PointerEvent> {
        let pointer = PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        };
        self.0.scale_factor = scale;
        Some(match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.0.position = *position;
                PointerEvent::Move(PointerUpdate {
                    pointer,
                    current: self.0.clone(),
                    coalesced: vec![],
                    predicted: vec![],
                })
            }
            WindowEvent::MouseInput {
                state,
                button: button @ (MouseButton::Left | MouseButton::Right),
                ..
            } => {
                let button = if *button == MouseButton::Left {
                    PointerButton::Primary
                } else {
                    PointerButton::Secondary
                };
                let down = *state == ElementState::Pressed;
                if down {
                    self.0.buttons.insert(button);
                } else {
                    self.0.buttons.remove(button);
                }
                let e = PointerButtonEvent {
                    pointer,
                    state: self.0.clone(),
                    button: Some(button),
                };
                if down {
                    PointerEvent::Down(e)
                } else {
                    PointerEvent::Up(e)
                }
            }
            WindowEvent::CursorLeft { .. } => PointerEvent::Leave(pointer),
            WindowEvent::Focused(false) => {
                self.0.buttons = Default::default();
                PointerEvent::Cancel(pointer)
            }
            _ => return None,
        })
    }
}
