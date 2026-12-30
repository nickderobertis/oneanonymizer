//! The written forms of a value: finding each in text, and writing a fake the same way.
use crate::{
    matching::normalized,
    spoken::{self, CountryCode},
    words::{self, Placement},
};
use aho_corasick::AhoCorasick;
use anyhow::Result;
use jiff::civil::Date;
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

/// What a replacement map holds for a value `remove` deleted; never written into text.
// llmlint: ignore[invalid_states_unrepresentable] The map's documented flat real-to-fake JSON spells a deletion this way; tokens and plugin replacements equal to it are refused where they enter.
pub(crate) const REMOVED: &str = "[removed]";

pub(crate) const MONTHS: [&str; 12] = [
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
pub(crate) const UNITS: [&str; 20] = [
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
pub(crate) const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// Whether a numeric date pads its month and day to two digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Padding {
    Padded,
    Bare,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Separator {
    Slash,
    Dash,
}
impl Separator {
    fn of(c: char) -> Option<Self> {
        match c {
            '/' => Some(Self::Slash),
            '-' => Some(Self::Dash),
            _ => None,
        }
    }
    fn char(self) -> char {
        match self {
            Self::Slash => '/',
            Self::Dash => '-',
        }
    }
}
/// `March` or `Mar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MonthName {
    Long,
    Short,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    MonthFirst,
    DayFirst,
}
/// `14` or `14th`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DayNumber {
    Plain,
    Ordinal,
}
/// `March fourteenth` or `the fourteenth of March`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpokenOrder {
    MonthFirst,
    TheOf,
}
/// `nineteen eighty` or `two thousand ten`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum YearWords {
    Century,
    Thousand,
}
impl YearWords {
    fn other(self) -> Self {
        match self {
            Self::Century => Self::Thousand,
            Self::Thousand => Self::Century,
        }
    }
}
/// How a date said digit by digit says its year: `nineteen eighty`, `one nine eight oh`, or
/// `eighty`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DigitYear {
    Words(YearWords),
    Digits,
    /// The last two digits, for a year from 1930 through 2029.
    Short,
}
const DIGIT_YEARS: [DigitYear; 4] = [
    DigitYear::Words(YearWords::Century),
    DigitYear::Words(YearWords::Thousand),
    DigitYear::Digits,
    DigitYear::Short,
];
/// The years a date said digit by digit may be, so a run of digits is not read as a year
/// nobody says.
const DIGIT_DATE_YEARS: std::ops::RangeInclusive<i16> = 1900..=2099;
/// The years two digits say, each the one nearest the present.
const SHORT_YEARS: std::ops::RangeInclusive<i16> = 1930..=2029;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateStyle {
    Iso,
    /// Month first: `03/14/1980`, `3-14-1980`.
    Numeric {
        padding: Padding,
        separator: Separator,
    },
    /// `March 14, 1980`, `Mar 14th, 1980`, `14 March 1980`.
    Named {
        month: MonthName,
        order: Order,
        day: DayNumber,
    },
    /// `March fourteenth, nineteen eighty`, `the fourteenth of March, two thousand ten`.
    Spoken {
        order: SpokenOrder,
        year: YearWords,
    },
    /// Month first, digit by digit: `oh three oh five nineteen eighty`, `three five eighty`.
    Digits {
        padding: Padding,
        year: DigitYear,
    },
}
const DATE_STYLES: [DateStyle; 24] = [
    DateStyle::Iso,
    DateStyle::Numeric {
        padding: Padding::Padded,
        separator: Separator::Slash,
    },
    DateStyle::Numeric {
        padding: Padding::Bare,
        separator: Separator::Slash,
    },
    DateStyle::Numeric {
        padding: Padding::Padded,
        separator: Separator::Dash,
    },
    DateStyle::Numeric {
        padding: Padding::Bare,
        separator: Separator::Dash,
    },
    DateStyle::Named {
        month: MonthName::Long,
        order: Order::MonthFirst,
        day: DayNumber::Plain,
    },
    DateStyle::Named {
        month: MonthName::Short,
        order: Order::MonthFirst,
        day: DayNumber::Plain,
    },
    DateStyle::Named {
        month: MonthName::Long,
        order: Order::DayFirst,
        day: DayNumber::Plain,
    },
    DateStyle::Named {
        month: MonthName::Short,
        order: Order::DayFirst,
        day: DayNumber::Plain,
    },
    DateStyle::Named {
        month: MonthName::Long,
        order: Order::MonthFirst,
        day: DayNumber::Ordinal,
    },
    DateStyle::Named {
        month: MonthName::Short,
        order: Order::MonthFirst,
        day: DayNumber::Ordinal,
    },
    DateStyle::Named {
        month: MonthName::Long,
        order: Order::DayFirst,
        day: DayNumber::Ordinal,
    },
    DateStyle::Spoken {
        order: SpokenOrder::MonthFirst,
        year: YearWords::Century,
    },
    DateStyle::Spoken {
        order: SpokenOrder::MonthFirst,
        year: YearWords::Thousand,
    },
    DateStyle::Spoken {
        order: SpokenOrder::TheOf,
        year: YearWords::Century,
    },
    DateStyle::Spoken {
        order: SpokenOrder::TheOf,
        year: YearWords::Thousand,
    },
    DateStyle::Digits {
        padding: Padding::Padded,
        year: DIGIT_YEARS[0],
    },
    DateStyle::Digits {
        padding: Padding::Padded,
        year: DIGIT_YEARS[1],
    },
    DateStyle::Digits {
        padding: Padding::Padded,
        year: DIGIT_YEARS[2],
    },
    DateStyle::Digits {
        padding: Padding::Padded,
        year: DIGIT_YEARS[3],
    },
    DateStyle::Digits {
        padding: Padding::Bare,
        year: DIGIT_YEARS[0],
    },
    DateStyle::Digits {
        padding: Padding::Bare,
        year: DIGIT_YEARS[1],
    },
    DateStyle::Digits {
        padding: Padding::Bare,
        year: DIGIT_YEARS[2],
    },
    DateStyle::Digits {
        padding: Padding::Bare,
        year: DIGIT_YEARS[3],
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
    /// A run of digits written as digits, with or without spaces and dashes.
    DigitsWritten,
    /// A run of digits said aloud: `eight oh four, double five`.
    DigitsSpoken,
    /// Letters said one by one: `d e s m o n d`.
    Spelled,
    /// One word of a name, its letters said one by one.
    SpelledWord(NameWord),
    /// An email address said aloud: `j smith at example dot com`.
    EmailSpoken,
}
/// Which word of a name an occurrence spells, so a fake name's matching word is spelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameWord {
    /// A word before the last, by its place.
    Given(usize),
    Family,
}
impl Form {
    /// Whether the form says a value aloud, so a fake is said the same way even where the
    /// occurrence is the real value itself.
    pub(crate) fn spoken(self) -> bool {
        matches!(
            self,
            Self::Date(DateStyle::Spoken { .. } | DateStyle::Digits { .. })
                | Self::PhoneSpoken
                | Self::DigitsSpoken
                | Self::Spelled
                | Self::SpelledWord(_)
                | Self::EmailSpoken
        )
    }
}
/// The most bytes a phone number's country code, `+1` and up to three marks or spaces after it,
/// takes before its digits.
const COUNTRY_CODE_LEAD: usize = 2 + 3 * 4;
/// The fewest digits a value needs to be a run of digits rather than text.
const DIGIT_RUN: usize = 4;

