//! The written forms of a value: finding each in text, and writing a fake the same way.
use crate::matching::normalized;
use anyhow::Result;
use jiff::civil::Date;
use regex::Regex;
use std::sync::LazyLock;

/// What a replacement map holds for a value `remove` deleted; never written into text.
pub(crate) const REMOVED: &str = "[removed]";

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const UNITS: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateStyle {
    Iso,
    /// Month first: `03/14/1980`, `3-14-1980`.
    Numeric {
        padded: bool,
        separator: char,
    },
    /// `March 14, 1980`, `Mar 14th, 1980`, `14 March 1980`.
    Named {
        short: bool,
        day_first: bool,
        ordinal: bool,
    },
    /// `March fourteenth, nineteen eighty`, `the fourteenth of March, two thousand ten`.
    Spoken {
        the_of: bool,
        thousand: bool,
    },
}
const DATE_STYLES: [DateStyle; 16] = [
    DateStyle::Iso,
    DateStyle::Numeric {
        padded: true,
        separator: '/',
    },
    DateStyle::Numeric {
        padded: false,
        separator: '/',
    },
    DateStyle::Numeric {
        padded: true,
        separator: '-',
    },
    DateStyle::Numeric {
        padded: false,
        separator: '-',
    },
    DateStyle::Named {
        short: false,
        day_first: false,
        ordinal: false,
    },
    DateStyle::Named {
        short: true,
        day_first: false,
        ordinal: false,
    },
    DateStyle::Named {
        short: false,
        day_first: true,
        ordinal: false,
    },
    DateStyle::Named {
        short: true,
        day_first: true,
        ordinal: false,
    },
    DateStyle::Named {
        short: false,
        day_first: false,
        ordinal: true,
    },
    DateStyle::Named {
        short: true,
        day_first: false,
        ordinal: true,
    },
    DateStyle::Named {
        short: false,
        day_first: true,
        ordinal: true,
    },
    DateStyle::Spoken {
        the_of: false,
        thousand: false,
    },
    DateStyle::Spoken {
        the_of: false,
        thousand: true,
    },
    DateStyle::Spoken {
        the_of: true,
        thousand: false,
    },
    DateStyle::Spoken {
        the_of: true,
        thousand: true,
    },
];

/// How one occurrence of a value is written, so its fake can be written the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// As the value itself is written, ignoring case and spacing.
    Exact,
    Date(DateStyle),
    PhoneDigits,
    PhoneSpoken,
    NameForward,
    /// `Last, First`.
    NameReversed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    Date(Date),
    /// The digits, a leading country code `1` dropped.
    Phone(String),
    /// Words in their spoken order, first name first.
    Name(Vec<String>),
    Email,
    Text,
}

fn ordinal_suffix(day: i8) -> &'static str {
    match (day % 10, day / 10) {
        (_, 1) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    }
}
fn below_hundred(n: u32) -> String {
    match n {
        0..20 => UNITS[n as usize].into(),
        _ if n.is_multiple_of(10) => TENS[(n / 10) as usize].into(),
        _ => format!("{}-{}", TENS[(n / 10) as usize], UNITS[(n % 10) as usize]),
    }
}
fn ordinal_words(day: i8) -> String {
    let ordinal = |n: u32| match n {
        1 => "first".to_owned(),
        2 => "second".into(),
        3 => "third".into(),
        5 => "fifth".into(),
        8 => "eighth".into(),
        9 => "ninth".into(),
        12 => "twelfth".into(),
        20 => "twentieth".into(),
        30 => "thirtieth".into(),
        n => format!("{}th", UNITS[n as usize]),
    };
    let day = day as u32;
    if day < 20 || day.is_multiple_of(10) {
        ordinal(day)
    } else {
        format!("{}-{}", TENS[(day / 10) as usize], ordinal(day % 10))
    }
}
/// A year as said aloud: `nineteen eighty`, `nineteen oh five`, or `two thousand ten`.
fn year_words(year: i16, thousand: bool) -> Option<String> {
    let (high, low) = ((year / 100) as u32, (year % 100) as u32);
    if thousand {
        (high == 20).then(|| match low {
            0 => "two thousand".into(),
            _ => format!("two thousand {}", below_hundred(low)),
        })
    } else {
        ((11..=20).contains(&high) && !(high == 20 && low < 10)).then(|| match low {
            0 => format!("{} hundred", below_hundred(high)),
            1..10 => format!("{} oh {}", below_hundred(high), UNITS[low as usize]),
            _ => format!("{} {}", below_hundred(high), below_hundred(low)),
        })
    }
}

