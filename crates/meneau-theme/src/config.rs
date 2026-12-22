//! Serde theme configuration, component overrides, and TOML persistence.

use std::collections::BTreeMap;

use meneau_core::{Color, SystemColorScheme};
use serde::de::{self, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Theme, ThemeContrast, ThemeMode, ThemePreference, ThemeToken};

/// A contrast requirement that a configured palette does not meet.
///
/// The component is the patch that broke the requirement; the base
/// palette has no patch and is reported with `None`.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigContrastViolation {
    /// The component whose patch broke the requirement.
    pub component: Option<String>,
    /// The mode the palette was resolved for.
    pub mode: ThemeMode,
    /// The role that carries the text or the boundary.
    pub foreground: ThemeToken,
    /// The role behind it.
    pub background: ThemeToken,
    /// The contrast ratio the palette has.
    pub ratio: f32,
    /// The smallest ratio that satisfies the requirement.
    pub minimum: f32,
}

/// A sparse set of token overrides.
///
/// A patch applies only the tokens it contains. Use it to brand a base palette
/// or to override colors for one component without duplicating the other
/// tokens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemePatch {
    colors: BTreeMap<ThemeToken, Color>,
}

impl ThemePatch {
    /// Creates an empty patch.
    pub const fn new() -> Self {
        Self {
            colors: BTreeMap::new(),
        }
    }

    /// Inserts a token color and returns the previous value.
    pub fn insert(&mut self, token: ThemeToken, color: Color) -> Option<Color> {
        self.colors.insert(token, color)
    }

    /// Removes a token override.
    pub fn remove(&mut self, token: ThemeToken) -> Option<Color> {
        self.colors.remove(&token)
    }

    /// Returns a token override.
    pub fn get(&self, token: ThemeToken) -> Option<Color> {
        self.colors.get(&token).copied()
    }

    /// Returns `true` when this patch overrides `token`.
    pub fn contains(&self, token: ThemeToken) -> bool {
        self.colors.contains_key(&token)
    }

    /// Returns the number of overridden tokens.
    pub fn len(&self) -> usize {
        self.colors.len()
    }

    /// Returns `true` when this patch overrides no tokens.
    pub fn is_empty(&self) -> bool {
        self.colors.is_empty()
    }

    /// Removes every override.
    pub fn clear(&mut self) {
        self.colors.clear();
    }

    /// Iterates over the overridden tokens in token order.
    pub fn iter(&self) -> impl Iterator<Item = (ThemeToken, Color)> + '_ {
        self.colors.iter().map(|(token, color)| (*token, *color))
    }

    /// Applies this patch to `theme`.
    ///
    /// The patch is not checked: the palette it produces may break the
    /// contrast floor of its contrast level. Use [`ThemePatch::apply_checked`]
    /// to reject such a patch, or [`Theme::contrast_violations`] to list the
    /// requirements the result breaks.
    pub fn apply(&self, theme: &mut Theme) {
        for (token, color) in &self.colors {
            theme.set_color(*token, *color);
        }
    }

    /// Applies this patch to `theme` when the result keeps the contrast floor.
    ///
    /// The patch is rejected when the patched palette does not meet the
    /// contrast requirements of its contrast level. A rejected patch leaves
    /// `theme` unchanged, so the caller keeps a palette it can still use.
    ///
    /// # Errors
    ///
    /// Returns [`ThemeConfigError::LowContrast`] with the first requirement
    /// the patched palette breaks.
    pub fn apply_checked(&self, theme: &mut Theme) -> Result<(), ThemeConfigError> {
        let patched = self.applied_to(*theme);
        let mode = patched.mode();
        let Some(violation) = patched.contrast_violations().into_iter().next() else {
            self.apply(theme);
            return Ok(());
        };
        Err(ThemeConfigError::LowContrast(ConfigContrastViolation {
            component: None,
            mode,
            foreground: violation.foreground,
            background: violation.background,
            ratio: violation.ratio,
            minimum: violation.minimum,
        }))
    }

    /// Returns `theme` with this patch applied.
    ///
    /// The result is not checked against the contrast requirements; see
    /// [`ThemePatch::apply`].
    pub fn applied_to(&self, mut theme: Theme) -> Theme {
        self.apply(&mut theme);
        theme
    }
}

