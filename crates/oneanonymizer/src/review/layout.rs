//! Dividing text into portions, and printing one.
use super::PortionId;
use super::text::{Key, Lines, OVERLAP, digest, head, push_shown, shown_len, shown_within, tail};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

/// The most characters one piece takes, so that check words stand all through a portion.
const PIECE: usize = 8000;
/// A check word follows the first piece to end this many characters after the last one.
const WORD_EVERY: usize = 5000;
/// Less room than this in a portion is left empty rather than spent on one more cut.
const WORTH_CUTTING: usize = 4000;
/// The least new text a piece of a split line brings.
const LEAST_NEW: usize = 500;
/// More than any heading adds to its text's label.
const HEADING: usize = 130;
/// A check word's line.
const WORD: usize = 20;
/// More than the lines that open a portion take, its part's number aside.
const OPENING_LINES: usize = 230;
/// How many unchanged lines are shown on either side of a change.
const CONTEXT: usize = 3;

/// The smallest portion that holds the overlap at its worst, a thousand empty lines, and
/// new text beside it.
pub(super) const LEAST_PORTION: usize = 6000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Opening {
    /// Shows a few lines before its first.
    Fresh,
    /// Goes on after a cut, so it repeats the last `OVERLAP` characters.
    Cut,
}

/// The lines or the part of one line a piece gives to read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Span {
    Lines {
        opening: Opening,
        /// The first line and the number of lines of each run.
        runs: Vec<(usize, usize)>,
    },
    /// Bytes `start..end` of a line, those before `fresh` repeated from the piece before.
    Part {
        opening: Opening,
        line: usize,
        start: usize,
        fresh: usize,
        end: usize,
    },
}
impl Span {
    /// Refuses lines or bytes that are not of the text. The portion's id already shows a
    /// changed record, so only one forged with an id to match gets this far; no test makes
    /// one, which would take a second copy of how ids are drawn.
    pub(super) fn is_of(&self, lines: &Lines) -> Result<()> {
        let fits = match self {
            Self::Lines { runs, .. } => {
                let mut free = 0;
                !runs.is_empty()
                    && runs.iter().all(|(start, count)| {
                        let first = std::mem::replace(&mut free, start.saturating_add(*count));
                        *count > 0 && *start >= first && free <= lines.len()
                    })
            }
            Self::Part {
                line,
                start,
                fresh,
                end,
                ..
            } => {
                *line < lines.len()
                    && start <= fresh
                    && fresh < end
                    && *end <= lines.get(*line).len()
            }
        };
        ensure!(
            fits,
            "the record names lines its text lacks. Next: restore it, or start a new one"
        );
        Ok(())
    }
}

/// Lines `line..`, the first of them from byte `from` on.
struct Before {
    line: usize,
    from: usize,
    characters: usize,
}

fn before(lines: &Lines, first: usize, opening: Opening) -> Before {
    let mut found = Before {
        line: first,
        from: 0,
        characters: 0,
    };
    let mut held = 0;
    while found.line > 0 && held < OVERLAP {
        let text = lines.get(found.line - 1);
        let from = tail(text, OVERLAP - held - 1);
        let nearest = found.line == first;
        if opening == Opening::Fresh && !nearest && (from > 0 || first - found.line == CONTEXT) {
            break;
        }
        let shown = shown_len(&text[from..]);
        held += shown + 1;
        found = Before {
            line: found.line - 1,
            from,
            characters: found.characters + shown + 3,
        };
        if from > 0 {
            break;
        }
    }
    found
}

/// Lines up to `end`, the last of them up to byte `to`.
struct After {
    end: usize,
    to: usize,
    characters: usize,
}

fn after(lines: &Lines, last: usize) -> After {
    let mut found = After {
        end: last + 1,
        to: 0,
        characters: 0,
    };
    let mut held = 0;
    while found.end < lines.len() && found.end - last <= CONTEXT {
        let text = lines.get(found.end);
        let (to, shown) = head(text, OVERLAP - held);
        if to < text.len() && found.end > last + 1 {
            break;
        }
        held += shown;
        found = After {
            end: found.end + 1,
            to,
            characters: found.characters + shown + 3,
        };
        if to < text.len() {
            break;
        }
    }
    found
}