pub(crate) fn render_date(date: Date, style: DateStyle) -> Option<String> {
    let month = MONTHS[date.month() as usize - 1];
    Some(match style {
        DateStyle::Iso => format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day()),
        DateStyle::Numeric { padded, separator } => {
            if padded {
                format!(
                    "{:02}{separator}{:02}{separator}{}",
                    date.month(),
                    date.day(),
                    date.year()
                )
            } else {
                format!(
                    "{}{separator}{}{separator}{}",
                    date.month(),
                    date.day(),
                    date.year()
                )
            }
        }
        DateStyle::Named {
            short,
            day_first,
            ordinal,
        } => {
            let month = if short { &month[..3] } else { month };
            let day = if ordinal {
                format!("{}{}", date.day(), ordinal_suffix(date.day()))
            } else {
                date.day().to_string()
            };
            if day_first {
                format!("{day} {month} {}", date.year())
            } else {
                format!("{month} {day}, {}", date.year())
            }
        }
        DateStyle::Spoken { the_of, thousand } => {
            let year = year_words(date.year(), thousand)?;
            let day = ordinal_words(date.day());
            if the_of {
                format!("the {day} of {month}, {year}")
            } else {
                format!("{month} {day}, {year}")
            }
        }
    })
}

fn month_number(word: &str) -> Option<i8> {
    let word = word.to_lowercase();
    MONTHS
        .iter()
        .position(|m| {
            let m = m.to_lowercase();
            word == m || (word.len() >= 3 && m.starts_with(&word) && word.len() <= 4)
        })
        .map(|i| i as i8 + 1)
}

/// Words of a spoken text, lowercase, hyphens and commas read as spaces.
fn spoken_words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| c.is_whitespace() || c == '-' || c == ',')
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}
fn spoken_ordinal(words: &[String]) -> Option<i8> {
    (1..=31).find(|day| spoken_words(&ordinal_words(*day)) == words)
}
fn spoken_year(words: &[String]) -> Option<(i16, bool)> {
    (1100..=2099).find_map(|year| {
        [false, true].into_iter().find_map(|thousand| {
            year_words(year, thousand)
                .filter(|said| spoken_words(said) == words)
                .map(|_| (year, thousand))
        })
    })
}

static ISO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{4})-(\d{2})-(\d{2})$").unwrap());
static NUMERIC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{1,2})([/-])(\d{1,2})[/-](\d{4})$").unwrap());
static NAMED_MONTH_FIRST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\p{L}+)\.?\s+(\d{1,2})(st|nd|rd|th)?,?\s+(\d{4})$").unwrap());
static NAMED_DAY_FIRST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{1,2})(st|nd|rd|th)?\s+(\p{L}+)\.?,?\s+(\d{4})$").unwrap());

