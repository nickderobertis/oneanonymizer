//! The record file: one JSON object a line, only ever added to, so that a stopped or a
//! concurrent command loses nothing another one stored. Each portion has a line of its own,
//! which a command that is about one portion need not read in the others.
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
    ops::Range,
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
    /// The text's place in its portion's `texts`.
    pub(super) text: usize,
    pub(super) span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Portion {
    pub(super) id: PortionId,
    pub(super) part: usize,
    pub(super) characters: usize,
    // `Heading` is all that stands before this.
    pub(super) words: usize,
    pub(super) texts: Vec<Text>,
    pub(super) pieces: Vec<Piece>,
}
impl Portion {
    pub(super) fn new(
        part: usize,
        characters: usize,
        words: usize,
        texts: Vec<Text>,
        pieces: Vec<Piece>,
        paths: &[Digest],
    ) -> Result<Self> {
        Ok(Self {
            id: portion_id((words, characters), &texts, &pieces, paths)?,
            part,
            characters,
            words,
            texts,
            pieces,
        })
    }
}

/// A digest of every object, line and byte a portion names, and of its counts.
fn portion_id(
    counts: (usize, usize),
    texts: &[Text],
    pieces: &[Piece],
    paths: &[Digest],
) -> Result<PortionId> {
    let mut named = serde_json::to_vec(&counts)?;
    for piece in pieces {
        let text = texts.get(piece.text).context("a piece without its text")?;
        let path = match text {
            Text::Message { .. } => None,
            Text::Path { path, .. } | Text::File { path, .. } => Some(
                path.checked_sub(1)
                    .and_then(|place| paths.get(place))
                    .context("a text without its path")?,
            ),
        };
        serde_json::to_writer(&mut named, &(text, path, &piece.span))?;
    }
    String::from(Digest(digest(&[&named])))[..16].parse()
}

/// What a command reads of each portion it is not about.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Heading {
    id: PortionId,
    part: usize,
    characters: usize,
}
impl Heading {
    const LINE: &[u8] = b"{\"portion\":";

    fn of(line: &[u8]) -> Result<Self> {
        #[derive(Deserialize)]
        struct Line {
            portion: Heading,
        }
        // As this program writes a line, its heading stands first. One written in another
        // order is read whole.
        if let Some(end) = memchr::memmem::find(line, b",\"words\":")
            && let Ok(Line { portion }) = serde_json::from_slice(&[&line[..end], b"}}"].concat())
        {
            return Ok(portion);
        }
        Ok(serde_json::from_slice::<Line>(line)?.portion)
    }
}

/// A portion's heading, and where its line stands in the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Listed {
    pub(super) id: PortionId,
    pub(super) part: usize,
    pub(super) characters: usize,
    line: Range<usize>,
}

/// The range one `start` was given, and the paths it gave a number, by the digests of their
/// bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Added {
    pub(super) base: Oid,
    pub(super) head: Oid,
    pub(super) paths: Vec<Digest>,
}

/// What one `start` added, as the record holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Extension {
    pub(super) added: Added,
    pub(super) portions: Vec<Listed>,
    seal: Digest,
}

/// Of every portion's id and part, which shows a portion taken out afterwards.
fn seal<'a>(portions: impl IntoIterator<Item = (&'a PortionId, usize)>) -> Digest {
    let listed: String = portions
        .into_iter()
        .map(|(id, part)| format!("{id} {part}\n"))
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
    /// Its portions follow, and then their seal, without which none of them counts.
    Extension(Added),
    Portion(Portion),
    Seal(Digest),
    Done(Done),
}
impl Event {
    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        serde_json::to_writer(&mut *out, self)?;
        out.push(b'\n');
        Ok(())
    }
}

#[derive(Debug)]
pub(super) struct Record {
    path: PathBuf,
    pub(super) division: Division,
    pub(super) extensions: Vec<Extension>,
    pub(super) read: HashSet<PortionId>,
    done: Vec<Done>,
    /// The file as far as it is whole; a command that was stopped can leave more.
    content: Vec<u8>,
}

impl Record {
    pub(super) fn new(path: &Path, division: Division) -> Self {
        Self {
            path: path.into(),
            division,
            extensions: Vec::new(),
            read: HashSet::new(),
            done: Vec::new(),
            content: Vec::new(),
        }
    }

    pub(super) fn load(path: &Path) -> Result<Self> {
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
        Self::parse(path, content).with_context(|| {
            format!(
                "{} is no review record this version reads. Next: restore it, or start a new one",
                path.display()
            )
        })
    }

