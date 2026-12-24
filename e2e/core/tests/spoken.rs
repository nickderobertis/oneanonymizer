//! Values said aloud in synthetic call transcripts: found by the `spoken` step with no known
//! value, found as known values in every spoken form, and replaced in each one's own form.
// llmlint: ignore-block[binary_e2e_is_its_own_crate] Detecting and rewriting spoken values is SDK logic driven through the built command, as replace.rs is, so an SDK-only change must reach these journeys in the shared fixture suite.
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

fn binary() -> PathBuf {
    let executable = std::env::current_exe().unwrap();
    executable
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(if cfg!(windows) {
            "oneanonymizer.exe"
        } else {
            "oneanonymizer"
        })
}

/// A directory to run the CLI in, with no user, project or host settings within reach.
struct Repo {
    temp: TempDir,
}
impl Repo {
    fn new() -> Self {
        Self {
            temp: tempfile::tempdir().unwrap(),
        }
    }
    fn root(&self) -> &Path {
        self.temp.path()
    }
    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.root().join(path), text).unwrap();
    }
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root().join(path)).unwrap()
    }
    fn map(&self) -> BTreeMap<String, String> {
        serde_json::from_str(&self.read("map.json")).unwrap()
    }
    fn cli(&self, args: &[&str]) -> Output {
        std::fs::create_dir_all(self.root().join(".plugins")).unwrap();
        let mut command = Command::new(binary());
        command
            .current_dir(self.root())
            .arg("--plugins-paths")
            .arg(self.root().join(".plugins"))
            .arg("--plugins-data-dir")
            .arg(self.root().join(".data"))
            .arg("--privateterms-fallback-dir")
            .arg(self.root().join(".fallback"))
            .args(args)
            .env("XDG_CONFIG_HOME", self.root().join(".config"));
        for key in oneanonymizer::SETTING_KEYS {
            command.env_remove(format!(
                "ONEANONYMIZER_{}",
                key.replace('.', "_").to_uppercase()
            ));
        }
        command.output().unwrap()
    }
    /// The findings `scan` prints as JSON, as `(label, value)` with each span checked
    /// against the text it was read from.
    fn scan(&self, args: &[&str]) -> Vec<(String, String)> {
        let out = self.cli(&[&["scan", "--format", "json"], args].concat());
        let mut findings = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            let Some(label) = row["label"].as_str() else {
                continue;
            };
            let text: Vec<char> = std::fs::read_to_string(row["source"].as_str().unwrap())
                .unwrap()
                .chars()
                .collect();
            let span: String = text
                [row["start"].as_u64().unwrap() as usize..row["end"].as_u64().unwrap() as usize]
                .iter()
                .collect();
            let value = row["value"].as_str().unwrap();
            assert_eq!(span, value, "a finding's span is its value");
            findings.push((label.to_owned(), value.to_owned()));
        }
        assert_eq!(
            out.status.code(),
            Some(i32::from(!findings.is_empty())),
            "stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        findings
    }
    fn replace(&self, args: &[&str]) {
        let out = self.cli(&[&["replace", "--replacement-map", "map.json"], args].concat());
        assert_eq!(
            out.status.code(),
            Some(0),
            "stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// The spoken step alone, with a rule for each of its labels.
fn spoken_workflow() -> Value {
    json!({
        "schema_version": 1,
        "steps": {"said": {"uses": "spoken"}},
        "replace": {
            "SPOKEN_DATE": {"with": "date"},
            "SPOKEN_PHONE": {"with": "phone"},
            "SPOKEN_IDENTIFIER": {"with": "digits"},
            "SPELLED_OUT": {"with": "name"},
            "SPOKEN_EMAIL": {"with": "email"},
        },
    })
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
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

/// A text's words, lowercase, punctuation and hyphens read as spaces.
fn said(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}
fn number(word: &str) -> Option<u32> {
    if word == "oh" {
        return Some(0);
    }
    UNITS
        .iter()
        .position(|u| *u == word)
        .or_else(|| {
            TENS.iter()
                .position(|t| !t.is_empty() && *t == word)
                .map(|n| n * 10)
        })
        .map(|n| n as u32)
}
fn number_words(n: u32) -> String {
    match n {
        0..20 => UNITS[n as usize].into(),
        _ if n.is_multiple_of(10) => TENS[n as usize / 10].into(),
        _ => format!("{} {}", TENS[n as usize / 10], UNITS[n as usize % 10]),
    }
}
/// The digits number words say: one by one, `double` and `triple`, tens with a unit, and a
/// unit `hundred`.
fn said_digits(text: &str) -> String {
    let words = said(text);
    let mut digits = String::new();
    let mut at = 0;
    while at < words.len() {
        let next = words.get(at + 1).and_then(|w| number(w));
        let times = match words[at].as_str() {
            "double" => 2,
            "triple" => 3,
            _ => 0,
        };
        if times > 0 {
            digits.push_str(&next.unwrap().to_string().repeat(times));
            at += 2;
            continue;
        }
        let value = number(&words[at]).unwrap_or_else(|| panic!("{text} says a non-number"));
        match next {
            Some(unit @ 1..10) if value >= 20 => {
                digits.push_str(&(value + unit).to_string());
                at += 2;
            }
            _ if words.get(at + 1).is_some_and(|w| w == "hundred") => {
                digits.push_str(&(value * 100).to_string());
                at += 2;
            }
            _ => {
                digits.push_str(&value.to_string());
                at += 1;
            }
        }
    }
    digits
}
/// The address words say: `at`, `dot`, digits as number words and letters run together.
fn said_email(text: &str) -> String {
    said(text)
        .iter()
        .map(|w| match w.as_str() {
            "at" => "@".to_owned(),
            "dot" => ".".to_owned(),
            w => number(w)
                .filter(|n| *n < 10)
                .map_or(w.to_owned(), |n| n.to_string()),
        })
        .collect()
}
fn letter(word: &str) -> bool {
    word.len() == 1 && word.chars().all(char::is_alphabetic)
}
/// Whether every word is a single letter, three or more of them.
fn spelled(text: &str) -> bool {
    let words = said(text);
    words.len() >= 3 && words.iter().all(|w| letter(w))
}

#[derive(Debug, Clone, Copy)]
enum Year {
    /// `nineteen eighty`.
    Century,
    /// `two thousand ten`.
    Thousand,
    /// `one nine eight oh`.
    Digits,
    /// `eighty`.
    Short,
}
#[derive(Debug, Clone, Copy)]
enum DateForm {
    /// `March fifth, nineteen eighty`.
    MonthFirst(Year),
    /// `the fifth of March, nineteen eighty`.
    TheOf(Year),
    /// `oh three oh five nineteen eighty`.
    Padded(Year),
    /// `three five eighty`.
    Bare(Year),
}
fn ordinal(day: u32) -> String {
    let irregular = |n: u32| match n {
        1 => "first".into(),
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
    if day < 20 || day.is_multiple_of(10) {
        irregular(day)
    } else {
        format!("{} {}", TENS[day as usize / 10], irregular(day % 10))
    }
}
fn pair(n: u32) -> String {
    let digit = |d: u32| if d == 0 { "oh" } else { UNITS[d as usize] };
    format!("{} {}", digit(n / 10), digit(n % 10))
}
fn year_said(year: u32, form: Year) -> Option<String> {
    let low = year % 100;
    Some(match form {
        Year::Century if low == 0 => format!("{} hundred", number_words(year / 100)),
        Year::Century if low < 10 => {
            format!("{} oh {}", number_words(year / 100), UNITS[low as usize])
        }
        Year::Century => format!("{} {}", number_words(year / 100), number_words(low)),
        Year::Thousand if year / 100 == 20 && low == 0 => "two thousand".into(),
        Year::Thousand if year / 100 == 20 => format!("two thousand {}", number_words(low)),
        Year::Thousand => return None,
        Year::Digits => format!("{} {}", pair(year / 100), pair(low)),
        Year::Short if (1930..=2029).contains(&year) && low < 10 => pair(low),
        Year::Short if (1930..=2029).contains(&year) => number_words(low),
        Year::Short => return None,
    })
}
/// A date said in `form`, as words.
fn say_date((year, month, day): (u32, u32, u32), form: DateForm) -> Option<String> {
    let name = MONTHS[month as usize - 1];
    Some(match form {
        DateForm::MonthFirst(y) => format!("{name} {} {}", ordinal(day), year_said(year, y)?),
        DateForm::TheOf(y) => format!("the {} of {name} {}", ordinal(day), year_said(year, y)?),
        DateForm::Padded(y) => format!("{} {} {}", pair(month), pair(day), year_said(year, y)?),
        DateForm::Bare(y) => format!(
            "{} {} {}",
            number_words(month),
            number_words(day),
            year_said(year, y)?
        ),
    })
}
fn days_in(year: u32, month: u32) -> u32 {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ][month as usize - 1]
}
/// The date within five years of `near` that `text` says in `form`.
fn date_said_as(text: &str, form: DateForm, near: u32) -> Option<(u32, u32, u32)> {
    let words = said(text).join(" ");
    (near - 5..=near + 5).find_map(|year| {
        (1..=12).find_map(|month| {
            (1..=days_in(year, month)).find_map(|day| {
                say_date((year, month, day), form)
                    .filter(|s| *s == words)
                    .map(|_| (year, month, day))
            })
        })
    })
}

/// `new`, read against `old` whose `planted` texts it replaced: what each became, failing
/// unless every byte around them is as it was.
fn replaced_in<'a>(old: &str, new: &str, planted: &[&'a str]) -> BTreeMap<&'a str, String> {
    let mut spans: Vec<(usize, &str)> = planted
        .iter()
        .map(|p| (old.find(p).unwrap_or_else(|| panic!("{p} is planted")), *p))
        .collect();
    spans.sort();
    let mut pattern = String::from("(?s)^");
    let mut last = 0;
    for (start, p) in &spans {
        pattern.push_str(&regex::escape(&old[last..*start]));
        pattern.push_str("(.*?)");
        last = start + p.len();
    }
    pattern.push_str(&regex::escape(&old[last..]));
    pattern.push('$');
    let captures = regex::Regex::new(&pattern)
        .unwrap()
        .captures(new)
        .unwrap_or_else(|| panic!("text outside the planted values changed:\n{old}\n---\n{new}"));
    spans
        .iter()
        .enumerate()
        .map(|(i, (_, p))| (*p, captures[i + 1].to_owned()))
        .collect()
}

