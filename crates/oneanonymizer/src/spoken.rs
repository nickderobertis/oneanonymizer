//! Values said aloud, as a speech-to-text transcript writes them: reading digits, letters and
//! addresses from words, saying a value the way an occurrence says its own, and finding such
//! values with no known value to go by.
use crate::forms::{
    self, Address, DateStyle, Letters, TENS, UNITS, below_hundred, case_like, substitute,
};

/// One word of a text: its byte range and its lowercase spelling.
#[derive(Debug, Clone)]
pub(crate) struct Word {
    start: usize,
    end: usize,
    lower: String,
}

/// Each word of `text`, as [`forms::tokens`] splits it.
fn words(text: &str) -> Vec<Word> {
    forms::tokens(text)
        .into_iter()
        .map(|(start, end)| Word {
            start,
            end,
            lower: text[start..end].to_lowercase(),
        })
        .collect()
}
/// Whether `gap` may part two words of one value said aloud.
fn joins(gap: &str) -> bool {
    gap.chars()
        .all(|c| c.is_whitespace() || matches!(c, ',' | '.' | '-'))
}
/// Whether everything in `text` outside `words` may part the words of one value.
fn only_gaps(text: &str, words: &[Word]) -> bool {
    let mut last = 0;
    for word in words {
        if !joins(&text[last..word.start]) {
            return false;
        }
        last = word.end;
    }
    joins(&text[last..])
}
/// Each longest stretch of consecutive words that `keep` accepts, parted only by gaps, as
/// index ranges into `words`.
fn stretches(
    text: &str,
    words: &[Word],
    keep: impl Fn(usize) -> bool,
) -> Vec<std::ops::Range<usize>> {
    let mut result = Vec::new();
    let mut start = None;
    for index in 0..words.len() {
        if !keep(index) {
            if let Some(first) = start.take() {
                result.push(first..index);
            }
            continue;
        }
        match start {
            Some(first) if !joins(&text[words[index - 1].end..words[index].start]) => {
                result.push(first..index);
                start = Some(index);
            }
            Some(_) => {}
            None => start = Some(index),
        }
    }
    if let Some(first) = start {
        result.push(first..words.len());
    }
    result
}

/// What a number word says: `oh` and `zero` through `nineteen`, and the tens.
pub(crate) fn number(word: &str) -> Option<u32> {
    if word == "oh" {
        return Some(0);
    }
    UNITS
        .iter()
        .position(|unit| *unit == word)
        .or_else(|| {
            TENS.iter()
                .position(|tens| !tens.is_empty() && *tens == word)
                .map(|n| n * 10)
        })
        .map(|n| n as u32)
}
fn digit(word: &str) -> Option<u32> {
    number(word).filter(|n| *n < 10)
}
/// Whether `word` can be part of a number said aloud.
fn numeric(word: &str) -> bool {
    number(word).is_some() || matches!(word, "double" | "triple" | "hundred" | "thousand")
}
/// The number one or two words say, as `seven`, `fifteen` or `fifty-five`.
pub(crate) fn spoken_number(words: &[String]) -> Option<u32> {
    match words {
        [one] => number(one),
        [tens, unit] => {
            let tens = number(tens).filter(|n| *n >= 20 && n % 10 == 0)?;
            Some(tens + digit(unit).filter(|n| *n > 0)?)
        }
        _ => None,
    }
}

