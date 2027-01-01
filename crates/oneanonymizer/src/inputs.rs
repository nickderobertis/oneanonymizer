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
    /// Files, and directories whose regular files are read: links, devices and whatever else is
    /// no regular file are passed over in them, as are ignored files and `.git`.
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

fn git_diff(root: &Path, base: &crate::DiffBase, path: Option<&str>) -> Result<String> {
    let mut command = Command::new("git");
    command.args([
        "--literal-pathspecs",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
    ]);
    if path.is_some() {
        command.arg("--unified=0");
    } else {
        command.args(["--name-only", "-z"]);
    }
    command.arg(base.as_ref()).arg("--");
    if let Some(path) = path {
        command.arg(path);
    }
    let output = command.current_dir(root).output()?;
    ensure!(
        output.status.success(),
        "git diff failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

/// The path a walked directory's files are reported under: relative to the
/// repository root whenever the directory is inside it. The two are compared
/// by their resolved locations as well as their spelling, because a root from
/// Git and a directory from the working directory can name one place
/// differently (a symlinked temporary directory, a Windows short name).
fn directory_source(root: &Path, directory: &Path) -> PathBuf {
    if let Ok(tail) = directory.strip_prefix(root) {
        return tail.to_path_buf();
    }
    if let (Ok(root), Ok(resolved)) = (root.canonicalize(), directory.canonicalize())
        && let Ok(tail) = resolved.strip_prefix(&root)
    {
        return tail.to_path_buf();
    }
    directory.to_path_buf()
}

pub fn read_inputs(root: &Path, options: &InputOptions) -> Result<Vec<Input>> {
    let mut inputs = Vec::new();
    if let Some(base) = &options.git_diff {
        let paths = git_diff(root, base, None)?;
        let header = regex::Regex::new(r"^@@ .* \+(\d+)")?;
        for path in paths.split('\0').filter(|path| !path.is_empty()) {
            let diff = git_diff(root, base, Some(path))?;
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
        leaves(
            &crate::strict_json::parse(&text)?,
            String::new(),
            &mut inputs,
        );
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
            let reported = directory_source(root, &full);
            for entry in ignore::WalkBuilder::new(&full).hidden(false).build() {
                let entry = entry?;
                if entry.file_type().is_some_and(|t| t.is_file())
                    && !entry.path().components().any(|c| c.as_os_str() == ".git")
                {
                    // The directory can list a regular file where a device is mounted over it. One
                    // that cannot be asked what it is may hold text, so it is read and that error
                    // ends the run.
                    if std::fs::metadata(entry.path()).is_ok_and(|m| !m.is_file()) {
                        continue;
                    }
                    inputs.push(Input {
                        source: Source::Path(
                            reported.join(entry.path().strip_prefix(&full).unwrap_or(entry.path())),
                        ),
                        text: std::fs::read_to_string(entry.path())
                            .with_context(|| format!("reading {}", entry.path().display()))?,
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