/// What one planted value is, and how its replacement must be written.
#[derive(Debug, Clone, Copy)]
enum Planted {
    Date(DateForm, u32),
    Phone,
    Identifier,
    Spelled,
    Email,
}
impl Planted {
    fn label(self) -> &'static str {
        match self {
            Self::Date(..) => "SPOKEN_DATE",
            Self::Phone => "SPOKEN_PHONE",
            Self::Identifier => "SPOKEN_IDENTIFIER",
            Self::Spelled => "SPELLED_OUT",
            Self::Email => "SPOKEN_EMAIL",
        }
    }
}

const PLANTED: [(&str, Planted); 32] = [
    (
        "March fifth, nineteen eighty",
        Planted::Date(DateForm::MonthFirst(Year::Century), 1980),
    ),
    (
        "June twelfth, two thousand ten",
        Planted::Date(DateForm::MonthFirst(Year::Thousand), 2010),
    ),
    (
        "the ninth of July, nineteen eighty-four",
        Planted::Date(DateForm::TheOf(Year::Century), 1984),
    ),
    (
        "the first of May, two thousand eleven",
        Planted::Date(DateForm::TheOf(Year::Thousand), 2011),
    ),
    (
        "oh three oh six nineteen eighty-one",
        Planted::Date(DateForm::Padded(Year::Century), 1981),
    ),
    (
        "one one two two two thousand twelve",
        Planted::Date(DateForm::Padded(Year::Thousand), 2012),
    ),
    (
        "oh four one seven one nine six two",
        Planted::Date(DateForm::Padded(Year::Digits), 1962),
    ),
    (
        "oh nine oh nine ninety-nine",
        Planted::Date(DateForm::Padded(Year::Short), 1999),
    ),
    (
        "seven four nineteen seventy-six",
        Planted::Date(DateForm::Bare(Year::Century), 1976),
    ),
    (
        "eight thirty two thousand nine",
        Planted::Date(DateForm::Bare(Year::Thousand), 2009),
    ),
    (
        "two fourteen one nine eight eight",
        Planted::Date(DateForm::Bare(Year::Digits), 1988),
    ),
    (
        "three seven eighty-two",
        Planted::Date(DateForm::Bare(Year::Short), 1982),
    ),
    ("five five five, double one, two three", Planted::Phone),
    (
        "four one five, five fifty-five, oh one nine eight",
        Planted::Phone,
    ),
    (
        "six one seven two two four nine three six one",
        Planted::Phone,
    ),
    (
        "one two one two, five five five, triple four, six",
        Planted::Phone,
    ),
    ("four four two nine one eight", Planted::Identifier),
    (
        "eight oh four five one two three three seven",
        Planted::Identifier,
    ),
    (
        "seven seven, double two, four nine one oh three six five",
        Planted::Identifier,
    ),
    (
        "nine three one, two two eight, four four six, five oh seven, one two three",
        Planted::Identifier,
    ),
    (
        "two hundred, four five one, eight eight",
        Planted::Identifier,
    ),
    // Its first groups say 1/6/2002, but a run as long as a phone number is one.
    (
        "one six zero two, five five five, oh one two six",
        Planted::Phone,
    ),
    ("d e s m o n d", Planted::Spelled),
    ("h a l e", Planted::Spelled),
    ("V A L E W R I G H T", Planted::Spelled),
    ("j smith at example dot com", Planted::Email),
    ("rowan dot t at mailbox dot net", Planted::Email),
    ("d h a l e at clinic dot example dot org", Planted::Email),
    ("imogen two at school dot edu", Planted::Email),
    ("t e s at example dot com", Planted::Email),
    ("mary underscore ann at example dot com", Planted::Email),
    ("lee dash park at clinic dot org", Planted::Email),
];
/// Ordinary speech the step leaves alone, kept apart from any value by plain words.
const ORDINARY: [&str; 8] = [
    "two appointments",
    "at three thirty",
    "room four",
    "plan b",
    "at the office",
    // Five digits are too few for an identifier, and sixteen too many.
    "one two three four five",
    "four one two two, eight eight one two, three four five six, seven seven eight nine",
    "a few",
];