impl FromIterator<(ThemeToken, Color)> for ThemePatch {
    fn from_iter<I: IntoIterator<Item = (ThemeToken, Color)>>(iter: I) -> Self {
        Self {
            colors: iter.into_iter().collect(),
        }
    }
}

impl Extend<(ThemeToken, Color)> for ThemePatch {
    fn extend<I: IntoIterator<Item = (ThemeToken, Color)>>(&mut self, iter: I) {
        self.colors.extend(iter);
    }
}

impl Serialize for ThemePatch {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.colors.len()))?;
        for (token, color) in &self.colors {
            map.serialize_entry(token.as_str(), &ColorHex(*color))?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for ThemePatch {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(PatchVisitor)
    }
}

struct PatchVisitor;

impl<'de> Visitor<'de> for PatchVisitor {
    type Value = ThemePatch;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a table mapping theme token names to colors")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut patch = ThemePatch::new();
        while let Some(name) = map.next_key::<String>()? {
            let token: ThemeToken = name
                .parse()
                .map_err(|error: crate::ThemeTokenParseError| de::Error::custom(error))?;
            let ColorHex(color) = map.next_value()?;
            if patch.insert(token, color).is_some() {
                return Err(de::Error::custom(format!(
                    "theme token `{name}` is overridden more than once"
                )));
            }
        }
        Ok(patch)
    }
}

struct ColorHex(Color);

impl Serialize for ColorHex {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Color { r, g, b, a } = self.0;
        let text = if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        };
        serializer.serialize_str(&text)
    }
}

impl<'de> Deserialize<'de> for ColorHex {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        parse_color(&text).map(ColorHex).map_err(de::Error::custom)
    }
}

fn parse_color(text: &str) -> Result<Color, String> {
    let hex = text.strip_prefix('#').unwrap_or(text);
    if hex.len() != 6 && hex.len() != 8 {
        return Err(format!(
            "expected a color in #RRGGBB or #RRGGBBAA form, got `{text}`"
        ));
    }
    if !hex.is_ascii() {
        return Err(format!(
            "expected a color in #RRGGBB or #RRGGBBAA form, got `{text}`"
        ));
    }
    let mut channels = [0_u8; 4];
    channels[3] = 255;
    let (pairs, remainder) = hex.as_bytes().as_chunks::<2>();
    debug_assert!(remainder.is_empty());
    for (index, pair) in pairs.iter().enumerate() {
        let pair = std::str::from_utf8(pair)
            .map_err(|_| format!("expected a color in #RRGGBB or #RRGGBBAA form, got `{text}`"))?;
        // `u8::from_str_radix` accepts an optional sign, so `#f+f+f` would parse
        // as `#0f0f0f` instead of being rejected. Every character is checked to
        // be a hexadecimal digit before the channel is parsed.
        if !pair.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!(
                "expected a color in #RRGGBB or #RRGGBBAA form, got `{text}`"
            ));
        }
        channels[index] = u8::from_str_radix(pair, 16)
            .map_err(|_| format!("expected a color in #RRGGBB or #RRGGBBAA form, got `{text}`"))?;
    }
    Ok(Color::rgba(
        channels[0],
        channels[1],
        channels[2],
        channels[3],
    ))
}

/// A persisted theme configuration.
///
/// The configuration stores the user's mode preference, contrast level, and a
/// sparse component override map. Resolve it against the current system
/// scheme with [`ThemeConfig::theme`] or [`ThemeConfig::component_theme`].
/// Unknown component names resolve to the base palette; they are not errors,
/// so an application can add components without rejecting old user files.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
#[must_use]
pub struct ThemeConfig {
    /// Whether to follow the system or force a mode.
    pub mode: ThemePreference,
    /// The palette contrast level.
    pub contrast: ThemeContrast,
    /// Sparse overrides keyed by component name (applied in all modes).
    pub components: BTreeMap<String, ThemePatch>,
    /// Optional component overrides applied only when resolved to light mode.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub light_components: BTreeMap<String, ThemePatch>,
    /// Optional component overrides applied only when resolved to dark mode.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dark_components: BTreeMap<String, ThemePatch>,
}

