//! Platform appearance hints.

/// The operating system's preferred color scheme.
///
/// Window backends report the current value when the window opens and again
/// when the user changes the system appearance. Applications decide whether
/// to follow it; Meneau never installs a global theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[must_use]
pub enum SystemColorScheme {
    /// Light backgrounds with dark text.
    Light,
    /// Dark backgrounds with light text.
    #[default]
    Dark,
}

impl SystemColorScheme {
    /// Returns the other scheme.
    pub const fn toggle(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    /// Returns `true` for [`SystemColorScheme::Dark`].
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }
}

/// The direction in which text and inline content advance.
///
/// The direction belongs to the layout layer rather than to a localization
/// layer, because it decides the order of inline content and the origin
/// that overflow is measured from. An application learns the direction from
/// the active locale and passes it to the layout engine; Meneau does not
/// consult the operating system or the environment on its own.
///
/// The layout mirrors the inline axis of a right-to-left element: a row
/// lays its children out from right to left, a column aligns them to the
/// right, and a grid places its first column on the right. The direction
/// is inherited from the enclosing elements, so an application sets it
/// once on the root.
///
/// The layout orders boxes, not characters. A paragraph that mixes
/// directions is ordered by the shaper that shapes it, so an application
/// that splits a paragraph into several elements lays those elements out
/// itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[must_use]
pub enum TextDirection {
    /// Content advances from the inline start towards the inline end, and
    /// the inline start is the left edge.
    ///
    /// This is the default because it is the only direction Meneau has
    /// always laid out.
    #[default]
    Ltr,
    /// Content advances from the inline start towards the inline end, and
    /// the inline start is the right edge.
    ///
    /// A right-to-left layout mirrors the inline axis: a row lays its
    /// children out from right to left, and text is aligned to the right
    /// edge of its box.
    Rtl,
}

impl TextDirection {
    /// Returns the opposite direction.
    pub const fn toggle(self) -> Self {
        match self {
            Self::Ltr => Self::Rtl,
            Self::Rtl => Self::Ltr,
        }
    }

    /// Returns `true` for [`TextDirection::Rtl`].
    pub const fn is_rtl(self) -> bool {
        matches!(self, Self::Rtl)
    }

    /// Returns the edge that inline content starts from.
    ///
    /// Layout uses this to place the first inline child of a row and to
    /// anchor scrollable content.
    pub const fn inline_start_is_left(self) -> bool {
        matches!(self, Self::Ltr)
    }
}

#[cfg(test)]
mod tests {
    use super::{SystemColorScheme, TextDirection};

    #[test]
    fn defaults_to_dark_and_toggles_between_schemes() {
        assert_eq!(SystemColorScheme::default(), SystemColorScheme::Dark);
        assert!(SystemColorScheme::Dark.is_dark());
        assert!(!SystemColorScheme::Light.is_dark());
        assert_eq!(SystemColorScheme::Dark.toggle(), SystemColorScheme::Light);
        assert_eq!(SystemColorScheme::Light.toggle(), SystemColorScheme::Dark);
    }

    #[test]
    fn the_text_direction_defaults_to_left_to_right() {
        assert_eq!(TextDirection::default(), TextDirection::Ltr);
        assert!(TextDirection::Ltr.inline_start_is_left());
        assert!(!TextDirection::Rtl.inline_start_is_left());
        assert!(TextDirection::Rtl.is_rtl());
        assert!(!TextDirection::Ltr.is_rtl());
        assert_eq!(TextDirection::Ltr.toggle(), TextDirection::Rtl);
        assert_eq!(TextDirection::Rtl.toggle(), TextDirection::Ltr);
    }
}