/// The transcript: each planted value and ordinary phrase on a line of its own, plain
/// words before and after.
/// Two dates said digit by digit in one breath, parted by a comma.
const ADJACENT: [(&str, Planted); 2] = [
    (
        "oh six one five nineteen seventy",
        Planted::Date(DateForm::Padded(Year::Century), 1970),
    ),
    (
        "seven sixteen seventy-one",
        Planted::Date(DateForm::Bare(Year::Short), 1971),
    ),
];
/// A phone number said after a `hundred` that starts no number.
const AFTER_HUNDRED: (&str, Planted) = (
    "six six one, two two four, nine three six one",
    Planted::Phone,
);
fn every_planted() -> Vec<(&'static str, Planted)> {
    PLANTED
        .into_iter()
        .chain(ADJACENT)
        .chain([AFTER_HUNDRED])
        .collect()
}
fn transcript() -> String {
    let mut text = String::from("Agent: Thanks for calling the clinic, how can I help?\n");
    for (i, (value, _)) in PLANTED.iter().enumerate() {
        text.push_str(&format!(
            "Caller: okay, item {} is {value} then.\n",
            UNITS[i % 10]
        ));
    }
    text.push_str(&format!(
        "Caller: born {}, {} I mean.\n",
        ADJACENT[0].0, ADJACENT[1].0
    ));
    text.push_str(&format!(
        "Caller: about a hundred, {} then.\n",
        AFTER_HUNDRED.0
    ));
    for phrase in ORDINARY {
        text.push_str(&format!("Agent: so we have {phrase} today.\n"));
    }
    text
}

