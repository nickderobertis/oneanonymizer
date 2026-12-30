//! What a range holds, read from the repository with Git's plumbing and never from a network.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

/// The full id of a Git object.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Oid(Box<str>);
impl std::fmt::Display for Oid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl TryFrom<String> for Oid {
    type Error = anyhow::Error;
    fn try_from(value: String) -> Result<Self> {
        ensure!(
            matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit()),
            "not a Git object id"
        );
        Ok(Self(value.into()))
    }
}
impl From<Oid> for String {
    fn from(value: Oid) -> Self {
        value.0.into()
    }
}
impl Oid {
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
    pub(super) fn short(&self) -> &str {
        &self.0[..12]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Entry {
    Blob(Oid),
    Submodule,
}

pub(super) struct Change {
    pub(super) path: Vec<u8>,
    pub(super) entry: Entry,
}

pub(super) struct Repository {
    root: PathBuf,
}
impl Repository {
    pub(super) fn at(root: &Path) -> Self {
        Self { root: root.into() }
    }

    fn git(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            // A partial clone would otherwise fetch an object it lacks.
            .args(["-c", "protocol.allow=never"])
            .args(arguments)
            .current_dir(&self.root)
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1");
        command
    }

    fn output(&self, arguments: &[&str]) -> Result<Vec<u8>> {
        let output = self.git(arguments).output().context("running git")?;
        ensure!(
            output.status.success(),
            "git {} failed: {}",
            arguments[0],
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(output.stdout)
    }

    pub(super) fn commit(&self, revision: &str) -> Result<Oid> {
        let commit = format!("{revision}^{{commit}}");
        let output = self
            .output(&["rev-parse", "--verify", "--end-of-options", &commit])
            .with_context(|| format!("{revision} names no commit of this repository"))?;
        String::from_utf8(output)?.trim().to_owned().try_into()
    }

    /// The commits of `base..head`, each after its parents.
    pub(super) fn commits(&self, base: &Oid, head: &Oid) -> Result<Vec<Oid>> {
        let range = format!("{}..{}", base.as_str(), head.as_str());
        String::from_utf8(self.output(&["rev-list", "--topo-order", "--reverse", &range, "--"])?)?
            .lines()
            .map(|line| line.to_owned().try_into())
            .collect()
    }

    pub(super) fn is_ancestor(&self, ancestor: &Oid, of: &Oid) -> Result<bool> {
        let status = self
            .git(&[
                "merge-base",
                "--is-ancestor",
                ancestor.as_str(),
                of.as_str(),
            ])
            .stderr(Stdio::null())
            .status()
            .context("running git")?;
        Ok(status.success())
    }

    /// The file versions each commit adds or changes: of a merge, those no parent holds.
    pub(super) fn changes(&self, commits: &[Oid]) -> Result<Vec<Vec<Change>>> {
        let mut child = self
            .git(&[
                "diff-tree",
                "--stdin",
                "--always",
                "--root",
                "-r",
                "-c",
                "-z",
                "--raw",
                "--no-renames",
                "--no-abbrev",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("running git")?;
        let mut input = child.stdin.take().context("git takes no input")?;
        let mut output = BufReader::new(child.stdout.take().context("git gives no output")?);
        let mut changes: Vec<Vec<Change>> = Vec::with_capacity(commits.len());
        std::thread::scope(|scope| -> Result<()> {
            let writer = scope.spawn(move || {
                commits
                    .iter()
                    .try_for_each(|commit| writeln!(input, "{}", commit.as_str()))
            });
            while let Some(field) = field(&mut output)? {
                if !field.starts_with(b":") {
                    changes.push(Vec::new());
                    continue;
                }
                let path = self::field(&mut output)?.context("git named no path")?;
                if let Some(entry) = result(std::str::from_utf8(&field)?)? {
                    changes
                        .last_mut()
                        .context("git named no commit")?
                        .push(Change { path, entry });
                }
            }
            writer
                .join()
                .map_err(|_| anyhow::anyhow!("writing to git failed"))??;
            Ok(())
        })?;
        ensure!(
            child.wait()?.success() && changes.len() == commits.len(),
            "git diff-tree did not read every commit"
        );
        Ok(changes)
    }

    /// Every path of a commit's tree.
    pub(super) fn tree(&self, commit: &Oid) -> Result<HashMap<Vec<u8>, Entry>> {
        let listed = self.output(&["ls-tree", "-r", "-z", "--full-tree", commit.as_str()])?;
        let mut tree = HashMap::new();
        for entry in listed.split(|b| *b == 0).filter(|e| !e.is_empty()) {
            let tab = entry
                .iter()
                .position(|b| *b == b'\t')
                .context("git named no path")?;
            let fields: Vec<_> = std::str::from_utf8(&entry[..tab])?.split(' ').collect();
            ensure!(fields.len() == 3, "git ls-tree answered unreadably");
            tree.insert(entry[tab + 1..].to_vec(), entry_of(fields[0], fields[2])?);
        }
        Ok(tree)
    }

    pub(super) fn objects(&self) -> Result<Objects> {
        let mut child = self
            .git(&["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("running git")?;
        Ok(Objects {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().context("git gives no output")?),
            waited: Duration::ZERO,
            child,
        })
    }
}

fn field(output: &mut impl BufRead) -> Result<Option<Vec<u8>>> {
    let mut field = Vec::new();
    output.read_until(0, &mut field)?;
    Ok((field.pop() == Some(0)).then_some(field))
}

/// What a raw diff line leaves at its path; nothing for a deletion. A merge's line starts
/// with one colon, and gives one mode and one id, for each parent before those of the result.
fn result(line: &str) -> Result<Option<Entry>> {
    let fields: Vec<_> = line.trim_start_matches(':').split(' ').collect();
    let parents = line.len() - line.trim_start_matches(':').len();
    ensure!(
        fields.len() == 2 * parents + 3,
        "git diff-tree answered unreadably"
    );
    if fields[parents] == "000000" {
        return Ok(None);
    }
    entry_of(fields[parents], fields[2 * parents + 1]).map(Some)
}

fn entry_of(mode: &str, oid: &str) -> Result<Entry> {
    Ok(if mode == "160000" {
        Entry::Submodule
    } else {
        Entry::Blob(oid.to_owned().try_into()?)
    })
}

/// One `git cat-file` that answers for one object after another.
pub(super) struct Objects {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    waited: Duration,
}
impl Objects {
    /// How long its answers have taken so far.
    pub(super) fn waited(&self) -> Duration {
        self.waited
    }

    /// An object's content, or nothing when the repository no longer has it.
    pub(super) fn find(&mut self, oid: &Oid) -> Result<Option<Vec<u8>>> {
        let asked = Instant::now();
        let answer = self.ask(oid);
        self.waited += asked.elapsed();
        answer
    }

    fn ask(&mut self, oid: &Oid) -> Result<Option<Vec<u8>>> {
        let input = self.input.as_mut().context("git has stopped")?;
        writeln!(input, "{}", oid.as_str())?;
        input.flush()?;
        let mut answer = String::new();
        self.output.read_line(&mut answer)?;
        let fields: Vec<_> = answer.trim_end().split(' ').collect();
        match fields[..] {
            [_, "missing"] => Ok(None),
            [_, _, size] => {
                let size: usize = size.parse().context("git cat-file answered unreadably")?;
                let mut content = vec![0; size + 1];
                self.output.read_exact(&mut content)?;
                content.pop();
                Ok(Some(content))
            }
            _ => bail!(
                "git could not read object {} here, and nothing is fetched. Next: fetch the \
                 range's objects, then run the command again",
                oid.as_str()
            ),
        }
    }

    pub(super) fn read(&mut self, oid: &Oid) -> Result<Vec<u8>> {
        self.find(oid)?.with_context(|| {
            format!(
                "the repository has no object {}. Next: run this in a repository that holds \
                 the whole range",
                oid.as_str()
            )
        })
    }

    pub(super) fn message(&mut self, commit: &Oid) -> Result<Vec<u8>> {
        let raw = self.read(commit)?;
        let start = raw
            .windows(2)
            .position(|pair| pair == b"\n\n")
            .map_or(raw.len(), |blank| blank + 2);
        Ok(raw[start..].to_vec())
    }
}
impl Drop for Objects {
    fn drop(&mut self) {
        self.input = None;
        // Reaps the process; its answers were each checked when they were read.
        let _ = self.child.wait();
    }
}
