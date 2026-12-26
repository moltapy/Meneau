//! Shared inline text representation for builders, macros and Markdown.
use meneau_kernel::{Color, core::TextStyleSpan};
use std::fmt::{Display, Write};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Ink {
    #[default]
    Inherit,
    Accent,
    Muted,
    Custom(Color),
}

/// Inline overrides. Unspecified attributes inherit the containing text style.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[must_use]
pub struct SpanStyle {
    ink: Ink,
    weight: Option<u16>,
    italic: bool,
    underline: bool,
    strike: bool,
    background: Option<Color>,
}

impl From<Color> for SpanStyle {
    fn from(color: Color) -> Self {
        Self::default().color(color)
    }
}

impl SpanStyle {
    /// Use the theme accent at projection time.
    pub fn accent(mut self) -> Self {
        self.ink = Ink::Accent;
        self
    }
    /// Use the theme secondary foreground.
    pub fn muted(mut self) -> Self {
        self.ink = Ink::Muted;
        self
    }
    /// Override the foreground.
    pub fn color(mut self, color: Color) -> Self {
        self.ink = Ink::Custom(color);
        self
    }
    /// Highlight this range.
    pub fn background(mut self, color: Color) -> Self {
        self.background = Some(color);
        self
    }
    /// Use an OpenType weight in the range 1 to 1000.
    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = Some(weight.clamp(1, 1000));
        self
    }
    /// Request 700 weight.
    pub fn bold(self) -> Self {
        self.weight(700)
    }
    /// Request an italic face.
    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }
    /// Underline the range.
    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }
    /// Strike through the range.
    pub fn strike(mut self) -> Self {
        self.strike = true;
        self
    }
}

/// A single UTF-8 string with ordered, non-overlapping byte ranges.
/// Theme colors resolve only when a text node is built.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichText {
    pub(crate) text: String,
    parts: Vec<(std::ops::Range<usize>, SpanStyle)>,
}

impl RichText {
    /// Append a display value, merging adjacent identical ranges.
    pub fn push(&mut self, value: impl Display, style: SpanStyle) {
        let start = self.text.len();
        write!(self.text, "{value}").expect("formatting into a String");
        let end = self.text.len();
        if start == end || style == SpanStyle::default() {
            return;
        }
        if let Some((range, prev)) = self.parts.last_mut()
            && *prev == style
            && range.end == start
        {
            range.end = end;
        } else {
            self.parts.push((start..end, style));
        }
    }
    /// Plain text for labels, tests or copying.
    pub fn as_str(&self) -> &str {
        &self.text
    }
    pub(crate) fn apply(self, props: &mut meneau_kernel::Props, accent: Color, muted: Color) {
        let spans: Vec<_> = self
            .parts
            .into_iter()
            .map(|(range, style)| TextStyleSpan {
                range,
                color: match style.ink {
                    Ink::Inherit => None,
                    Ink::Accent => Some(accent),
                    Ink::Muted => Some(muted),
                    Ink::Custom(c) => Some(c),
                },
                weight: style.weight,
                italic: style.italic.then_some(true),
                underline: style.underline.then_some(true),
                strikethrough: style.strike.then_some(true),
                background: style.background,
            })
            .collect();
        props.text = self.text.into();
        props.spans = (!spans.is_empty()).then(|| spans.into());
    }
}

impl From<&RichText> for RichText {
    fn from(value: &RichText) -> Self {
        value.clone()
    }
}
impl From<String> for RichText {
    fn from(text: String) -> Self {
        Self {
            text,
            parts: Vec::new(),
        }
    }
}
impl<T: AsRef<str> + ?Sized> From<&T> for RichText {
    fn from(value: &T) -> Self {
        value.as_ref().to_owned().into()
    }
}
// Generic arguments do not perform the &mut String -> &str coercion of a
// concrete string parameter. Borrow only for the conversion, never store a reference.
impl<T: AsRef<str> + ?Sized> From<&mut T> for RichText {
    fn from(value: &mut T) -> Self {
        Self::from(&*value)
    }
}
impl From<std::fmt::Arguments<'_>> for RichText {
    fn from(value: std::fmt::Arguments<'_>) -> Self {
        value.to_string().into()
    }
}
impl From<std::borrow::Cow<'_, str>> for RichText {
    fn from(value: std::borrow::Cow<'_, str>) -> Self {
        value.into_owned().into()
    }
}

macro_rules! numeric_text {
    ($($ty:ty),*) => {$(
        impl From<$ty> for RichText {
            fn from(value:$ty)->Self {value.to_string().into()}
        }
    )*};
}
numeric_text!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64
);

/// Borrow display values and compose them with inline styling. Theme colors resolve in `ui.text`.
///
/// ```
/// use meneau_widgets::rich;
/// let count = 3;
/// let value = rich!("Found ", accent(count), " ", bold("files"));
/// assert_eq!(value.as_str(), "Found 3 files");
/// ```
#[macro_export]
macro_rules! rich {
    (@items $out:ident;) => {};
    (@items $out:ident; accent($value:expr) $(, $($tail:tt)*)?) => {{
        $out.push(&($value), $crate::SpanStyle::default().accent());
        $crate::rich!(@items $out; $($($tail)*)?);
    }};
    (@items $out:ident; muted($value:expr) $(, $($tail:tt)*)?) => {{
        $out.push(&($value), $crate::SpanStyle::default().muted());
        $crate::rich!(@items $out; $($($tail)*)?);
    }};
    (@items $out:ident; bold($value:expr) $(, $($tail:tt)*)?) => {{
        $out.push(&($value), $crate::SpanStyle::default().bold());
        $crate::rich!(@items $out; $($($tail)*)?);
    }};
    (@items $out:ident; italic($value:expr) $(, $($tail:tt)*)?) => {{
        $out.push(&($value), $crate::SpanStyle::default().italic());
        $crate::rich!(@items $out; $($($tail)*)?);
    }};
    (@items $out:ident; underline($value:expr) $(, $($tail:tt)*)?) => {{
        $out.push(&($value), $crate::SpanStyle::default().underline());
        $crate::rich!(@items $out; $($($tail)*)?);
    }};
    (@items $out:ident; strike($value:expr) $(, $($tail:tt)*)?) => {{
        $out.push(&($value), $crate::SpanStyle::default().strike());
        $crate::rich!(@items $out; $($($tail)*)?);
    }};
    (@items $out:ident; $value:expr $(, $($tail:tt)*)?) => {{
        $out.push(&($value), $crate::SpanStyle::default());
        $crate::rich!(@items $out; $($($tail)*)?);
    }};
    ($($items:tt)*) => {{
        let mut result = $crate::RichText::default();
        $crate::rich!(@items result; $($items)*);
        result
    }};
}
