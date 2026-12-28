//! User settings. Unknown or missing fields fall back to safe defaults, so an
//! older or newer file never stops the app from starting.

use std::{collections::BTreeMap, io, path::Path};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub provider: ProviderChoice,
    pub model: ModelChoice,
    pub speed: ActionSpeed,
    pub shortcuts: Shortcuts,
    pub voice: VoiceSettings,
    /// Key: lower-case executable name, for example `keepassxc.exe`.
    pub app_rules: BTreeMap<String, AppRule>,
    pub custom_instructions: String,
    pub overlay: OverlaySettings,
    pub limits: Limits,
    pub history: bool,
    /// The user has read what is sent to the model provider, and agreed.
    pub privacy_accepted: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: ProviderChoice::ChatGptPlan,
            model: ModelChoice::Automatic,
            speed: ActionSpeed::Balanced,
            shortcuts: Shortcuts::default(),
            voice: VoiceSettings::default(),
            app_rules: BTreeMap::new(),
            custom_instructions: String::new(),
            overlay: OverlaySettings::default(),
            limits: Limits::default(),
            history: true,
            privacy_accepted: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProviderChoice {
    ChatGptPlan,
    OpenAiKey,
    OpenAiCompatible { base_url: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModelChoice {
    Automatic,
    Fast,
    Best,
    Specific { slug: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionSpeed {
    Deliberate,
    Balanced,
    Fast,
}

impl ActionSpeed {
    /// How long the target stays outlined before the click.
    pub const fn highlight_ms(self) -> u64 {
        match self {
            Self::Deliberate => 250,
            Self::Balanced => 120,
            Self::Fast => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shortcuts {
    pub open: String,
    pub stop: String,
    pub resume: String,
    pub push_to_talk: String,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            open: "ctrl+alt+space".into(),
            stop: "ctrl+alt+backspace".into(),
            resume: "ctrl+alt+enter".into(),
            push_to_talk: "ctrl+alt+v".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    pub enabled: bool,
    pub hands_free: bool,
    pub microphone: Option<String>,
    /// `en`, `bn`, `hi`, or `auto`.
    pub language: String,
    pub spoken_replies: bool,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hands_free: false,
            microphone: None,
            language: "en".into(),
            spoken_replies: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppRule {
    Allow,
    AskEveryTime,
    Never,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlaySettings {
    /// `None` means top centre.
    pub position: Option<(i32, i32)>,
    pub scale: f32,
    pub theme: Theme,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self { position: None, scale: 1.0, theme: Theme::System }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub model_calls_per_task: u32,
    pub minutes_per_task: u32,
    /// Only for an API key. `None` means no cap was set.
    pub daily_usd: Option<f64>,
}

impl Default for Limits {
    fn default() -> Self {
        Self { model_calls_per_task: 40, minutes_per_task: 10, daily_usd: None }
    }
}

impl Settings {
    /// A missing file gives the defaults. A damaged file is an error, so that
    /// the user's rules are never silently replaced.
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(self)?;
        write_atomic(path, &json)
    }
}

/// Writes a private file so that a crash leaves the old or the new content,
/// never half of one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no folder"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let result = options.open(&tmp).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    });
    if result.is_err() {
        // The write error is the one worth reporting.
        let _ = std::fs::remove_file(&tmp);
    }
    result?;
    // Makes the rename itself survive a power cut.
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("updraft-test-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn round_trips_and_accepts_partial_files() {
        let dir = temp();
        let path = dir.join("settings.json");
        assert_eq!(Settings::load(&path).unwrap(), Settings::default());
        let mut s = Settings::default();
        s.app_rules.insert("bank.exe".into(), AppRule::Never);
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), s);
        std::fs::write(&path, r#"{"history":false,"from_the_future":1}"#).unwrap();
        let partial = Settings::load(&path).unwrap();
        assert!(!partial.history && partial.limits == Limits::default());
        std::fs::write(&path, "{").unwrap();
        assert!(Settings::load(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp();
        let path = dir.join("f");
        write_atomic(&path, b"x").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
