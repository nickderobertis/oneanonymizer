//! The texts known real values are written as, searched for inside a fake.
use crate::{
    forms::{self, Kind},
    matching::normalized,
    words::Placement,
};
use std::collections::{BTreeSet, HashSet};

/// Reserved, so no fake address reaches anyone.
pub(crate) const FAKE_EMAIL_DOMAIN: &str = "example.com";

/// How a text stands for a fake, which decides where in it a value of letters counts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Writing {
    /// The fake as its map holds it: a value counts anywhere, as in a scan.
    Held,
    /// Another form of it: `eve` in `seven` is no name, so letters count only as whole words.
    Derived,
}

fn numeric(text: &str) -> bool {
    text.contains(|c: char| c.is_ascii_digit())
}
fn lone_letter(text: &str) -> bool {
    text.chars().count() == 1 && !numeric(text)
}

/// Every form of every known real value, normalized. A fake is searched by looking up its
/// substrings, so the cost does not grow with how many values are known.
#[derive(Default)]
pub(crate) struct RealTexts {
    texts: HashSet<String>,
    /// Those of values that count only as whole words.
    whole_words: HashSet<String>,
    /// How many characters the texts have.
    lengths: BTreeSet<usize>,
}
impl RealTexts {
    pub(crate) fn len(&self) -> usize {
        self.texts.len() + self.whole_words.len()
    }
    /// Count `real` as known, unless it is an initial with its period: one that a map holds, as
    /// earlier releases recorded for `Marla T.`, stands in every fake with that initial.
    pub(crate) fn insert(&mut self, real: &str, placement: Placement) {
        if forms::is_abbreviation(real) {
            return;
        }
        let mut texts = vec![normalized(real)];
        texts.extend(forms::writings(real));
        if let Kind::Date(date) = forms::analyze(real).0 {
            texts.push(date.strftime("%Y%m%d").to_string());
            texts.push(date.strftime("%d/%m/%Y").to_string());
        }
        let digits: String = real.chars().filter(char::is_ascii_digit).collect();
        if digits.len() >= 7 && !real.chars().any(char::is_alphabetic) {
            texts.push(digits);
        }
        // A scan also finds an address by its street alone, and a block by its first line.
        if real.starts_with(|c: char| c.is_ascii_digit())
            && let Some((street, _)) = real.split_once(',')
        {
            texts.push(normalized(street));
        }
        texts.extend(real.trim().lines().next().map(normalized));
        for text in texts.into_iter().filter(|text| !text.is_empty()) {
            self.lengths.insert(text.chars().count());
            match placement {
                Placement::Anywhere => self.texts.insert(text),
                Placement::WholeWords => self.whole_words.insert(text),
            };
        }
    }
    /// Whether `fake`, as held or in another form the library writes it, holds a real value.
    pub(crate) fn holds(&self, fake: &str) -> bool {
        if fake == forms::REMOVED {
            return false;
        }
        let held = normalized(fake);
        match forms::analyze(fake).0 {
            Kind::Email(address) => {
                let drawn = address
                    .as_str()
                    .split_once('@')
                    .is_some_and(|(_, domain)| domain == FAKE_EMAIL_DOMAIN);
                if !drawn {
                    // Another domain is its author's, whose words are no draw's to change.
                    return self.found_in(&held, Writing::Held, numeric);
                }
                let name = held
                    .split_once('@')
                    .or_else(|| held.rsplit_once(" at "))
                    .map_or(held.as_str(), |(name, _)| name);
                self.found_in(name, Writing::Held, |_| true)
            }
            kind => {
                // Written with a country code, a number's first digits follow a `1`.
                let coded = match &kind {
                    Kind::Phone(number) if number.digits().len() == 10 => {
                        let coded = format!("1{}", number.digits());
                        (2..=coded.len()).any(|end| self.texts.contains(&coded[..end]))
                    }
                    _ => false,
                };
                coded
                    || self.found_in(&held, Writing::Held, |_| true)
                    || forms::writings(fake)
                        .iter()
                        .any(|text| self.found_in(text, Writing::Derived, |_| true))
            }
        }
    }
    /// Whether `text` ends in a real value, as written or by its digits alone; a lone letter
    /// is none, since what follows it decides that.
    pub(crate) fn end(&self, text: &str) -> bool {
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        [text.to_lowercase(), digits].iter().any(|text| {
            text.char_indices()
                .map(|(start, _)| &text[start..])
                .any(|part| !lone_letter(part) && self.texts.contains(part))
        })
    }
    fn found_in(&self, text: &str, writing: Writing, counts: impl Fn(&str) -> bool) -> bool {
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let whole_words_only = writing == Writing::Derived && !numeric(text);
        let mut bounds: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
        bounds.push(text.len());
        bounds.iter().enumerate().any(|(first, &start)| {
            let inside = word(text[..start].chars().next_back());
            if whole_words_only && inside {
                return false;
            }
            self.lengths
                .iter()
                .map_while(|length| bounds.get(first + length))
                .any(|&end| {
                    let part = &text[start..end];
                    let whole = !inside && !word(text[end..].chars().next());
                    let known =
                        self.texts.contains(part) || (whole && self.whole_words.contains(part));
                    if !known || !counts(part) {
                        return false;
                    }
                    // A lone letter stands in nearly every word, so it is a value, an
                    // initial, only by itself.
                    match writing {
                        Writing::Held => whole || !lone_letter(part),
                        Writing::Derived => numeric(part) || (whole && !lone_letter(part)),
                    }
                })
        })
    }
}