#[test]
fn the_spoken_step_finds_and_replaces_values_said_aloud_with_no_known_value() {
    let repo = Repo::new();
    repo.write("workflow.yaml", &spoken_workflow().to_string());
    let original = transcript();
    repo.write("call.txt", &original);

    let mut found = repo.scan(&["--workflow", "workflow.yaml", "call.txt"]);
    let mut expected: Vec<(String, String)> = every_planted()
        .iter()
        .map(|(value, kind)| (kind.label().to_owned(), (*value).to_owned()))
        .collect();
    found.sort();
    expected.sort();
    // Exactly the planted values: nothing in ordinary speech, no single letter, no `at`
    // outside an address, and no five- or sixteen-digit run, which `transcript` also holds.
    assert_eq!(found, expected);

    repo.replace(&["--workflow", "workflow.yaml", "call.txt"]);
    let new = repo.read("call.txt");
    let values: Vec<&str> = every_planted().iter().map(|(v, _)| *v).collect();
    let became = replaced_in(&original, &new, &values);
    let map = repo.map();
    for (value, kind) in every_planted() {
        let fake = &became[value];
        assert_ne!(said(fake), said(value), "{value} was replaced");
        // A spelled word's fake is kept as the word, and spelled wherever it is written.
        assert_eq!(
            said(&map[value]).concat(),
            said(fake).concat(),
            "{value}'s fake is its map entry"
        );
        match kind {
            Planted::Date(form, year) => {
                let real = date_said_as(value, form, year).unwrap();
                let date = date_said_as(fake, form, year)
                    .unwrap_or_else(|| panic!("{value} became {fake}, not a date said as it is"));
                assert_ne!(date, real);
            }
            Planted::Phone | Planted::Identifier => {
                let digits = said_digits(fake);
                assert_eq!(
                    digits.len(),
                    said_digits(value).len(),
                    "{value} became {fake}"
                );
                assert_ne!(digits, said_digits(value));
                if matches!(kind, Planted::Phone) {
                    // A fictional 555-01xx line, as many digits as the original.
                    assert_eq!(&digits[digits.len() - 7..digits.len() - 2], "55501");
                }
            }
            Planted::Spelled => {
                assert!(spelled(fake), "{value} became {fake}");
                assert_eq!(
                    fake.chars().any(char::is_uppercase),
                    value.chars().any(char::is_uppercase),
                    "{value} became {fake}"
                );
            }
            Planted::Email => {
                let (local, domain) = fake.split_once(" at ").unwrap();
                let address = said_email(fake);
                assert!(address.ends_with(".com"), "{value} became {fake}");
                assert_ne!(address, said_email(value));
                let (real_local, _) = value.split_once(" at ").unwrap();
                assert_eq!(spelled(local), spelled(real_local), "{value} became {fake}");
                assert_eq!(local.contains("dot"), real_local.contains("dot"));
                assert!(domain.contains(" dot "));
            }
        }
    }
    for phrase in ORDINARY {
        assert!(
            new.contains(&format!("we have {phrase} today")),
            "{phrase} stayed"
        );
    }

    // Read afresh, each replacement is found again as what it replaced.
    let rescanned = repo.scan(&["--workflow", "workflow.yaml", "call.txt"]);
    for (value, kind) in every_planted() {
        let fake = &became[value];
        assert!(
            rescanned.contains(&(kind.label().to_owned(), fake.clone())),
            "{fake} reads as a {}",
            kind.label()
        );
    }
}

/// The known values, none written in the transcript in digits or as a whole word.
const KNOWN: &str = "1980-03-05\n(415) 555-1123\n804512337\n90210\nDesmond Hale\njsmith@example.com\nmary_ann.lee-2@example.com\n";

