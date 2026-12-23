//! Whole words from the pieces a token classifier reports.
//!
//! A model labels word pieces, so one word may come back as several findings, or as part of
//! one. Only labels whose plugin manifest declares `spans` are aligned: any other finding,
//! such as a regex's `value` group, covers exactly what its detector meant it to.
use crate::{Finding, LabelSpan, forms, workflow::Detected};
use std::{collections::BTreeMap, ops::Range};
use unicode_normalization::char::is_combining_mark;

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || is_combining_mark(c)
}
fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '’')
}
/// A character that joins words into one identifier, as in `loc_demo-01`.
fn is_connector(c: char) -> bool {
    matches!(c, '_' | '-')
}

/// One input's characters, and where its words begin and end.
struct Text(Vec<char>);
impl Text {
    fn at(&self, index: usize) -> Option<char> {
        self.0.get(index).copied()
    }
    fn before(&self, index: usize) -> Option<char> {
        index.checked_sub(1).and_then(|i| self.at(i))
    }
    fn word_at(&self, index: usize) -> bool {
        self.at(index).is_some_and(is_word)
    }
    fn word_before(&self, index: usize) -> bool {
        self.before(index).is_some_and(is_word)
    }
    fn has_word(&self, span: &Range<usize>) -> bool {
        self.0[span.clone()].iter().any(|c| is_word(*c))
    }

    fn capitalized(&self, span: &Range<usize>) -> bool {
        self.0[span.clone()].iter().any(|c| c.is_uppercase())
    }

    /// Whether `index` holds the letter of an escape, the `n` of a JSON string's `\n`, which
    /// is no part of the word written after it.
    fn escape_letter(&self, index: usize) -> bool {
        matches!(self.at(index), Some('b' | 'f' | 'n' | 'r' | 't'))
            && self.0[..index]
                .iter()
                .rev()
                .take_while(|c| **c == '\\')
                .count()
                % 2
                == 1
    }

    /// Whether the mark at `index` is inside a name word: `O'Neil` and `Mary-Jane`, but not
    /// the possessive in `Keller's` or the compound in `Keller-led`.
    fn mark_in_name(&self, index: usize) -> bool {
        let (Some(mark), Some(next)) = (self.at(index), self.at(index + 1)) else {
            return false;
        };
        let possessive = matches!(next, 's' | 'S') && !self.word_at(index + 2);
        self.word_before(index)
            && ((is_apostrophe(mark) && is_word(next) && !possessive)
                || (mark == '-' && next.is_uppercase()))
    }

    /// Whether the characters on both sides of `index` belong to one word.
    fn inside_word(&self, index: usize, kind: LabelSpan) -> bool {
        let Some(previous) = index.checked_sub(1) else {
            return false;
        };
        if self.escape_letter(previous) {
            return false;
        }
        (self.word_at(previous) && self.word_at(index))
            || (kind == LabelSpan::Name
                && (self.mark_in_name(index) || self.mark_in_name(previous)))
    }

    /// `span` without the marks around it.
    fn without_outer_marks(&self, mut span: Range<usize>) -> Range<usize> {
        while span.start < span.end && !self.word_at(span.start) {
            span.start += 1;
        }
        while span.start < span.end && !self.word_before(span.end) {
            span.end -= 1;
        }
        span
    }

    /// `span` widened to the words it starts and ends in. One that starts or ends on a
    /// connector inside an identifier is a piece of that whole identifier.
    fn whole_words(&self, mut span: Range<usize>, kind: LabelSpan) -> Range<usize> {
        if self.escape_letter(span.start) && span.len() > 1 {
            span.start += 1;
        }
        let cut_at_connector = (self.at(span.start).is_some_and(is_connector)
            && self.word_before(span.start))
            || (self.before(span.end).is_some_and(is_connector) && self.word_at(span.end));
        if kind == LabelSpan::Word && cut_at_connector {
            let joins = |c: char| is_word(c) || is_connector(c);
            while self.before(span.start).is_some_and(joins) && !self.escape_letter(span.start - 1)
            {
                span.start -= 1;
            }
            while self.at(span.end).is_some_and(joins) {
                span.end += 1;
            }
            return self.without_outer_marks(span);
        }
        while self.inside_word(span.start, kind) {
            span.start -= 1;
        }
        while self.inside_word(span.end, kind) {
            span.end += 1;
        }
        span
    }

    /// Whether the character at `index` ends one phrase of a name span, as a comma does.
    fn ends_phrase(&self, index: usize) -> bool {
        match self.0[index] {
            c if is_word(c) || c.is_whitespace() => false,
            c if is_apostrophe(c) || c == '-' => {
                !(self.word_before(index) && self.word_at(index + 1))
            }
            // `J. Marlowe` and `Dr. Marlowe` go on; `Zane. let` does not.
            '.' => !self.0[index + 1..]
                .iter()
                .find(|c| !c.is_whitespace())
                .is_some_and(|c| c.is_uppercase()),
            _ => true,
        }
    }

