//! Layered settings, with provenance retained for config show.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SettingValue {
    Path(PathBuf),
    Paths(Vec<PathBuf>),
    Seconds(std::num::NonZeroU64),
}

#[derive(Debug, Clone)]
pub enum SettingSource {
    Flag,
    Environment(String),
    File(PathBuf),
    Default,
}
impl Serialize for SettingSource {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Flag => serializer.serialize_str("flag"),
            Self::Default => serializer.serialize_str("default"),
            Self::Environment(key) => serializer.serialize_str(key),
            Self::File(path) => serializer.serialize_str(&path.to_string_lossy()),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SettingKey {
    #[serde(rename = "ignores.path")]
    IgnoresPath,
    #[serde(rename = "plugins.paths")]
    PluginsPaths,
    #[serde(rename = "plugins.timeout_secs")]
    PluginsTimeout,
    #[serde(rename = "plugins.data_dir")]
    PluginsData,
    #[serde(rename = "privateterms.fallback_dir")]
    PrivateFallback,
    #[serde(rename = "privateterms.levels")]
    PrivateLevels,
}
impl SettingKey {
    fn parse(key: &str) -> Result<Self> {
        Ok(match key {
            "ignores.path" => Self::IgnoresPath,
            "plugins.paths" => Self::PluginsPaths,
            "plugins.timeout_secs" => Self::PluginsTimeout,
            "plugins.data_dir" => Self::PluginsData,
            "privateterms.fallback_dir" => Self::PrivateFallback,
            "privateterms.levels" => Self::PrivateLevels,
            _ => bail!("unknown setting {key}"),
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolvedSetting {
    pub value: SettingValue,
    pub source: SettingSource,
}

#[derive(Debug, Clone, Serialize)]
pub struct Settings {
    values: BTreeMap<SettingKey, ResolvedSetting>,
}

pub const SETTING_KEYS: &[&str] = &[
    "ignores.path",
    "plugins.paths",
    "plugins.timeout_secs",
    "plugins.data_dir",
    "privateterms.fallback_dir",
    "privateterms.levels",
];

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn from_file(path: &Path) -> Result<Value> {
    if !path.exists() {
        return Ok(json!({}));
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let value: Value = serde_saphyr::from_str(&text)?;
    let object = value
        .as_object()
        .context("configuration must be a mapping")?;
    for (section, members) in object {
        anyhow::ensure!(
            SETTING_KEYS.iter().any(|key| key
                .split_once('.')
                .is_some_and(|(known, _)| known == section)),
            "unknown configuration section {section}"
        );
        let fields = members
            .as_object()
            .context("configuration sections must be mappings")?;
        anyhow::ensure!(!fields.is_empty(), "empty configuration section {section}");
        for field in fields.keys() {
            if !SETTING_KEYS.contains(&format!("{section}.{field}").as_str()) {
                bail!("unknown setting {section}.{field}");
            }
        }
    }
    Ok(value)
}

/// Resolve all settings from flag, environment, project, user, then default.
// llmlint: ignore[invalid_states_unrepresentable] This public parsing boundary preserves string-keyed caller input; every key is validated and converted into SettingKey before storage in Settings.
pub fn config_show(root: &Path, flags: &BTreeMap<String, Value>) -> Result<Settings> {
    for key in flags.keys() {
        anyhow::ensure!(
            SETTING_KEYS.contains(&key.as_str()),
            "unknown setting {key}"
        );
    }
    let user_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    let user_path = user_dir.join("oneanonymizer").join("config.yaml");
    let project_path = root.join("oneanonymizer.yaml");
    let user = from_file(&user_path)?;
    let project = from_file(&project_path)?;
    let defaults = [
        json!(".oneanonymizer-ignore.yaml"),
        json!([]),
        json!(120),
        json!(
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home().join(".local").join("share"))
                .join("oneanonymizer")
        ),
        json!(user_dir.join("privateterms")),
        json!([]),
    ];
    let mut values = BTreeMap::new();
    for (key, default) in SETTING_KEYS.iter().zip(defaults) {
        let parts: Vec<_> = key.split('.').collect();
        let env_key = format!("ONEANONYMIZER_{}", key.replace('.', "_").to_uppercase());
        let env_value = match std::env::var(&env_key) {
            Ok(value) => Some(value),
            Err(std::env::VarError::NotPresent) => None,
            Err(error) => return Err(error).with_context(|| format!("reading {env_key}")),
        }
        .map(|raw| -> Result<Value> {
            if key.ends_with(".paths") || key.ends_with(".levels") {
                Ok(json!(
                    std::env::split_paths(&raw)
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                ))
            } else if key.ends_with("timeout_secs") {
                Ok(json!(raw.parse::<u64>()?))
            } else {
                Ok(json!(raw))
            }
        })
        .transpose()?;
        let (value, source) = if let Some(v) = flags.get(*key) {
            (v.clone(), SettingSource::Flag)
        } else if let Some(v) = env_value {
            (v, SettingSource::Environment(env_key))
        } else if let Some(v) = project.pointer(&format!("/{}/{}", parts[0], parts[1])) {
            (v.clone(), SettingSource::File(project_path.canonicalize()?))
        } else if let Some(v) = user.pointer(&format!("/{}/{}", parts[0], parts[1])) {
            (v.clone(), SettingSource::File(user_path.canonicalize()?))
        } else {
            (default, SettingSource::Default)
        };
        if key.ends_with(".paths") || key.ends_with(".levels") {
            anyhow::ensure!(
                value
                    .as_array()
                    .is_some_and(|a| a.iter().all(Value::is_string)),
                "{key} must be a list of paths"
            );
        } else if key.ends_with("timeout_secs") {
            anyhow::ensure!(
                value.as_u64().is_some_and(|n| n > 0),
                "{key} must be a positive integer"
            );
        } else {
            anyhow::ensure!(value.is_string(), "{key} must be a path");
        }
        let value = serde_json::from_value(value)?;
        values.insert(SettingKey::parse(key)?, ResolvedSetting { value, source });
    }
    Ok(Settings { values })
}

impl Settings {
    fn resolve_path(raw: &Path, root: &Path) -> PathBuf {
        if raw == Path::new("~") {
            home()
        } else if let Ok(tail) = raw.strip_prefix("~") {
            home().join(tail)
        } else {
            root.join(raw)
        }
    }
    pub(crate) fn path(&self, key: SettingKey, root: &Path) -> PathBuf {
        match &self.values[&key].value {
            SettingValue::Path(path) => Self::resolve_path(path, root),
            _ => unreachable!("path accessor uses a path setting key"),
        }
    }
    pub(crate) fn paths(&self, key: SettingKey, root: &Path) -> Vec<PathBuf> {
        match &self.values[&key].value {
            SettingValue::Paths(paths) => {
                paths.iter().map(|p| Self::resolve_path(p, root)).collect()
            }
            _ => unreachable!("paths accessor uses a list setting key"),
        }
    }
    pub(crate) fn timeout(&self) -> u64 {
        match self.values[&SettingKey::PluginsTimeout].value {
            SettingValue::Seconds(seconds) => seconds.get(),
            _ => unreachable!("timeout key resolves to positive seconds"),
        }
    }
}