/// The seven or ten digits of a phone number, a leading country code `1` dropped.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PhoneNumber(String);
impl PhoneNumber {
    fn new(digits: String) -> Option<Self> {
        match digits.len() {
            7 | 10 => Some(Self(digits)),
            11 if digits.starts_with('1') => Some(Self(digits[1..].into())),
            _ => None,
        }
    }
    pub(crate) fn digits(&self) -> &str {
        &self.0
    }
}
/// One to four words in their spoken order, first name first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PersonName(Vec<String>);
impl PersonName {
    fn new(words: Vec<String>, written: &Regex) -> Option<Self> {
        ((1..=4).contains(&words.len()) && words.iter().all(|w| written.is_match(w)))
            .then_some(Self(words))
    }
    pub(crate) fn words(&self) -> &[String] {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    Date(Date),
    /// An ISO 8601 date and time.
    Timestamp(Timestamp),
    Phone(PhoneNumber),
    /// Two or more words.
    Name(PersonName),
    Email(Address),
    /// Digits that are no date or phone number.
    Digits(DigitRun),
    /// Letters said one by one.
    Spelled(Letters),
    Text,
}
/// An ISO 8601 calendar date and time of day: its date, and the format to write another in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Timestamp {
    date: Date,
    marks: Marks,
    /// The `T` before the time.
    designator: LetterCase,
    precision: Precision,
    fraction: Option<Fraction>,
    zone: Zone,
}
/// Whether a timestamp writes `2026-07-14T15:00` or `20260714T1500`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marks {
    Written,
    Omitted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LetterCase {
    Upper,
    Lower,
}
impl LetterCase {
    fn of(text: &str) -> Self {
        if text.starts_with(char::is_lowercase) {
            Self::Lower
        } else {
            Self::Upper
        }
    }
    fn write(self, upper: char) -> char {
        match self {
            Self::Upper => upper,
            Self::Lower => upper.to_ascii_lowercase(),
        }
    }
}
/// The smallest whole unit a time of day writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Precision {
    Hour,
    Minute,
    Second,
}
/// A decimal fraction of the smallest unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fraction {
    mark: DecimalMark,
    digits: std::num::NonZeroUsize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DecimalMark {
    Point,
    Comma,
}
#[derive(Debug, Clone, PartialEq, Eq)]
enum Zone {
    Unstated,
    Utc(LetterCase),
    Offset(Offset),
}
/// A UTC offset as written, `+05:30`, under a day and its minutes under an hour.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Offset(String);
impl Offset {
    fn new(text: &str) -> Option<Self> {
        let digits = text.strip_prefix(['+', '-'])?.replace(':', "");
        let below = |at: std::ops::Range<usize>, limit: u8| {
            digits
                .get(at)
                .is_none_or(|n| n.parse::<u8>().is_ok_and(|n| n < limit))
        };
        (matches!(digits.len(), 2 | 4) && below(0..2, 24) && below(2..4, 60))
            .then(|| Self(text.into()))
    }
}
impl Timestamp {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let c = TIMESTAMP.captures(value.trim())?;
        let part = |name: &str| {
            c.name(name)
                .or_else(|| c.name(&format!("compact_{name}")))
                .map(|m| m.as_str())
        };
        let compact = part("date")?.replace('-', "");
        let date = Date::new(
            compact[..4].parse().ok()?,
            compact[4..6].parse().ok()?,
            compact[6..].parse().ok()?,
        )
        .ok()?;
        let time = part("time")?.replace(':', "");
        let precision = match time.len() {
            2 => Precision::Hour,
            4 => Precision::Minute,
            _ => Precision::Second,
        };
        // A leap second is second 60.
        for (at, last) in [(0, 24), (2, 59), (4, 60)] {
            if let Some(unit) = time.get(at..at + 2)
                && unit.parse::<u8>().ok()? > last
            {
                return None;
            }
        }
        // Hour 24 is only the end of a day, with nothing after it.
        let after_hour = [&time[2..], part("fraction").unwrap_or_default()].concat();
        if time.starts_with("24") && after_hour.contains(|c| matches!(c, '1'..='9')) {
            return None;
        }
        let fraction = match part("fraction") {
            None => None,
            Some(text) => Some(Fraction {
                mark: if text.starts_with(',') {
                    DecimalMark::Comma
                } else {
                    DecimalMark::Point
                },
                digits: std::num::NonZeroUsize::new(text.len() - 1)?,
            }),
        };
        Some(Self {
            date,
            marks: if part("date")?.contains('-') {
                Marks::Written
            } else {
                Marks::Omitted
            },
            designator: LetterCase::of(part("designator")?),
            precision,
            fraction,
            zone: match part("zone") {
                None => Zone::Unstated,
                Some(zone @ ("Z" | "z")) => Zone::Utc(LetterCase::of(zone)),
                Some(offset) => Zone::Offset(Offset::new(offset)?),
            },
        })
    }
    pub(crate) fn date(&self) -> Date {
        self.date
    }
    /// Another timestamp of the same format on `date`, its time drawn by `below`, which gives
    /// a number under its argument, and its zone designator the same.
    pub(crate) fn redrawn(&self, date: Date, mut below: impl FnMut(u8) -> u8) -> Option<String> {
        let mut fake = render_date(date, DateStyle::Iso)?;
        if self.marks == Marks::Omitted {
            fake = fake.replace('-', "");
        }
        fake.push(self.designator.write('T'));
        let limits: &[u8] = match self.precision {
            Precision::Hour => &[24],
            Precision::Minute => &[24, 60],
            Precision::Second => &[24, 60, 60],
        };
        let units: Vec<String> = limits.iter().map(|n| format!("{:02}", below(*n))).collect();
        fake.push_str(&units.join(match self.marks {
            Marks::Written => ":",
            Marks::Omitted => "",
        }));
        if let Some(fraction) = self.fraction {
            fake.push(match fraction.mark {
                DecimalMark::Point => '.',
                DecimalMark::Comma => ',',
            });
            fake.extend((0..fraction.digits.get()).map(|_| char::from(b'0' + below(10))));
        }
        match &self.zone {
            Zone::Unstated => {}
            Zone::Utc(case) => fake.push(case.write('Z')),
            Zone::Offset(offset) => fake.push_str(&offset.0),
        }
        Some(fake)
    }
}
/// An email address, lowercase.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Address(String);
impl Address {
    pub(crate) fn new(address: &str) -> Option<Self> {
        let address = address.trim();
        EMAIL
            .is_match(address)
            .then(|| Self(address.to_lowercase()))
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}
/// [`DIGIT_RUN`] or more ASCII digits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct DigitRun(String);
impl DigitRun {
    fn new(digits: String) -> Option<Self> {
        (digits.len() >= DIGIT_RUN && digits.chars().all(|c| c.is_ascii_digit()))
            .then_some(Self(digits))
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}
/// Three or more letters, lowercase and run together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Letters(String);
impl Letters {
    pub(crate) fn new(letters: &str) -> Option<Self> {
        (letters.chars().count() >= 3 && letters.chars().all(char::is_alphabetic))
            .then(|| Self(letters.to_lowercase()))
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// What makes two writings the same value: any one shared identity joins them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Identity {
    /// The text itself, ignoring case and spacing.
    Text(String),
    Date(Date),
    Phone(PhoneNumber),
    Email(Address),
    /// A full name, ignoring case and spacing.
    Name(String),
    /// A run of digits, however written or said.
    Digits(DigitRun),
}
impl Identity {
    pub(crate) fn text(value: &str) -> Self {
        Self::Text(normalized(value))
    }
}

/// The letter of `word` when it writes a name's word as an initial, `T` or `T.`.
pub(crate) fn initial(word: &str) -> Option<char> {
    let mut letters = word.strip_suffix('.').unwrap_or(word).chars();
    letters
        .next()
        .filter(|c| c.is_alphabetic() && letters.next().is_none())
}
/// Whether `value` is an initial with its period, which names no one by itself.
pub(crate) fn is_abbreviation(value: &str) -> bool {
    let value = value.trim();
    value.ends_with('.') && initial(value).is_some()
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
pub(crate) fn below_hundred(n: u32) -> String {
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
fn year_words(year: i16, words: YearWords) -> Option<String> {
    let (high, low) = ((year / 100) as u32, (year % 100) as u32);
    if words == YearWords::Thousand {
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

/// A year as a date said digit by digit says it.
fn digit_year(year: i16, style: DigitYear) -> Option<String> {
    if !DIGIT_DATE_YEARS.contains(&year) {
        return None;
    }
    match style {
        DigitYear::Words(words) => year_words(year, words),
        DigitYear::Digits => {
            Some(digit_pairs(year as u32 / 100) + " " + &digit_pairs(year as u32 % 100))
        }
        DigitYear::Short => SHORT_YEARS
            .contains(&year)
            .then(|| digit_pair_or_number(year as u32 % 100)),
    }
}
/// Two digits said one by one, `0` as `oh`: `oh three`, `one two`.
fn digit_pairs(n: u32) -> String {
    let said = |d: u32| if d == 0 { "oh" } else { UNITS[d as usize] };
    format!("{} {}", said(n / 10), said(n % 10))
}
/// Two digits said as a number, or as `oh five` below ten.
fn digit_pair_or_number(n: u32) -> String {
    if n < 10 {
        digit_pairs(n)
    } else {
        below_hundred(n)
    }
}

pub(crate) fn render_date(date: Date, style: DateStyle) -> Option<String> {
    let month = MONTHS[date.month() as usize - 1];
    Some(match style {
        DateStyle::Iso => format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day()),
        DateStyle::Numeric { padding, separator } => {
            let separator = separator.char();
            if padding == Padding::Padded {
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
            month: name,
            order,
            day,
        } => {
            let month = if name == MonthName::Short {
                &month[..3]
            } else {
                month
            };
            let day = if day == DayNumber::Ordinal {
                format!("{}{}", date.day(), ordinal_suffix(date.day()))
            } else {
                date.day().to_string()
            };
            if order == Order::DayFirst {
                format!("{day} {month} {}", date.year())
            } else {
                format!("{month} {day}, {}", date.year())
            }
        }
        DateStyle::Spoken { order, year } => {
            let year = year_words(date.year(), year)?;
            let day = ordinal_words(date.day());
            if order == SpokenOrder::TheOf {
                format!("the {day} of {month}, {year}")
            } else {
                format!("{month} {day}, {year}")
            }
        }
        DateStyle::Digits { padding, year } => {
            let year = digit_year(date.year(), year)?;
            let (month, day) = (date.month() as u32, date.day() as u32);
            if padding == Padding::Padded {
                format!("{} {} {year}", digit_pairs(month), digit_pairs(day))
            } else {
                format!("{} {} {year}", below_hundred(month), below_hundred(day))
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
/// The year words say, checked against how [`year_words`] says it.
fn spoken_year(words: &[String]) -> Option<(i16, YearWords)> {
    let (year, style) = match words {
        [two, thousand, rest @ ..] if two == "two" && thousand == "thousand" => {
            let low = if rest.is_empty() {
                0
            } else {
                spoken::spoken_number(rest)?
            };
            (2000 + low, YearWords::Thousand)
        }
        [high, rest @ ..] => {
            let low = match rest {
                [hundred] if hundred == "hundred" => 0,
                [oh, unit] if oh == "oh" => spoken::spoken_number(std::slice::from_ref(unit))?,
                _ => spoken::spoken_number(rest)?,
            };
            (spoken::number(high)? * 100 + low, YearWords::Century)
        }
        [] => return None,
    };
    let year = i16::try_from(year).ok()?;
    year_words(year, style)
        .filter(|said| spoken_words(said) == words)
        .map(|_| (year, style))
}
/// A date said digit by digit, month first, its words as [`spoken_words`] gives them.
fn spoken_digit_date(words: &[String]) -> Option<(Date, DateStyle)> {
    let words: Vec<String> = words
        .iter()
        .map(|w| if w == "zero" { "oh".into() } else { w.clone() })
        .collect();
    let number = |part: &[String], padding: Padding| -> Option<i8> {
        let n = match (padding, part) {
            (Padding::Padded, [tens, unit]) => {
                spoken::number(tens).filter(|n| *n < 10)? * 10
                    + spoken::number(unit).filter(|n| *n < 10)?
            }
            (Padding::Bare, part) => spoken::spoken_number(part)?,
            _ => return None,
        };
        i8::try_from(n).ok()
    };
    let year = |part: &[String], style: DigitYear| -> Option<i16> {
        let year = match (style, part) {
            (DigitYear::Words(words), part) => {
                spoken_year(part).filter(|(_, said)| *said == words)?.0
            }
            (DigitYear::Digits, [_, _, _, _]) => {
                (number(&part[..2], Padding::Padded)? as i16) * 100
                    + number(&part[2..], Padding::Padded)? as i16
            }
            (DigitYear::Short, part) => {
                let low =
                    number(part, Padding::Padded).or_else(|| number(part, Padding::Bare))? as i16;
                SHORT_YEARS.clone().find(|y| y % 100 == low)?
            }
            _ => return None,
        };
        Some(year)
    };
    for (padding, month_words, day_words) in [
        (Padding::Padded, 2, 2),
        (Padding::Bare, 1, 1),
        (Padding::Bare, 1, 2),
    ] {
        let split = month_words + day_words;
        if words.len() <= split {
            continue;
        }
        let (Some(month), Some(day)) = (
            number(&words[..month_words], padding),
            number(&words[month_words..split], padding),
        ) else {
            continue;
        };
        for style in DIGIT_YEARS {
            let style = DateStyle::Digits {
                padding,
                year: style,
            };
            let DateStyle::Digits { year: said, .. } = style else {
                continue;
            };
            if let Some(year) = year(&words[split..], said)
                && let Ok(date) = Date::new(year, month, day)
                && render_date(date, style).is_some_and(|r| spoken_words(&r) == words)
            {
                return Some((date, style));
            }
        }
    }
    None
}

/// An ISO 8601 calendar date, with or without a time and zone designator. What stands on
/// either side is the reader's to check.
pub(crate) static ISO_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)
        \d{4}-\d{2}-\d{2} (?: [Tt]\d{2} (?: :\d{2} (?: :\d{2} )? )? (?: [.,]\d+ )?
            (?: [Zz] | [+-]\d{2} (?: :?\d{2} )? )? )?
        | \d{8} [Tt]\d{2} (?: \d{2} (?: \d{2} )? )? (?: [.,]\d+ )?
            (?: [Zz] | [+-]\d{2} (?: :?\d{2} )? )?",
    )
    .unwrap()
});
static TIMESTAMP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)^ (?: (?<date>\d{4}-\d{2}-\d{2}) (?<designator>[Tt])
                (?<time>\d{2} (?: :\d{2} (?: :\d{2} )? )? )
            | (?<compact_date>\d{8}) (?<compact_designator>[Tt])
                (?<compact_time>\d{2} (?: \d{2} (?: \d{2} )? )? ) )
        (?<fraction>[.,]\d+)? (?<zone>[Zz] | [+-]\d{2} (?: :?\d{2} )? )? $",
    )
    .unwrap()
});
static ISO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{4})-(\d{2})-(\d{2})$").unwrap());
static NUMERIC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{1,2})([/-])(\d{1,2})[/-](\d{4})$").unwrap());
static NAMED_MONTH_FIRST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\p{L}+)\.?\s+(\d{1,2})(st|nd|rd|th)?,?\s+(\d{4})$").unwrap());
static NAMED_DAY_FIRST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{1,2})(st|nd|rd|th)?\s+(\p{L}+)\.?,?\s+(\d{4})$").unwrap());

