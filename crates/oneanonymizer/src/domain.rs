//! Validated identities used after external inputs cross the SDK boundary.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PluginName(String);
impl FromStr for PluginName {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        ensure!(
            !value.is_empty()
                && value
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'),
            "invalid plugin name {value}"
        );
        Ok(Self(value.into()))
    }
}
impl TryFrom<String> for PluginName {
    type Error = anyhow::Error;
    fn try_from(value: String) -> Result<Self> {
        value.parse()
    }
}
impl From<PluginName> for String {
    fn from(value: PluginName) -> Self {
        value.0
    }
}
impl fmt::Display for PluginName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Clone)]
pub struct DiffBase(String);
impl FromStr for DiffBase {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        ensure!(
            !value.is_empty() && !value.starts_with('-') && !value.contains('\0'),
            "invalid diff base"
        );
        Ok(Self(value.into()))
    }
}

impl AsRef<str> for PluginName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}
impl AsRef<str> for DiffBase {
    fn as_ref(&self) -> &str {
        &self.0
    }
}
