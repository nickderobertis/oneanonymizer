//! Whole words from the pieces a token classifier reports.
//!
//! A model labels word pieces, so one word may come back as several findings, or as part of
//! one. Only labels whose plugin manifest declares `spans` are aligned: any other finding,
//! such as a regex's `value` group, covers exactly what its detector meant it to.
use crate::{
    Finding, LabelSpan,
    forms::{self, Form, PersonName},
    workflow::{Detected, Extent},
};
use regex::Regex;
use serde::Deserialize;
use std::{collections::BTreeMap, ops::Range, sync::LazyLock};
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

/// Digits joined by single dots, as in a version or an IP address.
static DOTTED_NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+(?:\.\d+)+").unwrap());

/// Whether `letter`, after `before` read backwards, is the letter of an escape, the `n` of a
/// JSON string's `\n`, which is no part of the word written after it.
fn is_escape_letter(letter: char, before: impl Iterator<Item = char>) -> bool {
    matches!(letter, 'b' | 'f' | 'n' | 'r' | 't')
        && before.take_while(|c| *c == '\\').count() % 2 == 1
}

/// Where in a text a known value counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(from = "bool")]
pub(crate) enum Placement {
    #[default]
    Anywhere,
    /// Only where it neither starts nor ends inside a word.
    WholeWords,
}
/// `whole_words: true` in a `known-values` step's settings.
impl From<bool> for Placement {
    fn from(whole_words: bool) -> Self {
        if whole_words {
            Self::WholeWords
        } else {
            Self::Anywhere
        }
    }
}