    /// The names in `span`: all of it when it is one name or crosses no punctuation, else
    /// each phrase from its first capitalized word to its last. A span with no capitalized
    /// word stays whole, since nothing tells its name from the words beside it.
    fn names(&self, span: Range<usize>) -> Vec<Range<usize>> {
        let value: String = self.0[span.clone()].iter().collect();
        if forms::parse_name(&value).is_some() || !span.clone().any(|i| self.ends_phrase(i)) {
            return vec![span];
        }
        let mut names = Vec::new();
        let mut name: Option<Range<usize>> = None;
        let mut index = span.start;
        while index < span.end {
            if self.ends_phrase(index) {
                names.extend(name.take());
                index += 1;
                continue;
            }
            let word = index;
            while index < span.end && !self.0[index].is_whitespace() && !self.ends_phrase(index) {
                index += 1;
            }
            if self.0[word].is_uppercase() {
                name = Some(name.map_or(word, |n| n.start)..index);
            }
            index = index.max(word + 1);
        }
        names.extend(name);
        if names.is_empty() {
            return vec![span];
        }
        names
            .into_iter()
            .map(|name| self.without_outer_marks(name))
            .collect()
    }
}

/// Findings that cover the same words, as one.
struct Piece {
    kind: LabelSpan,
    span: Range<usize>,
    /// What the detector reported, before widening.
    reported: Vec<Range<usize>>,
    /// How many characters each label was reported over, and its best score.
    labels: BTreeMap<String, (usize, f64)>,
    /// Whether any of it was reported as part of a word.
    broken: bool,
    finding: Finding,
}
impl Piece {
    /// `finding` widened to whole words, or nothing when it holds no letter or digit.
    fn new(text: &Text, finding: Finding, kind: LabelSpan) -> Option<Self> {
        let reported = finding.start..finding.end;
        if !text.has_word(&reported) {
            return None;
        }
        let trimmed = match kind {
            LabelSpan::Name => text.without_outer_marks(reported.clone()),
            LabelSpan::Word => reported.clone(),
        };
        let span = text.whole_words(trimmed.clone(), kind);
        Some(Self {
            kind,
            broken: span != trimmed,
            span,
            labels: BTreeMap::from([(finding.label.clone(), (reported.len(), finding.score))]),
            reported: vec![reported],
            finding,
        })
    }
    /// Whether `next`, which starts no earlier, is another piece of the same words. Findings
    /// the detector itself reported over the same text under two labels stay two.
    fn continues_in(&self, next: &Self, text: &Text) -> bool {
        if self.kind != next.kind {
            return false;
        }
        if next.span.start < self.span.end {
            return self.labels.keys().eq(next.labels.keys())
                || !self.reported.iter().any(|a| {
                    next.reported
                        .iter()
                        .any(|b| a.start < b.end && b.start < a.end)
                });
        }
        if self.kind != LabelSpan::Name {
            return false;
        }
        let between = &text.0[self.span.end..next.span.start];
        if between.iter().any(|c| is_word(*c) || *c == '\n') {
            return false;
        }
        if between.iter().all(|c| c.is_whitespace()) {
            // A classifier reports a run of words under one label as one finding, so a name
            // with a broken word goes on into the name word beside it.
            self.broken || next.broken
        } else {
            // The `born` of `Lev Upton, born`, whether or not the comma was reported too:
            // joined so that it is trimmed as the same phrase.
            text.capitalized(&self.span) && !text.capitalized(&next.span)
        }
    }
    fn join(&mut self, next: Self) {
        self.span.end = self.span.end.max(next.span.end);
        self.reported.extend(next.reported);
        for (label, (length, score)) in next.labels {
            let entry = self.labels.entry(label).or_insert((0, 0.0));
            *entry = (entry.0 + length, entry.1.max(score));
        }
        self.broken = true;
    }
    /// The finding of each name or word, under the label reported over most of it.
    fn findings(self, text: &Text) -> Vec<Finding> {
        let score = self.labels.values().map(|(_, s)| *s).fold(0.0, f64::max);
        let label = self
            .labels
            .into_iter()
            .max_by(|(_, a), (_, b)| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))
            .map_or_else(|| self.finding.label.clone(), |(label, _)| label);
        let spans = match self.kind {
            LabelSpan::Name => text.names(self.span),
            LabelSpan::Word => vec![self.span],
        };
        spans
            .into_iter()
            .map(|span| Finding {
                start: span.start,
                end: span.end,
                value: text.0[span].iter().collect(),
                label: label.clone(),
                score,
                ..self.finding.clone()
            })
            .collect()
    }
}

/// `detected` in `text`, each finding under a label in `spans` covering whole words and the
/// pieces of one word made one finding. A finding with its own replacement stays exact: its
/// detector wrote that text for exactly what it reported.
pub(crate) fn align(
    text: &str,
    detected: Vec<Detected>,
    spans: &BTreeMap<String, LabelSpan>,
) -> Vec<Detected> {
    let text = Text(text.chars().collect());
    let mut aligned = Vec::new();
    let mut pieces = Vec::new();
    for d in detected {
        match spans.get(&d.finding.label) {
            Some(kind) if d.replacement.is_none() => {
                pieces.extend(Piece::new(&text, d.finding, *kind));
            }
            _ => aligned.push(d),
        }
    }
    pieces.sort_by_key(|p| (p.span.start, p.span.end));
    let mut joined: Vec<Piece> = Vec::new();
    for piece in pieces {
        match joined
            .iter_mut()
            .rev()
            .find(|earlier| earlier.continues_in(&piece, &text))
        {
            Some(earlier) => earlier.join(piece),
            None => joined.push(piece),
        }
    }
    aligned.extend(
        joined
            .into_iter()
            .flat_map(|piece| piece.findings(&text))
            .map(Detected::from),
    );
    aligned
}