/// How one stretch of a spoken number says its digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Saying {
    /// `five`.
    Digit(u32),
    /// `double five`, `triple oh`.
    Repeated { digit: u32, times: Times },
    /// `fifty-five`, `twelve`, `fifty`: ten through ninety-nine.
    Number(u32),
    /// `five hundred`: one through nine hundred.
    Hundred(u32),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Times {
    Double,
    Triple,
}
impl Saying {
    fn digits(self) -> String {
        match self {
            Self::Digit(n) | Self::Number(n) => n.to_string(),
            Self::Repeated { digit, times } => digit.to_string().repeat(match times {
                Times::Double => 2,
                Times::Triple => 3,
            }),
            Self::Hundred(n) => format!("{n}00"),
        }
    }
}
/// One stretch of a spoken number: how it says its digits, and its byte range.
#[derive(Debug, Clone)]
pub(crate) struct Group {
    saying: Saying,
    start: usize,
    end: usize,
}
/// The group `words` starts with and how many words it takes.
fn group(words: &[Word]) -> Option<(usize, Saying)> {
    let first = words.first()?.lower.as_str();
    let next = words.get(1).map(|w| w.lower.as_str());
    let times = match first {
        "double" => Some(Times::Double),
        "triple" => Some(Times::Triple),
        _ => None,
    };
    if let Some(times) = times {
        let digit = next.and_then(digit)?;
        return Some((2, Saying::Repeated { digit, times }));
    }
    let value = number(first)?;
    if value >= 20
        && let Some(unit) = next.and_then(digit).filter(|n| *n > 0)
    {
        return Some((2, Saying::Number(value + unit)));
    }
    if (1..10).contains(&value) && next == Some("hundred") {
        return Some((2, Saying::Hundred(value)));
    }
    Some((
        1,
        if value < 10 {
            Saying::Digit(value)
        } else {
            Saying::Number(value)
        },
    ))
}
/// Every word of `words` read into groups, or `None` when one starts no group.
fn read(words: &[Word]) -> Option<Vec<Group>> {
    let mut groups = Vec::new();
    let mut at = 0;
    while at < words.len() {
        let (taken, saying) = group(&words[at..])?;
        groups.push(Group {
            saying,
            start: words[at].start,
            end: words[at + taken - 1].end,
        });
        at += taken;
    }
    Some(groups)
}
pub(crate) fn digits_of(groups: &[Group]) -> String {
    groups.iter().map(|g| g.saying.digits()).collect()
}
/// The digits `text` says when every word of it is a spoken digit or number.
pub(crate) fn said_digits(text: &str) -> Option<String> {
    let words = words(text);
    if words.is_empty() || !only_gaps(text, &words) {
        return None;
    }
    Some(digits_of(&read(&words)?))
}
/// Each run of spoken number words in `text`, read into groups; a word that starts no group,
/// like a `hundred` alone, ends a run.
pub(crate) fn number_runs(text: &str) -> Vec<Vec<Group>> {
    runs_in(text, &words(text), |_| true)
}
/// The runs of number words among the `words` of `text` that `keep` accepts.
fn runs_in(text: &str, words: &[Word], keep: impl Fn(usize) -> bool) -> Vec<Vec<Group>> {
    let mut runs = Vec::new();
    for stretch in stretches(text, words, |i| keep(i) && numeric(&words[i].lower)) {
        let stretch = &words[stretch];
        let mut run = Vec::new();
        let mut at = 0;
        while at < stretch.len() {
            if let Some((taken, saying)) = group(&stretch[at..]) {
                run.push(Group {
                    saying,
                    start: stretch[at].start,
                    end: stretch[at + taken - 1].end,
                });
                at += taken;
            } else {
                runs.push(std::mem::take(&mut run));
                at += 1;
            }
        }
        runs.push(run);
    }
    runs.retain(|run| !run.is_empty());
    runs
}
/// Whether a `one` said just before a number's digits is a country code belonging to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CountryCode {
    Belongs,
    None,
}
/// The byte ranges where `runs` say `digits`, each starting and ending on whole groups.
pub(crate) fn digit_hits<'a>(
    runs: impl Iterator<Item = &'a Vec<Group>>,
    digits: &str,
    country_code: CountryCode,
) -> Vec<(usize, usize)> {
    let mut hits = Vec::new();
    for run in runs {
        let mut offsets = vec![0];
        for group in run {
            offsets.push(offsets[offsets.len() - 1] + group.saying.digits().len());
        }
        let said = digits_of(run);
        let mut free = 0;
        for first in 0..run.len() {
            if first < free || !said[offsets[first]..].starts_with(digits) {
                continue;
            }
            let Some(last) = offsets
                .iter()
                .position(|o| *o == offsets[first] + digits.len())
            else {
                continue;
            };
            let start = if country_code == CountryCode::Belongs
                && first > free
                && run[first - 1].saying == Saying::Digit(1)
            {
                first - 1
            } else {
                first
            };
            hits.push((run[start].start, run[last - 1].end));
            free = last;
        }
    }
    hits
}