/// The date a value writes, in whichever style it is written.
pub(crate) fn parse_date(value: &str) -> Option<(Date, DateStyle)> {
    let value = value.trim();
    let date = |y: &str, m: i8, d: &str| Date::new(y.parse().ok()?, m, d.parse().ok()?).ok();
    if let Some(c) = ISO.captures(value) {
        return Some((date(&c[1], c[2].parse().ok()?, &c[3])?, DateStyle::Iso));
    }
    if let Some(c) = NUMERIC.captures(value) {
        let style = DateStyle::Numeric {
            padded: c[1].len() == 2 && c[3].len() == 2,
            separator: c[2].chars().next()?,
        };
        return Some((date(&c[4], c[1].parse().ok()?, &c[3])?, style));
    }
    if let Some(c) = NAMED_MONTH_FIRST.captures(value) {
        let style = DateStyle::Named {
            short: c[1].chars().count() < 5
                && c[1].len() < MONTHS[month_number(&c[1])? as usize - 1].len(),
            day_first: false,
            ordinal: c.get(3).is_some(),
        };
        return Some((date(&c[4], month_number(&c[1])?, &c[2])?, style));
    }
    if let Some(c) = NAMED_DAY_FIRST.captures(value) {
        let style = DateStyle::Named {
            short: c[3].len() < MONTHS[month_number(&c[3])? as usize - 1].len(),
            day_first: true,
            ordinal: c.get(2).is_some(),
        };
        return Some((date(&c[4], month_number(&c[3])?, &c[1])?, style));
    }
    let words = spoken_words(value);
    let (the_of, rest) = match words.first().map(String::as_str) {
        Some("the") => (true, &words[1..]),
        _ => (false, &words[..]),
    };
    let (month, day, year) = if the_of {
        let of = rest.iter().position(|w| w == "of")?;
        (rest.get(of + 1)?, &rest[..of], rest.get(of + 2..)?)
    } else {
        let month = rest.first()?;
        let split =
            (1..=2).find(|n| rest.len() > n + 1 && spoken_ordinal(&rest[1..=*n]).is_some())?;
        (month, &rest[1..=split], &rest[split + 1..])
    };
    let month = MONTHS
        .iter()
        .position(|m| m.to_lowercase() == *month)
        .map(|i| i as i8 + 1)?;
    let (year, thousand) = spoken_year(year)?;
    let date = Date::new(year, month, spoken_ordinal(day)?).ok()?;
    Some((date, DateStyle::Spoken { the_of, thousand }))
}

fn digit_word(word: &str) -> Option<char> {
    match word.to_lowercase().as_str() {
        "oh" => Some('0'),
        word => UNITS[..10]
            .iter()
            .position(|unit| *unit == word)
            .and_then(|digit| char::from_digit(digit as u32, 10)),
    }
}
/// The digits of a dialable-length number written with digits and punctuation, or as
/// spoken digits, a leading country code `1` dropped.
pub(crate) fn parse_phone(value: &str) -> Option<(String, Form)> {
    let value = value.trim();
    let digits: String = value.chars().filter(char::is_ascii_digit).collect();
    let (digits, form) = if !digits.is_empty() {
        let punctuation = value
            .chars()
            .all(|c| c.is_ascii_digit() || " ()+-.".contains(c));
        (punctuation.then_some(digits)?, Form::PhoneDigits)
    } else {
        let words = value
            .split(|c: char| c.is_whitespace() || ",.-".contains(c))
            .filter(|w| !w.is_empty())
            .map(digit_word)
            .collect::<Option<String>>()?;
        (words, Form::PhoneSpoken)
    };
    match digits.len() {
        7 | 10 => Some((digits, form)),
        11 if digits.starts_with('1') => Some((digits[1..].into(), form)),
        _ => None,
    }
}