/// How a known value is said in one line, and what its fake must be said as.
#[derive(Debug, Clone, Copy)]
enum Said {
    Date(DateForm),
    /// The phone's digits, with any country code said before them.
    Phone,
    Digits(&'static str),
    Spelled(usize),
    SpelledEmail,
    InitialEmail,
    /// Said with `dot`, `underscore`, `dash` or `hyphen`, in words or spelled.
    WordsEmail,
}
const KNOWN_FORMS: [(&str, &str, Said); 19] = [
    (
        "1980-03-05",
        "oh three oh five nineteen eighty",
        Said::Date(DateForm::Padded(Year::Century)),
    ),
    (
        "1980-03-05",
        "oh three oh five one nine eight oh",
        Said::Date(DateForm::Padded(Year::Digits)),
    ),
    (
        "1980-03-05",
        "zero three zero five eighty",
        Said::Date(DateForm::Padded(Year::Short)),
    ),
    (
        "1980-03-05",
        "three five nineteen eighty",
        Said::Date(DateForm::Bare(Year::Century)),
    ),
    (
        "1980-03-05",
        "three five eighty",
        Said::Date(DateForm::Bare(Year::Short)),
    ),
    (
        "(415) 555-1123",
        "four one five, five fifty-five, double one, two three",
        Said::Phone,
    ),
    (
        "(415) 555-1123",
        "four one five five five five one one two three",
        Said::Phone,
    ),
    (
        "(415) 555-1123",
        "one, four one five, triple five, eleven, twenty-three",
        Said::Phone,
    ),
    (
        "804512337",
        "eight oh four five one two three three seven",
        Said::Digits("804512337"),
    ),
    (
        "804512337",
        "eight oh four, fifty-one, two, double three, seven",
        Said::Digits("804512337"),
    ),
    ("90210", "nine zero two one zero", Said::Digits("90210")),
    ("90210", "nine oh two ten", Said::Digits("90210")),
    ("Desmond Hale", "d e s m o n d", Said::Spelled(0)),
    ("Desmond Hale", "H-A-L-E", Said::Spelled(1)),
    (
        "jsmith@example.com",
        "j smith at example dot com",
        Said::InitialEmail,
    ),
    (
        "jsmith@example.com",
        "j s m i t h at example dot com",
        Said::SpelledEmail,
    ),
    (
        "jsmith@example.com",
        "J S M I T H, at example, dot com",
        Said::SpelledEmail,
    ),
    (
        "mary_ann.lee-2@example.com",
        "mary underscore ann dot lee dash two at example dot com",
        Said::WordsEmail,
    ),
    (
        "mary_ann.lee-2@example.com",
        "m a r y underscore a n n dot l e e hyphen two at example dot com",
        Said::WordsEmail,
    ),
];

#[test]
fn known_values_are_found_and_replaced_in_every_spoken_form_each_in_its_own() {
    let repo = Repo::new();
    repo.write(
        "workflow.yaml",
        &json!({
            "schema_version": 1,
            "steps": {"known": {"uses": "known-values", "with": {"forms": true}}},
        })
        .to_string(),
    );
    repo.write("known.txt", KNOWN);
    let mut original = String::from("Agent: Can you confirm a few details?\n");
    for (_, occurrence, _) in KNOWN_FORMS {
        original.push_str(&format!("Caller: sure, that is {occurrence} okay.\n"));
    }
    original.push_str("Agent: You have two appointments, at three thirty in room four.\n");
    repo.write("call.txt", &original);

    let found = repo.scan(&[
        "--workflow",
        "workflow.yaml",
        "--known-values",
        "known.txt",
        "call.txt",
    ]);
    let occurrences: Vec<(String, String)> = KNOWN_FORMS
        .iter()
        .map(|(_, o, _)| ("KNOWN_VALUE".to_owned(), (*o).to_owned()))
        .collect();
    assert_eq!(found, occurrences);

    repo.replace(&[
        "--workflow",
        "workflow.yaml",
        "--known-values",
        "known.txt",
        "call.txt",
    ]);
    let new = repo.read("call.txt");
    let planted: Vec<&str> = KNOWN_FORMS.iter().map(|(_, o, _)| *o).collect();
    let became = replaced_in(&original, &new, &planted);
    let map = repo.map();
    for (real, occurrence, form) in KNOWN_FORMS {
        let fake = &map[real];
        let written = &became[occurrence];
        assert_ne!(said(written), said(occurrence), "{occurrence} was replaced");
        match form {
            Said::Date(form) => {
                let parts: Vec<u32> = fake.split('-').map(|p| p.parse().unwrap()).collect();
                let expected = say_date((parts[0], parts[1], parts[2]), form).unwrap();
                assert_eq!(
                    said(written).join(" "),
                    expected,
                    "{occurrence} said as {fake}"
                );
            }
            Said::Phone => {
                let digits: String = fake.chars().filter(char::is_ascii_digit).collect();
                let code = if said_digits(occurrence).len() == 11 {
                    "1"
                } else {
                    ""
                };
                assert_eq!(
                    said_digits(written),
                    format!("{code}{digits}"),
                    "{occurrence}"
                );
            }
            Said::Digits(real_digits) => {
                assert_eq!(said_digits(written), *fake, "{occurrence} said as {fake}");
                assert_eq!(fake.len(), real_digits.len());
                assert_ne!(fake, real_digits);
            }
            Said::Spelled(index) => {
                let word = fake.split_whitespace().nth(index).unwrap().to_lowercase();
                assert!(spelled(written), "{occurrence} became {written}");
                assert_eq!(
                    said(written).concat(),
                    word,
                    "{occurrence} spelled as {fake}"
                );
                assert_eq!(
                    written.chars().any(char::is_uppercase),
                    occurrence.chars().any(char::is_uppercase)
                );
            }
            Said::WordsEmail => {
                assert_eq!(said_email(written), *fake, "{occurrence} said as {fake}");
            }
            Said::SpelledEmail | Said::InitialEmail => {
                assert_eq!(said_email(written), *fake, "{occurrence} said as {fake}");
                let (local, _) = written.split_once(" at ").unwrap();
                let words = said(local);
                if matches!(form, Said::SpelledEmail) {
                    // The fake's letters spelled, its digits said.
                    assert!(
                        words.iter().all(|w| letter(w) || number(w).is_some()),
                        "{occurrence} became {written}"
                    );
                } else {
                    assert_eq!(words[0].len(), 1, "{occurrence} became {written}");
                    assert!(words[1].len() > 1, "{occurrence} became {written}");
                }
            }
        }
    }
    assert!(new.ends_with("Agent: You have two appointments, at three thirty in room four.\n"));
}

/// Twelve-digit numbers said `one one ten` three times over, replaced beside every real date
/// of 1980 in months and days said in one word. A fake said that way says one of them in part
/// (`three five eighty-six`) about one time in five, so drawn blind, two dozen all but always
/// include one, which the scan after replacing then finds.
fn numbers_beside_dates(known_numbers: bool) {
    let repo = Repo::new();
    repo.write("workflow.yaml", &spoken_workflow().to_string());
    let dates: Vec<String> = (1..10)
        .flat_map(|m| (1..10).map(move |d| format!("1980-{m:02}-{d:02}")))
        .collect();
    // Real dates an earlier run replaced, and real dates this run is given.
    let (mapped, given) = dates.split_at(40);
    let mapped: BTreeMap<&String, String> = mapped
        .iter()
        .enumerate()
        .map(|(n, date)| (date, format!("earlier-fake-{n}")))
        .collect();
    repo.write("map.json", &serde_json::to_string(&mapped).unwrap());
    let numbers: Vec<String> = (12..36)
        .map(|n| {
            let (first, second) = (UNITS[n / 10], UNITS[n % 10]);
            format!("{first} {second} ten one one ten one one ten")
        })
        .collect();
    let mut known = given.to_vec();
    if known_numbers {
        known.extend(numbers.iter().map(|n| said_digits(n)));
    }
    repo.write("known.txt", &known.join("\n"));
    let mut text = format!("Dates: {}\n", given.join(" "));
    for number in &numbers {
        text.push_str(&format!("Caller: it is {number} okay.\n"));
    }
    repo.write("call.txt", &text);

    repo.replace(&[
        "--workflow",
        "workflow.yaml",
        "--known-values",
        "known.txt",
        "call.txt",
    ]);

    let (map, new) = (repo.map(), repo.read("call.txt"));
    assert_eq!(new.lines().count(), numbers.len() + 1);
    for (number, line) in numbers.iter().zip(new.lines().skip(1)) {
        let fake = line
            .strip_prefix("Caller: it is ")
            .and_then(|l| l.strip_suffix(" okay."))
            .unwrap();
        let digits = said_digits(number);
        assert_ne!(said_digits(fake), digits);
        if known_numbers {
            assert_eq!(said_digits(fake), map[&digits], "{number} said as {fake}");
        } else {
            assert_eq!(fake, map[number]);
        }
    }
}
#[test]
fn a_known_number_s_fake_never_says_a_real_date_in_part() {
    numbers_beside_dates(true);
}
#[test]
fn a_detected_number_s_fake_never_says_a_real_date_in_part() {
    numbers_beside_dates(false);
}

/// Every text this rule can write says the real date in part, so no draw helps: the value is
/// still replaced, and the scan after replacing names the date it says.
#[test]
fn a_number_whose_every_fake_says_a_real_date_is_replaced_and_the_date_reported() {
    let repo = Repo::new();
    let mut workflow = spoken_workflow();
    workflow["replace"]["SPOKEN_IDENTIFIER"] =
        json!({"with": "pattern", "generate": "222222223585"});
    repo.write("workflow.yaml", &workflow.to_string());
    repo.write("map.json", r#"{"1980-03-05": "1979-12-12"}"#);
    repo.write(
        "call.txt",
        "Caller: it is four one ten one one ten one one ten okay.\n",
    );

    let out = repo.cli(&[
        "replace",
        "--replacement-map",
        "map.json",
        "--workflow",
        "workflow.yaml",
        "call.txt",
    ]);

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stdout}");
    assert!(
        stdout.contains("\"three five eighty\" (found after replacing)"),
        "{stdout}"
    );
    assert_eq!(
        repo.read("call.txt"),
        "Caller: it is two two twenty-two two two twenty-two three five eighty-five okay.\n"
    );
}

#[test]
fn a_fake_first_given_to_a_spoken_value_replaces_it_in_digits_and_other_forms_later() {
    let repo = Repo::new();
    repo.write("workflow.yaml", &spoken_workflow().to_string());
    repo.write(
        "first.txt",
        "Caller: born oh three oh five nineteen eighty, call four one five, five fifty-five, double one, two three please.\n",
    );
    repo.replace(&["--workflow", "workflow.yaml", "first.txt"]);
    let map = repo.map();
    let date_fake = &map["oh three oh five nineteen eighty"];
    let phone_fake = &map["four one five, five fifty-five, double one, two three"];
    assert!(repo.read("first.txt").contains(date_fake.as_str()));
    let (year, month, day) =
        date_said_as(date_fake, DateForm::Padded(Year::Century), 1980).unwrap();
    let phone = said_digits(phone_fake);
    assert_eq!(phone.len(), 10);

    let second = "Record: 03/05/1980, (415) 555-1123.\n\
                  Caller: March fifth, nineteen eighty; four one five five five five one one two three.\n";
    repo.write("second.txt", second);
    repo.replace(&["--workflow", "workflow.yaml", "second.txt"]);
    assert_eq!(
        repo.map(),
        map,
        "the second run reads its fakes from the map"
    );
    let new = repo.read("second.txt");
    let (written, spoken) = new.split_once('\n').unwrap();
    assert_eq!(
        written,
        format!(
            "Record: {month:02}/{day:02}/{year}, ({}) {}-{}.",
            &phone[..3],
            &phone[3..6],
            &phone[6..]
        )
    );
    let said_phone: Vec<&str> = phone
        .chars()
        .map(|d| UNITS[d.to_digit(10).unwrap() as usize])
        .collect();
    assert_eq!(
        said(spoken).join(" "),
        format!(
            "caller {} {}",
            say_date((year, month, day), DateForm::MonthFirst(Year::Century)).unwrap(),
            said_phone.join(" ")
        )
    );
    assert!(
        spoken.starts_with("Caller: ") && spoken.contains(", nineteen") && spoken.contains("; ")
    );
}

#[test]
fn spoken_replacement_refuses_bad_input_and_reuses_what_the_map_holds() {
    let repo = Repo::new();
    repo.write(
        "call.txt",
        "Caller: Quillmoss, born oh three oh five nineteen eighty.\n",
    );

    // The step takes no settings, refused before anything runs.
    repo.write(
        "strict.yaml",
        &json!({"schema_version": 1, "steps": {"said": {"uses": "spoken", "with": {"strict": true}}}})
            .to_string(),
    );
    let out = repo.cli(&["scan", "--workflow", "strict.yaml", "call.txt"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("spoken does not accept with settings"));

    // A `digits` rule over a value with no digits leaves it, reporting why.
    repo.write(
        "code.yaml",
        &json!({
            "schema_version": 1,
            "steps": {"codes": {"uses": "patterns", "with": {"values": [{"value": "Quillmoss", "label": "CODE"}]}}},
            "replace": {"CODE": {"with": "digits"}},
        })
        .to_string(),
    );
    let out = repo.cli(&["replace", "--workflow", "code.yaml", "call.txt"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("(under digits, but no run of digits)"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );

    // A known-values file that cannot be read fails the run and writes nothing.
    repo.write("workflow.yaml", &spoken_workflow().to_string());
    let before = repo.read("call.txt");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "--known-values",
        "missing.txt",
        "call.txt",
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("missing.txt"));
    assert_eq!(repo.read("call.txt"), before);
    assert!(!repo.root().join("map.json").exists());

    // A known value the map already holds keeps its fake; one absent from the text is not
    // recorded; a fake whose year the original's short year cannot say is said in words.
    repo.write(
        "map.json",
        &json!({"1980-03-05": "1977-07-01", "oh four oh six seventy": "2045-01-02"}).to_string(),
    );
    repo.write("known.txt", "1980-03-05\nImogen Valewright\n");
    repo.write(
        "call.txt",
        "Caller: born oh three oh five nineteen eighty.\nCaller: and oh four oh six seventy too.\n",
    );
    repo.replace(&[
        "--workflow",
        "workflow.yaml",
        "--known-values",
        "known.txt",
        "call.txt",
    ]);
    assert_eq!(
        repo.read("call.txt"),
        "Caller: born oh seven oh one nineteen seventy-seven.\nCaller: and oh one oh two twenty forty-five too.\n"
    );
    assert_eq!(
        repo.map(),
        BTreeMap::from([
            ("1980-03-05".to_owned(), "1977-07-01".to_owned()),
            ("oh four oh six seventy".to_owned(), "2045-01-02".to_owned()),
        ])
    );
}

#[test]
fn known_values_are_found_in_written_runs_and_spellings_and_left_when_their_fake_cannot_be_said() {
    let repo = Repo::new();
    repo.write(
        "workflow.yaml",
        &json!({
            "schema_version": 1,
            "steps": {"known": {"uses": "known-values", "with": {"forms": true}}},
        })
        .to_string(),
    );
    // A run of digits is the same value written with dashes or spaces; a known word is the
    // same value spelled out; and one that writes anything else gets a fake of its shape.
    repo.write("known.txt", "804512337\nThistlecombe\nQX-7731\n6203\n");
    let original = "Member 804-512-337, or 8045 12337.\n\
                    Surname t h i s t l e c o m b e.\n\
                    Reference QX-7731.\n\
                    Code six two oh thirty-one, then code six two oh three.\n";
    repo.write("call.txt", original);
    assert_eq!(
        repo.scan(&[
            "--workflow",
            "workflow.yaml",
            "--known-values",
            "known.txt",
            "call.txt"
        ]),
        [
            "804-512-337",
            "8045 12337",
            "t h i s t l e c o m b e",
            "QX-7731",
            // `thirty-one` says two digits, so `six two oh` before it is no `6203`.
            "six two oh three",
        ]
        .map(|v| ("KNOWN_VALUE".to_owned(), v.to_owned()))
    );
    repo.replace(&[
        "--workflow",
        "workflow.yaml",
        "--known-values",
        "known.txt",
        "call.txt",
    ]);
    let map = repo.map();
    let member = &map["804512337"];
    let became = replaced_in(
        original,
        &repo.read("call.txt"),
        &[
            "804-512-337",
            "8045 12337",
            "t h i s t l e c o m b e",
            "QX-7731",
            "six two oh three.",
        ],
    );
    assert_eq!(
        became["804-512-337"],
        format!("{}-{}-{}", &member[..3], &member[3..6], &member[6..])
    );
    assert_eq!(
        became["8045 12337"],
        format!("{} {}", &member[..4], &member[4..])
    );
    let surname = &became["t h i s t l e c o m b e"];
    assert!(spelled(surname), "{surname}");
    assert_eq!(said(surname).concat(), map["Thistlecombe"].to_lowercase());
    let reference = &became["QX-7731"];
    assert!(
        regex::Regex::new(r"^[A-Z]{2}-\d{4}$")
            .unwrap()
            .is_match(reference),
        "{reference}"
    );
    assert_eq!(reference, &map["QX-7731"]);
    assert_eq!(said_digits(&became["six two oh three."]), map["6203"]);

    // A word the map holds spelled out is the same value written whole.
    let spelled_map = Repo::new();
    spelled_map.write("workflow.yaml", &spoken_workflow().to_string());
    spelled_map.write("map.json", &json!({"d e s m o n d": "Milo"}).to_string());
    spelled_map.write("call.txt", "Caller: it is Desmond, d e s m o n d.\n");
    spelled_map.replace(&["--workflow", "workflow.yaml", "call.txt"]);
    assert_eq!(
        spelled_map.read("call.txt"),
        "Caller: it is Milo, m i l o.\n"
    );

    // A mapped fake with no digits cannot be said as one: the real number is still found,
    // left as written and reported.
    let unsayable = Repo::new();
    unsayable.write("workflow.yaml", &spoken_workflow().to_string());
    unsayable.write(
        "map.json",
        &json!({"(415) 555-1123": "on file"}).to_string(),
    );
    let call = "Caller: four one five five five five one one two three.\n";
    unsayable.write("call.txt", call);
    let out = unsayable.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "call.txt",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("(its fake cannot be written in this form)"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(unsayable.read("call.txt"), call);
}

#[test]
fn a_run_of_single_digits_longer_than_a_date_is_one_identifier() {
    let repo = Repo::new();
    repo.write("workflow.yaml", &spoken_workflow().to_string());
    let runs = [
        "two two one, nine zero four, seven one six",
        // Fewer digits than an identifier has alone, and more.
        "three five zero eight, two",
        "oh three oh five one nine eight oh, four one five, two two one, nine zero four, six",
    ];
    let born = "oh four one two nineteen eighty-one";
    for run in runs {
        let call = format!(
            "- caller: It's X Q T, {run}.\n- agent: And the birth date?\n- caller: {born}.\n"
        );
        repo.write("call.txt", &call);
        let _ = std::fs::remove_file(repo.root().join("map.json"));
        let args = ["--workflow", "workflow.yaml", "call.txt"];
        let expected = [
            ("SPELLED_OUT", "X Q T"),
            ("SPOKEN_IDENTIFIER", run),
            ("SPOKEN_DATE", born),
        ]
        .map(|(label, value)| (label.to_owned(), value.to_owned()));
        assert_eq!(repo.scan(&args), expected);

        repo.replace(&args);
        let rewritten = repo.read("call.txt");
        let lines: Vec<&str> = rewritten.lines().collect();
        let fake = lines[0].split_once(", ").unwrap().1.trim_end_matches('.');
        assert_eq!(said_digits(fake), said_digits(&repo.map()[run]));
        assert_eq!(said_digits(fake).len(), said_digits(run).len());
        assert_ne!(said_digits(fake), said_digits(run));
        assert_eq!(lines[1], "- agent: And the birth date?");
        assert_eq!(lines[2], format!("- caller: {}.", repo.map()[born]));
    }

    // A birth date said before a phone number, together too long for an identifier, stays one.
    let date = "oh three oh five one nine eight oh";
    let phone = "four one five, five five five, oh one two three";
    repo.write("call.txt", &format!("{date}, {phone}\n"));
    assert_eq!(
        repo.scan(&["--workflow", "workflow.yaml", "call.txt"]),
        [("SPOKEN_DATE", date), ("SPOKEN_PHONE", phone)]
            .map(|(label, value)| (label.to_owned(), value.to_owned()))
    );
}

#[test]
fn a_year_and_a_month_parted_by_a_comma_are_never_one_number() {
    let repo = Repo::new();
    repo.write("workflow.yaml", &spoken_workflow().to_string());
    // Read as `seventy-seven`, the line would hold the eleven digits of a phone number.
    repo.write(
        "call.txt",
        "Caller: born one oh oh eight nineteen seventy, seven five seventy-one I mean.\n",
    );
    let date = |said: &str| ("SPOKEN_DATE".to_owned(), said.to_owned());
    assert_eq!(
        repo.scan(&["--workflow", "workflow.yaml", "call.txt"]),
        [
            date("one oh oh eight nineteen seventy"),
            date("seven five seventy-one"),
        ]
    );
}

#[test]
fn spoken_values_on_adjacent_lines_are_found_and_replaced_each_on_its_own() {
    let repo = Repo::new();
    repo.write("workflow.yaml", &spoken_workflow().to_string());
    let letters = "X Q T";
    let email = "r o s a l i n d, dot pemberwick, at hotmail dot com";
    let text = format!("- It's {letters}.\n- {email}.\n- nine zero four,\n- seven one six.\n");
    repo.write("call.txt", &text);
    // YAML lines are the document's structure, and JSON writes a line break as an escape.
    repo.write("call.yaml", &text);
    repo.write("call.json", &json!({"turns": text}).to_string());
    let expected = [("SPELLED_OUT", letters), ("SPOKEN_EMAIL", email)]
        .map(|(label, value)| (label.to_owned(), value.to_owned()));
    for file in ["call.txt", "call.yaml", "call.json"] {
        assert_eq!(
            repo.scan(&["--workflow", "workflow.yaml", file]),
            expected,
            "{file}"
        );
    }
    repo.replace(&[
        "--workflow",
        "workflow.yaml",
        "call.txt",
        "call.yaml",
        "call.json",
    ]);
    let rewritten = repo.read("call.txt");
    let lines: Vec<&str> = rewritten.lines().collect();
    let fake_letters = lines[0]
        .strip_prefix("- It's ")
        .unwrap()
        .trim_end_matches('.');
    let fake_email = lines[1].strip_prefix("- ").unwrap().trim_end_matches('.');
    assert!(spelled(fake_letters) && fake_letters != letters);
    let map = repo.map();
    assert_eq!(said_email(fake_email), said_email(&map[email]));
    assert_ne!(said_email(fake_email), said_email(email));
    assert_eq!(lines[2..], ["- nine zero four,", "- seven one six."]);
    assert_eq!(repo.read("call.yaml"), rewritten);
    let document: Value = serde_json::from_str(&repo.read("call.json")).unwrap();
    assert_eq!(document["turns"], rewritten);
}

#[test]
fn a_spelled_run_is_one_value_and_a_lone_letter_elsewhere_stays() {
    let repo = Repo::new();
    repo.write("workflow.yaml", &spoken_workflow().to_string());
    for run in ["X Q T", "b-r-e-k", "W, O, L, V"] {
        let _ = std::fs::remove_file(repo.root().join("map.json"));
        let call = |said: &str| {
            format!("- caller: It's {said}.\n- caller: T shirts and vitamin B are fine, X.\n")
        };
        repo.write("call.txt", &call(run));
        let args = ["--workflow", "workflow.yaml", "call.txt"];
        assert_eq!(
            repo.scan(&args),
            [("SPELLED_OUT".to_owned(), run.to_owned())]
        );
        repo.replace(&args);
        let map = repo.map();
        assert!(
            map.keys().all(|real| real.chars().count() > 1),
            "no letter is a value: {map:?}"
        );
        let rewritten = repo.read("call.txt");
        let fake = rewritten
            .lines()
            .next()
            .unwrap()
            .strip_prefix("- caller: It's ")
            .unwrap()
            .trim_end_matches('.');
        assert_eq!(rewritten, call(fake), "only the run changes");
        // One letter at a time, in the run's own case and spacing.
        let gap = &run[1..run.len() - 1]
            .split(char::is_alphabetic)
            .next()
            .unwrap();
        let mut spelling = map[run].to_lowercase();
        if run.starts_with(char::is_uppercase) {
            spelling = spelling.to_uppercase();
        }
        let letters: Vec<String> = spelling.chars().map(String::from).collect();
        assert_eq!(fake, letters.join(gap));
        assert_ne!(fake, run);
        // Later files spell the same fake.
        repo.write("call.txt", &call(run));
        repo.replace(&args);
        assert_eq!(repo.read("call.txt"), rewritten);
    }
}
// llmlint: ignore-end[binary_e2e_is_its_own_crate]
