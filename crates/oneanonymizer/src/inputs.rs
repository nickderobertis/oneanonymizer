//! Input adapters retain independent source coordinate systems.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Input {
    pub source: String,
    pub text: String,
    pub line: Option<usize>,
}

#[derive(Debug, Default, Clone)]
pub struct InputOptions {
    pub paths: Vec<PathBuf>,
    pub git_diff: Option<String>,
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
        ensure!(
            !base.starts_with('-') && !base.contains('\0'),
            "invalid diff base"
        );
        let output = Command::new("git")
            .args([
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--unified=0",
                base,
                "--",
            ])
            .current_dir(root)
            .output()?;
        ensure!(
            output.status.success(),
            "git diff failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let diff = String::from_utf8(output.stdout)?;
        let header = regex::Regex::new(r"^@@ .* \+(\d+)")?;
        let mut source = String::new();
        let mut line_number = 0;
        for line in diff.lines() {
            if let Some(path) = line.strip_prefix("+++ b/") {
                source = path.into();
            } else if let Some(c) = header.captures(line) {
                line_number = c[1].parse()?;
            } else if let Some(text) = line.strip_prefix('+') {
                inputs.push(Input {
                    source: source.clone(),
                    text: text.into(),
                    line: Some(line_number),
                });
                line_number += 1;
            } else if line.starts_with(' ') {
                line_number += 1;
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
                    source: pointer,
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
                source: path.to_string_lossy().into_owned(),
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
                        source: entry
                            .path()
                            .strip_prefix(root)
                            .unwrap_or(entry.path())
                            .to_string_lossy()
                            .into_owned(),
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
