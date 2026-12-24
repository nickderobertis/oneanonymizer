//! Whole words from the pieces a token classifier reports.
//!
//! A model labels word pieces, so one word may come back as several findings, or as part of
//! one. Only labels whose plugin manifest declares `spans` are aligned: any other finding,
//! such as a regex's `value` group, covers exactly what its detector meant it to.
use crate::{
    Finding, LabelSpan, forms,
    workflow::{Detected, Extent},
};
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

/// Titles written before a name, lowercase and without a period.
const TITLES: [&str; 17] = [
    "dr",
    "doctor",
    "mr",
    "mister",
    "mrs",
    "missus",
    "ms",
    "miss",
    "mx",
    "prof",
    "professor",
    "rev",
    "reverend",
    "sir",
    "madam",
    "ma'am",
    "maam",
];
/// Greetings and filler words a transcript opens a line with, lowercase.
const FILLERS: [&str; 51] = [
    "hi",
    "hi there",
    "hello",
    "hello there",
    "hey",
    "hey there",
    "howdy",
    "greetings",
    "good morning",
    "good afternoon",
    "good evening",
    "good night",
    "good day",
    "goodbye",
    "bye",
    "bye bye",
    "welcome",
    "thanks",
    "thank you",
    "please",
    "sorry",
    "yes",
    "yeah",
    "yep",
    "yup",
    "no",
    "nope",
    "nah",
    "ok",
    "okay",
    "alright",
    "all right",
    "right",
    "sure",
    "well",
    "so",
    "you know",
    "i mean",
    "oh",
    "ah",
    "uh",
    "uh huh",
    "uhh",
    "um",
    "umm",
    "er",
    "erm",
    "hm",
    "hmm",
    "mm",
    "mhm",
];
const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];
const SHORT_WEEKDAYS: [&str; 11] = [
    "mon", "tue", "tues", "wed", "weds", "thu", "thur", "thurs", "fri", "sat", "sun",
];