/// Whether a month word is its long name or an abbreviation of it.
fn month_name(word: &str) -> Option<MonthName> {
    let long = MONTHS[month_number(word)? as usize - 1];
    Some(if word.chars().count() < long.chars().count() {
        MonthName::Short
    } else {
        MonthName::Long
    })
}
fn day_number(ordinal: bool) -> DayNumber {
    if ordinal {
        DayNumber::Ordinal
    } else {
        DayNumber::Plain
    }
}

/// The date a value writes, in whichever style it is written.
pub(crate) fn parse_date(value: &str) -> Option<(Date, DateStyle)> {
    let value = value.trim();
    let date = |y: &str, m: i8, d: &str| Date::new(y.parse().ok()?, m, d.parse().ok()?).ok();
    if let Some(c) = ISO.captures(value) {
        return Some((date(&c[1], c[2].parse().ok()?, &c[3])?, DateStyle::Iso));
    }
    if let Some(c) = NUMERIC.captures(value) {
        let style = DateStyle::Numeric {
            padding: if c[1].len() == 2 && c[3].len() == 2 {
                Padding::Padded
            } else {
                Padding::Bare
            },
            separator: Separator::of(c[2].chars().next()?)?,
        };
        return Some((date(&c[4], c[1].parse().ok()?, &c[3])?, style));
    }
    if let Some(c) = NAMED_MONTH_FIRST.captures(value) {
        let style = DateStyle::Named {
            month: month_name(&c[1])?,
            order: Order::MonthFirst,
            day: day_number(c.get(3).is_some()),
        };
        return Some((date(&c[4], month_number(&c[1])?, &c[2])?, style));
    }
    if let Some(c) = NAMED_DAY_FIRST.captures(value) {
        let style = DateStyle::Named {
            month: month_name(&c[3])?,
            order: Order::DayFirst,
            day: day_number(c.get(2).is_some()),
        };
        return Some((date(&c[4], month_number(&c[3])?, &c[1])?, style));
    }
    let words = spoken_words(value);
    // Said aloud, a date is words alone; this spares the year search for digits.
    if words.is_empty() || words.iter().any(|w| !w.chars().all(char::is_alphabetic)) {
        return None;
    }
    said_date(&words)
}
/// A date said aloud with its month named: `March fifth, nineteen eighty`.
fn named_said_date(words: &[String]) -> Option<(Date, DateStyle)> {
    let (order, rest) = match words.first().map(String::as_str) {
        Some("the") => (SpokenOrder::TheOf, &words[1..]),
        _ => (SpokenOrder::MonthFirst, words),
    };
    let (month, day, year) = if order == SpokenOrder::TheOf {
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
    let (year, words) = spoken_year(year)?;
    let date = Date::new(year, month, spoken_ordinal(day)?).ok()?;
    Some((date, DateStyle::Spoken { order, year: words }))
}
/// A date said aloud with its month named, or said digit by digit.
fn said_date(words: &[String]) -> Option<(Date, DateStyle)> {
    named_said_date(words).or_else(|| spoken_digit_date(words))
}

/// The digits of a dialable-length number written with digits and punctuation, or said
/// aloud one by one or in groups, a leading country code `1` dropped.
pub(crate) fn parse_phone(value: &str) -> Option<(PhoneNumber, Form)> {
    let value = value.trim();
    let digits: String = value.chars().filter(char::is_ascii_digit).collect();
    let (digits, form) = if !digits.is_empty() {
        let punctuation = value
            .chars()
            .all(|c| c.is_ascii_digit() || " ()+-.".contains(c));
        (punctuation.then_some(digits)?, Form::PhoneDigits)
    } else {
        (spoken::said_digits(value)?, Form::PhoneSpoken)
    };
    Some((PhoneNumber::new(digits)?, form))
}

pub(crate) static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}$").unwrap()
});
static NAME_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\p{Lu}[\p{L}\p{M}'’-]*\.?$").unwrap());
static NAME_WORD_IN_ANY_CASE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\p{L}[\p{L}\p{M}'’-]*\.?$").unwrap());

/// A person's name of one to four capitalized words, or `Last, First`, in spoken order.
pub(crate) fn parse_name(value: &str) -> Option<(PersonName, Form)> {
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
    Some((PersonName::new(words, &NAME_WORD)?, form))
}
/// A person's name as [`parse_name`] reads it, or one to four words in any case. Only for a
/// value something else says is a name, since most words read as one this way.
pub(crate) fn parse_name_in_any_case(value: &str) -> Option<(PersonName, Form)> {
    parse_name(value).or_else(|| {
        let words = value.split_whitespace().map(str::to_owned).collect();
        let name = PersonName::new(words, &NAME_WORD_IN_ANY_CASE)?;
        Some((name, Form::NameForward))
    })
}

/// What a value is, judged from how it is written alone, and the form it is written in.
pub(crate) fn analyze(value: &str) -> (Kind, Form) {
    if let Some(address) = Address::new(value) {
        return (Kind::Email(address), Form::Exact);
    }
    if let Some(address) = spoken::said_email(value) {
        return (Kind::Email(address), Form::EmailSpoken);
    }
    if let Some(timestamp) = Timestamp::parse(value) {
        return (Kind::Timestamp(timestamp), Form::Exact);
    }
    if let Some((date, style)) = parse_date(value) {
        return (Kind::Date(date), Form::Date(style));
    }
    if let Some((digits, form)) = parse_phone(value) {
        return (Kind::Phone(digits), form);
    }
    if let Some((digits, form)) = parse_digits(value) {
        return (Kind::Digits(digits), form);
    }
    // Before a name: `X Q T` is one word spelled, not three names of a letter each.
    if let Some(letters) = spoken::spelled(value) {
        return (Kind::Spelled(letters), Form::Spelled);
    }
    if let Some((name, form)) = parse_name(value)
        && name.words().len() > 1
    {
        return (Kind::Name(name), form);
    }
    (Kind::Text, Form::Exact)
}
/// A run of [`DIGIT_RUN`] or more digits, written with spaces or dashes between them or
/// said aloud.
fn parse_digits(value: &str) -> Option<(DigitRun, Form)> {
    let value = value.trim();
    let (digits, form) = if value.starts_with(|c: char| c.is_ascii_digit()) {
        value
            .chars()
            .all(|c| c.is_ascii_digit() || c == ' ' || c == '-')
            .then(|| {
                (
                    value.chars().filter(char::is_ascii_digit).collect(),
                    Form::DigitsWritten,
                )
            })?
    } else {
        (spoken::said_digits(value)?, Form::DigitsSpoken)
    };
    Some((DigitRun::new(digits)?, form))
}

/// The identities a value claims, any one shared with another value making them the same
/// value: its text, and the date, number, address or name parts it writes. An initial is no
/// part of a name to know it by.
pub(crate) fn identities(value: &str) -> Vec<Identity> {
    let mut keys = vec![Identity::text(value)];
    match analyze(value).0 {
        Kind::Date(date) => keys.push(Identity::Date(date)),
        // The date alone is found inside the timestamp too.
        Kind::Timestamp(timestamp) => keys.push(Identity::Date(timestamp.date())),
        Kind::Phone(number) => keys.push(Identity::Phone(number)),
        Kind::Email(address) => keys.push(Identity::Email(address)),
        Kind::Digits(digits) => keys.push(Identity::Digits(digits)),
        Kind::Spelled(letters) => keys.push(Identity::text(letters.as_str())),
        Kind::Name(name) => {
            keys.push(Identity::Name(normalized(&name.words().join(" "))));
            let words = name.words().iter().filter(|w| initial(w).is_none());
            keys.extend(words.map(|w| Identity::text(w)));
        }
        Kind::Text => {}
    }
    keys
}
/// Each other text the library writes or finds `value` as, normalized: a number's digits
/// alone, written and said, stand for every way to group them.
pub(crate) fn writings(value: &str) -> Vec<String> {
    let spell = |word: &str| {
        letters_in(word)
            .filter(|letters| letters.chars().count() >= 3)
            .map(|letters| spelled_pattern(&letters, Form::Spelled).written)
    };
    let texts: Vec<String> = match analyze(value).0 {
        Kind::Date(date) => DATE_STYLES
            .iter()
            .filter_map(|style| {
                let written = render_date(date, *style)?;
                Some(match style {
                    // As `spoken::one_by_one` says a zero.
                    DateStyle::Digits { .. } => written
                        .split(' ')
                        .map(|word| if word == "oh" { "zero" } else { word })
                        .collect::<Vec<_>>()
                        .join(" "),
                    _ => written,
                })
            })
            .collect(),
        Kind::Phone(number) => vec![number.digits().into(), spoken::one_by_one(number.digits())],
        Kind::Digits(run) => vec![run.as_str().into(), spoken::one_by_one(run.as_str())],
        Kind::Name(name) => {
            let words = name.words();
            let reversed = words
                .split_last()
                .map(|(last, rest)| format!("{last}, {}", rest.join(" ")));
            words
                .iter()
                .filter_map(|word| spell(word))
                .chain([words.join(" ")])
                .chain(reversed)
                .collect()
        }
        Kind::Email(address) => spoken::say_email_like(value, address.as_str())
            .into_iter()
            .chain([address.as_str().into()])
            .collect(),
        Kind::Spelled(letters) => spell(letters.as_str())
            .into_iter()
            .chain([letters.as_str().into()])
            .collect(),
        Kind::Timestamp(_) => Vec::new(),
        Kind::Text => spell(value).into_iter().collect(),
    };
    texts.iter().map(|text| normalized(text)).collect()
}
/// The one identity two writings of the same value share, whatever their forms.
pub(crate) fn primary_identity(value: &str) -> Identity {
    match analyze(value).0 {
        Kind::Date(date) => Identity::Date(date),
        Kind::Phone(number) => Identity::Phone(number),
        Kind::Email(address) => Identity::Email(address),
        Kind::Digits(digits) => Identity::Digits(digits),
        // A word spelled out is the word itself.
        Kind::Spelled(letters) => Identity::text(letters.as_str()),
        Kind::Name(name) => Identity::Name(normalized(&name.words().join(" "))),
        Kind::Timestamp(_) | Kind::Text => Identity::text(value),
    }
}

pub(crate) fn case_like(original: &str, text: &str) -> String {
    let letters: Vec<char> = original.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        text.to_uppercase()
    } else if !letters.is_empty() && letters.iter().all(|c| c.is_lowercase()) {
        text.to_lowercase()
    } else {
        text.into()
    }
}
pub(crate) fn tokens(text: &str) -> Vec<(usize, usize)> {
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
pub(crate) fn substitute(original: &str, rendered: &str) -> String {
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
/// The digits `fake` writes, or says when it writes none.
fn digits_in(fake: &str) -> Option<String> {
    let written: String = fake.chars().filter(char::is_ascii_digit).collect();
    if written.is_empty() {
        spoken::said_digits(fake)
    } else {
        Some(written)
    }
}
/// The letters of the one word `fake` writes or spells, lowercase.
fn letters_in(fake: &str) -> Option<String> {
    if let Some(letters) = spoken::spelled(fake) {
        return Some(letters.as_str().to_owned());
    }
    let fake = fake.trim();
    (!fake.is_empty() && fake.chars().all(char::is_alphabetic)).then(|| fake.to_lowercase())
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
        Form::Exact if parse_name(fake).is_some() => {
            Some(if parse_name_in_any_case(original).is_some() {
                substitute(original, fake)
            } else {
                case_like(original, fake)
            })
        }
        Form::Exact if EMAIL.is_match(fake) => Some(case_like(original, fake)),
        Form::Exact => Some(fake.into()),
        Form::Date(style) => {
            let (date, _) = parse_date(fake)?;
            let rendered = render_date(date, style).or_else(|| match style {
                DateStyle::Spoken { order, year } => render_date(
                    date,
                    DateStyle::Spoken {
                        order,
                        year: year.other(),
                    },
                ),
                // A year said short or in words the fake's year cannot be said in is said
                // in words that can.
                DateStyle::Digits { padding, .. } => [YearWords::Century, YearWords::Thousand]
                    .into_iter()
                    .find_map(|words| {
                        render_date(
                            date,
                            DateStyle::Digits {
                                padding,
                                year: DigitYear::Words(words),
                            },
                        )
                    }),
                _ => None,
            })?;
            // Spoken words do not pair one for one: `ninth` against `twenty-fifth`.
            Some(if matches!(style, DateStyle::Spoken { .. }) {
                case_like(original, &rendered)
            } else {
                substitute(original, &rendered)
            })
        }
        Form::PhoneDigits => substitute_digits(original, parse_phone(fake)?.0.digits()),
        Form::PhoneSpoken => spoken::say_like(original, parse_phone(fake)?.0.digits()),
        Form::DigitsWritten => substitute_digits(original, &digits_in(fake)?),
        Form::DigitsSpoken => spoken::say_like(original, &digits_in(fake)?),
        Form::Spelled => Some(spoken::spell_like(original, &letters_in(fake)?)),
        Form::SpelledWord(word) => {
            let (name, _) = parse_name(fake)?;
            let words = name.words();
            let said = match word {
                NameWord::Given(index) => &words[index.min(words.len().saturating_sub(2))],
                NameWord::Family => words.last()?,
            };
            Some(spoken::spell_like(original, &said.to_lowercase()))
        }
        Form::EmailSpoken => match analyze(fake).0 {
            Kind::Email(address) => spoken::say_email_like(original, address.as_str()),
            _ => None,
        },
        Form::NameForward => Some(substitute(original, &parse_name(fake)?.0.words().join(" "))),
        Form::NameReversed => {
            let (name, _) = parse_name(fake)?;
            let (last, words) = name.words().split_last()?;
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

/// One value, with a pattern per form it can be written in, each compiled only once a text
/// holds what its matches must contain.
pub(crate) struct Matcher {
    patterns: Vec<Lazy>,
    /// The digits of a number found where spoken numbers say them, grouped or one by one.
    said: Option<SaidDigits>,
    fake: Option<String>,
    /// Where its forms count: `Anywhere` still leaves out one its own [`Edge`] refuses.
    placement: Placement,
}
/// A number of a matcher's value, found wherever spoken numbers say its digits.
enum SaidDigits {
    Phone(PhoneNumber),
    Digits(DigitRun),
}
impl SaidDigits {
    fn digits(&self) -> &str {
        match self {
            Self::Phone(number) => number.digits(),
            Self::Digits(digits) => digits.as_str(),
        }
    }
    fn form(&self) -> Form {
        match self {
            Self::Phone(_) => Form::PhoneSpoken,
            Self::Digits(_) => Form::DigitsSpoken,
        }
    }
    /// Only a ten-digit phone number can follow a country code.
    fn country_code(&self) -> CountryCode {
        match self {
            Self::Phone(number) if number.digits().len() == 10 => CountryCode::Belongs,
            _ => CountryCode::None,
        }
    }
}
struct Lazy {
    pattern: Pattern,
    /// What every match contains, or `None` where nothing is sure to be in one.
    needle: Option<Needle>,
    /// The compiled regex, or `None` once the pattern proves unusable for the fake.
    compiled: std::cell::OnceCell<Option<Regex>>,
}
/// One pattern of a matcher, with the value as that pattern finds it written.
struct Pattern {
    regex: String,
    form: Form,
    edge: Edge,
    written: String,
}
/// `letters` said one by one, in any case, parted by spaces or punctuation.
fn spelled_pattern(letters: &str, form: Form) -> Pattern {
    Pattern {
        regex: format!(
            "(?i){}",
            letters
                .chars()
                .map(|c| regex::escape(&c.to_string()))
                .collect::<Vec<_>>()
                .join(r"[\s,.\-]+")
        ),
        form,
        edge: Edge::Word,
        written: letters
            .chars()
            .map(String::from)
            .collect::<Vec<_>>()
            .join(" "),
    }
}
fn flexible(text: &str) -> String {
    tokens(text)
        .iter()
        .map(|(start, end)| regex::escape(&text[*start..*end]))
        .collect::<Vec<_>>()
        .join(r"[\s,.\-]+")
}
/// `c` as needles are written: ASCII lowercase, as are the two other characters a
/// case-insensitive regex folds to an ASCII letter, KELVIN SIGN and LONG S.
fn fold(c: char) -> char {
    match c {
        '\u{212A}' => 'k',
        '\u{17F}' => 's',
        c => c.to_ascii_lowercase(),
    }
}
/// Whether `c` may part two words of one value.
fn parts_words(c: char) -> bool {
    c.is_whitespace() || matches!(c, ',' | '.' | '-')
}

/// A text rewritten to look for needles in, and where each byte of it came from.
#[derive(Default)]
struct Reading {
    text: String,
    from: Vec<usize>,
}
impl Reading {
    fn push(&mut self, c: char, at: usize) {
        self.text.push(c);
        self.from.resize(self.text.len(), at);
    }
    /// `text` folded, whatever parts its words one space, and `zero` as `oh`, which a date said
    /// digit by digit may say for it.
    fn words(text: &str) -> Self {
        let mut words = Self::default();
        for (at, c) in text.char_indices() {
            if !parts_words(c) {
                words.push(fold(c), at);
                if words.text.ends_with("zero") {
                    let start = words.text.len() - "zero".len();
                    let at = words.from[start];
                    words.text.truncate(start);
                    words.from.truncate(start);
                    words.push('o', at);
                    words.push('h', at);
                }
            } else if !words.text.ends_with(' ') {
                words.push(' ', at);
            }
        }
        words
    }
    /// The digits of `text`, whatever stands between them.
    fn digits(text: &str) -> Self {
        let mut digits = Self::default();
        for (at, c) in text.char_indices().filter(|(_, c)| c.is_ascii_digit()) {
            digits.push(c, at);
        }
        digits
    }
    /// `text` folded, without what may part its words.
    fn letters(text: &str) -> Self {
        let mut letters = Self::default();
        for (at, c) in text.char_indices().filter(|(_, c)| !parts_words(*c)) {
            letters.push(fold(c), at);
        }
        letters
    }
    /// The letters `text` may spell one by one: those on either side of each gap between words,
    /// run together while a single letter stands between two gaps, each run on its own line.
    fn spelled(text: &str) -> Self {
        let mut spelled = Self::default();
        let mut before: Option<&str> = None;
        let mut start = 0;
        for word in text.split_inclusive(parts_words) {
            let at = start;
            start += word.len();
            let word = word.trim_end_matches(parts_words);
            let Some(first) = word.chars().next() else {
                continue;
            };
            if let Some(before) = before
                && (spelled.text.is_empty() || before.chars().nth(1).is_some())
                && let Some((last, c)) = before.char_indices().next_back()
            {
                spelled.push('\n', at);
                let offset = before.as_ptr() as usize - text.as_ptr() as usize;
                spelled.push(fold(c), offset + last);
            }
            if before.is_some() {
                spelled.push(fold(first), at);
            }
            before = Some(word);
        }
        spelled
    }
}
/// Which reading of a text a needle is looked for in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadAs {
    Words,
    Digits,
    Letters,
    Spelled,
}
/// ASCII text no match can be without.
struct Needle {
    read_as: ReadAs,
    text: String,
    /// How many bytes before the needle a match may start, or `None` where that has no limit.
    lead: Option<usize>,
}
impl Needle {
    /// The longest part of `value` that a regex ignoring case matches only in ASCII, its words
    /// parted by any gap.
    fn words(value: &str) -> Option<Self> {
        let words = Reading::words(value).text;
        let part = words
            .split(|c: char| !c.is_ascii())
            .map(str::trim)
            .max_by_key(|part| part.len())
            .filter(|part| !part.is_empty())?;
        Some(Self {
            read_as: ReadAs::Words,
            lead: words.starts_with(part).then_some(0),
            text: part.into(),
        })
    }
    /// `digits`, `lead` bytes at most before which a match may start.
    fn digits(digits: &str, lead: usize) -> Self {
        Self {
            read_as: ReadAs::Digits,
            text: digits.into(),
            lead: Some(lead),
        }
    }
    fn spelled(letters: &str) -> Option<Self> {
        letters.is_ascii().then(|| Self {
            read_as: ReadAs::Spelled,
            text: letters.into(),
            lead: Some(0),
        })
    }
    /// What the name of `address`, said aloud, starts with, up to what is said in several ways.
    fn said_address(address: &str) -> Option<Self> {
        let said = address
            .split(|c: char| !(c.is_ascii_alphabetic() || matches!(c, '.' | '_')))
            .next()?
            .replace('.', "dot")
            .replace('_', "underscore");
        (!said.is_empty()).then_some(Self {
            read_as: ReadAs::Letters,
            text: said,
            lead: Some(0),
        })
    }
}
/// A text, read once in each way values are looked for in it.
pub(crate) struct Searched<'a> {
    text: &'a str,
    words: Reading,
    digits: Reading,
    letters: Reading,
    spelled: Reading,
    said: Vec<Vec<spoken::Group>>,
    /// The digits each run in `said` says, a line each, by the run's position.
    said_digits: Reading,
}
impl<'a> Searched<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        let said = spoken::number_runs(text);
        let mut said_digits = Reading::default();
        for (run, groups) in said.iter().enumerate() {
            for digit in spoken::digits_of(groups).chars().chain(['\n']) {
                said_digits.push(digit, run);
            }
        }
        Self {
            text,
            words: Reading::words(text),
            digits: Reading::digits(text),
            letters: Reading::letters(text),
            spelled: Reading::spelled(text),
            said,
            said_digits,
        }
    }
}
/// Many needles looked for in one pass over a reading, each for what it `owners` names.
struct Sought<T> {
    needles: AhoCorasick,
    owners: Vec<T>,
}
impl<T: Copy + Ord> Sought<T> {
    fn new<'n>(needles: impl Iterator<Item = (&'n str, T)>) -> Result<Self> {
        let (needles, owners): (Vec<&str>, Vec<T>) = needles.unzip();
        Ok(Self {
            needles: AhoCorasick::new(needles)?,
            owners,
        })
    }
    /// Each needle's owner and where in the original each occurrence starts, in order.
    fn find(&self, reading: &Reading) -> BTreeMap<T, BTreeSet<usize>> {
        let mut found: BTreeMap<T, BTreeSet<usize>> = BTreeMap::new();
        for hit in self.needles.find_overlapping_iter(&reading.text) {
            let owner = self.owners[hit.pattern().as_usize()];
            let at = reading.from[hit.start()];
            found.entry(owner).or_default().insert(at);
        }
        found
    }
}
/// Many matchers, each of which searches only where a text holds one of its needles, so the
/// cost of a search follows what the text holds rather than how many values are known.
pub(crate) struct Matchers {
    matchers: Vec<Matcher>,
    /// Each matcher with a pattern that has no needle.
    always: BTreeSet<usize>,
    /// By a matcher's position and its pattern's.
    words: Sought<(usize, usize)>,
    digits: Sought<(usize, usize)>,
    letters: Sought<(usize, usize)>,
    spelled: Sought<(usize, usize)>,
    said: Sought<usize>,
}
impl Matchers {
    pub(crate) fn new(matchers: Vec<Matcher>) -> Result<Self> {
        let needles = |read_as: ReadAs| {
            let patterns = matchers.iter().enumerate().flat_map(|(owner, matcher)| {
                let patterns = matcher.patterns.iter().enumerate();
                patterns.map(move |(pattern, lazy)| ((owner, pattern), &lazy.needle))
            });
            Sought::new(patterns.filter_map(move |(owner, needle)| {
                let needle = needle.as_ref().filter(|n| n.read_as == read_as)?;
                Some((needle.text.as_str(), owner))
            }))
        };
        let numbers = matchers.iter().enumerate();
        let numbers =
            numbers.filter_map(|(owner, matcher)| Some((matcher.said.as_ref()?.digits(), owner)));
        let without = |matcher: &Matcher| matcher.patterns.iter().any(|p| p.needle.is_none());
        Ok(Self {
            words: needles(ReadAs::Words)?,
            digits: needles(ReadAs::Digits)?,
            letters: needles(ReadAs::Letters)?,
            spelled: needles(ReadAs::Spelled)?,
            said: Sought::new(numbers)?,
            always: (0..matchers.len())
                .filter(|owner| without(&matchers[*owner]))
                .collect(),
            matchers,
        })
    }
    /// Every occurrence of each value in `text`, with its matcher's position, in that order.
    pub(crate) fn hits(&self, text: &Searched) -> Result<Vec<(usize, Hit)>> {
        let mut places: BTreeMap<(usize, usize), BTreeSet<usize>> = BTreeMap::new();
        for (sought, reading) in [
            (&self.words, &text.words),
            (&self.digits, &text.digits),
            (&self.letters, &text.letters),
            (&self.spelled, &text.spelled),
        ] {
            places.extend(sought.find(reading));
        }
        let said = self.said.find(&text.said_digits);
        let mut owners = self.always.clone();
        owners.extend(places.keys().map(|(owner, _)| owner));
        owners.extend(said.keys());
        let mut hits = Vec::new();
        for owner in owners {
            let places = |pattern: usize| places.get(&(owner, pattern));
            let found = self.matchers[owner].hits(text, places, said.get(&owner))?;
            hits.extend(found.into_iter().map(|hit| (owner, hit)));
        }
        Ok(hits)
    }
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
        let mut patterns = vec![(
            Pattern {
                regex: format!("(?i){words}"),
                form: Form::Exact,
                edge: if EMAIL.is_match(real) {
                    Edge::Email
                } else {
                    Edge::Word
                },
                written: real.into(),
            },
            Needle::words(real),
        )];
        let mut said = None;
        match &kind {
            Kind::Date(date) => {
                for style in DATE_STYLES {
                    if let Some(written) = render_date(*date, style) {
                        let numeric = matches!(style, DateStyle::Iso | DateStyle::Numeric { .. });
                        let words = tokens(&written)
                            .iter()
                            .map(|(s, e)| &written[*s..*e])
                            .collect::<Vec<_>>();
                        let needle = Needle::words(&written);
                        patterns.push((
                            Pattern {
                                regex: if numeric {
                                    regex::escape(&written)
                                } else if matches!(style, DateStyle::Digits { .. }) {
                                    format!(
                                        "(?i){}",
                                        words
                                            .iter()
                                            .map(|w| match *w {
                                                "oh" => "(?:oh|zero)".to_owned(),
                                                w => regex::escape(w),
                                            })
                                            .collect::<Vec<_>>()
                                            .join(r"[\s,.\-]+")
                                    )
                                } else {
                                    format!("(?i){}", flexible(&written))
                                },
                                form: Form::Date(style),
                                edge: if numeric { Edge::Digits } else { Edge::Word },
                                written,
                            },
                            needle,
                        ));
                    }
                }
            }
            Kind::Phone(number) => {
                let digits = number.digits();
                let written = digits
                    .chars()
                    .map(|c| c.to_string())
                    .collect::<Vec<_>>()
                    .join(r"[\s().+\-]{0,3}");
                patterns.push((
                    Pattern {
                        // A country code is part of the number, or the digit it ends in
                        // would hide a number written straight after it.
                        regex: if digits.len() == 10 {
                            format!(r"(?:\+?\b1[\s().+\-]{{0,3}})?{written}")
                        } else {
                            written
                        },
                        form: Form::PhoneDigits,
                        edge: Edge::Digits,
                        written: digits.into(),
                    },
                    Some(Needle::digits(digits, COUNTRY_CODE_LEAD)),
                ));
                said = Some(SaidDigits::Phone(number.clone()));
            }
            Kind::Digits(run) => {
                let digits = run.as_str();
                patterns.push((
                    Pattern {
                        regex: digits
                            .chars()
                            .map(String::from)
                            .collect::<Vec<_>>()
                            .join(r"[\s\-]?"),
                        form: Form::DigitsWritten,
                        edge: Edge::Digits,
                        written: digits.into(),
                    },
                    Some(Needle::digits(digits, 0)),
                ));
                said = Some(SaidDigits::Digits(run.clone()));
            }
            Kind::Email(address) => {
                let address = address.as_str();
                if let Some(regex) = spoken::email_regex(address) {
                    patterns.push((
                        Pattern {
                            regex,
                            form: Form::EmailSpoken,
                            edge: Edge::Word,
                            written: spoken::say_email_like(address, address)
                                .unwrap_or_else(|| address.into()),
                        },
                        Needle::said_address(address),
                    ));
                }
            }
            Kind::Timestamp(_) => {}
            Kind::Text => {
                if let Some(letters) = letters_in(real).filter(|l| l.chars().count() >= 3) {
                    let needle = Needle::spelled(&letters);
                    patterns.push((spelled_pattern(&letters, Form::Spelled), needle));
                }
            }
            Kind::Spelled(letters) => {
                let letters = letters.as_str();
                patterns.push((
                    Pattern {
                        regex: format!("(?i){}", regex::escape(letters)),
                        form: Form::Exact,
                        edge: Edge::Word,
                        written: letters.into(),
                    },
                    Needle::words(letters),
                ));
                patterns.push((
                    spelled_pattern(letters, Form::Spelled),
                    Needle::spelled(letters),
                ));
            }
            Kind::Name(name) => {
                let words = name.words();
                let escaped: Vec<_> = words.iter().map(|w| regex::escape(w)).collect();
                let (last, rest) = escaped.split_last().unwrap_or((&escaped[0], &[]));
                let (said_last, said_rest) = words.split_last().unwrap_or((&words[0], &[]));
                patterns.push((
                    Pattern {
                        regex: format!(r"(?i){}", escaped.join(r"\s+")),
                        form: Form::NameForward,
                        edge: Edge::Word,
                        written: words.join(" "),
                    },
                    Needle::words(&words.join(" ")),
                ));
                patterns.push((
                    Pattern {
                        regex: format!(r"(?i){last}\s*,\s*{}", rest.join(r"\s+")),
                        form: Form::NameReversed,
                        edge: Edge::Word,
                        written: format!("{said_last}, {}", said_rest.join(" ")),
                    },
                    Needle::words(&format!("{said_last} {}", said_rest.join(" "))),
                ));
                for (index, word) in words.iter().enumerate() {
                    let part = if index + 1 == words.len() {
                        NameWord::Family
                    } else {
                        NameWord::Given(index)
                    };
                    if let Some(letters) = letters_in(word).filter(|l| l.chars().count() >= 3) {
                        patterns.push((
                            spelled_pattern(&letters, Form::SpelledWord(part)),
                            Needle::spelled(&letters),
                        ));
                    }
                }
            }
        }
        let mut lazy: Vec<Lazy> = Vec::new();
        for (pattern, needle) in patterns {
            if !lazy.iter().any(|l| l.pattern.regex == pattern.regex) {
                lazy.push(Lazy {
                    pattern,
                    needle,
                    compiled: std::cell::OnceCell::new(),
                });
            }
        }
        let fake = fake.map(str::to_owned);
        let said = said.filter(|said| {
            fake.as_deref().is_none_or(|fake| {
                render(fake, said.form(), &spoken::one_by_one(said.digits())).is_some()
            })
        });
        Ok(Self {
            patterns: lazy,
            said,
            fake,
            placement: Placement::Anywhere,
        })
    }
    pub(crate) fn placed(self, placement: Placement) -> Self {
        Self { placement, ..self }
    }

    /// The regex of `lazy`, compiled on first use, or `None` when it can write no fake.
    fn regex<'a>(&self, lazy: &'a Lazy) -> Result<Option<&'a Regex>> {
        if lazy.compiled.get().is_none() {
            let pattern = &lazy.pattern;
            let writable = self
                .fake
                .as_deref()
                .is_none_or(|fake| render(fake, pattern.form, &pattern.written).is_some());
            let regex = if writable {
                Some(Regex::new(&pattern.regex)?)
            } else {
                None
            };
            let _ = lazy.compiled.set(regex);
        }
        Ok(lazy.compiled.get().and_then(Option::as_ref))
    }

    /// Every occurrence in `searched`, earlier forms first where two cover the same place.
    /// `places` gives where the text holds the needle of the pattern at a position, and `said`
    /// the runs of spoken numbers that say this one's digits.
    fn hits<'p>(
        &self,
        searched: &Searched,
        places: impl Fn(usize) -> Option<&'p BTreeSet<usize>>,
        said: Option<&BTreeSet<usize>>,
    ) -> Result<Vec<Hit>> {
        let text = searched.text;
        let mut hits: Vec<Hit> = Vec::new();
        for (position, lazy) in self.patterns.iter().enumerate() {
            let places = places(position);
            if lazy.needle.is_some() && places.is_none() {
                continue;
            }
            let Some(regex) = self.regex(lazy)? else {
                continue;
            };
            let (form, edge) = (lazy.pattern.form, lazy.pattern.edge);
            // The first match from `from` on, sought no earlier than its needle allows.
            let find = |from: usize| {
                let from = match (places, lazy.needle.as_ref().and_then(|n| n.lead)) {
                    (Some(places), Some(lead)) => {
                        let place = places.range(from..).next()?;
                        let first = place.saturating_sub(lead).max(from);
                        (first..=*place).find(|at| text.is_char_boundary(*at))?
                    }
                    _ => from,
                };
                regex.find_at(text, from).map(|found| found.range())
            };
            let (matches, edge) = match self.placement {
                Placement::Anywhere => {
                    let next = |found: &std::ops::Range<usize>| find(found.end);
                    (std::iter::successors(find(0), next).collect(), Some(edge))
                }
                // An address's edge is wider than a word's; a word's own would take the letter
                // of an escape before it for part of it.
                Placement::WholeWords => (
                    words::standing_alone(text, find),
                    matches!(edge, Edge::Email).then_some(edge),
                ),
            };
            for found in matches {
                let before = text[..found.start].chars().next_back();
                let after = text[found.end..].chars().next();
                let first = text[found.clone()].chars().next();
                let last = text[found.clone()].chars().next_back();
                let bounded = |outside: Option<char>, inside: Option<char>| {
                    let joins = |c| edge.is_some_and(|edge| edge.joins(c));
                    !(outside.is_some_and(joins) && inside.is_some_and(joins))
                };
                if found.is_empty()
                    || !bounded(before, first)
                    || !bounded(after, last)
                    || hits
                        .iter()
                        .any(|h| h.start < found.end && found.start < h.end)
                {
                    continue;
                }
                hits.push(Hit {
                    start: found.start,
                    end: found.end,
                    form,
                });
            }
        }
        if let (Some(said), Some(runs)) = (&self.said, said) {
            let runs = runs.iter().map(|run| &searched.said[*run]);
            for (start, end) in spoken::digit_hits(runs, said.digits(), said.country_code()) {
                let counts = self.placement == Placement::Anywhere
                    || words::stands_alone(text, &(start..end));
                if counts && !hits.iter().any(|h| h.start < end && start < h.end) {
                    hits.push(Hit {
                        start,
                        end,
                        form: said.form(),
                    });
                }
            }
        }
        hits.sort_by_key(|h| h.start);
        Ok(hits)
    }
}
