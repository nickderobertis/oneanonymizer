//! Reading all the text of a git range in portions, and proving that none was left out.
//!
//! A record names text by Git object, line and byte and never holds it, so `next` and
//! `check` read the text from the repository again. A line counts as read together with
//! the line before and the line after it, which is what each portion shows of it.
mod git;
mod layout;
mod range;
mod record;
mod text;

use anyhow::{Context, Result, anyhow, ensure};
pub use git::Oid;
use git::{Objects, Repository};
use layout::{Draft, LEAST_PORTION, Packer, Passage, path_label, print_portion};
use range::{Counted, Holdings, Place, Range, Visit, walk};
use record::{Added, Division, Piece, Portion, Record, Text, Whole};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    num::NonZeroUsize,
    path::{Path, PathBuf},
    str::FromStr,
    time::{Duration, Instant},
};
use text::{Lines, shown};

/// A range of commits, written `<base>..<head>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRange {
    base: String,
    head: String,
}
impl FromStr for GitRange {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        let named =
            |name: &str| !name.is_empty() && !name.starts_with(['-', '.']) && !name.contains("..");
        let (base, head) = value
            .split_once("..")
            .filter(|(base, head)| named(base) && named(head) && !value.contains('\0'))
            .context("a range is written <base>..<head>")?;
        Ok(Self {
            base: base.into(),
            head: head.into(),
        })
    }
}

/// The most one portion prints, in tokens of four characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "usize", into = "usize")]
pub struct PortionSize(usize);
impl PortionSize {
    const CHARACTERS_A_TOKEN: usize = 4;

    fn characters(self) -> usize {
        self.0 * Self::CHARACTERS_A_TOKEN
    }
}
impl Default for PortionSize {
    fn default() -> Self {
        Self(6000)
    }
}
impl TryFrom<usize> for PortionSize {
    type Error = anyhow::Error;
    fn try_from(tokens: usize) -> Result<Self> {
        let least = LEAST_PORTION / Self::CHARACTERS_A_TOKEN;
        ensure!(
            tokens >= least,
            "a portion of {tokens} tokens is too small to repeat {} characters at each cut and \
             hold new text beside them: the least is {least}",
            text::OVERLAP
        );
        ensure!(
            tokens <= usize::MAX / Self::CHARACTERS_A_TOKEN,
            "a portion of {tokens} tokens is too large"
        );
        Ok(Self(tokens))
    }
}
impl From<PortionSize> for usize {
    fn from(size: PortionSize) -> Self {
        size.0
    }
}
impl FromStr for PortionSize {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        value.parse::<usize>()?.try_into()
    }
}

/// A portion's id, a digest of what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PortionId(String);
impl FromStr for PortionId {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        ensure!(
            value.len() == 16
                && value
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "a portion's id is 16 hexadecimal digits"
        );
        Ok(Self(value.into()))
    }
}
impl TryFrom<String> for PortionId {
    type Error = anyhow::Error;
    fn try_from(value: String) -> Result<Self> {
        value.parse()
    }
}
impl From<PortionId> for String {
    fn from(id: PortionId) -> Self {
        id.0
    }
}
impl std::fmt::Display for PortionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// What a reader found: a value, its label and its place, in the reader's own words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewFinding {
    #[serde(deserialize_with = "stated")]
    pub value: String,
    #[serde(deserialize_with = "stated")]
    pub label: String,
    #[serde(deserialize_with = "stated")]
    pub place: String,
}

const UNSTATED: &str = "a finding is without a value, a label or a place";

fn stated<'de, D: serde::Deserializer<'de>>(from: D) -> std::result::Result<String, D::Error> {
    let field = String::deserialize(from)?;
    if field.trim().is_empty() {
        return Err(serde::de::Error::custom(UNSTATED));
    }
    Ok(field)
}