fn digit_name(digit: char, zero: &'static str) -> &'static str {
    match digit.to_digit(10) {
        Some(0) | None => zero,
        Some(n) => UNITS[n as usize],
    }
}
/// `digits` said one by one, `0` as `zero`.
pub(crate) fn one_by_one(digits: &str) -> String {
    said_one_by_one(digits, "zero")
}
fn said_one_by_one(digits: &str, zero: &'static str) -> String {
    digits
        .chars()
        .map(|d| digit_name(d, zero))
        .collect::<Vec<_>>()
        .join(" ")
}
/// `chunk` said as `like` says its digits where it can be, else one digit at a time.
fn say(chunk: &str, like: Saying, zero: &'static str) -> String {
    let mut chars = chunk.chars();
    let first = chars.next().unwrap_or('0');
    let value: u32 = chunk.parse().unwrap_or_default();
    match like {
        Saying::Repeated { .. } if chunk.chars().all(|c| c == first) => format!(
            "{} {}",
            if chunk.len() == 3 { "triple" } else { "double" },
            digit_name(first, zero)
        ),
        // `ninety` said before a digit would read as one number with it: `ninety six`.
        Saying::Number(_) if first != '0' && (value < 20 || !value.is_multiple_of(10)) => {
            below_hundred(value)
        }
        Saying::Hundred(_) if first != '0' && chunk.ends_with("00") => {
            format!("{} hundred", digit_name(first, zero))
        }
        _ => said_one_by_one(chunk, zero),
    }
}
/// `digits` said the way `original` says its own, each of its groups keeping its shape where
/// the same stretch of `digits` allows; a leading `one` stays for a number one digit shorter.
pub(crate) fn say_like(original: &str, digits: &str) -> Option<String> {
    let words = words(original);
    let groups = read(&words)?;
    let said = digits_of(&groups);
    let digits = match said.len().checked_sub(digits.len()) {
        Some(0) => digits.to_owned(),
        Some(1) if said.starts_with('1') => format!("1{digits}"),
        _ => return None,
    };
    let zero = if words.iter().any(|w| w.lower == "oh") {
        "oh"
    } else {
        "zero"
    };
    let mut result = String::new();
    let mut last = 0;
    let mut rest = digits.as_str();
    for group in &groups {
        let (chunk, tail) = rest.split_at(group.saying.digits().len());
        rest = tail;
        let written = &original[group.start..group.end];
        result.push_str(&original[last..group.start]);
        result.push_str(&substitute(written, &say(chunk, group.saying, zero)));
        last = group.end;
    }
    result.push_str(&original[last..]);
    Some(result)
}

fn letter(word: &Word) -> bool {
    let mut chars = word.lower.chars();
    chars.next().is_some_and(char::is_alphabetic) && chars.next().is_none()
}
/// The letters `text` spells one at a time, three or more of them, lowercase.
pub(crate) fn spelled(text: &str) -> Option<Letters> {
    let words = words(text);
    if !(only_gaps(text, &words) && words.iter().all(letter)) {
        return None;
    }
    Letters::new(&words.iter().map(|w| w.lower.as_str()).collect::<String>())
}
/// `letters` spelled the way `original` spells its own: letter for letter in its spacing and
/// case where they number the same, else parted by its first gap.
pub(crate) fn spell_like(original: &str, letters: &str) -> String {
    let words = words(original);
    let gap = match words.as_slice() {
        [first, second, ..] => &original[first.end..second.start],
        _ => " ",
    };
    // Cased as a whole first: one capital letter alone does not say the run is in capitals.
    let parted = case_like(
        original,
        &letters
            .chars()
            .map(String::from)
            .collect::<Vec<_>>()
            .join(gap),
    );
    if letters.chars().count() == words.len() {
        substitute(original, &parted)
    } else {
        parted
    }
}

/// Domain endings an address said aloud may end in.
const DOMAIN_ENDINGS: [&str; 11] = [
    "com", "net", "org", "edu", "gov", "mil", "us", "io", "co", "info", "biz",
];
fn connector(word: &str) -> Option<char> {
    match word {
        "dot" => Some('.'),
        "underscore" => Some('_'),
        "dash" | "hyphen" => Some('-'),
        _ => None,
    }
}
/// The part of an address `words` say, digits read from number words and `dot`, `underscore`
/// and `dash` as their characters.
fn address_part(words: &[Word]) -> Option<String> {
    let mut part = String::new();
    let mut at = 0;
    while at < words.len() {
        let word = &words[at].lower;
        if let Some(c) = connector(word) {
            part.push(c);
            at += 1;
        } else if let Some((taken, saying)) = group(&words[at..]) {
            part.push_str(&saying.digits());
            at += taken;
        } else {
            part.push_str(word);
            at += 1;
        }
    }
    Some(part).filter(|p| !p.is_empty())
}
/// How many of `words` say a domain: labels parted by `dot`, of up to three words each, the
/// last a domain ending.
fn domain_length(words: &[Word]) -> Option<usize> {
    let mut end = None;
    let mut label = 0;
    let mut labels = 0;
    for (index, word) in words.iter().enumerate() {
        if word.lower == "dot" {
            if label == 0 {
                break;
            }
            label = 0;
        } else if word.lower == "at" || connector(&word.lower).is_some() || label == 3 {
            break;
        } else {
            if label == 0 {
                labels += 1;
            }
            label += 1;
            if labels > 1 && label == 1 && DOMAIN_ENDINGS.contains(&word.lower.as_str()) {
                end = Some(index + 1);
            }
        }
    }
    end
}
/// The address `text` says, as `j smith at example dot com`.
pub(crate) fn said_email(text: &str) -> Option<Address> {
    let words = words(text);
    if !only_gaps(text, &words) {
        return None;
    }
    let at = words.iter().position(|w| w.lower == "at")?;
    let domain = &words[at + 1..];
    if domain_length(domain)? != domain.len() || connector(&words.first()?.lower).is_some() {
        return None;
    }
    Address::new(&format!(
        "{}@{}",
        address_part(&words[..at])?,
        address_part(domain)?
    ))
}
/// A regex for `address` said aloud: each part's letters spelled or run together, digits as
/// digits or words, and `at`, `dot`, `underscore` and `dash` said.
pub(crate) fn email_regex(address: &str) -> Option<String> {
    let (local, domain) = address.split_once('@')?;
    let part = |text: &str| {
        let mut regex = String::new();
        let mut previous = None;
        for c in text.chars() {
            let said = match c {
                '.' => r"[\s,]+dot[\s,]+".to_owned(),
                '_' => r"[\s,]+underscore[\s,]+".to_owned(),
                '-' => r"[\s,]+(?:dash|hyphen)[\s,]+".to_owned(),
                d if d.is_ascii_digit() => format!("(?:{d}|{})", digit_name(d, "(?:zero|oh)")),
                c => regex::escape(&c.to_string()),
            };
            if previous.is_some_and(char::is_alphanumeric) && c.is_alphanumeric() {
                regex.push_str(r"[\s,.\-]*");
            }
            regex.push_str(&said);
            previous = Some(c);
        }
        regex
    };
    Some(format!(
        r"(?i){}[\s,]+at[\s,]+{}",
        part(local),
        part(domain)
    ))
}
/// How the name before `at` in an address said aloud is said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spelling {
    /// `j s m i t h`.
    Letters,
    /// `j smith`.
    Initial,
    /// `jsmith`, or `john dot smith`.
    Words,
}
/// `address` said the way `original` says its own: the name before `at` spelled letter by
/// letter, as an initial and a word, or as words, digits one by one, and the domain's labels
/// parted by `dot`.
pub(crate) fn say_email_like(original: &str, address: &str) -> Option<String> {
    let (local, domain) = address.split_once('@')?;
    let words = words(original);
    let local_words = &words[..words.iter().position(|w| w.lower == "at")?];
    let spelling = match local_words {
        [_, _, ..] if local_words.iter().all(letter) => Spelling::Letters,
        [first, _, ..] if letter(first) => Spelling::Initial,
        _ => Spelling::Words,
    };
    let mut said: Vec<String> = Vec::new();
    let mut letters = String::new();
    let flush = |letters: &mut String, said: &mut Vec<String>| {
        let mut chars = letters.chars();
        match (spelling, chars.next()) {
            (_, None) => {}
            (Spelling::Letters, _) => said.extend(letters.chars().map(String::from)),
            (Spelling::Initial, Some(head)) if said.is_empty() && !chars.as_str().is_empty() => {
                said.push(head.into());
                said.push(chars.as_str().into());
            }
            _ => said.push(letters.clone()),
        }
        letters.clear();
    };
    for c in local.chars() {
        let word = match c {
            '.' => "dot",
            '_' => "underscore",
            '-' => "dash",
            d if d.is_ascii_digit() => digit_name(d, "zero"),
            c => {
                letters.push(c);
                continue;
            }
        };
        flush(&mut letters, &mut said);
        said.push(word.into());
    }
    flush(&mut letters, &mut said);
    said.push("at".into());
    said.push(domain.split('.').collect::<Vec<_>>().join(" dot "));
    Some(case_like(original, &said.join(" ")))
}