/// One text and how a piece of it is headed.
pub(super) struct Passage<'a> {
    pub(super) label: &'a str,
    pub(super) lines: &'a Lines<'a>,
}
impl Passage<'_> {
    /// How many of the lines in `runs` one piece of at most `room` characters holds.
    fn fitting(&self, runs: &[(usize, usize)], opening: Opening, room: usize) -> usize {
        let Some(first) = runs.first().map(|run| run.0) else {
            return 0;
        };
        let mut used =
            self.label.chars().count() + HEADING + before(self.lines, first, opening).characters;
        let (mut next, mut taken, mut fitting) = (first, 0, 0);
        for line in runs.iter().flat_map(|(start, count)| *start..start + count) {
            while next <= line {
                let left = room.saturating_sub(used + 3);
                match shown_within(self.lines.get(next), left) {
                    Some(shown) if used + 3 <= room => used += shown + 3,
                    _ => return fitting,
                }
                next += 1;
            }
            taken += 1;
            if used + after(self.lines, line).characters <= room {
                fitting = taken;
            }
        }
        fitting
    }

    /// The piece of `line` that starts its new text at `fresh`, of at most `room`
    /// characters; nothing where too little new text fits.
    fn part(&self, line: usize, opening: Opening, fresh: usize, room: usize) -> Option<Span> {
        let text = self.lines.get(line);
        let start = if fresh == 0 {
            0
        } else {
            tail(&text[..fresh], OVERLAP)
        };
        let mut used = self.label.chars().count() + HEADING + 3 + shown_len(&text[start..fresh]);
        if fresh == 0 {
            used += before(self.lines, line, opening).characters;
        }
        let left = room.checked_sub(used)?;
        let (width, shown) = head(&text[fresh..], left);
        let mut end = fresh + width;
        if end == text.len() && shown + after(self.lines, line).characters > left {
            // The next line does not fit beside the rest of this one, so a last piece
            // shows the two together.
            end = tail(&text[..end], 1);
        }
        (end == text.len() || shown >= LEAST_NEW).then_some(Span::Part {
            opening,
            line,
            start,
            fresh,
            end,
        })
    }

    /// The piece as it is printed.
    pub(super) fn print(&self, span: &Span) -> String {
        let mut out = format!("\n{}", self.label);
        match span {
            Span::Lines { opening, runs } => {
                let (first, last) = match (runs.first(), runs.last()) {
                    (Some(first), Some(last)) => (first.0, last.0 + last.1 - 1),
                    _ => return String::new(),
                };
                if first == last {
                    out.push_str(&format!(", line {}\n", first + 1));
                } else {
                    out.push_str(&format!(", lines {}-{}\n", first + 1, last + 1));
                }
                self.print_before(first, *opening, &mut out);
                let mut next = first;
                for (start, count) in runs {
                    for line in next..start + count {
                        let margin = if line < *start { "  " } else { "+ " };
                        push_line(margin, self.lines.get(line), &mut out);
                    }
                    next = start + count;
                }
                self.print_after(last, &mut out);
            }
            Span::Part {
                opening,
                line,
                start,
                fresh,
                end,
            } => {
                let text = self.lines.get(*line);
                out.push_str(&format!(
                    ", line {}, bytes {}-{end} of {}",
                    line + 1,
                    start + 1,
                    text.len()
                ));
                if fresh > start {
                    let repeated = shown_len(&text[*start..*fresh]);
                    out.push_str(&format!(", the first {repeated} characters repeated"));
                }
                out.push('\n');
                if *start == 0 {
                    self.print_before(*line, *opening, &mut out);
                }
                push_line("* ", &text[*start..*end], &mut out);
                if *end == text.len() {
                    self.print_after(*line, &mut out);
                }
            }
        }
        out
    }

    fn print_before(&self, first: usize, opening: Opening, out: &mut String) {
        let shown = before(self.lines, first, opening);
        for line in shown.line..first {
            let text = self.lines.get(line);
            if line == shown.line && shown.from > 0 {
                push_line("~ ", &text[shown.from..], out);
            } else {
                push_line("  ", text, out);
            }
        }
    }

    fn print_after(&self, last: usize, out: &mut String) {
        let shown = after(self.lines, last);
        for line in last + 1..shown.end {
            let text = self.lines.get(line);
            if line + 1 == shown.end && shown.to < text.len() {
                push_line("~ ", &text[..shown.to], out);
            } else {
                push_line("  ", text, out);
            }
        }
    }
}

fn push_line(margin: &str, text: &[u8], out: &mut String) {
    out.push_str(margin);
    push_shown(text, out);
    out.push('\n');
}

