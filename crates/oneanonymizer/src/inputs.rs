//! Input adapters retain independent source coordinate systems.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, Serialize)]
pub struct Input {
    pub source: Source,
    pub text: String,
    pub line: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Path(PathBuf),
    JsonPointer(Vec<String>),
    Stdin,
}
impl Source {
    pub fn as_str(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Path(path) => path.to_string_lossy(),
            Self::Stdin => "<stdin>".into(),
            Self::JsonPointer(parts) => parts
                .iter()
                .map(|p| format!("/{}", p.replace('~', "~0").replace('/', "~1")))
                .collect::<String>()
                .into(),
        }
    }
}
impl From<&str> for Source {
    fn from(value: &str) -> Self {
        if value == "<stdin>" {
            Self::Stdin
        } else {
            Self::Path(value.into())
        }
    }
}
impl PartialEq<str> for Source {
    fn eq(&self, value: &str) -> bool {
        match self {
            Self::Path(path) => path == Path::new(value),
            _ => self.as_str() == value,
        }
    }
}
impl PartialEq<&str> for Source {
    fn eq(&self, value: &&str) -> bool {
        self == *value
    }
}
impl PartialEq<Source> for String {
    fn eq(&self, value: &Source) -> bool {
        value == self.as_str()
    }
}
impl Serialize for Source {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.as_str())
    }
}

#[derive(Debug, Default, Clone)]
pub struct InputOptions {
    pub paths: Vec<PathBuf>,
    pub git_diff: Option<crate::DiffBase>,
    // llmlint: ignore[invalid_states_unrepresentable] The fixed public SDK InputOptions signature represents JSON stdin with the documented dash path; the boundary validates supplied stdin before reading (c52).
    pub json: Option<PathBuf>,
    pub stdin: Option<String>,
}

pub fn repository_root(directory: &Path) -> Result<PathBuf> {
    let output = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(directory)
        .output()?;
    if output.status.success() {
        Ok(PathBuf::from(String::from_utf8(output.stdout)?.trim()))
    } else {
        Ok(directory.canonicalize()?)
    }
}

pub fn read_inputs(root: &Path, options: &InputOptions) -> Result<Vec<Input>> {
    let mut inputs = Vec::new();
    if let Some(base) = &options.git_diff {
        let output = Command::new("git")
            .args([
                "diff",
                "--name-only",
                "-z",
                "--no-ext-diff",
                "--no-textconv",
                base.as_ref(),
                "--",
            ])
            .current_dir(root)
            .output()?;
        ensure!(
            output.status.success(),
            "git diff failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let paths = String::from_utf8(output.stdout)?;
        let header = regex::Regex::new(r"^@@ .* \+(\d+)")?;
        for path in paths.split('\0').filter(|path| !path.is_empty()) {
            let output = Command::new("git")
                .args([
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--unified=0",
                    base.as_ref(),
                    "--",
                    path,
                ])
                .current_dir(root)
                .output()?;
            ensure!(
                output.status.success(),
                "git diff failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let diff = String::from_utf8(output.stdout)?;
            let mut line_number = None;
            for line in diff.lines() {
                if let Some(capture) = header.captures(line) {
                    line_number = Some(capture[1].parse::<usize>()?);
                } else if let Some(number) = &mut line_number {
                    if let Some(text) = line.strip_prefix('+') {
                        inputs.push(Input {
                            source: Source::Path(path.into()),
                            text: text.into(),
                            line: Some(*number),
                        });
                        *number += 1;
                    } else if line.starts_with(' ') {
                        *number += 1;
                    }
                }
            }
        }
    }
    if let Some(path) = &options.json {
        let text = if path.as_os_str() == "-" {
            options.stdin.clone().context("JSON stdin missing")?
        } else {
            std::fs::read_to_string(root.join(path))?
        };
        fn leaves(value: &serde_json::Value, pointer: String, inputs: &mut Vec<Input>) {
            match value {
                serde_json::Value::String(text) => inputs.push(Input {
                    source: Source::JsonPointer(
                        pointer
                            .split('/')
                            .skip(1)
                            .map(|s| s.replace("~1", "/").replace("~0", "~"))
                            .collect(),
                    ),
                    text: text.clone(),
                    line: None,
                }),
                serde_json::Value::Array(items) => {
                    for (index, item) in items.iter().enumerate() {
                        leaves(item, format!("{pointer}/{index}"), inputs);
                    }
                }
                serde_json::Value::Object(items) => {
                    for (key, item) in items {
                        leaves(
                            item,
                            format!("{pointer}/{}", key.replace('~', "~0").replace('/', "~1")),
                            inputs,
                        );
                    }
                }
                _ => {}
            }
        }
        leaves(&serde_json::from_str(&text)?, String::new(), &mut inputs);
    }
    for path in &options.paths {
        let full = root.join(path);
        if full.is_file() {
            inputs.push(Input {
                source: Source::Path(path.clone()),
                text: std::fs::read_to_string(&full)
                    .with_context(|| format!("reading {}", full.display()))?,
                line: None,
            });
        } else {
            ensure!(full.is_dir(), "unreadable input {}", full.display());
            for entry in ignore::WalkBuilder::new(&full).hidden(false).build() {
                let entry = entry?;
                if entry.file_type().is_some_and(|t| t.is_file())
                    && !entry.path().components().any(|c| c.as_os_str() == ".git")
                {
                    inputs.push(Input {
                        source: Source::Path(
                            entry
                                .path()
                                .strip_prefix(root)
                                .unwrap_or(entry.path())
                                .to_path_buf(),
                        ),
                        text: std::fs::read_to_string(entry.path())?,
                        line: None,
                    });
                }
            }
        }
    }
    if options.json.is_none()
        && let Some(text) = &options.stdin
    {
        inputs.push(Input {
            source: "<stdin>".into(),
            text: text.clone(),
            line: None,
        });
    }
    Ok(inputs)
}