/// What a value said aloud is, by the label the `spoken` step gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Said {
    Date,
    Phone,
    Identifier,
    Spelled,
    Email,
}
impl Said {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Date => "SPOKEN_DATE",
            Self::Phone => "SPOKEN_PHONE",
            Self::Identifier => "SPOKEN_IDENTIFIER",
            Self::Spelled => "SPELLED_OUT",
            Self::Email => "SPOKEN_EMAIL",
        }
    }
}
/// The fewest and most digits a spoken run labelled an identifier has.
const IDENTIFIER_DIGITS: std::ops::RangeInclusive<usize> = 6..=15;
/// The most words a date said with a month name takes: `the twenty-first of September, two
/// thousand twenty-one`.
const LONGEST_SAID_DATE: usize = 10;

/// What a run of spoken digits is by how many it has: a phone number, an identifier, or
/// neither.
pub(crate) fn digits_said(digits: &str) -> Option<Said> {
    match digits.len() {
        7 | 10 => Some(Said::Phone),
        11 if digits.starts_with('1') => Some(Said::Phone),
        n if IDENTIFIER_DIGITS.contains(&n) => Some(Said::Identifier),
        _ => None,
    }
}
/// Whether [`find`] reads all of `text` as one value of kind `said`, or, with no kind,
/// reads nothing in it.
pub(crate) fn reads_whole(text: &str, said: Option<Said>) -> bool {
    let text = text.trim();
    let found = find(text);
    match said {
        Some(said) => found == [(0, text.len(), said)],
        None => found.is_empty(),
    }
}