#[derive(Debug, Clone)]
pub struct ReviewStart {
    pub git_range: GitRange,
    pub record: PathBuf,
    /// One for a new record, and an existing record's own, when not given.
    pub parts: Option<NonZeroUsize>,
    /// The default for a new record, and an existing record's own, when not given.
    pub portion_size: Option<PortionSize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewPart {
    pub portions: usize,
    pub unread: usize,
    /// Estimated, four characters a token.
    pub tokens: usize,
}

#[derive(Debug, Clone)]
pub struct ReviewStarted {
    /// Each part of the record, from part 1.
    pub parts: Vec<ReviewPart>,
    /// How many files of the range are not text, so that only their paths are listed.
    pub not_text: usize,
    /// What the time went to, in order.
    pub phases: Vec<(&'static str, Duration)>,
}

#[derive(Debug, Clone)]
pub struct ReviewCheck {
    /// At least one. With `part`, the first decides what the part is.
    pub records: Vec<PathBuf>,
    pub part: Option<NonZeroUsize>,
    /// The records' own ranges when not given.
    pub git_range: Option<GitRange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ReviewText {
    Message,
    /// The path itself.
    Path(String),
    /// Lines of the file at a path, counted from 1, as first and last.
    Lines(String, Vec<(usize, usize)>),
}

/// Text that `review check` found unread, and the first commit of the range that holds it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReviewPlace {
    pub text: ReviewText,
    pub commit: Oid,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewVerdict {
    /// Text that an unread portion of a given record holds.
    pub unread: Vec<ReviewPlace>,
    /// Text that no given record holds.
    pub not_covered: Vec<ReviewPlace>,
    /// The path of each file that is not text, with the first commit that shows it so.
    pub not_text: BTreeMap<String, Oid>,
}
impl ReviewVerdict {
    /// 0 when everything is read, 4 when a record lacks some of the text, and otherwise 3.
    pub fn exit_code(&self) -> i32 {
        if !self.not_covered.is_empty() {
            4
        } else if !self.unread.is_empty() {
            3
        } else {
            0
        }
    }
}

fn resolve(repository: &Repository, range: &GitRange) -> Result<(Oid, Oid)> {
    Ok((
        repository.commit(&range.base)?,
        repository.commit(&range.head)?,
    ))
}

/// The record to start from: the one that exists, or a new one.
fn opened(options: &ReviewStart) -> Result<Record> {
    if !options.record.exists() {
        return Ok(Record::new(
            &options.record,
            Division::new(
                options.parts.unwrap_or(NonZeroUsize::MIN),
                options.portion_size.unwrap_or_default(),
            ),
        ));
    }
    let record = Record::load(&options.record)?;
    let Division {
        parts,
        portion_size,
        ..
    } = record.division;
    if let Some(asked) = options.parts {
        ensure!(
            asked == parts,
            "{} has {parts} part(s), not {asked}. Next: leave --parts out, or start a new record",
            options.record.display()
        );
    }
    if let Some(asked) = options.portion_size {
        ensure!(
            asked == portion_size,
            "{} has portions of {} tokens, not {}. Next: leave --portion-size out, or start a \
             new record",
            options.record.display(),
            portion_size.0,
            asked.0
        );
    }
    Ok(record)
}

/// Divides the text of a range that the record does not hold yet, and stores the division.
pub fn review_start(root: &Path, options: &ReviewStart) -> Result<ReviewStarted> {
    let started = Instant::now();
    let repository = Repository::at(root);
    let record = opened(options)?;
    let (base, head) = resolve(&repository, &options.git_range)?;
    let range = Range::read(&repository, base, head)?;
    let listed = started.elapsed();
    let mut objects = repository.objects()?;
    let whole = Whole::of(&record)?;
    let mut added = Adding::to(&whole.paths, &range);
    let mut not_text = BTreeMap::new();
    let limit = record.division.portion_size.characters();
    let parts = record.division.parts.get();
    let mut packer = Packer::new(limit, parts);
    walk(
        &range,
        &mut objects,
        &[Holdings::of([&whole], Counted::Held)],
        |visit| {
            let listed: Vec<usize> = visit
                .listed
                .iter()
                .copied()
                .filter(|line| {
                    let length = visit.lines.get(*line).len();
                    !visit.covers[0].holds(visit.keys[*line], 0, length)
                })
                .collect();
            if listed.is_empty() {
                return Ok(());
            }
            let text = added.add(visit.place);
            let path = match visit.place {
                Place::Message { .. } => None,
                Place::Path(place) | Place::File { path: place, .. } => {
                    Some(range.paths[place].path.as_slice())
                }
            };
            let passage = Passage {
                label: &text_label(&added.texts[text], path)?,
                lines: visit.lines,
            };
            packer.add(text, &passage, &listed)
        },
        |path, version| {
            not_text.insert(path.digest, version.commit.clone());
        },
    )?;
    let read = objects.waited();
    let compared = started.elapsed() - listed - read;
    let divided = divide(packer.finish(), limit, parts, |text, found| {
        let text = &added.texts[text];
        let path = match text {
            Text::Message { .. } => None,
            Text::Path { path, .. } | Text::File { path, .. } => added.name(*path),
        };
        with_text(text, path, &mut objects, found)
    })?;
    let (added, portions) = added.finish(divided)?;
    let leveled = started.elapsed() - listed - read - compared;
    // A range already in the record adds nothing, unless a portion was lost from it.
    let known = record
        .extensions
        .iter()
        .any(|held| (&held.added.base, &held.added.head) == (&range.base, &range.head));
    let record = if known && portions.is_empty() {
        record
    } else {
        record.store(added, portions)?
    };
    let mut summary = vec![
        ReviewPart {
            portions: 0,
            unread: 0,
            tokens: 0
        };
        parts
    ];
    for portion in record.portions() {
        let part = &mut summary[portion.part - 1];
        part.portions += 1;
        part.unread += usize::from(!record.is_read(&portion.id));
        part.tokens += portion.characters.div_ceil(PortionSize::CHARACTERS_A_TOKEN);
    }
    Ok(ReviewStarted {
        parts: summary,
        not_text: not_text.len(),
        phases: vec![
            ("list the range", listed),
            ("read its text", read),
            ("compare and divide it", compared),
            ("level the parts", leveled),
            (
                "store the record",
                started.elapsed() - listed - read - compared - leveled,
            ),
        ],
    })
}

/// Gives each part an equal share of what the portions print, cutting the portion that
/// stands across the end of a part's share.
fn divide(
    drafts: Vec<Draft>,
    limit: usize,
    parts: usize,
    mut read: impl FnMut(usize, &mut dyn FnMut(&Passage) -> Result<()>) -> Result<()>,
) -> Result<Vec<(usize, Draft)>> {
    let mut left: usize = drafts.iter().map(|draft| draft.characters).sum();
    let mut drafts: VecDeque<Draft> = drafts.into();
    let mut divided = Vec::with_capacity(drafts.len());
    for part in 1..=parts {
        let mut share = left / (parts - part + 1);
        while let Some(draft) = drafts.pop_front() {
            if part == parts || draft.characters <= share {
                share = share.saturating_sub(draft.characters);
                left -= draft.characters;
                divided.push((part, draft));
                continue;
            }
            let mut pieces = draft.split(share, limit, parts, &mut read)?;
            let rest = pieces.split_off(1.min(pieces.len()));
            left -= draft.characters;
            left += rest.iter().map(|draft| draft.characters).sum::<usize>();
            for draft in rest.into_iter().rev() {
                drafts.push_front(draft);
            }
            divided.extend(
                pieces
                    .into_iter()
                    .filter(|draft| !draft.pieces.is_empty())
                    .map(|draft| (part, draft)),
            );
            break;
        }
    }
    Ok(divided)
}

/// The paths and texts an extension adds to a record, numbered as they are met.
struct Adding<'a> {
    range: &'a Range,
    /// Every numbered path, the record's own first.
    paths: Vec<record::Digest>,
    first_new: usize,
    numbers: HashMap<record::Digest, usize>,
    /// Where each path of the range stands in it.
    places: HashMap<record::Digest, usize>,
    texts: Vec<Text>,
}
impl<'a> Adding<'a> {
    fn to(paths: &[record::Digest], range: &'a Range) -> Self {
        Self {
            range,
            first_new: paths.len(),
            numbers: (1..).zip(paths).map(|(n, path)| (*path, n)).collect(),
            paths: paths.to_vec(),
            places: (0..)
                .zip(&range.paths)
                .map(|(n, path)| (path.digest, n))
                .collect(),
            texts: Vec::new(),
        }
    }