/// Runs of lines close enough to be read as one stretch of the text.
fn stretches(lines: &Lines, listed: &[usize]) -> Vec<Vec<(usize, usize)>> {
    let mut found: Vec<Vec<(usize, usize)>> = Vec::new();
    for line in listed {
        let near = found.last().and_then(|runs| runs.last()).map(|run| {
            let next = run.0 + run.1;
            let gap = next..*line;
            let mut left = OVERLAP;
            let near = gap.len() <= 2 * CONTEXT
                && gap.into_iter().all(|between| {
                    let shown = shown_within(lines.get(between), left);
                    left -= shown.unwrap_or(0);
                    shown.is_some()
                });
            (next, near)
        });
        match (near, found.last_mut()) {
            (Some((next, _)), Some(runs)) if next == *line => {
                if let Some(run) = runs.last_mut() {
                    run.1 += 1;
                }
            }
            (Some((_, true)), Some(runs)) => runs.push((*line, 1)),
            _ => found.push(vec![(*line, 1)]),
        }
    }
    found
}

fn split_runs(runs: &[(usize, usize)], mut taken: usize) -> [Vec<(usize, usize)>; 2] {
    let mut parts = [Vec::new(), Vec::new()];
    for (start, count) in runs {
        let first = taken.min(*count);
        if first > 0 {
            parts[0].push((*start, first));
        }
        if first < *count {
            parts[1].push((start + first, count - first));
        }
        taken -= first;
    }
    parts
}

/// A portion before it has a part and an id. `text` is the caller's number for each text.
#[derive(Default)]
pub(super) struct Draft {
    pub(super) pieces: Vec<(usize, Span)>,
    pub(super) characters: usize,
    pub(super) words: usize,
}

/// Fills portions one after another with whatever text it is given.
pub(super) struct Packer {
    limit: usize,
    opening: usize,
    open: Draft,
    /// The least room the open portion is cut into.
    worth_cutting: usize,
    since_word: usize,
    closed: Vec<Draft>,
}
impl Packer {
    pub(super) fn new(limit: usize, parts: usize) -> Self {
        Self {
            worth_cutting: WORTH_CUTTING,
            ..Self::starting_with(limit, limit, parts)
        }
    }

    /// The first portion takes at most `first` characters, and stays empty where nothing
    /// fits in that.
    fn starting_with(first: usize, limit: usize, parts: usize) -> Self {
        let opening = OPENING_LINES + 2 * parts.to_string().len();
        Self {
            limit,
            opening,
            // The room a smaller first portion lacks counts as used.
            open: Draft {
                characters: opening + (limit - first),
                ..Draft::default()
            },
            worth_cutting: 0,
            since_word: 0,
            closed: Vec::new(),
        }
    }

    fn room(&self) -> usize {
        PIECE.min(self.limit.saturating_sub(self.open.characters + 2 * WORD))
    }

    fn close(&mut self) {
        if self.since_word > 0 {
            self.open.characters += WORD;
            self.open.words += 1;
        }
        self.since_word = 0;
        self.worth_cutting = WORTH_CUTTING;
        let empty = Draft {
            characters: self.opening,
            ..Draft::default()
        };
        self.closed.push(std::mem::replace(&mut self.open, empty));
    }

    fn push(&mut self, text: usize, passage: &Passage, span: Span) {
        let characters = passage.print(&span).chars().count();
        self.open.pieces.push((text, span));
        self.open.characters += characters;
        self.since_word += characters;
        if self.since_word >= WORD_EVERY {
            self.open.characters += WORD;
            self.open.words += 1;
            self.since_word = 0;
        }
    }

    pub(super) fn add(&mut self, text: usize, passage: &Passage, listed: &[usize]) -> Result<()> {
        for runs in stretches(passage.lines, listed) {
            self.add_runs(text, passage, runs, Opening::Fresh)?;
        }
        Ok(())
    }

    fn best_room(&self) -> usize {
        PIECE.min(self.limit - self.opening - 2 * WORD)
    }

    fn add_runs(
        &mut self,
        text: usize,
        passage: &Passage,
        mut runs: Vec<(usize, usize)>,
        mut opening: Opening,
    ) -> Result<()> {
        while let Some((line, _)) = runs.first().copied() {
            let count: usize = runs.iter().map(|run| run.1).sum();
            let room = self.room();
            let fitting = passage.fitting(&runs, opening, room);
            if fitting < count && room < self.worth_cutting.min(self.best_room()) {
                self.close();
                continue;
            }
            if fitting > 0 {
                let [taken, left] = split_runs(&runs, fitting);
                self.push(
                    text,
                    passage,
                    Span::Lines {
                        opening,
                        runs: taken,
                    },
                );
                runs = left;
            } else if room < self.best_room() {
                self.close();
                continue;
            } else {
                self.add_part(
                    text,
                    passage,
                    line,
                    opening,
                    0,
                    passage.lines.get(line).len(),
                )?;
                runs = split_runs(&runs, 1)[1].clone();
            }
            opening = Opening::Cut;
        }
        Ok(())
    }

