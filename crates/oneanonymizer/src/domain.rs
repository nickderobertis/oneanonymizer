//! Validated identities used after external inputs cross the SDK boundary.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct StepId(String);
impl FromStr for StepId {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        value
            .parse::<PluginName>()
            .map_err(|_| anyhow::anyhow!("invalid step id {value}"))?;
        Ok(Self(value.into()))
    }
}
impl AsRef<str> for StepId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}
impl fmt::Display for StepId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RequestId(String);
impl RequestId {
    pub(crate) fn for_input(index: usize) -> Self {
        Self(index.to_string())
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone)]
pub(crate) struct VersionRange(Vec<u64>);
impl FromStr for VersionRange {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        let parts = value.split('.').collect::<Vec<_>>();
        ensure!(
            (1..=3).contains(&parts.len())
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())),
            "invalid plugin version range @{value}"
        );
        Ok(Self(
            parts
                .into_iter()
                .map(str::parse)
                .collect::<std::result::Result<_, _>>()?,
        ))
    }
}
impl VersionRange {
    pub(crate) fn matches(&self, version: &semver::Version) -> bool {
        self.0
            .iter()
            .zip([version.major, version.minor, version.patch])
            .all(|(expected, actual)| *expected == actual)
    }
}
impl fmt::Display for VersionRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, part) in self.0.iter().enumerate() {
            if i > 0 {
                write!(f, ".")?;
            }
            write!(f, "{part}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DetectorReference {
    pub(crate) name: PluginName,
    pub(crate) range: Option<VersionRange>,
}
impl FromStr for DetectorReference {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        let (name, range) = value
            .split_once('@')
            .map_or((value, None), |(n, r)| (n, Some(r)));
        Ok(Self {
            name: name.parse()?,
            range: range.map(str::parse).transpose()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct Label(String);
/// Ordered as its text is, so a map keyed by labels is searched by a finding's label.
impl std::borrow::Borrow<str> for Label {
    fn borrow(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Label {
    type Error = anyhow::Error;
    fn try_from(label: String) -> Result<Self> {
        ensure!(!label.is_empty(), "empty pattern label");
        Ok(Self(label))
    }
}
impl AsRef<str> for Label {
    fn as_ref(&self) -> &str {
        &self.0
    }
}
