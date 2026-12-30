//! The record file: one JSON object a line, only ever added to, so that a stopped or a
//! concurrent command loses nothing another one stored.
use super::{
    PortionId, PortionSize, ReviewFinding,
    git::Oid,
    layout::{Span, check_words},
    text::{Key, digest},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    num::NonZeroUsize,
    path::{Path, PathBuf},
};

const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Division {
    schema_version: u32,
    pub(super) parts: NonZeroUsize,
    pub(super) portion_size: PortionSize,
}
impl Division {
    pub(super) fn new(parts: NonZeroUsize, portion_size: PortionSize) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            parts,
            portion_size,
        }
    }
}

/// A digest of 128 bits, written as text: a JSON number holds no more than 64.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(super) struct Digest(pub(super) Key);
impl TryFrom<String> for Digest {
    type Error = std::num::ParseIntError;
    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        Key::from_str_radix(&value, 16).map(Self)
    }
}
impl From<Digest> for String {
    fn from(value: Digest) -> Self {
        format!("{:032x}", value.0)
    }
}

/// A text of the range, and the first commit that holds it. `path` is the path's number,
/// counted from 1 through the record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Text {
    Message { commit: Oid, message: Digest },
    Path { path: usize, commit: Oid },
    File { path: usize, commit: Oid, blob: Oid },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Piece {
    /// The text's place in its extension's `texts`.
    pub(super) text: usize,
    pub(super) span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Portion {
    pub(super) id: PortionId,
    pub(super) part: usize,
    pub(super) characters: usize,
    pub(super) words: usize,
    pub(super) pieces: Vec<Piece>,
}

/// What one `start` added: the range it was given and the portions that were new in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Extension {
    pub(super) base: Oid,
    pub(super) head: Oid,
    /// The paths it gave a number, by the digests of their bytes.
    pub(super) paths: Vec<Digest>,
    pub(super) texts: Vec<Text>,
    pub(super) portions: Vec<Portion>,
    /// Of every portion's id and part, which shows a portion taken out afterwards.
    pub(super) seal: Digest,
}