impl ThemeConfig {
    /// Creates a configuration that follows the system at normal contrast.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the theme mode preference and returns `self`.
    pub fn with_mode(mut self, mode: ThemePreference) -> Self {
        self.mode = mode;
        self
    }

    /// Sets the palette contrast level and returns `self`.
    pub fn with_contrast(mut self, contrast: ThemeContrast) -> Self {
        self.contrast = contrast;
        self
    }

    /// Returns the base palette for `system`.
    ///
    /// ```
    /// use meneau_core::SystemColorScheme;
    /// use meneau_theme::{Theme, ThemeConfig, ThemePreference};
    ///
    /// let config = ThemeConfig::new().with_mode(ThemePreference::System);
    /// assert_eq!(config.theme(SystemColorScheme::Light), Theme::light());
    /// ```
    pub fn theme(&self, system: SystemColorScheme) -> Theme {
        Theme::new_with_contrast(self.mode.resolve(system), self.contrast)
    }

    /// Returns the palette for one component.
    ///
    /// The base palette is resolved for `system`, then the component patch is
    /// applied. Unknown components return the base palette unchanged.
    ///
    /// The patch is not checked: the palette it produces may break the
    /// contrast floor. Use [`ThemeConfig::component_theme_checked`] to reject
    /// such a palette, or [`ThemeConfig::contrast_violations`] to list every
    /// violation the configuration can produce.
    pub fn component_theme(&self, system: SystemColorScheme, component: &str) -> Theme {
        let mut theme = self.theme(system);
        if let Some(patch) = self.components.get(component) {
            patch.apply(&mut theme);
        }
        let mode_map = match theme.mode() {
            ThemeMode::Light => &self.light_components,
            ThemeMode::Dark => &self.dark_components,
        };
        if let Some(patch) = mode_map.get(component) {
            patch.apply(&mut theme);
        }
        theme
    }

    /// Returns the palette for one component when it keeps the contrast floor.
    ///
    /// The palette is the one [`ThemeConfig::component_theme`] returns. It is
    /// rejected when it does not meet the contrast requirements of its
    /// contrast level, so the caller never receives a palette that fails the
    /// promise the factory palettes keep.
    ///
    /// # Errors
    ///
    /// Returns [`ThemeConfigError::LowContrast`] with the first requirement
    /// the palette breaks.
    pub fn component_theme_checked(
        &self,
        system: SystemColorScheme,
        component: &str,
    ) -> Result<Theme, ThemeConfigError> {
        let theme = self.component_theme(system, component);
        let mode = theme.mode();
        let Some(violation) = theme.contrast_violations().into_iter().next() else {
            return Ok(theme);
        };
        Err(ThemeConfigError::LowContrast(ConfigContrastViolation {
            component: Some(component.to_owned()),
            mode,
            foreground: violation.foreground,
            background: violation.background,
            ratio: violation.ratio,
            minimum: violation.minimum,
        }))
    }

    /// Returns a component patch.
    pub fn patch(&self, component: &str) -> Option<&ThemePatch> {
        self.components.get(component)
    }

    /// Inserts a component patch and returns the previous one.
    pub fn set_component(
        &mut self,
        component: impl Into<String>,
        patch: ThemePatch,
    ) -> Option<ThemePatch> {
        self.components.insert(component.into(), patch)
    }

    /// Adds a component patch and returns `self`.
    pub fn with_component(mut self, component: impl Into<String>, patch: ThemePatch) -> Self {
        self.components.insert(component.into(), patch);
        self
    }

    /// Adds a light-mode component patch and returns `self`.
    pub fn with_light_component(mut self, component: impl Into<String>, patch: ThemePatch) -> Self {
        self.light_components.insert(component.into(), patch);
        self
    }

    /// Adds a dark-mode component patch and returns `self`.
    pub fn with_dark_component(mut self, component: impl Into<String>, patch: ThemePatch) -> Self {
        self.dark_components.insert(component.into(), patch);
        self
    }