    /// Bytes `fresh..end` of a line that no piece holds whole.
    fn add_part(
        &mut self,
        text: usize,
        passage: &Passage,
        line: usize,
        opening: Opening,
        mut fresh: usize,
        end: usize,
    ) -> Result<()> {
        loop {
            let room = self.room();
            let full = room == self.best_room();
            let Some(mut span) = passage
                .part(line, opening, fresh, room)
                .filter(|_| full || room >= self.worth_cutting)
            else {
                ensure!(
                    !full,
                    "no portion holds this text; please report this defect"
                );
                self.close();
                continue;
            };
            let Span::Part { end: reached, .. } = &mut span else {
                return Ok(());
            };
            *reached = end.min(*reached);
            fresh = *reached;
            self.push(text, passage, span);
            if fresh == end {
                return Ok(());
            }
        }
    }

    pub(super) fn finish(mut self) -> Vec<Draft> {
        if !self.open.pieces.is_empty() {
            self.close();
        }
        self.closed
    }
}

impl Draft {
    /// The same text as two drafts or more, the first of at most `first` characters and
    /// empty where nothing fits in that. `read` hands over a text by the caller's number.
    pub(super) fn split(
        &self,
        first: usize,
        limit: usize,
        parts: usize,
        mut read: impl FnMut(usize, &mut dyn FnMut(&Passage) -> Result<()>) -> Result<()>,
    ) -> Result<Vec<Self>> {
        let mut packer = Packer::starting_with(first.min(limit), limit, parts);
        for pieces in self.pieces.chunk_by(|one, next| one.0 == next.0) {
            read(pieces[0].0, &mut |passage| {
                pieces.iter().try_for_each(|(text, span)| match span {
                    Span::Lines { opening, runs } => {
                        packer.add_runs(*text, passage, runs.clone(), *opening)
                    }
                    Span::Part {
                        opening,
                        line,
                        fresh,
                        end,
                        ..
                    } => packer.add_part(*text, passage, *line, *opening, *fresh, *end),
                })
            })?;
        }
        let mut drafts = packer.finish();
        if let Some(draft) = drafts.first_mut() {
            draft.characters -= limit - first.min(limit);
        }
        Ok(drafts)
    }
}

/// What a portion prints, from its pieces as printed.
pub(super) fn print_portion(
    id: &PortionId,
    part: usize,
    parts: usize,
    pieces: &[String],
) -> String {
    let words = check_words(id, pieces.len() + 1);
    let mut words = words.iter();
    let mut out = format!(
        "portion {id}, part {part} of {parts}\n\
         margins: \"+\" to read, \"*\" to read, a part of a line, \" \" context, \"~\" context, a part of a line\n"
    );
    let mut since_word = 0;
    for piece in pieces {
        out.push_str(piece);
        since_word += piece.chars().count();
        if since_word >= WORD_EVERY {
            push_word(words.next(), &mut out);
            since_word = 0;
        }
    }
    if since_word > 0 {
        push_word(words.next(), &mut out);
    }
    out
}

fn push_word(word: Option<&String>, out: &mut String) {
    if let Some(word) = word {
        out.push_str(&format!("[check word {word}]\n"));
    }
}

/// The first `count` check words of a portion, no two alike.
pub(super) fn check_words(id: &PortionId, count: usize) -> Vec<String> {
    const CONSONANTS: &[u8; 16] = b"bdfghjklmnprstvz";
    const VOWELS: &[u8; 4] = b"aeio";
    let mut words = Vec::with_capacity(count);
    let mut drawn: u64 = 0;
    while words.len() < count {
        let mut bits: Key = digest(&[b"check word", id.0.as_bytes(), &drawn.to_be_bytes()]);
        drawn += 1;
        let mut word = String::with_capacity(6);
        for _ in 0..3 {
            word.push(char::from(CONSONANTS[(bits & 15) as usize]));
            word.push(char::from(VOWELS[(bits >> 4 & 3) as usize]));
            bits >>= 6;
        }
        if !words.contains(&word) {
            words.push(word);
        }
    }
    words
}

pub(super) fn path_label(number: usize, path: &str) -> String {
    let characters = path.chars().count();
    if characters <= 200 {
        return format!("[path {number}] {path}");
    }
    let first: String = path.chars().take(80).collect();
    let last: String = path.chars().skip(characters - 80).collect();
    format!("[path {number}] {first} ... {last}")
}