/// Whether the bytes `range` of `text` neither start nor end inside a word.
pub(crate) fn stands_alone(text: &str, range: &Range<usize>) -> bool {
    let inside_word = |at: usize| {
        let mut before = text[..at].chars().rev();
        before.next().is_some_and(|previous| {
            is_word(previous)
                && text[at..].chars().next().is_some_and(is_word)
                && !is_escape_letter(previous, before)
        })
    };
    !inside_word(range.start) && !inside_word(range.end)
}
/// Each match that stands alone in `text`, `find` giving the first from a place on; one that
/// does not hides no other that starts within it.
pub(crate) fn standing_alone(
    text: &str,
    find: impl Fn(usize) -> Option<Range<usize>>,
) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(hit) = find(from) {
        let Some(first) = text[hit.clone()].chars().next() else {
            break;
        };
        if stands_alone(text, &hit) {
            from = hit.end;
            found.push(hit);
        } else {
            from = hit.start + first.len_utf8();
        }
    }
    found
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
/// The titles whose period is part of them, lowercase.
const ABBREVIATED_TITLES: [&str; 7] = ["dr", "mr", "mrs", "ms", "mx", "prof", "rev"];
/// Greetings, filler words, and words that address people in general, lowercase.
const FILLERS: [&str; 61] = [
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
    "guys",
    "you guys",
    "folks",
    "you folks",
    "y'all",
    "yall",
    "everyone",
    "everybody",
    "all",
    "you all",
];
/// Words that stand beside a name in ordinary speech, lowercase. A word that is also a name in
/// common use, such as `will`, `mark` or `do`, stays out, so that no name is trimmed away.
const ORDINARY: [&str; 175] = [
    "a",
    "the",
    "this",
    "that",
    "these",
    "those",
    "it",
    "its",
    "it's",
    "i",
    "i'm",
    "im",
    "i've",
    "i'll",
    "me",
    "my",
    "mine",
    "we",
    "we're",
    "our",
    "us",
    "you",
    "your",
    "you're",
    "he",
    "he's",
    "she",
    "she's",
    "his",
    "him",
    "her",
    "they",
    "they're",
    "their",
    "them",
    "who",
    "who's",
    "is",
    "isn't",
    "are",
    "was",
    "were",
    "be",
    "been",
    "am",
    "has",
    "have",
    "had",
    "does",
    "did",
    "can",
    "could",
    "would",
    "should",
    "and",
    "or",
    "but",
    "if",
    "not",
    "for",
    "from",
    "to",
    "of",
    "in",
    "on",
    "at",
    "by",
    "with",
    "about",
    "as",
    "up",
    "out",
    "here",
    "here's",
    "there",
    "there's",
    "that's",
    "what",
    "what's",
    "when",
    "where",
    "why",
    "how",
    "because",
    "just",
    "also",
    "then",
    "than",
    "now",
    "still",
    "again",
    "too",
    "very",
    "call",
    "called",
    "calling",
    "calls",
    "speak",
    "speaking",
    "talk",
    "talking",
    "ask",
    "asked",
    "asking",
    "see",
    "seeing",
    "saw",
    "need",
    "needs",
    "want",
    "wants",
    "wanted",
    "get",
    "gets",
    "got",
    "know",
    "think",
    "let",
    "say",
    "says",
    "said",
    "tell",
    "told",
    "take",
    "takes",
    "took",
    "named",
    "born",
    "name",
    "names",
    "first",
    "last",
    "middle",
    "full",
    "caller",
    "agent",
    "patient",
    "patients",
    "nurse",
    "client",
    "customer",
    "member",
    "speaker",
    "user",
    "husband",
    "wife",
    "son",
    "daughter",
    "mother",
    "father",
    "mom",
    "mum",
    "dad",
    "brother",
    "sister",
    "aunt",
    "uncle",
    "cousin",
    "grandmother",
    "grandfather",
    "grandma",
    "grandpa",
    "parent",
    "child",
    "baby",
    "kid",
    "friend",
    "partner",
    "refill",
    "appointment",
    "prescription",
    "medication",
    "today",
    "tomorrow",
    "yesterday",
];
/// Words a sentence ends in, so that a name typed right after its period is no file extension:
/// `call me.joe`.
const PRONOUNS: [&str; 7] = ["me", "you", "him", "her", "it", "us", "them"];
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
/// Whether `word`, lowercase, stands beside names rather than in one.
fn is_ordinary(word: &str) -> bool {
    ORDINARY.contains(&word)
        || FILLERS
            .iter()
            .any(|f| f.split(' ').any(|part| part == word))
}
/// Whether `text` holds only ordinary words, in any case.
fn only_ordinary(text: &[char]) -> bool {
    let words = lower_words(text);
    !words.is_empty() && words.iter().all(|word| is_ordinary(word))
}
/// The name `value` writes in any case; none when an ordinary lowercase word is part of it,
/// which would be replaced wherever else it is written.
pub(crate) fn found_name(value: &str) -> Option<(PersonName, Form)> {
    forms::parse_name_in_any_case(value).filter(|(name, _)| {
        !name.words().iter().any(|word| {
            word.starts_with(char::is_lowercase)
                && !forms::is_abbreviation(word)
                && only_ordinary(&word.chars().collect::<Vec<_>>())
        })
    })
}
/// Whether `text` holds titles, fillers and words addressing anyone, and no other word.
fn is_filler(text: &[char]) -> bool {
    let words = lower_words(text);
    !words.is_empty() && only_fillers(&words)
}
/// Whether each of `words`, lowercase, is a title or part of a filler phrase.
fn only_fillers(words: &[String]) -> bool {
    let mut rest = words;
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
    true
}
/// Whether a title stands right before `index`, making the word there a name: `Dr. Oh`.
fn titled(text: &[char], index: usize) -> bool {
    title_before(text, index).is_some()
}
/// The title right before `index`, with its period.
fn title_before(text: &[char], index: usize) -> Option<String> {
    let spaced = text[..index]
        .iter()
        .rev()
        .take_while(|c| c.is_whitespace() && **c != '\n')
        .count();
    let end = index - spaced;
    let length = text[..end]
        .iter()
        .rev()
        .take_while(|c| is_word(**c) || is_apostrophe(**c) || **c == '.')
        .count();
    let title: String = text[end - length..end].iter().collect();
    (index > end && is_title(&title)).then_some(title)
}
/// Whether the word at `index` is a surname for the title before it. A period after a title
/// written in full ends a sentence instead: `Yes, sir. Okay, Elian`.
fn is_titled_surname(text: &[char], index: usize) -> bool {
    text[index].is_uppercase()
        && title_before(text, index).is_some_and(|title| {
            title
                .strip_suffix('.')
                .is_none_or(|title| ABBREVIATED_TITLES.contains(&title.to_lowercase().as_str()))
        })
}
/// Whether `span` of `text`, a name, holds a fake and otherwise only titles, fillers, and an
/// `and` between two fakes. `fakes` tells of each character of `text` whether a fake holds it.
pub(crate) fn only_fakes_and_fillers(text: &[char], span: Range<usize>, fakes: &[bool]) -> bool {
    let mut index = span.start;
    let mut fake_before = false;
    while index < span.end {
        let fake = fakes[index];
        let end = (index..span.end)
            .find(|i| fakes[*i] != fake)
            .unwrap_or(span.end);
        if !fake {
            let surname = (index..end).any(|i| {
                is_word(text[i])
                    && (i == index || !is_word(text[i - 1]))
                    && is_titled_surname(text, i)
                    && !lower_words(&text[i..end])
                        .first()
                        .is_some_and(|word| is_title(word))
            });
            let words = lower_words(&text[index..end]);
            let between_fakes = fake_before && end < span.end;
            let filler = if between_fakes {
                words.split(|word| word == "and").all(only_fillers)
            } else {
                only_fillers(&words)
            };
            if surname || !filler {
                return false;
            }
        }
        fake_before |= fake;
        index = end;
    }
    fake_before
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

    /// Whether `index` holds the letter of an escape.
    fn escape_letter(&self, index: usize) -> bool {
        self.at(index)
            .is_some_and(|letter| is_escape_letter(letter, self.0[..index].iter().rev().copied()))
    }

    /// The characters each match of `regex` covers.
    fn matches(&self, regex: &Regex) -> Vec<Range<usize>> {
        let text: String = self.0.iter().collect();
        let (mut byte, mut index) = (0, 0);
        let mut matches = Vec::new();
        for found in regex.find_iter(&text) {
            index += text[byte..found.start()].chars().count();
            byte = found.start();
            matches.push(index..index + found.as_str().chars().count());
        }
        matches
    }

    /// Each ISO 8601 calendar date or timestamp that stands as a word of its own.
    fn iso_tokens(&self) -> Vec<Range<usize>> {
        let mut tokens = self.matches(&forms::ISO_TOKEN);
        tokens.retain(|token| {
            let opens = !self.word_before(token.start) || self.escape_letter(token.start - 1);
            opens && !self.word_at(token.end)
        });
        tokens
    }

    /// Whether `word` is the extension of a file name, the `yaml` of `refill-notes.yaml`,
    /// judged by how the file name is written, since any word can be an extension.
    fn is_extension(&self, word: &Range<usize>) -> bool {
        let in_stem = |c: char| is_word(c) || is_connector(c);
        let goes_on = self
            .at(word.end)
            .is_some_and(|c| in_stem(c) || matches!(c, '@' | '/'))
            || (self.at(word.end) == Some('.') && self.word_at(word.end + 1));
        if word.is_empty() || goes_on || self.before(word.start) != Some('.') {
            return false;
        }
        let dot = word.start - 1;
        let mut start = dot;
        while self.before(start).is_some_and(|c| in_stem(c) || c == '.')
            && !self.escape_letter(start - 1)
        {
            start -= 1;
        }
        let stem = &self.0[start..dot];
        if !stem.last().is_some_and(|c| in_stem(*c)) || self.before(start) == Some('@') {
            return false;
        }
        // `left.Elian` opens a sentence, but no sentence ends in the stem of `visit_2.Rmd`.
        let extension = &self.0[word.clone()];
        let sentence_case =
            extension[0].is_uppercase() && extension.iter().any(|c| c.is_lowercase());
        let plain = stem.iter().all(|c| c.is_alphabetic());
        let before_name = matches!(stem, [initial] if initial.is_uppercase())
            || only_titles(stem)
            || PRONOUNS.contains(&stem.iter().collect::<String>().to_lowercase().as_str());
        !(plain && (sentence_case || before_name))
    }

    /// Whether a line ends at `index`, by a line break or the letter of an escaped one.
    fn breaks_line(&self, index: usize) -> bool {
        matches!(self.0[index], '\n' | '\r')
            || (matches!(self.0[index], 'n' | 'r') && self.escape_letter(index))
    }

    /// Where the value starts when `start`, the first word of a line, opens a key before a
    /// colon: one lowercase word, or ordinary words in any case.
    fn past_key(&self, start: usize) -> Option<usize> {
        let length = self.0[start..]
            .iter()
            .position(|c| !(is_word(*c) || is_connector(*c) || *c == ' '))?;
        let key = &self.0[start..start + length];
        let quoted = matches!(self.at(start + length), Some('"' | '\''));
        let colon = start + length + usize::from(quoted);
        let one_lowercase = !key.contains(&' ') && !key.iter().any(|c| c.is_uppercase());
        (self.at(colon) == Some(':') && (one_lowercase || only_ordinary(key))).then_some(colon + 1)
    }

    /// The part of `span` on each line it touches.
    fn lines(&self, span: Range<usize>) -> Vec<Range<usize>> {
        let mut lines = Vec::new();
        let mut start = span.start;
        // An escape's letter that opens the span ends the line before it.
        let breaks = (span.start + 1..span.end).filter(|i| self.breaks_line(*i));
        for end in breaks.chain([span.end]) {
            lines.push(start..end);
            start = end + 1;
        }
        lines
    }

    /// The part of `span`, a name, on each line it touches, without the key a later line
    /// opens with.
    fn name_lines(&self, span: Range<usize>) -> Vec<Range<usize>> {
        let mut lines = Vec::new();
        for part in self.lines(span.clone()) {
            let start = part.start;
            let mut line = self.without_outer_marks(part);
            if start > span.start
                && let Some(value) = self.past_key(line.start)
            {
                line = self.without_outer_marks(value.min(line.end)..line.end);
            }
            if !line.is_empty() {
                lines.push(line);
            }
        }
        lines
    }

    /// Whether `span`, found under a label of `kind`, names no one: a weekday under a date,
    /// or under a name a file extension, or titles and fillers. After a title such a word is
    /// a surname, `Oh` or `So`.
    fn names_no_one(&self, span: &Range<usize>, kind: LabelSpan) -> bool {
        let value = &self.0[span.clone()];
        match kind {
            LabelSpan::Word => false,
            LabelSpan::Date => is_weekdays(value),
            LabelSpan::Name => {
                let name = span.start + title_length(value);
                let surname = titled(&self.0, name)
                    && self.0[name].is_uppercase()
                    && !only_titles(&self.0[name..span.end]);
                self.is_extension(span) || (is_filler(value) && !surname)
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

    /// `span` without the marks around it, but for the `+` of a phone number's country code.
    fn without_outer_punctuation(&self, span: Range<usize>) -> Range<usize> {
        let start = span.start;
        let mut trimmed = self.without_outer_marks(span);
        let digit = self.at(trimmed.start).is_some_and(|c| c.is_numeric());
        if trimmed.start > start && digit && self.before(trimmed.start) == Some('+') {
            trimmed.start -= 1;
        }
        trimmed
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

    /// `span`, found under a `word` label, widened to the words and the `dotted` numbers it
    /// starts and ends in, without the marks around them.
    fn whole_value(&self, mut span: Range<usize>, dotted: &[Range<usize>]) -> Range<usize> {
        loop {
            let words = self.whole_words(span.clone(), LabelSpan::Word);
            let mut whole = words.clone();
            for number in dotted {
                let cut = |at: usize| number.start < at && at < number.end;
                if cut(words.start) || cut(words.end) {
                    whole = whole.start.min(number.start)..whole.end.max(number.end);
                }
            }
            // A number may itself stand in a longer word, the `v0.4.0` of `.4`.
            if whole == words {
                return self.without_outer_punctuation(whole);
            }
            span = whole;
        }
    }

    /// Whether the character at `index` ends one phrase of a name span, as a comma does.
    fn ends_phrase(&self, index: usize) -> bool {
        match self.0[index] {
            c if is_word(c) || c.is_whitespace() => false,
            c if is_apostrophe(c) || c == '-' => {
                !(self.word_before(index) && self.word_at(index + 1))
            }
            // `J. Marlowe` and `dr. marlowe` go on; `Zane. let` and `Marlowe.PDF` do not.
            '.' => {
                let letters = |c: &&char| is_word(**c);
                let before = self.0[..index].iter().rev().take_while(letters).count();
                let after = self.0[index + 1..].iter().take_while(letters).count();
                let abbreviated = before == 1
                    || is_title(&self.0[index - before..index].iter().collect::<String>());
                let capital_next = self.0[index + 1..]
                    .iter()
                    .find(|c| !c.is_whitespace())
                    .is_some_and(|c| c.is_uppercase());
                self.is_extension(&(index + 1..index + 1 + after)) || !(abbreviated || capital_next)
            }
            _ => true,
        }
    }

    /// The words of `span`, in the phrases punctuation parts it into.
    fn phrases(&self, span: Range<usize>) -> Vec<Vec<Range<usize>>> {
        let mut phrases = vec![Vec::new()];
        let mut index = span.start;
        while index < span.end {
            if self.ends_phrase(index) {
                phrases.push(Vec::new());
                index += 1;
                continue;
            }
            let word = index;
            while index < span.end && !self.0[index].is_whitespace() && !self.ends_phrase(index) {
                index += 1;
            }
            if index > word
                && let Some(phrase) = phrases.last_mut()
            {
                phrase.push(word..index);
            }
            index = index.max(word + 1);
        }
        phrases
    }

    /// Whether the word at `index` of `phrase` is an ordinary one beside a name: written in
    /// lowercase, or opening a phrase that goes on in lowercase, as `Its` in `Its for joe`.
    fn beside_name(&self, phrase: &[Range<usize>], index: usize) -> bool {
        let lowercase = |word: &Range<usize>| self.0[word.start].is_lowercase();
        only_ordinary(&self.0[phrase[index].clone()])
            && (lowercase(&phrase[index]) || (index == 0 && phrase.get(1).is_some_and(lowercase)))
    }

    /// The names in `span`: all of it when it is one capitalized name, else what ordinary
    /// words leave of each phrase. Of a span that crosses punctuation and has a capitalized
    /// word, each phrase is first cut to its capitalized words.
    fn names(&self, span: Range<usize>) -> Vec<Range<usize>> {
        let value: String = self.0[span.clone()].iter().collect();
        if forms::parse_name(&value).is_some() {
            return vec![span];
        }
        let phrases = self.phrases(span);
        let capital = |phrase: &[Range<usize>], index: usize| {
            self.0[phrase[index].start].is_uppercase() && !self.beside_name(phrase, index)
        };
        let by_capitals = phrases.len() > 1
            && phrases
                .iter()
                .any(|phrase| (0..phrase.len()).any(|i| capital(phrase, i)));
        let mut names = Vec::new();
        for phrase in &phrases {
            let mut capitals = (0..phrase.len()).filter(|i| capital(phrase, *i));
            let kept = match (by_capitals, capitals.next()) {
                (false, _) => 0..phrase.len(),
                (true, Some(first)) => first..capitals.next_back().unwrap_or(first) + 1,
                (true, None) => continue,
            };
            let mut name: Option<Range<usize>> = None;
            for index in kept {
                if self.beside_name(phrase, index) {
                    names.extend(name.take());
                } else {
                    let start = name.map_or(phrase[index].start, |n| n.start);
                    name = Some(start..phrase[index].end);
                }
            }
            names.extend(name);
        }
        names
            .into_iter()
            .map(|name| self.without_outer_marks(name))
            .filter(|name| !name.is_empty())
            .collect()
    }
}

/// What in a text a finding never covers only a part of, beside its words.
struct Tokens {
    iso: Vec<Range<usize>>,
    dotted: Vec<Range<usize>>,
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
    /// `finding` widened to whole words, a date also to the whole of each of `tokens.iso` it
    /// starts or ends in and a word to each of `tokens.dotted`, or nothing when it holds no
    /// letter or digit.
    fn new(text: &Text, tokens: &Tokens, finding: Finding, kind: LabelSpan) -> Option<Self> {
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
            for token in tokens
                .iso
                .iter()
                .filter(|t| t.start < reported.end && reported.start < t.end)
            {
                whole = whole.start.min(token.start)..whole.end.max(token.end);
                iso = Some(finding.label.clone());
            }
        }
        let span = match kind {
            LabelSpan::Word => text.whole_value(whole, &tokens.dotted),
            LabelSpan::Name | LabelSpan::Date => text.whole_words(whole, kind),
        };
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

/// `detected` in `text`, each finding under a label in `spans` covering whole words, a name or
/// a word made one finding a line, the pieces of one word made one finding, and those that name
/// no one dropped. A finding with its own replacement stays exact: its detector wrote that text
/// for exactly what it reported.
pub(crate) fn align(
    text: &str,
    detected: Vec<Detected>,
    spans: &BTreeMap<String, LabelSpan>,
) -> Vec<Detected> {
    let text = Text(text.chars().collect());
    let reports = |kind| {
        detected
            .iter()
            .any(|d| spans.get(&d.finding.label) == Some(&kind))
    };
    let tokens = Tokens {
        iso: if reports(LabelSpan::Date) {
            text.iso_tokens()
        } else {
            Vec::new()
        },
        dotted: if reports(LabelSpan::Word) {
            text.matches(&DOTTED_NUMBER)
        } else {
            Vec::new()
        },
    };
    let mut aligned = Vec::new();
    let mut pieces = Vec::new();
    for d in detected {
        match spans.get(&d.finding.label) {
            Some(kind) if d.replacement.is_none() => {
                let reported = d.finding.start..d.finding.end;
                let spans = match kind {
                    LabelSpan::Name => text.name_lines(reported),
                    LabelSpan::Word => text.lines(reported),
                    LabelSpan::Date => vec![reported],
                };
                pieces.extend(spans.into_iter().filter_map(|span| {
                    let finding = Finding {
                        start: span.start,
                        end: span.end,
                        ..d.finding.clone()
                    };
                    Piece::new(&text, &tokens, finding, *kind)
                }));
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
