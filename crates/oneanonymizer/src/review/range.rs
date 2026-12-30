//! What a range gives to read, and how much of it records already hold.
use super::{
    git::{Entry, Objects, Oid, Repository},
    layout::Span,
    record::{Digest, Record, Text},
    text::{Key, KeyHash, KeySet, Lines, digest, is_text, neighbor_keys},
};
use anyhow::{Result, ensure};
use std::collections::{BTreeMap, HashMap, HashSet, hash_map};

pub(super) struct Version {
    pub(super) commit: Oid,
    pub(super) entry: Entry,
}

/// A path the range adds or changes, with the distinct versions the range gives it.
pub(super) struct RangePath {
    pub(super) path: Vec<u8>,
    pub(super) digest: Digest,
    /// The first commit of the range that changes it.
    pub(super) commit: Oid,
    /// What the base holds there.
    pub(super) base: Option<Entry>,
    pub(super) versions: Vec<Version>,
}

pub(super) struct Range {
    pub(super) base: Oid,
    pub(super) head: Oid,
    pub(super) commits: Vec<Oid>,
    /// In the order the commits change them.
    pub(super) paths: Vec<RangePath>,
}

impl Range {
    pub(super) fn read(repository: &Repository, base: Oid, head: Oid) -> Result<Self> {
        let commits = repository.commits(&base, &head)?;
        let mut tree = repository.tree(&base)?;
        let mut paths: Vec<RangePath> = Vec::new();
        let mut places = HashMap::new();
        for (commit, changes) in commits.iter().zip(repository.changes(&commits)?) {
            for change in changes {
                let place = match places.entry(change.path) {
                    hash_map::Entry::Occupied(known) => *known.get(),
                    hash_map::Entry::Vacant(new) => {
                        let path = new.key().clone();
                        paths.push(RangePath {
                            digest: Digest(digest(&[&path])),
                            base: tree.remove(&path),
                            path,
                            commit: commit.clone(),
                            versions: Vec::new(),
                        });
                        *new.insert(paths.len() - 1)
                    }
                };
                paths[place].versions.push(Version {
                    commit: commit.clone(),
                    entry: change.entry,
                });
            }
        }
        for path in &mut paths {
            let mut seen: HashSet<Entry> = path.base.iter().cloned().collect();
            path.versions
                .retain(|version| seen.insert(version.entry.clone()));
        }
        Ok(Self {
            base,
            head,
            commits,
            paths,
        })
    }
}

/// A part of a line shown whole within itself, as `Span::Part` names it.
type Stretch = (usize, usize, usize);

/// Text by the keys of its lines: whole lines, and the stretches held of split ones.
#[derive(Default)]
pub(super) struct Cover {
    whole: KeySet,
    stretches: HashMap<Key, Vec<Stretch>, KeyHash>,
}
impl Cover {
    fn add(&mut self, span: &Span, keys: &[Key]) {
        match span {
            Span::Lines { runs, .. } => {
                for (start, count) in runs {
                    self.whole.extend(&keys[*start..start + count]);
                }
            }
            Span::Part {
                line,
                start,
                fresh,
                end,
                ..
            } => self
                .stretches
                .entry(keys[*line])
                .or_default()
                .push((*start, *fresh, *end)),
        }
    }

    /// Joins stretches that share the overlap a cut leaves, so that a value across the
    /// place they meet stood whole in one of them.
    fn joined(&self, key: Key) -> Vec<(usize, usize)> {
        let mut stretches = self.stretches.get(&key).cloned().unwrap_or_default();
        stretches.sort_unstable();
        let mut joined: Vec<(usize, usize)> = Vec::new();
        for (start, fresh, end) in stretches {
            match joined.last_mut() {
                Some(last) if fresh <= last.1 => last.1 = last.1.max(end),
                _ => joined.push((start, end)),
            }
        }
        joined
    }

    pub(super) fn holds(&self, key: Key, start: usize, end: usize) -> bool {
        self.whole.contains(&key)
            || self
                .joined(key)
                .iter()
                .any(|held| held.0 <= start && end <= held.1)
    }

    /// The stretches of a line of `length` bytes this holds.
    pub(super) fn held(&self, key: Key, length: usize) -> Vec<(usize, usize)> {
        if self.whole.contains(&key) {
            vec![(0, length)]
        } else {
            self.joined(key)
        }
    }
}

/// Which portions of a record count.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Counted {
    Held,
    Read,
    Part(usize),
}

/// The pieces of the counted portions, by the text they are of.
#[derive(Default)]
pub(super) struct Holdings<'a> {
    messages: HashMap<Digest, Vec<&'a Span>>,
    paths: HashMap<Digest, Vec<&'a Span>>,
    files: HashMap<Digest, BTreeMap<&'a Oid, Vec<&'a Span>>>,
}
impl<'a> Holdings<'a> {
    pub(super) fn of(records: impl IntoIterator<Item = &'a Record>, counted: Counted) -> Self {
        let mut found = Self::default();
        for record in records {
            let paths = record.paths();
            for (added, portion) in record.portions() {
                let counts = match counted {
                    Counted::Held => true,
                    Counted::Read => record.is_read(portion),
                    Counted::Part(part) => portion.part == part,
                };
                if !counts {
                    continue;
                }
                for piece in &portion.pieces {
                    match &added.texts[piece.text] {
                        Text::Message { message, .. } => found.messages.entry(*message),
                        Text::Path { path, .. } => found.paths.entry(paths[path - 1]),
                        Text::File { path, blob, .. } => {
                            found
                                .files
                                .entry(paths[path - 1])
                                .or_default()
                                .entry(blob)
                                .or_default()
                                .push(&piece.span);
                            continue;
                        }
                    }
                    .or_default()
                    .push(&piece.span);
                }
            }
        }
        found
    }