pub(super) fn seal(portions: &[Portion]) -> Digest {
    let listed: String = portions
        .iter()
        .map(|portion| format!("{} {}\n", portion.id, portion.part))
        .collect();
    Digest(digest(&[listed.as_bytes()]))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Done {
    portion: PortionId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    findings: Vec<ReviewFinding>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Event {
    Extension(Extension),
    Done(Done),
}

#[derive(Debug)]
pub(super) struct Record {
    path: PathBuf,
    pub(super) division: Division,
    pub(super) extensions: Vec<Extension>,
    pub(super) read: HashSet<PortionId>,
    done: Vec<Done>,
    /// How much of the file is whole lines; a command that was stopped can leave more.
    whole: u64,
}

impl Record {
    pub(super) fn new(path: &Path, division: Division) -> Self {
        Self {
            path: path.into(),
            division,
            extensions: Vec::new(),
            read: HashSet::new(),
            done: Vec::new(),
            whole: 0,
        }
    }

    /// The record with every portion compared with its id.
    pub(super) fn load(path: &Path) -> Result<Self> {
        let record = Self::load_to_read(path)?;
        record.are_unchanged(record.portions())?;
        Ok(record)
    }

    /// The record for a command that is about one portion, and compares that one alone.
    pub(super) fn load_to_read(path: &Path) -> Result<Self> {
        let mut file = File::open(path).with_context(|| {
            format!(
                "reading the record {}. Next: make it with `oneanonymizer review start`",
                path.display()
            )
        })?;
        file.lock_shared()?;
        Self::read_from(path, &mut file)
    }

    fn read_from(path: &Path, file: &mut File) -> Result<Self> {
        let mut content = Vec::new();
        file.read_to_end(&mut content)?;
        Self::parse(path, &content).with_context(|| {
            format!(
                "{} is no review record this version reads. Next: restore it, or start a new one",
                path.display()
            )
        })
    }

    fn parse(path: &Path, content: &[u8]) -> Result<Self> {
        let whole = memchr::memrchr(b'\n', content).map_or(0, |last| last + 1);
        let mut lines = content[..whole].split_inclusive(|b| *b == b'\n');
        let division: Division = serde_json::from_slice(lines.next().context("it is empty")?)?;
        ensure!(
            division.schema_version == SCHEMA_VERSION,
            "its schema version is {}",
            division.schema_version
        );
        let mut record = Self {
            whole: whole as u64,
            ..Self::new(path, division)
        };
        for line in lines {
            match serde_json::from_slice(line)? {
                Event::Extension(extension) => record.extend(extension)?,
                Event::Done(done) => record.mark(done),
            }
        }
        let held: HashSet<_> = record.portions().map(|(_, portion)| &portion.id).collect();
        ensure!(
            record.read.iter().all(|portion| held.contains(portion)),
            "it marks a portion read that it lacks"
        );
        Ok(record)
    }

    fn extend(&mut self, extension: Extension) -> Result<()> {
        let paths = self.paths().len() + extension.paths.len();
        let numbered = extension.texts.iter().all(|text| match text {
            Text::Message { .. } => true,
            Text::Path { path, .. } | Text::File { path, .. } => (1..=paths).contains(path),
        });
        let placed = extension.portions.iter().all(|portion| {
            (1..=self.division.parts.get()).contains(&portion.part)
                && portion
                    .pieces
                    .iter()
                    .all(|piece| piece.text < extension.texts.len())
        });
        ensure!(numbered && placed, "it names a path, text or part it lacks");
        self.extensions.push(extension);
        Ok(())
    }

    /// Refuses portions that hold other than what they were made with. An id is of every
    /// object, line and byte its portion names.
    pub(super) fn are_unchanged<'a>(
        &self,
        portions: impl IntoIterator<Item = (&'a Extension, &'a Portion)>,
    ) -> Result<()> {
        let paths = self.paths();
        for (added, portion) in portions {
            let counts = (portion.words, portion.characters);
            ensure!(
                portion_id(&portion.pieces, counts, &added.texts, &paths)? == portion.id,
                "{} changed what portion {} holds. Next: restore it, or start a new one",
                self.path.display(),
                portion.id
            );
        }
        Ok(())
    }

    fn mark(&mut self, done: Done) {
        self.read.insert(done.portion.clone());
        self.done.push(done);
    }

    /// The paths by their numbers, the first at 0.
    pub(super) fn paths(&self) -> Vec<Digest> {
        self.extensions
            .iter()
            .flat_map(|added| added.paths.iter().copied())
            .collect()
    }

    pub(super) fn portions(&self) -> impl Iterator<Item = (&Extension, &Portion)> {
        self.extensions
            .iter()
            .flat_map(|added| added.portions.iter().map(move |portion| (added, portion)))
    }

    pub(super) fn is_read(&self, portion: &Portion) -> bool {
        self.read.contains(&portion.id)
    }

    pub(super) fn has_part(&self, part: usize) -> Result<()> {
        let parts = self.division.parts;
        ensure!(
            (1..=parts.get()).contains(&part),
            "{} has no part {part}: its parts are 1 to {parts}",
            self.path.display()
        );
        Ok(())
    }

    /// Refuses a record that lacks a portion its division made.
    pub(super) fn is_whole(&self) -> Result<()> {
        for added in &self.extensions {
            ensure!(
                seal(&added.portions) == added.seal,
                "{} lacks a portion its division made, so it cannot say what a part holds. \
                 Next: restore it, or start a new record",
                self.path.display()
            );
        }
        Ok(())
    }

    pub(super) fn findings(self) -> Vec<ReviewFinding> {
        self.done
            .into_iter()
            .flat_map(|done| done.findings)
            .collect()
    }

    /// Stores `extension`, computed from this record as it was loaded.
    pub(super) fn store(mut self, extension: Extension) -> Result<Self> {
        if self.whole == 0 {
            let mut content = serde_json::to_vec(&self.division)?;
            content.push(b'\n');
            serde_json::to_writer(&mut content, &Event::Extension(extension.clone()))?;
            content.push(b'\n');
            let directory = match self.path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent,
                _ => Path::new("."),
            };
            let mut file = tempfile::NamedTempFile::new_in(directory)
                .with_context(|| format!("writing in {}", directory.display()))?;
            file.write_all(&content)?;
            // The error would otherwise keep the temporary file, and it past the exit.
            let stored = file
                .persist_noclobber(&self.path)
                .map_err(|failed| failed.error);
            stored.with_context(|| {
                format!(
                    "writing the record {}. Next: run the command again if another one just \
                     made it",
                    self.path.display()
                )
            })?;
        } else {
            let (mut file, current) = Self::open_to_add(&self.path)?;
            ensure!(
                current.extensions == self.extensions,
                "another `review start` changed {} meanwhile. Next: run the command again",
                self.path.display()
            );
            current.append(&mut file, &Event::Extension(extension.clone()))?;
            // Portions may have been marked read since this one was loaded.
            self = current;
        }
        self.extend(extension)?;
        Ok(self)
    }

    /// The record's file, locked until it is dropped, and what it holds under that lock.
    fn open_to_add(path: &Path) -> Result<(File, Self)> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .with_context(|| format!("opening the record {}", path.display()))?;
        file.lock()?;
        let record = Self::read_from(path, &mut file)?;
        Ok((file, record))
    }

    pub(super) fn finish(
        path: &Path,
        portion: &PortionId,
        words: &str,
        findings: Vec<ReviewFinding>,
    ) -> Result<()> {
        let (mut file, record) = Self::open_to_add(path)?;
        let Some((added, found)) = record.portions().find(|(_, held)| held.id == *portion) else {
            bail!("{} has no portion {portion}", path.display());
        };
        record.are_unchanged([(added, found)])?;
        ensure!(
            words
                .split_whitespace()
                .eq(check_words(portion, found.words)),
            "these are not the check words of portion {portion}, all of them in order. Next: \
             read the portion again to its end, and give each [check word ...] it shows"
        );
        // A caller that never saw the first answer may repeat the command.
        let stored: Vec<_> = record
            .done
            .iter()
            .filter(|done| done.portion == *portion)
            .flat_map(|done| &done.findings)
            .collect();
        let findings: Vec<_> = findings
            .into_iter()
            .filter(|finding| !stored.contains(&finding))
            .collect();
        if record.is_read(found) && findings.is_empty() {
            return Ok(());
        }
        record.append(
            &mut file,
            &Event::Done(Done {
                portion: portion.clone(),
                findings,
            }),
        )
    }

    fn append(&self, file: &mut File, event: &Event) -> Result<()> {
        let mut line = serde_json::to_vec(event)?;
        line.push(b'\n');
        file.set_len(self.whole)?;
        file.seek(SeekFrom::End(0))?;
        file.write_all(&line)?;
        Ok(file.sync_data()?)
    }
}

/// The id of a portion with these pieces, and this many check words and characters.
pub(super) fn portion_id(
    pieces: &[Piece],
    counts: (usize, usize),
    texts: &[Text],
    paths: &[Digest],
) -> Result<PortionId> {
    let mut named = serde_json::to_vec(&counts)?;
    for piece in pieces {
        let text = texts.get(piece.text).context("a piece without its text")?;
        let path = match text {
            Text::Message { .. } => None,
            Text::Path { path, .. } | Text::File { path, .. } => paths.get(path - 1),
        };
        serde_json::to_writer(&mut named, &(text, path, &piece.span))?;
    }
    String::from(Digest(digest(&[&named])))[..16].parse()
}