    /// Removes a component patch.
    pub fn remove_component(&mut self, component: &str) -> Option<ThemePatch> {
        self.components.remove(component)
    }

    /// Inserts a mode-specific component patch for `mode` and returns the previous one.
    pub fn set_mode_component(
        &mut self,
        mode: ThemeMode,
        component: impl Into<String>,
        patch: ThemePatch,
    ) -> Option<ThemePatch> {
        let map = match mode {
            ThemeMode::Light => &mut self.light_components,
            ThemeMode::Dark => &mut self.dark_components,
        };
        map.insert(component.into(), patch)
    }

    /// Adds a mode-specific component patch for `mode` and returns `self`.
    pub fn with_mode_component(
        mut self,
        mode: ThemeMode,
        component: impl Into<String>,
        patch: ThemePatch,
    ) -> Self {
        self.set_mode_component(mode, component, patch);
        self
    }

    /// Validates component names, non-empty patches, and the contrast of the
    /// palettes the configuration can produce.
    ///
    /// An all-mode patch ([`ThemeConfig::components`]) is applied in every
    /// palette the configuration can produce, so it is rejected as soon as it
    /// breaks the contrast floor in any one of them: under
    /// [`ThemePreference::System`] that means both the light and the dark
    /// palette must keep their contrast. A mode-specific patch is rejected
    /// when it breaks the floor in its own mode. A configuration pinned to
    /// [`ThemePreference::Light`] or [`ThemePreference::Dark`] is only
    /// checked against the palette it can produce, because it never resolves
    /// to the other one; [`ThemeConfig::contrast_violations`] still reports
    /// every violation the configuration can produce.
    pub fn validate(&self) -> Result<(), ThemeConfigError> {
        for map in [
            &self.components,
            &self.light_components,
            &self.dark_components,
        ] {
            for (name, patch) in map {
                if name.is_empty() {
                    return Err(ThemeConfigError::EmptyComponentName);
                }
                if name.trim() != name {
                    return Err(ThemeConfigError::UntrimmedComponentName(name.clone()));
                }
                if patch.is_empty() {
                    return Err(ThemeConfigError::EmptyComponentPatch(name.clone()));
                }
            }
        }
        let modes = self.modes();
        let violations = self.contrast_violations();
        if let Some(violation) = violations
            .iter()
            .find(|violation| violation.component.is_none())
        {
            return Err(ThemeConfigError::LowContrast(violation.clone()));
        }
        // An all-mode patch reaches every palette this configuration can
        // produce, so one broken mode is enough to reject it. A configuration
        // pinned to a single mode still passes when only the palette it cannot
        // produce would break, which is the relaxation an application that
        // pins the mode relies on.
        for name in self.components.keys() {
            if let Some(violation) = violations.iter().find(|violation| {
                violation.component.as_deref() == Some(name.as_str())
                    && modes.contains(&violation.mode)
            }) {
                return Err(ThemeConfigError::LowContrast(violation.clone()));
            }
        }
        for (mode, map) in [
            (ThemeMode::Light, &self.light_components),
            (ThemeMode::Dark, &self.dark_components),
        ] {
            if !modes.contains(&mode) {
                continue;
            }
            for name in map.keys() {
                if let Some(violation) = violations.iter().find(|violation| {
                    violation.component.as_deref() == Some(name.as_str()) && violation.mode == mode
                }) {
                    return Err(ThemeConfigError::LowContrast(violation.clone()));
                }
            }
        }
        Ok(())
    }

    /// Returns the contrast requirements the palettes of this configuration
    /// do not meet.
    ///
    /// The base palette and every component patch are checked for each mode
    /// the configuration can resolve to. A configuration that follows the
    /// system is checked against both system palettes, so a patch that only
    /// suits one mode is reported with that mode.
    pub fn contrast_violations(&self) -> Vec<ConfigContrastViolation> {
        let mut violations = Vec::new();
        let names = self.all_component_names();
        for mode in self.modes() {
            let scheme = scheme_for(mode);
            let base = self.theme(scheme);
            collect_violations(&mut violations, None, mode, &base);
            for name in &names {
                let patched = self.component_theme(scheme, name);
                collect_violations(&mut violations, Some(name.clone()), mode, &patched);
            }
        }
        violations
    }

