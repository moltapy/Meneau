use super::{
    AssetChange, AssetId, AssetKind, AssetRevision, ReloadDiagnostic, ReloadError, ReloadOutcome,
    catalog, reload::Failure,
};
use meneau_core::SystemColorScheme;
use meneau_i18n::Localizer;
#[cfg(feature = "render")]
use meneau_render::{ShaderDevice, ShaderError, ShaderSlot};
use meneau_theme::{ThemeConfig, ThemeConfigError, ThemeMode};
use meneau_ui::{Keymap, KeymapConfigError};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(feature = "render")]
use std::path::PathBuf;

enum Resource {
    Theme(ThemeConfig),
    Keymap(Keymap<String>),
    Catalog(Localizer),
    #[cfg(feature = "render")]
    Shader(ShaderSlot),
}

struct Entry {
    value: Resource,
    revision: AssetRevision,
    #[cfg(feature = "render")]
    path: PathBuf,
}

/// Installed resources and the most recent rejection per source. Keep this
/// in application state and call [`Self::apply`] at an update boundary.
/// A rejection never replaces an installed resource or advances its revision.
#[derive(Default)]
pub struct AssetRegistry {
    actions: BTreeSet<String>,
    active: BTreeMap<AssetId, Entry>,
    seen: BTreeMap<AssetId, u64>,
    diagnostics: BTreeMap<AssetId, ReloadDiagnostic>,
    #[cfg(feature = "render")]
    device: Option<ShaderDevice>,
    #[cfg(feature = "render")]
    pending_candidate: BTreeMap<AssetId, AssetChange>,
}

impl AssetRegistry {
    /// Creates an empty registry without a GPU or registered actions.
    pub fn new() -> Self {
        Self::default()
    }

    /// Allows this application action name in subsequent keymaps.
    pub fn register_action(&mut self, action: impl Into<String>) {
        self.actions.insert(action.into());
    }

    /// Last known good theme for this registration.
    pub fn theme(&self, id: AssetId) -> Option<&ThemeConfig> {
        match &self.active.get(&id)?.value {
            Resource::Theme(value) => Some(value),
            _ => None,
        }
    }

    /// Last known good keymap for this registration.
    pub fn keymap(&self, id: AssetId) -> Option<&Keymap<String>> {
        match &self.active.get(&id)?.value {
            Resource::Keymap(value) => Some(value),
            _ => None,
        }
    }

    /// Last known good catalog with its locale selected.
    pub fn localizer(&self, id: AssetId) -> Option<&Localizer> {
        match &self.active.get(&id)?.value {
            Resource::Catalog(value) => Some(value),
            _ => None,
        }
    }

    /// Last known good shader. While suspended its source remains available
    /// for recovery and rendering returns a device error.
    #[cfg(feature = "render")]
    pub fn shader(&self, id: AssetId) -> Option<&ShaderSlot> {
        match &self.active.get(&id)?.value {
            Resource::Shader(value) => Some(value),
            _ => None,
        }
    }

    /// Forwards a window device lifecycle event to every installed shader.
    /// Recovery uses the retained source without advancing the asset revision.
    /// The latest shader observed without a device is then retried. Only a
    /// successful new install advances its revision.
    /// Returns a diagnostic per failed rebuild. Other slots still recover.
    #[cfg(feature = "render")]
    pub fn set_device(&mut self, device: Option<ShaderDevice>) -> Vec<ReloadDiagnostic> {
        self.device = device;
        let mut errors = Vec::new();
        for (&asset, entry) in &mut self.active {
            if let Resource::Shader(slot) = &mut entry.value
                && let Err(error) = slot.set_device(self.device.clone())
            {
                let failure = shader_failure(error);
                errors.push(ReloadDiagnostic {
                    asset,
                    path: entry.path.clone(),
                    error: failure.error,
                    message: failure.message,
                    location: None,
                });
            }
        }
        if self.device.is_some() {
            for (asset, change) in std::mem::take(&mut self.pending_candidate) {
                if let ReloadOutcome::Rejected { .. } = self.install(change, true)
                    && let Some(error) = self.diagnostic(asset)
                {
                    errors.push(error.clone());
                }
            }
        }
        errors
    }

    /// Last successfully installed version, or none before first success.
    pub fn revision(&self, asset: AssetId) -> Option<AssetRevision> {
        self.active.get(&asset).map(|e| e.revision)
    }

    /// Most recent rejection, cleared by the next successful install.
    pub fn diagnostic(&self, asset: AssetId) -> Option<&ReloadDiagnostic> {
        self.diagnostics.get(&asset)
    }

    /// Validates and swaps exactly one resource. The worker's sequence is
    /// checked under its publication lock after preparation so a file edited
    /// during compilation cannot install an older result.
    pub fn apply(&mut self, change: AssetChange) -> ReloadOutcome {
        self.install(change, false)
    }