    /// What the counted portions hold of one path's versions, read from the repository. A
    /// version it no longer has counts for nothing.
    fn cover_file(&self, path: Digest, objects: &mut Objects) -> Result<Cover> {
        let mut cover = Cover::default();
        for (blob, spans) in self.files.get(&path).into_iter().flatten() {
            if let Some(content) = objects.find(blob)? {
                let lines = Lines::of(&content);
                let keys = neighbor_keys(&lines);
                add_all(&mut cover, spans, &lines, &keys)?;
            }
        }
        Ok(cover)
    }
}

fn add_all(cover: &mut Cover, spans: &[&Span], lines: &Lines, keys: &[Key]) -> Result<()> {
    for span in spans {
        ensure!(
            span.fits(lines),
            "a record names lines its text lacks. Next: restore it, or start a new one"
        );
        cover.add(span, keys);
    }
    Ok(())
}

/// Lines known by their place: a message or a path is one text wherever it stands.
fn places(lines: &Lines) -> Vec<Key> {
    (0..lines.len()).map(|line| line as Key).collect()
}

fn cover_plain(spans: Option<&Vec<&Span>>, lines: &Lines) -> Result<Cover> {
    let mut cover = Cover::default();
    add_all(
        &mut cover,
        spans.map_or(&[], Vec::as_slice),
        lines,
        &places(lines),
    )?;
    Ok(cover)
}

/// Where a text of the range stands.
#[derive(Clone, Copy)]
pub(super) enum Place<'a> {
    Message {
        commit: &'a Oid,
        message: Digest,
    },
    Path(usize),
    File {
        path: usize,
        commit: &'a Oid,
        blob: &'a Oid,
    },
}

/// One text of the range as `walk` gives it.
pub(super) struct Visit<'a> {
    pub(super) place: Place<'a>,
    pub(super) lines: &'a Lines<'a>,
    pub(super) keys: &'a [Key],
    /// The lines neither the base nor a version visited before holds.
    pub(super) listed: &'a [usize],
    /// What each of the given holdings has of the text, or of its path's files.
    pub(super) covers: &'a [Cover],
}

/// Goes through every text of the range once, and names each file version that is not text.
pub(super) fn walk(
    range: &Range,
    objects: &mut Objects,
    holdings: &[Holdings],
    mut visit: impl FnMut(Visit) -> Result<()>,
    mut not_text: impl FnMut(&RangePath, &Version),
) -> Result<()> {
    let mut messages = HashSet::new();
    for commit in &range.commits {
        let content = objects.message(commit)?;
        let message = Digest(digest(&[&content]));
        if messages.insert(message) {
            let lines = Lines::of(&content);
            let covers: Result<Vec<_>> = holdings
                .iter()
                .map(|held| cover_plain(held.messages.get(&message), &lines))
                .collect();
            visit_plain(
                Place::Message { commit, message },
                &lines,
                &covers?,
                &mut visit,
            )?;
        }
    }
    for (number, path) in range.paths.iter().enumerate() {
        if path.base.is_none() {
            let lines = Lines::single(&path.path);
            let covers: Result<Vec<_>> = holdings
                .iter()
                .map(|held| cover_plain(held.paths.get(&path.digest), &lines))
                .collect();
            visit_plain(Place::Path(number), &lines, &covers?, &mut visit)?;
        }
        let covers: Result<Vec<_>> = holdings
            .iter()
            .map(|held| held.cover_file(path.digest, objects))
            .collect();
        let covers = covers?;
        let mut seen = KeySet::default();
        if let Some(Entry::Blob(blob)) = &path.base {
            let content = objects.read(blob)?;
            if is_text(&content) {
                seen.extend(neighbor_keys(&Lines::of(&content)));
            }
        }
        for version in &path.versions {
            let Entry::Blob(blob) = &version.entry else {
                not_text(path, version);
                continue;
            };
            let content = objects.read(blob)?;
            if !is_text(&content) {
                not_text(path, version);
                continue;
            }
            let lines = Lines::of(&content);
            let keys = neighbor_keys(&lines);
            let listed: Vec<usize> = (0..keys.len())
                .filter(|line| seen.insert(keys[*line]))
                .collect();
            visit(Visit {
                place: Place::File {
                    path: number,
                    commit: &version.commit,
                    blob,
                },
                lines: &lines,
                keys: &keys,
                listed: &listed,
                covers: &covers,
            })?;
        }
    }
    Ok(())
}

fn visit_plain(
    place: Place,
    lines: &Lines,
    covers: &[Cover],
    visit: &mut impl FnMut(Visit) -> Result<()>,
) -> Result<()> {
    let listed: Vec<usize> = (0..lines.len()).collect();
    visit(Visit {
        place,
        lines,
        keys: &places(lines),
        listed: &listed,
        covers,
    })
}
