use crate::{
    core::Clipboard,
    editor::{Motion, TextBuffer},
    window::{
        SystemClipboard,
        winit::{
            event::{Ime, WindowEvent},
            keyboard::{Key, ModifiersState as Mods, NamedKey as K},
        },
    },
};

/// Native editing policy. Both variants operate on application-owned TextBuffer values.
#[derive(Clone, Copy, Debug)]
pub struct TextInput {
    pub(super) multiline: bool,
    pub(super) limit: usize,
}
impl TextInput {
    /// Single-line field. Newlines in pasted text become spaces.
    pub const fn single_line() -> Self {
        Self {
            multiline: false,
            limit: usize::MAX,
        }
    }
    /// Multi-line field with logical row navigation.
    pub const fn multi_line() -> Self {
        Self {
            multiline: true,
            ..Self::single_line()
        }
    }
    /// Limit the resulting document's UTF-8 byte count.
    pub const fn max_bytes(mut self, n: usize) -> Self {
        self.limit = n;
        self
    }
    /// Route native input only for the application's active field.
    pub fn handle(self, b: &mut TextBuffer, event: &WindowEvent, mods: Mods) -> bool {
        match event {
            WindowEvent::Focused(false) | WindowEvent::Ime(Ime::Disabled) => {
                b.set_preedit("");
                true
            }
            WindowEvent::Ime(Ime::Commit(t)) => self.commit(b, t),
            WindowEvent::Ime(Ime::Preedit(t, _)) => {
                b.set_preedit(t);
                true
            }
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                match &event.logical_key {
                    Key::Named(key) => self.key(b, *key, mods),
                    Key::Character(t) => self.character(
                        b,
                        if mods.control_key() {
                            t
                        } else {
                            event.text.as_deref().unwrap_or(t)
                        },
                        mods,
                    ),
                    _ => false,
                }
            }
            _ => false,
        }
    }
    /// Commit text or a paste through a single validated edit.
    pub fn commit(self, b: &mut TextBuffer, t: &str) -> bool {
        let mut t = t.replace("\r\n", "\n").replace('\r', "\n");
        if !self.multiline {
            t = t.replace('\n', " ")
        }
        b.set_preedit("");
        if (b.text().len() - b.selected().len()).saturating_add(t.len()) > self.limit {
            return false;
        }
        b.insert(&t)
    }
    /// Apply text entry and conventional desktop clipboard/history shortcuts.
    pub fn character(self, b: &mut TextBuffer, s: &str, mods: Mods) -> bool {
        if !b.preedit().is_empty() {
            return false;
        }
        if mods.control_key() && !mods.alt_key() {
            return match s.to_ascii_lowercase().as_str() {
                "a" => {
                    b.select_all();
                    true
                }
                "z" if !mods.shift_key() => b.undo(),
                "y" | "z" => b.redo(),
                "x" | "c" => {
                    if b.selected().is_empty()
                        || SystemClipboard::new()
                            .write_text_result(b.selected())
                            .is_err()
                    {
                        return false;
                    }
                    if s.eq_ignore_ascii_case("x") {
                        b.delete(false);
                    }
                    true
                }
                "v" => SystemClipboard::new()
                    .read_text()
                    .is_some_and(|t| self.commit(b, &t)),
                _ => false,
            };
        }
        !s.is_empty() && !s.chars().any(char::is_control) && self.commit(b, s)
    }
    /// Apply movement or deletion. Enter is left to the caller in a single-line field.
    pub fn key(self, b: &mut TextBuffer, k: K, m: Mods) -> bool {
        if !b.preedit().is_empty() {
            return false;
        }
        let motion = match k {
            K::Space if !m.control_key() => return self.commit(b, " "),
            K::Enter if self.multiline => return self.commit(b, "\n"),
            K::Backspace | K::Delete => return b.delete(k == K::Delete),
            K::ArrowLeft => Motion::Left,
            K::ArrowRight => Motion::Right,
            K::ArrowUp if self.multiline => Motion::Up,
            K::ArrowDown if self.multiline => Motion::Down,
            K::Home if m.control_key() => Motion::First,
            K::End if m.control_key() => Motion::Last,
            K::Home => Motion::Home,
            K::End => Motion::End,
            _ => return false,
        };
        b.navigate(motion, m.shift_key());
        true
    }
}