    fn parse(path: &Path, mut content: Vec<u8>) -> Result<Self> {
        content.truncate(memchr::memrchr(b'\n', &content).map_or(0, |last| last + 1));
        let mut at = memchr::memchr(b'\n', &content).context("it is empty")? + 1;
        let division: Division = serde_json::from_slice(&content[..at])?;
        ensure!(
            division.schema_version == SCHEMA_VERSION,
            "its schema version is {}",
            division.schema_version
        );
        let mut record = Self::new(path, division);
        // The start of an extension not yet sealed, its range and its portions.
        let mut open: Option<(usize, Added, Vec<Listed>)> = None;
        while let Some(length) = memchr::memchr(b'\n', &content[at..]) {
            let line = at..at + length + 1;
            at = line.end;
            let text = &content[line.clone()];
            if text.starts_with(Heading::LINE) {
                let Heading {
                    id,
                    part,
                    characters,
                } = Heading::of(text)?;
                ensure!(
                    (1..=division.parts.get()).contains(&part),
                    "it names a part it lacks"
                );
                let (.., portions) = open.as_mut().context("a portion of no range")?;
                portions.push(Listed {
                    id,
                    part,
                    characters,
                    line,
                });
                continue;
            }
            match (serde_json::from_slice(text)?, open.take()) {
                (Event::Extension(added), None) => open = Some((line.start, added, Vec::new())),
                (Event::Seal(seal), Some((_, added, portions))) => {
                    record.extensions.push(Extension {
                        added,
                        portions,
                        seal,
                    });
                }
                (Event::Done(done), None) => record.mark(done),
                _ => bail!("its lines are out of order"),
            }
        }
        if let Some((start, ..)) = open {
            content.truncate(start);
        }
        let held: HashSet<_> = record.portions().map(|portion| &portion.id).collect();
        ensure!(
            record.read.iter().all(|portion| held.contains(portion)),
            "it marks a portion read that it lacks"
        );
        record.content = content;
        Ok(record)
    }

    /// A portion, refused where it holds other than what it was made with.
    pub(super) fn portion(&self, listed: &Listed, paths: &[Digest]) -> Result<Portion> {
        let read = || {
            let Event::Portion(portion) =
                serde_json::from_slice(&self.content[listed.line.clone()])?
            else {
                bail!("it is no portion");
            };
            let counts = (portion.words, portion.characters);
            let id = portion_id(counts, &portion.texts, &portion.pieces, paths)?;
            ensure!(id == listed.id, "its id is of something else");
            Ok(portion)
        };
        read().with_context(|| {
            format!(
                "{} changed what portion {} holds. Next: restore it, or start a new one",
                self.path.display(),
                listed.id
            )
        })
    }

    fn mark(&mut self, done: Done) {
        self.read.insert(done.portion.clone());
        self.done.push(done);
    }

    /// The paths by their numbers, the first at 0.
    pub(super) fn paths(&self) -> Vec<Digest> {
        self.extensions
            .iter()
            .flat_map(|extension| extension.added.paths.iter().copied())
            .collect()
    }

    pub(super) fn portions(&self) -> impl Iterator<Item = &Listed> {
        self.extensions
            .iter()
            .flat_map(|extension| &extension.portions)
    }

    pub(super) fn is_read(&self, portion: &PortionId) -> bool {
        self.read.contains(portion)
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
        for extension in &self.extensions {
            let listed = extension.portions.iter();
            ensure!(
                seal(listed.map(|portion| (&portion.id, portion.part))) == extension.seal,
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

    /// Stores what a `start` adds, computed from this record as it was loaded, and gives the
    /// record that holds it.
    pub(super) fn store(self, added: Added, portions: Vec<Portion>) -> Result<Self> {
        let seal = seal(portions.iter().map(|portion| (&portion.id, portion.part)));
        let mut lines = Vec::new();
        Event::Extension(added).write(&mut lines)?;
        for portion in portions {
            Event::Portion(portion).write(&mut lines)?;
        }
        Event::Seal(seal).write(&mut lines)?;
        let content = if self.content.is_empty() {
            let mut content = serde_json::to_vec(&self.division)?;
            content.push(b'\n');
            content.append(&mut lines);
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
            content
        } else {
            let (mut file, current) = Self::open_to_add(&self.path)?;
            ensure!(
                current.extensions == self.extensions,
                "another `review start` changed {} meanwhile. Next: run the command again",
                self.path.display()
            );
            current.append(&mut file, &lines)?;
            // Portions may have been marked read since this one was loaded.
            [current.content, lines].concat()
        };
        Self::parse(&self.path, content)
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
        let Some(listed) = record.portions().find(|held| held.id == *portion) else {
            bail!("{} has no portion {portion}", path.display());
        };
        let found = record.portion(listed, &record.paths())?;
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
        if record.is_read(portion) && findings.is_empty() {
            return Ok(());
        }
        let mut line = Vec::new();
        Event::Done(Done {
            portion: portion.clone(),
            findings,
        })
        .write(&mut line)?;
        record.append(&mut file, &line)
    }

    fn append(&self, file: &mut File, lines: &[u8]) -> Result<()> {
        file.set_len(self.content.len() as u64)?;
        file.seek(SeekFrom::End(0))?;
        file.write_all(lines)?;
        Ok(file.sync_data()?)
    }
}

/// A record with all its portions, for a command that is about every one.
pub(super) struct Whole<'a> {
    pub(super) record: &'a Record,
    pub(super) paths: Vec<Digest>,
    pub(super) portions: Vec<Portion>,
}
impl<'a> Whole<'a> {
    pub(super) fn of(record: &'a Record) -> Result<Self> {
        let paths = record.paths();
        let portions = record
            .portions()
            .map(|listed| record.portion(listed, &paths))
            .collect::<Result<_>>()?;
        Ok(Self {
            record,
            paths,
            portions,
        })
    }
}