/// Where `words[at]`, an `at`, sits inside an address said aloud: the index of its first word
/// and one past its last.
fn email_around(text: &str, words: &[Word], at: usize) -> Option<(usize, usize)> {
    let joined = |i: usize| joins(&text[words[i].end..words[i + 1].start]);
    let domain = &words[at + 1..];
    let length = domain_length(domain)?;
    if !(at..at + length).all(joined) {
        return None;
    }
    // Back from `at`: letters and number words run on, and a whole word only right before
    // `at`, a `dot`, `underscore` or `dash`, or a number word.
    let mut start = at;
    while start > 0 && joined(start - 1) {
        let word = &words[start - 1];
        let right = &words[start].lower;
        let fits = connector(&word.lower).map_or_else(
            || {
                letter(word)
                    || numeric(&word.lower)
                    || right == "at"
                    || connector(right).is_some()
                    || numeric(right)
            },
            |_| true,
        );
        if !fits || word.lower == "at" {
            break;
        }
        start -= 1;
    }
    while start < at && connector(&words[start].lower).is_some() {
        start += 1;
    }
    (start < at).then_some((start, at + 1 + length))
}

/// Whether `stretch`, said one digit at a time, runs on past the `dates` read in it, so that
/// it is one longer number. One too long for an identifier is only where splitting it would
/// leave digits that are no value of their own, as a birth date said before a phone does not.
fn longer_than_its_dates(
    words: &[Word],
    stretch: &std::ops::Range<usize>,
    dates: &[std::ops::Range<usize>],
) -> bool {
    let digits = |range: std::ops::Range<usize>| read(&words[range]).map(|g| digits_of(&g));
    let one_by_one = read(&words[stretch.clone()]).is_some_and(|groups| {
        groups
            .iter()
            .all(|g| matches!(g.saying, Saying::Digit(_) | Saying::Repeated { .. }))
    });
    if !one_by_one || dates.is_empty() || dates == [stretch.clone()] {
        return false;
    }
    if digits(stretch.clone()).is_some_and(|d| IDENTIFIER_DIGITS.contains(&d.len())) {
        return true;
    }
    let mut last = stretch.start;
    dates
        .iter()
        .map(|date| (date.start, date.end))
        .chain([(stretch.end, stretch.end)])
        .any(|(start, end)| {
            let between = std::mem::replace(&mut last, end)..start;
            !between.is_empty() && digits(between).and_then(|d| digits_said(&d)).is_none()
        })
}

/// The byte ranges of the lines of `text`, parted by line breaks and by the escapes a JSON
/// string writes for them and other blanks, whose letter is no word said.
fn lines(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices();
    while let Some((index, c)) = chars.next() {
        let end = match c {
            '\n' | '\r' => index + 1,
            '\\' => match chars.next() {
                Some((at, 'b' | 'f' | 'n' | 'r' | 't')) => at + 1,
                _ => continue,
            },
            _ => continue,
        };
        lines.push(start..index);
        start = end;
    }
    lines.push(start..text.len());
    lines
}