    fn number(&mut self, place: usize) -> usize {
        let path = self.range.paths[place].digest;
        *self.numbers.entry(path).or_insert_with(|| {
            self.paths.push(path);
            self.paths.len()
        })
    }

    fn add(&mut self, place: Place) -> usize {
        let text = match place {
            Place::Message { commit, message } => Text::Message {
                commit: commit.clone(),
                message,
            },
            Place::Path(place) => Text::Path {
                path: self.number(place),
                commit: self.range.paths[place].commit.clone(),
            },
            Place::File { path, commit, blob } => Text::File {
                path: self.number(path),
                commit: commit.clone(),
                blob: blob.clone(),
            },
        };
        self.texts.push(text);
        self.texts.len() - 1
    }

    fn name(&self, number: usize) -> Option<&'a [u8]> {
        let place = self.places.get(self.paths.get(number - 1)?)?;
        Some(&self.range.paths[*place].path)
    }

    fn finish(self, divided: Vec<(usize, Draft)>) -> Result<(Added, Vec<Portion>)> {
        let mut portions = Vec::with_capacity(divided.len());
        for (part, draft) in divided {
            let mut texts = Vec::new();
            let mut pieces = Vec::with_capacity(draft.pieces.len());
            let mut last = None;
            for (text, span) in draft.pieces {
                if last.replace(text) != Some(text) {
                    texts.push(self.texts[text].clone());
                }
                pieces.push(Piece {
                    text: texts.len() - 1,
                    span,
                });
            }
            portions.push(Portion::new(
                part,
                draft.characters,
                draft.words,
                texts,
                pieces,
                &self.paths,
            )?);
        }
        let added = Added {
            base: self.range.base.clone(),
            head: self.range.head.clone(),
            paths: self.paths[self.first_new..].to_vec(),
        };
        Ok((added, portions))
    }
}

/// How the pieces of a text are headed. `path` is the text's path, where it has one.
fn text_label(text: &Text, path: Option<&[u8]>) -> Result<String> {
    let named = || path.context("a text without its path");
    Ok(match text {
        Text::Message { commit, .. } => format!("[message] commit {}", commit.short()),
        Text::Path {
            path: number,
            commit,
        } => {
            format!("[path {number}] the path itself, commit {}", commit.short())
        }
        Text::File {
            path: number,
            commit,
            ..
        } => format!(
            "{}, commit {}",
            path_label(*number, &shown(named()?)),
            commit.short()
        ),
    })
}

/// Hands over a text, read from the repository.
fn with_text<T>(
    text: &Text,
    path: Option<&[u8]>,
    objects: &mut Objects,
    found: impl FnOnce(&Passage) -> Result<T>,
) -> Result<T> {
    let label = text_label(text, path)?;
    let content = match text {
        Text::Message { commit, .. } => objects.message(commit)?,
        Text::Path { .. } => path.context("a text without its path")?.to_vec(),
        Text::File { blob, .. } => objects.read(blob)?,
    };
    let lines = match text {
        Text::Path { .. } => Lines::single(&content),
        _ => Lines::of(&content),
    };
    found(&Passage {
        label: &label,
        lines: &lines,
    })
}

/// The first unread portion, of `part` alone where one is given, as it is to be read.
pub fn review_next(
    root: &Path,
    record: &Path,
    part: Option<NonZeroUsize>,
) -> Result<Option<String>> {
    let record = Record::load(record)?;
    if let Some(part) = part {
        record.has_part(part.get())?;
    }
    let Some(listed) = record.portions().find(|portion| {
        part.is_none_or(|part| part.get() == portion.part) && !record.is_read(&portion.id)
    }) else {
        return Ok(None);
    };
    let paths = record.paths();
    let portion = record.portion(listed, &paths)?;
    let repository = Repository::at(root);
    let mut commits: Vec<Oid> = portion
        .pieces
        .iter()
        .filter_map(|piece| match &portion.texts[piece.text] {
            Text::Message { .. } => None,
            Text::Path { commit, .. } | Text::File { commit, .. } => Some(commit.clone()),
        })
        .collect();
    commits.dedup();
    let names: HashMap<record::Digest, Vec<u8>> = repository
        .changes(&commits)?
        .into_iter()
        .flatten()
        .map(|change| (record::Digest(text::digest(&[&change.path])), change.path))
        .collect();
    let mut objects = repository.objects()?;
    let mut printed = Vec::with_capacity(portion.pieces.len());
    for pieces in portion.pieces.chunk_by(|one, next| one.text == next.text) {
        let text = &portion.texts[pieces[0].text];
        let path = match text {
            Text::Message { .. } => None,
            Text::Path { path, .. } | Text::File { path, .. } => names.get(&paths[path - 1]),
        };
        with_text(text, path.map(Vec::as_slice), &mut objects, |passage| {
            for piece in pieces {
                piece.span.is_of(passage.lines)?;
                printed.push(passage.print(&piece.span));
            }
            Ok(())
        })?;
    }
    Ok(Some(print_portion(
        &portion.id,
        portion.part,
        record.division.parts.get(),
        &printed,
    )))
}

/// Marks a portion read and stores what the reader found in it.
pub fn review_done(
    record: &Path,
    portion: &PortionId,
    words: &str,
    findings: Vec<ReviewFinding>,
) -> Result<()> {
    ensure!(
        findings
            .iter()
            .flat_map(|found| [&found.value, &found.label, &found.place])
            .all(|field| !field.trim().is_empty()),
        UNSTATED
    );
    Record::finish(record, portion, words, findings)
}

/// The findings of a record, in the order they were stored.
pub fn review_findings(record: &Path) -> Result<Vec<ReviewFinding>> {
    Ok(Record::load(record)?.findings())
}

/// The ranges to check, without one that another holds whole.
fn ranges(
    repository: &Repository,
    records: &[Record],
    given: Option<&GitRange>,
) -> Result<Vec<(Oid, Oid)>> {
    if let Some(range) = given {
        return Ok(vec![resolve(repository, range)?]);
    }
    let mut kept: Vec<(Oid, Oid)> = Vec::new();
    let extensions = records.iter().flat_map(|record| &record.extensions);
    for added in extensions.map(|extension| &extension.added) {
        let holds = |outer: &(Oid, Oid), inner: &(Oid, Oid)| {
            Ok::<_, anyhow::Error>(
                outer.0 == inner.0
                    && (outer.1 == inner.1 || repository.is_ancestor(&inner.1, &outer.1)?),
            )
        };
        let range = (added.base.clone(), added.head.clone());
        let mut held = false;
        for other in &kept {
            held |= holds(other, &range)?;
        }
        if held {
            continue;
        }
        let mut others = Vec::new();
        for other in kept {
            if !holds(&range, &other)? {
                others.push(other);
            }
        }
        kept = others;
        kept.push(range);
    }
    Ok(kept)
}

/// Compares the text a range holds, read from the repository, with what the portions read
/// in the records held.
pub fn review_check(root: &Path, options: &ReviewCheck) -> Result<ReviewVerdict> {
    let records: Vec<Record> = options
        .records
        .iter()
        .map(|path| Record::load(path))
        .collect::<Result<_>>()?;
    let first = records.first().context("a check needs a record")?;
    let wholes = records.iter().map(Whole::of).collect::<Result<Vec<_>>>()?;
    let mut holdings = vec![
        Holdings::of(&wholes, Counted::Read),
        Holdings::of(&wholes, Counted::Held),
    ];
    if let Some(part) = options.part {
        first.has_part(part.get())?;
        first.is_whole()?;
        holdings.push(Holdings::of(&wholes[..1], Counted::Part(part.get())));
    }
    let repository = Repository::at(root);
    let mut objects = repository.objects()?;
    let mut verdict = ReviewVerdict::default();
    for (base, head) in ranges(&repository, &records, options.git_range.as_ref())? {
        let range = Range::read(&repository, base, head)?;
        let mut not_text = Vec::new();
        walk(
            &range,
            &mut objects,
            &holdings,
            |visit| {
                let [mut unread, mut not_covered] = missing(&visit)?;
                for (lines, places) in [
                    (&mut unread, &mut verdict.unread),
                    (&mut not_covered, &mut verdict.not_covered),
                ] {
                    places.extend(place_of(&range, &visit, std::mem::take(lines)));
                }
                Ok(())
            },
            |path, version| not_text.push((shown(&path.path), version.commit.clone())),
        )?;
        for (path, commit) in not_text {
            verdict.not_text.entry(path).or_insert(commit);
        }
    }
    // Ranges that share commits name the same place.
    for places in [&mut verdict.unread, &mut verdict.not_covered] {
        let mut seen = HashSet::new();
        places.retain(|place| seen.insert(place.clone()));
    }
    Ok(verdict)
}

/// The lines of a text no read portion holds: those an unread one does, then the others.
fn missing(visit: &Visit) -> Result<[Vec<usize>; 2]> {
    let [read, held, wanted @ ..] = visit.covers else {
        return Err(anyhow!("a check compares read portions with all of them"));
    };
    let mut found = [Vec::new(), Vec::new()];
    for line in visit.listed {
        let key = visit.keys[*line];
        let length = visit.lines.get(*line).len();
        let needed = match wanted {
            [] => vec![(0, length)],
            [part, ..] => part.held(key, length),
        };
        let lacks = |cover: &range::Cover| {
            needed
                .iter()
                .any(|(start, end)| !cover.holds(key, *start, *end))
        };
        if lacks(read) {
            found[usize::from(lacks(held))].push(*line);
        }
    }
    Ok(found)
}

fn place_of(range: &Range, visit: &Visit, lines: Vec<usize>) -> Option<ReviewPlace> {
    if lines.is_empty() {
        return None;
    }
    let (text, commit) = match visit.place {
        Place::Message { commit, .. } => (ReviewText::Message, commit),
        Place::Path(place) => {
            let path = &range.paths[place];
            (ReviewText::Path(shown(&path.path)), &path.commit)
        }
        Place::File { path, commit, .. } => {
            let mut runs: Vec<(usize, usize)> = Vec::new();
            for line in lines {
                match runs.last_mut() {
                    Some(run) if run.1 == line => run.1 += 1,
                    _ => runs.push((line + 1, line + 1)),
                }
            }
            (
                ReviewText::Lines(shown(&range.paths[path].path), runs),
                commit,
            )
        }
    };
    Some(ReviewPlace {
        text,
        commit: commit.clone(),
    })
}