    fn all_component_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .components
            .keys()
            .chain(self.light_components.keys())
            .chain(self.dark_components.keys())
            .cloned()
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Returns the modes this configuration can resolve to.
    fn modes(&self) -> Vec<ThemeMode> {
        match self.mode {
            ThemePreference::System => vec![ThemeMode::Light, ThemeMode::Dark],
            ThemePreference::Light => vec![ThemeMode::Light],
            ThemePreference::Dark => vec![ThemeMode::Dark],
        }
    }

    /// Parses and validates a TOML theme configuration.
    ///
    /// ```
    /// use meneau_theme::ThemeConfig;
    ///
    /// let config = ThemeConfig::from_toml(
    ///     "mode = \"dark\"\n[components.button]\naccent = \"#3366ff\"\n",
    /// )
    /// .unwrap();
    /// assert_eq!(config.components.len(), 1);
    /// ```
    pub fn from_toml(source: &str) -> Result<Self, ThemeConfigError> {
        let config: Self = toml::from_str(source).map_err(ThemeConfigError::TomlDe)?;
        config.validate()?;
        Ok(config)
    }

    /// Serializes and validates a TOML theme configuration.
    pub fn to_toml(&self) -> Result<String, ThemeConfigError> {
        self.validate()?;
        toml::to_string(self).map_err(ThemeConfigError::TomlSer)
    }
}

/// A theme configuration error.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ThemeConfigError {
    /// Parsing TOML failed.
    #[error("failed to parse theme TOML: {0}")]
    TomlDe(#[from] toml::de::Error),
    /// Serializing TOML failed.
    #[error("failed to serialize theme TOML: {0}")]
    TomlSer(#[from] toml::ser::Error),
    /// A component name is empty.
    #[error("theme component names must not be empty")]
    EmptyComponentName,
    /// A component name has leading or trailing whitespace.
    #[error("theme component `{0}` must not have leading or trailing whitespace")]
    UntrimmedComponentName(String),
    /// A component has no token overrides.
    #[error("theme component `{0}` has no token overrides")]
    EmptyComponentPatch(String),
    /// A configured palette does not meet the contrast requirements.
    #[error(
        "theme {} does not keep enough contrast between {} and {}: \
         {:.2}:1 is below the required {:.2}:1",
        .0.component.as_deref().unwrap_or("the base palette"),
        .0.foreground,
        .0.background,
        .0.ratio,
        .0.minimum
    )]
    LowContrast(ConfigContrastViolation),
}

/// Returns the system scheme that resolves to `mode`.
fn scheme_for(mode: ThemeMode) -> SystemColorScheme {
    match mode {
        ThemeMode::Light => SystemColorScheme::Light,
        ThemeMode::Dark => SystemColorScheme::Dark,
    }
}

/// Appends the requirements `theme` does not meet to `violations`.
fn collect_violations(
    violations: &mut Vec<ConfigContrastViolation>,
    component: Option<String>,
    mode: ThemeMode,
    theme: &Theme,
) {
    for violation in theme.contrast_violations() {
        violations.push(ConfigContrastViolation {
            component: component.clone(),
            mode,
            foreground: violation.foreground,
            background: violation.background,
            ratio: violation.ratio,
            minimum: violation.minimum,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::parse_color;

    #[test]
    fn a_signed_channel_is_rejected() {
        // `u8::from_str_radix` accepts an optional sign, so these would
        // otherwise parse as `#0f0f0f` and `#0a0a0a`.
        assert!(parse_color("#f+f+f").is_err(), "a plus sign is not a digit");
        assert!(
            parse_color("#-a-a-a").is_err(),
            "a minus sign is not a digit"
        );
        assert!(parse_color("f+f+f").is_err(), "the prefix is optional");
    }

    #[test]
    fn a_plain_color_still_parses() {
        assert_eq!(parse_color("#ffffff").map(|color| color.r), Ok(255));
        assert_eq!(parse_color("ffffff").map(|color| color.r), Ok(255));
        assert_eq!(parse_color("#000000").map(|color| color.r), Ok(0));
    }
}