/// The words of `text`, lowercase, with a straight apostrophe.
fn lower_words(text: &[char]) -> Vec<String> {
    text.split(|c| !is_word(*c) && !is_apostrophe(*c))
        .map(|word| {
            word.iter()
                .collect::<String>()
                .to_lowercase()
                .replace('’', "'")
        })
        .map(|word| word.trim_matches('\'').to_owned())
        .filter(|word| !word.is_empty())
        .collect()
}
pub(crate) fn is_title(word: &str) -> bool {
    TITLES.contains(
        &word
            .strip_suffix('.')
            .unwrap_or(word)
            .to_lowercase()
            .replace('’', "'")
            .as_str(),
    )
}
/// Whether `text` holds no word but titles.
fn only_titles(text: &[char]) -> bool {
    lower_words(text).iter().all(|word| is_title(word))
}
/// Whether `text` holds titles, greetings and filler words and no other word.
fn is_filler(text: &[char]) -> bool {
    let words = lower_words(text);
    let mut rest = words.as_slice();
    while !rest.is_empty() {
        let taken = (1..=rest.len().min(2)).rev().find(|n| {
            let phrase = rest[..*n].join(" ");
            FILLERS.contains(&phrase.as_str()) || TITLES.contains(&phrase.as_str())
        });
        let Some(taken) = taken else {
            return false;
        };
        rest = &rest[taken..];
    }
    !words.is_empty()
}
/// Whether `text` holds weekday names, one or a list of them, and no other word.
fn is_weekdays(text: &[char]) -> bool {
    let weekday = |word: &str| {
        let word = word.strip_suffix("'s").unwrap_or(word);
        SHORT_WEEKDAYS.contains(&word) || WEEKDAYS.contains(&word.strip_suffix('s').unwrap_or(word))
    };
    let words = lower_words(text);
    words.iter().any(|word| weekday(word))
        && words
            .iter()
            .all(|word| weekday(word) || ["and", "or", "to", "through"].contains(&word.as_str()))
}
/// How many characters of `name` are titles before the name itself, `Dr. and Mrs. ` among
/// them; none when no name follows.
fn title_length(name: &[char]) -> usize {
    let word_end = |start: usize| {
        name[start..]
            .iter()
            .position(|c| !is_word(*c) && !is_apostrophe(*c))
            .map_or(name.len(), |n| start + n)
    };
    let past_spaces = |start: usize| {
        name[start..]
            .iter()
            .position(|c| !c.is_whitespace())
            .map_or(name.len(), |n| start + n)
    };
    let past_title = |start: usize| {
        let mut end = word_end(start);
        if !is_title(&name[start..end].iter().collect::<String>()) {
            return None;
        }
        let period = name.get(end) == Some(&'.');
        end += usize::from(period);
        let next = past_spaces(end);
        (next > end || period).then_some(next)
    };
    let mut length = 0;
    while let Some(next) = past_title(length) {
        length = next;
        let and = name[next..]
            .iter()
            .position(|c| c.is_whitespace())
            .map_or(name.len(), |n| next + n);
        let joined = past_spaces(and);
        if ["and", "&"].contains(&name[next..and].iter().collect::<String>().as_str())
            && past_title(joined).is_some()
        {
            length = joined;
        }
    }
    if only_titles(&name[length..]) {
        0
    } else {
        length
    }
}
/// `d`, a name, without the title it opens with. One with its own replacement stays exact.
pub(crate) fn without_title(mut d: Detected) -> Detected {
    let name: Vec<char> = d.finding.value.chars().collect();
    let length = title_length(&name);
    if length > 0 && d.replacement.is_none() {
        d.finding.start += length;
        d.finding.value = name[length..].iter().collect();
        d.extent = Extent::AfterTitle;
    }
    d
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

    /// Each ISO 8601 calendar date or timestamp that stands as a word of its own.
    fn iso_tokens(&self) -> Vec<Range<usize>> {
        let text: String = self.0.iter().collect();
        let (mut byte, mut index) = (0, 0);
        let mut tokens = Vec::new();
        for found in forms::ISO_TOKEN.find_iter(&text) {
            index += text[byte..found.start()].chars().count();
            byte = found.start();
            let token = index..index + found.as_str().chars().count();
            let opens = !self.word_before(token.start) || self.escape_letter(token.start - 1);
            if opens && !self.word_at(token.end) {
                tokens.push(token);
            }
        }
        tokens
    }

    /// Whether a title stands right before `index`, making the word there a name: `Dr. Oh`.
    fn titled(&self, index: usize) -> bool {
        let spaced = self.0[..index]
            .iter()
            .rev()
            .take_while(|c| c.is_whitespace() && **c != '\n')
            .count();
        let end = index - spaced;
        let length = self.0[..end]
            .iter()
            .rev()
            .take_while(|c| is_word(**c) || is_apostrophe(**c) || **c == '.')
            .count();
        index > end && is_title(&self.0[end - length..end].iter().collect::<String>())
    }

    /// Whether `span`, found under a label of `kind`, names no one: a weekday under a date,
    /// or titles, greetings and filler words under a name. After a title such a word is a
    /// surname, `Oh` or `So`.
    fn names_no_one(&self, span: &Range<usize>, kind: LabelSpan) -> bool {
        let value = &self.0[span.clone()];
        match kind {
            LabelSpan::Word => false,
            LabelSpan::Date => is_weekdays(value),
            LabelSpan::Name => {
                let name = span.start + title_length(value);
                let surname = self.titled(name)
                    && self.0[name].is_uppercase()
                    && !only_titles(&self.0[name..span.end]);
                is_filler(value) && !surname
            }
        }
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
        if kind != LabelSpan::Name && cut_at_connector {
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
    /// The label a date was reported under inside an ISO 8601 token, which decides the token's.
    iso: Option<String>,
    /// Whether any of it was reported as part of a word.
    broken: bool,
    finding: Finding,
}
impl Piece {
    /// `finding` widened to whole words, and a date to the whole of each of `iso_tokens` it
    /// starts or ends in, or nothing when it holds no letter or digit.
    fn new(
        text: &Text,
        iso_tokens: &[Range<usize>],
        finding: Finding,
        kind: LabelSpan,
    ) -> Option<Self> {
        let reported = finding.start..finding.end;
        if !text.has_word(&reported) {
            return None;
        }
        let trimmed = match kind {
            LabelSpan::Name => text.without_outer_marks(reported.clone()),
            LabelSpan::Word | LabelSpan::Date => reported.clone(),
        };
        let mut whole = trimmed.clone();
        let mut iso = None;
        if kind == LabelSpan::Date {
            for token in iso_tokens
                .iter()
                .filter(|t| t.start < reported.end && reported.start < t.end)
            {
                whole = whole.start.min(token.start)..whole.end.max(token.end);
                iso = Some(finding.label.clone());
            }
        }
        let span = text.whole_words(whole, kind);
        Some(Self {
            kind,
            broken: span != trimmed,
            span,
            labels: BTreeMap::from([(finding.label.clone(), (reported.len(), finding.score))]),
            reported: vec![reported],
            iso,
            finding,
        })
    }
    /// Whether `next`, which starts no earlier, is another piece of the same words. Findings
    /// the detector itself reported over the same text under two labels stay two.
    fn continues_in(&self, next: &Self, text: &Text) -> bool {
        if (self.kind == LabelSpan::Name) != (next.kind == LabelSpan::Name) {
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
        self.iso = self.iso.take().or(next.iso);
        self.broken = true;
    }
    /// The finding of each name, date or word, under the label reported over most of it.
    fn findings(self, text: &Text, kinds: &BTreeMap<String, LabelSpan>) -> Vec<Finding> {
        let score = self.labels.values().map(|(_, s)| *s).fold(0.0, f64::max);
        let label = self.iso.unwrap_or_else(|| {
            self.labels
                .into_iter()
                .max_by(|(_, a), (_, b)| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))
                .map_or_else(|| self.finding.label.clone(), |(label, _)| label)
        });
        let kind = kinds.get(&label).copied().unwrap_or(self.kind);
        let spans = match kind {
            LabelSpan::Name => text.names(self.span),
            LabelSpan::Word | LabelSpan::Date => vec![self.span],
        };
        spans
            .into_iter()
            .filter(|span| !text.names_no_one(span, kind))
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

/// `detected` in `text`, each finding under a label in `spans` covering whole words, the
/// pieces of one word made one finding, and those that name no one dropped. A finding with its own replacement stays exact: its
/// detector wrote that text for exactly what it reported.
pub(crate) fn align(
    text: &str,
    detected: Vec<Detected>,
    spans: &BTreeMap<String, LabelSpan>,
) -> Vec<Detected> {
    let text = Text(text.chars().collect());
    let dates = detected
        .iter()
        .any(|d| spans.get(&d.finding.label) == Some(&LabelSpan::Date));
    let iso_tokens = if dates { text.iso_tokens() } else { Vec::new() };
    let mut aligned = Vec::new();
    let mut pieces = Vec::new();
    for d in detected {
        match spans.get(&d.finding.label) {
            Some(kind) if d.replacement.is_none() => {
                pieces.extend(Piece::new(&text, &iso_tokens, d.finding, *kind));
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
            .flat_map(|piece| piece.findings(&text, spans))
            .map(|finding| Detected {
                span: spans.get(&finding.label).copied(),
                ..Detected::from(finding)
            }),
    );
    aligned
}