/// Every value `text` says aloud, each within one line, as byte ranges with what each is.
pub(crate) fn find(text: &str) -> Vec<(usize, usize, Said)> {
    lines(text)
        .into_iter()
        .flat_map(|line| {
            let start = line.start;
            find_in_line(&text[line])
                .into_iter()
                .map(move |(from, to, said)| (start + from, start + to, said))
        })
        .collect()
}
/// What one line says aloud: addresses, then dates, then runs of number words, then letters
/// spelled one by one.
fn find_in_line(text: &str) -> Vec<(usize, usize, Said)> {
    let words = words(text);
    let mut taken = vec![false; words.len()];
    let mut found = Vec::new();
    let mut claim = |range: std::ops::Range<usize>, said: Said, taken: &mut [bool]| {
        taken[range.clone()].iter_mut().for_each(|t| *t = true);
        found.push((words[range.start].start, words[range.end - 1].end, said));
    };
    let span =
        |range: &std::ops::Range<usize>| &text[words[range.start].start..words[range.end - 1].end];
    for at in 0..words.len() {
        if words[at].lower == "at"
            && !taken[at]
            && let Some((first, last)) = email_around(text, &words, at)
            && said_email(span(&(first..last))).is_some()
        {
            claim(first..last, Said::Email, &mut taken);
        }
    }
    for first in 0..words.len() {
        let opens = words[first].lower == "the"
            || forms::MONTHS
                .iter()
                .any(|m| m.eq_ignore_ascii_case(&words[first].lower));
        if !opens || taken[first] {
            continue;
        }
        let longest = (first + LONGEST_SAID_DATE).min(words.len());
        let date = (first + 3..=longest).rev().find(|last| {
            !taken[first..*last].contains(&true)
                && matches!(
                    forms::parse_date(span(&(first..*last))),
                    Some((_, DateStyle::Spoken { .. }))
                )
        });
        if let Some(last) = date {
            claim(first..last, Said::Date, &mut taken);
        }
    }
    // A date said digit by digit runs into the numbers said beside it, so one is sought
    // between the commas that part a run of number words, longest first; a run as long as
    // a phone number is one, though its first groups might say a date.
    for stretch in stretches(text, &words, |i| !taken[i] && numeric(&words[i].lower)) {
        let comma = |i: usize| text[words[i - 1].end..words[i].start].contains(',');
        // `seventy, seven` ends one date and starts another as often as it says 77, so a
        // phone number is as long as one read either way.
        let phone = |pieces: &[std::ops::Range<usize>]| {
            let groups: Option<Vec<_>> = pieces.iter().map(|p| read(&words[p.clone()])).collect();
            groups.is_some_and(|g| digits_said(&digits_of(&g.concat())) == Some(Said::Phone))
        };
        let cuts: Vec<usize> = std::iter::once(stretch.start)
            .chain((stretch.start + 1..stretch.end).filter(|i| comma(*i)))
            .chain([stretch.end])
            .collect();
        let pieces: Vec<_> = cuts.windows(2).map(|cut| cut[0]..cut[1]).collect();
        let split = !(phone(std::slice::from_ref(&stretch)) && phone(&pieces));
        let parted = |i: usize| i == stretch.end || (split && comma(i));
        let mut dates = Vec::new();
        let mut first = stretch.start;
        while first < stretch.end {
            let date = (first + 3..=stretch.end).rev().find(|last| {
                parted(*last)
                    && matches!(
                        forms::parse_date(span(&(first..*last))),
                        Some((_, DateStyle::Digits { .. }))
                    )
            });
            let next = date.unwrap_or_else(|| {
                (first + 1..=stretch.end)
                    .find(|i| parted(*i))
                    .unwrap_or(stretch.end)
            });
            if date.is_some() {
                dates.push(first..next);
            }
            first = next;
        }
        if longer_than_its_dates(&words, &stretch, &dates) {
            claim(stretch, Said::Identifier, &mut taken);
        } else {
            for date in dates {
                claim(date, Said::Date, &mut taken);
            }
        }
    }
    for run in runs_in(text, &words, |i| !taken[i]) {
        if let Some(said) = digits_said(&digits_of(&run)) {
            found.push((run[0].start, run[run.len() - 1].end, said));
        }
    }
    for stretch in stretches(text, &words, |i| !taken[i] && letter(&words[i])) {
        if stretch.len() >= 3 {
            found.push((
                words[stretch.start].start,
                words[stretch.end - 1].end,
                Said::Spelled,
            ));
        }
    }
    found.sort_by_key(|(start, _, _)| *start);
    found
}
