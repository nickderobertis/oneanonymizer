//! Layered settings, with provenance retained for config show.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedSetting {
    pub value: Value,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub values: BTreeMap<String, ResolvedSetting>,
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
        let fields = members
            .as_object()
            .context("configuration sections must be mappings")?;
        for field in fields.keys() {
            if !SETTING_KEYS.contains(&format!("{section}.{field}").as_str()) {
                bail!("unknown setting {section}.{field}");
            }
        }
    }
    Ok(value)
}

/// Resolve all settings from flag, environment, project, user, then default.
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
    let user_path = user_dir.join("oneanonymizer/config.yaml");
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
                .unwrap_or_else(|| home().join(".local/share"))
                .join("oneanonymizer")
        ),
        json!(user_dir.join("privateterms")),
        json!([]),
    ];
    let mut values = BTreeMap::new();
    for (key, default) in SETTING_KEYS.iter().zip(defaults) {
        let parts: Vec<_> = key.split('.').collect();
        let env_key = format!("ONEANONYMIZER_{}", key.replace('.', "_").to_uppercase());
        let env_value = std::env::var(&env_key)
            .ok()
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
            (v.clone(), "flag".into())
        } else if let Some(v) = env_value {
            (v, env_key)
        } else if let Some(v) = project.pointer(&format!("/{}/{}", parts[0], parts[1])) {
            (v.clone(), project_path.display().to_string())
        } else if let Some(v) = user.pointer(&format!("/{}/{}", parts[0], parts[1])) {
            (v.clone(), user_path.display().to_string())
        } else {
            (default, "default".into())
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
        values.insert((*key).into(), ResolvedSetting { value, source });
    }
    Ok(Settings { values })
}

impl Settings {
    pub(crate) fn path(&self, key: &str, root: &Path) -> PathBuf {
        let raw = self.values[key].value.as_str().unwrap_or_default();
        let path = if raw == "~" {
            home()
        } else if let Some(tail) = raw.strip_prefix("~/") {
            home().join(tail)
        } else {
            PathBuf::from(raw)
        };
        if path.is_absolute() {
            path
        } else {
            root.join(path)
        }
    }
    pub(crate) fn paths(&self, key: &str, root: &Path) -> Vec<PathBuf> {
        self.values[key]
            .value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|p| {
                if let Some(tail) = p.strip_prefix("~/") {
                    home().join(tail)
                } else {
                    root.join(p)
                }
            })
            .collect()
    }
    pub(crate) fn timeout(&self) -> u64 {
        self.values["plugins.timeout_secs"]
            .value
            .as_u64()
            .unwrap_or(120)
    }
}