static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}$").unwrap()
});
static NAME_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\p{Lu}[\p{L}'’-]*\.?$").unwrap());

/// A person's name of one to four capitalized words, or `Last, First`, in spoken order.
pub(crate) fn parse_name(value: &str) -> Option<(Vec<String>, Form)> {
    let (words, form) = match value.split_once(',') {
        Some((last, rest)) => {
            let mut words: Vec<String> = rest.split_whitespace().map(str::to_owned).collect();
            words.push(last.trim().to_owned());
            (words, Form::NameReversed)
        }
        None => (
            value.split_whitespace().map(str::to_owned).collect(),
            Form::NameForward,
        ),
    };
    ((1..=4).contains(&words.len()) && words.iter().all(|w| NAME_WORD.is_match(w)))
        .then_some((words, form))
}

/// What a value is, judged from how it is written alone, and the form it is written in.
pub(crate) fn analyze(value: &str) -> (Kind, Form) {
    if EMAIL.is_match(value.trim()) {
        return (Kind::Email, Form::Exact);
    }
    if let Some((date, style)) = parse_date(value) {
        return (Kind::Date(date), Form::Date(style));
    }
    if let Some((digits, form)) = parse_phone(value) {
        return (Kind::Phone(digits), form);
    }
    if let Some((words, form)) = parse_name(value)
        && words.len() > 1
    {
        return (Kind::Name(words), form);
    }
    (Kind::Text, Form::Exact)
}

/// The identities a value claims, any one shared with another value making them the same
/// value: its text, and the date, number, address or name parts it writes.
pub(crate) fn identities(value: &str) -> Vec<String> {
    let mut keys = vec![format!("t:{}", normalized(value))];
    match analyze(value).0 {
        Kind::Date(date) => keys.push(format!("d:{date}")),
        Kind::Phone(digits) => keys.push(format!("p:{digits}")),
        Kind::Email => keys.push(format!("e:{}", value.trim().to_lowercase())),
        Kind::Name(words) => {
            keys.push(format!("n:{}", normalized(&words.join(" "))));
            keys.extend(words.iter().map(|w| format!("t:{}", normalized(w))));
        }
        Kind::Text => {}
    }
    keys
}
/// The one identity two writings of the same value share, whatever their forms.
pub(crate) fn primary_identity(value: &str) -> String {
    match analyze(value).0 {
        Kind::Date(date) => format!("d:{date}"),
        Kind::Phone(digits) => format!("p:{digits}"),
        Kind::Email => format!("e:{}", value.trim().to_lowercase()),
        Kind::Name(words) => format!("n:{}", normalized(&words.join(" "))),
        Kind::Text => format!("t:{}", normalized(value)),
    }
}

fn case_like(original: &str, text: &str) -> String {
    let letters: Vec<char> = original.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        text.to_uppercase()
    } else if !letters.is_empty() && letters.iter().all(|c| c.is_lowercase()) {
        text.to_lowercase()
    } else {
        text.into()
    }
}
fn tokens(text: &str) -> Vec<(usize, usize)> {
    let mut result = Vec::new();
    let mut start = None;
    for (index, c) in text.char_indices() {
        let word = c.is_alphanumeric() || c == '\'' || c == '’';
        match (word, start) {
            (true, None) => start = Some(index),
            (false, Some(s)) => {
                result.push((s, index));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        result.push((s, text.len()));
    }
    result
}
/// `rendered` written into `original`'s punctuation and spacing word by word when the two
/// have as many words, else `rendered` in `original`'s case.
fn substitute(original: &str, rendered: &str) -> String {
    let (old, new) = (tokens(original), tokens(rendered));
    if old.len() != new.len() {
        return case_like(original, rendered);
    }
    let mut result = String::new();
    let mut last = 0;
    for ((start, end), (from, to)) in old.into_iter().zip(new) {
        result.push_str(&original[last..start]);
        result.push_str(&case_like(&original[start..end], &rendered[from..to]));
        last = end;
    }
    result.push_str(&original[last..]);
    result
}
fn substitute_digits(original: &str, digits: &str) -> Option<String> {
    let count = original.chars().filter(char::is_ascii_digit).count();
    let digits = match count.checked_sub(digits.len()) {
        Some(0) => digits.to_owned(),
        Some(1)
            if original
                .trim_start_matches(|c: char| !c.is_ascii_digit())
                .starts_with('1') =>
        {
            format!("1{digits}")
        }
        _ => return None,
    };
    let mut fake = digits.chars();
    Some(
        original
            .chars()
            .map(|c| {
                if c.is_ascii_digit() {
                    fake.next().unwrap_or(c)
                } else {
                    c
                }
            })
            .collect(),
    )
}
fn substitute_spoken(original: &str, digits: &str) -> Option<String> {
    let words = tokens(original);
    let digits = match words.len().checked_sub(digits.len()) {
        Some(0) => digits.to_owned(),
        Some(1) => format!("1{digits}"),
        _ => return None,
    };
    let mut result = String::new();
    let mut last = 0;
    for ((start, end), digit) in words.into_iter().zip(digits.chars()) {
        let word = &original[start..end];
        let said = match digit.to_digit(10)? {
            0 if word.eq_ignore_ascii_case("oh") => "oh",
            digit => UNITS[digit as usize],
        };
        result.push_str(&original[last..start]);
        result.push_str(&case_like(word, said));
        last = end;
    }
    result.push_str(&original[last..]);
    Some(result)
}

/// `fake` written in `form`, the way `original` writes the value it replaces; `None` when
/// `fake` cannot be written that way.
pub(crate) fn render(fake: &str, form: Form, original: &str) -> Option<String> {
    if fake == REMOVED {
        return Some(String::new());
    }
    match form {
        // Only words written in a case of their own, a name or a month, follow the original's;
        // a token or a generated id is written exactly.
        Form::Exact if parse_name(fake).is_some() || EMAIL.is_match(fake) => {
            Some(case_like(original, fake))
        }
        Form::Exact => Some(fake.into()),
        Form::Date(style) => {
            let (date, _) = parse_date(fake)?;
            let rendered = render_date(date, style).or_else(|| match style {
                DateStyle::Spoken { the_of, thousand } => render_date(
                    date,
                    DateStyle::Spoken {
                        the_of,
                        thousand: !thousand,
                    },
                ),
                _ => None,
            })?;
            // Spoken words do not pair one for one: `ninth` against `twenty-fifth`.
            Some(if matches!(style, DateStyle::Spoken { .. }) {
                case_like(original, &rendered)
            } else {
                substitute(original, &rendered)
            })
        }
        Form::PhoneDigits => substitute_digits(original, &parse_phone(fake)?.0),
        Form::PhoneSpoken => substitute_spoken(original, &parse_phone(fake)?.0),
        Form::NameForward => Some(substitute(original, &parse_name(fake)?.0.join(" "))),
        Form::NameReversed => {
            let (mut words, _) = parse_name(fake)?;
            let last = words.pop()?;
            Some(substitute(
                original,
                &format!("{last}, {}", words.join(" ")),
            ))
        }
    }
}

/// Where a pattern's match may start and end: not inside a longer run of the same kind.
#[derive(Clone, Copy)]
enum Edge {
    Word,
    Digits,
    Email,
}
impl Edge {
    fn joins(self, c: char) -> bool {
        match self {
            Self::Word => c.is_alphanumeric(),
            Self::Digits => c.is_ascii_digit(),
            Self::Email => c.is_alphanumeric() || "_%+-@".contains(c),
        }
    }
}

/// One occurrence of a value: its byte range and the form it is written in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Hit {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) form: Form,
}

/// One value compiled once into a pattern per form it can be written in.
pub(crate) struct Matcher {
    patterns: Vec<(Regex, Form, Edge)>,
}
/// One pattern of a matcher, with the value as that pattern finds it written.
struct Pattern {
    regex: String,
    form: Form,
    edge: Edge,
    written: String,
}
fn flexible(text: &str) -> String {
    tokens(text)
        .iter()
        .map(|(start, end)| regex::escape(&text[*start..*end]))
        .collect::<Vec<_>>()
        .join(r"[\s,.\-]+")
}
impl Matcher {
    /// Every form of `real`; with `fake`, only those `fake` can be written in.
    pub(crate) fn new(real: &str, fake: Option<&str>) -> Result<Self> {
        let real = real.trim();
        let words = real
            .split_whitespace()
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join(r"\s+");
        anyhow::ensure!(!words.is_empty(), "known values must not be empty");
        let (kind, _) = analyze(real);
        let mut patterns = vec![Pattern {
            regex: format!("(?i){words}"),
            form: Form::Exact,
            edge: if kind == Kind::Email {
                Edge::Email
            } else {
                Edge::Word
            },
            written: real.into(),
        }];
        match &kind {
            Kind::Date(date) => {
                for style in DATE_STYLES {
                    if let Some(written) = render_date(*date, style) {
                        let numeric = matches!(style, DateStyle::Iso | DateStyle::Numeric { .. });
                        patterns.push(Pattern {
                            regex: if numeric {
                                regex::escape(&written)
                            } else {
                                format!("(?i){}", flexible(&written))
                            },
                            form: Form::Date(style),
                            edge: if numeric { Edge::Digits } else { Edge::Word },
                            written,
                        });
                    }
                }
            }
            Kind::Phone(digits) => {
                patterns.push(Pattern {
                    regex: digits
                        .chars()
                        .map(|c| c.to_string())
                        .collect::<Vec<_>>()
                        .join(r"[\s().+\-]{0,3}"),
                    form: Form::PhoneDigits,
                    edge: Edge::Digits,
                    written: digits.clone(),
                });
                let said: Vec<&str> = digits
                    .chars()
                    .map(|c| UNITS[c.to_digit(10).unwrap_or_default() as usize])
                    .collect();
                patterns.push(Pattern {
                    regex: format!(
                        "(?i){}",
                        said.iter()
                            .map(|w| if *w == "zero" { "(?:zero|oh)" } else { w })
                            .collect::<Vec<_>>()
                            .join(r"[\s,.\-]+")
                    ),
                    form: Form::PhoneSpoken,
                    edge: Edge::Word,
                    written: said.join(" "),
                });
            }
            Kind::Name(words) => {
                let escaped: Vec<_> = words.iter().map(|w| regex::escape(w)).collect();
                let (last, rest) = escaped.split_last().unwrap_or((&escaped[0], &[]));
                let (said_last, said_rest) = words.split_last().unwrap_or((&words[0], &[]));
                patterns.push(Pattern {
                    regex: format!(r"(?i){}", escaped.join(r"\s+")),
                    form: Form::NameForward,
                    edge: Edge::Word,
                    written: words.join(" "),
                });
                patterns.push(Pattern {
                    regex: format!(r"(?i){last}\s*,\s*{}", rest.join(r"\s+")),
                    form: Form::NameReversed,
                    edge: Edge::Word,
                    written: format!("{said_last}, {}", said_rest.join(" ")),
                });
            }
            Kind::Email | Kind::Text => {}
        }
        let mut compiled: Vec<(Regex, Form, Edge)> = Vec::new();
        for pattern in patterns {
            let writable =
                fake.is_none_or(|fake| render(fake, pattern.form, &pattern.written).is_some());
            if writable && !compiled.iter().any(|(r, _, _)| r.as_str() == pattern.regex) {
                compiled.push((Regex::new(&pattern.regex)?, pattern.form, pattern.edge));
            }
        }
        Ok(Self { patterns: compiled })
    }

    /// Every occurrence in `text`, earlier forms first where two cover the same place.
    pub(crate) fn hits(&self, text: &str) -> Vec<Hit> {
        let mut hits: Vec<Hit> = Vec::new();
        for (pattern, form, edge) in &self.patterns {
            for found in pattern.find_iter(text) {
                let before = text[..found.start()].chars().next_back();
                let after = text[found.end()..].chars().next();
                let first = found.as_str().chars().next();
                let last = found.as_str().chars().next_back();
                let bounded = |outside: Option<char>, inside: Option<char>| {
                    !(outside.is_some_and(|c| edge.joins(c))
                        && inside.is_some_and(|c| edge.joins(c)))
                };
                if found.is_empty()
                    || !bounded(before, first)
                    || !bounded(after, last)
                    || hits
                        .iter()
                        .any(|h| h.start < found.end() && found.start() < h.end)
                {
                    continue;
                }
                hits.push(Hit {
                    start: found.start(),
                    end: found.end(),
                    form: *form,
                });
            }
        }
        hits.sort_by_key(|h| h.start);
        hits
    }
}