    fn install(&mut self, change: AssetChange, retry: bool) -> ReloadOutcome {
        let asset = change.asset;
        let source = change
            .content
            .as_ref()
            .map_err(|e| Failure::new(ReloadError::Io, e))
            .and_then(|bytes| {
                std::str::from_utf8(bytes)
                    .map_err(|e| Failure::new(ReloadError::InvalidEncoding, e))
            });
        let mut candidate = match source {
            Ok(text) => self.prepare(change.kind, text),
            Err(e) => Err(e),
        };
        let latest = change.latest.lock().unwrap_or_else(|e| e.into_inner());
        if *latest != change.sequence
            || self
                .seen
                .get(&asset)
                .is_some_and(|seq| *seq > change.sequence || (!retry && *seq == change.sequence))
        {
            candidate = Err(Failure::new(
                ReloadError::StaleCandidate,
                "newer or already consumed source",
            ));
        } else {
            self.seen.insert(asset, change.sequence);
            #[cfg(feature = "render")]
            if change.kind == AssetKind::Wgsl {
                if matches!(&candidate, Err(e) if e.error == ReloadError::UnsupportedBackend) {
                    self.pending_candidate.insert(asset, change.clone());
                } else {
                    self.pending_candidate.remove(&asset);
                }
            }
        }
        match candidate {
            Ok(value) => {
                let revision = AssetRevision(self.revision(asset).map_or(1, |r| r.0 + 1));
                self.diagnostics.remove(&asset);
                self.active.insert(
                    asset,
                    Entry {
                        value,
                        revision,
                        #[cfg(feature = "render")]
                        path: change.path,
                    },
                );
                ReloadOutcome::Applied { asset, revision }
            }
            Err(failure) => {
                let location = failure.offset.and_then(|offset| {
                    let prefix =
                        std::str::from_utf8(change.content.as_ref().ok()?.get(..offset)?).ok()?;
                    let line = 1 + prefix.matches('\n').count();
                    let column = 1 + prefix.rsplit('\n').next()?.chars().count();
                    Some((line, column))
                });
                let error = failure.error;
                self.diagnostics.insert(
                    asset,
                    ReloadDiagnostic {
                        asset,
                        path: change.path,
                        error,
                        message: failure.message,
                        location,
                    },
                );
                ReloadOutcome::Rejected {
                    asset,
                    retained_revision: self.revision(asset),
                    error,
                }
            }
        }
    }

    fn prepare(&self, kind: AssetKind, text: &str) -> Result<Resource, Failure> {
        match kind {
            AssetKind::Theme => {
                parse_theme(text)
                    .map(Resource::Theme)
                    .map_err(|error| match error {
                        ThemeConfigError::LowContrast(_) => {
                            Failure::new(ReloadError::ContrastViolation, error)
                        }
                        ThemeConfigError::TomlDe(e) => Failure::toml(&e),
                        _ => Failure::new(ReloadError::InvalidToml, error),
                    })
            }
            AssetKind::Keymap => {
                Keymap::from_toml(text, |action| self.actions.get(action).cloned())
                    .map(Resource::Keymap)
                    .map_err(|error| match error {
                        KeymapConfigError::UnknownAction { .. } => {
                            Failure::new(ReloadError::UnknownAction, error)
                        }
                        KeymapConfigError::DuplicateBinding { .. }
                        | KeymapConfigError::PrefixBinding { .. } => {
                            Failure::new(ReloadError::KeyConflict, error)
                        }
                        KeymapConfigError::Toml(e) => Failure::toml(&e),
                        _ => Failure::new(ReloadError::InvalidToml, error),
                    })
            }
            AssetKind::Catalog => catalog::parse(text).map(Resource::Catalog),
            #[cfg(feature = "render")]
            AssetKind::Wgsl => {
                let device = self.device.clone().ok_or_else(|| {
                    Failure::new(ReloadError::UnsupportedBackend, "no active shader device")
                })?;
                let mut slot = ShaderSlot::new(device);
                slot.reload(text).map_err(shader_failure)?;
                Ok(Resource::Shader(slot))
            }
            #[cfg(not(feature = "render"))]
            AssetKind::Wgsl => Err(Failure::new(
                ReloadError::UnsupportedBackend,
                "GPU feature disabled",
            )),
        }
    }
}

// Validate the merged patch for each reachable palette, including a
// mode-specific correction to a shared override.
fn parse_theme(source: &str) -> Result<ThemeConfig, ThemeConfigError> {
    let config = ThemeConfig::from_toml(source)?;
    for scheme in [SystemColorScheme::Dark, SystemColorScheme::Light] {
        let base = config.theme(scheme);
        let overrides = if base.mode() == ThemeMode::Dark {
            &config.dark_components
        } else {
            &config.light_components
        };
        for name in config.components.keys().chain(overrides.keys()) {
            let mut patch = config.patch(name).cloned().unwrap_or_default();
            if let Some(extra) = overrides.get(name) {
                for (token, color) in extra.iter() {
                    patch.insert(token, color);
                }
            }
            let mut theme = base;
            patch.apply_checked(&mut theme)?;
        }
    }
    Ok(config)
}

#[cfg(feature = "render")]
fn shader_failure(error: ShaderError) -> Failure {
    let code = match error {
        ShaderError::ShaderValidation(_) => ReloadError::ShaderValidation,
        ShaderError::DeviceChanged => ReloadError::DeviceChanged,
        ShaderError::StaleCandidate => ReloadError::StaleCandidate,
        _ => ReloadError::PipelineCreation,
    };
    Failure::new(code, error)
}
