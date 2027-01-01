//! `oneanonymizer replace` and `fakes`, driven as a user runs them over synthetic records.
// llmlint: ignore-block[binary_e2e_is_its_own_crate] The acceptance criteria require SDK replace and fakes and the built command in one fixture suite, and their logic lives in the SDK, so an SDK-only change must reach these journeys.
use oneanonymizer as sdk;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

/// How long the core waits on each script or plugin reply. A Python start on a busy Windows
/// runner can take more than a second, so a reply that is merely slow must not read as a hang.
const PLUGIN_WAIT_SECS: u64 = 10;
/// The wait a case that exercises a hung script sets, so its hang costs about two seconds.
const HUNG_PLUGIN_WAIT_SECS: u64 = 2;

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
fn python() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}
fn house_rule() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/script/house_rule.py")
        .to_string_lossy()
        .into_owned()
}

/// The names fakes are drawn from.
const GIVEN_NAMES: &str = include_str!("../../../crates/oneanonymizer/names/given.txt");
const FAMILY_NAMES: &str = include_str!("../../../crates/oneanonymizer/names/family.txt");

/// A directory to replace in, with no user, project or host settings within reach.
struct Repo {
    temp: TempDir,
    wait: std::cell::Cell<u64>,
    /// The pool names, separated by commas, each fake name or email draws the first free one of.
    draw: std::cell::Cell<Option<&'static str>>,
}
impl Repo {
    fn new() -> Self {
        Self {
            temp: tempfile::tempdir().unwrap(),
            wait: PLUGIN_WAIT_SECS.into(),
            draw: None.into(),
        }
    }
    fn root(&self) -> &Path {
        self.temp.path()
    }
    fn write(&self, path: &str, text: &str) {
        let path = self.root().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root().join(path)).unwrap()
    }
    fn bytes(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.root().join(path)).unwrap()
    }
    fn workflow(&self, path: &str, workflow: Value) {
        self.write(path, &workflow.to_string());
    }
    fn flags(&self) -> Vec<String> {
        vec![
            "--plugins-paths".into(),
            self.root().join(".plugins").to_string_lossy().into_owned(),
            "--plugins-data-dir".into(),
            self.root().join(".data").to_string_lossy().into_owned(),
            "--plugins-timeout-secs".into(),
            self.wait.get().to_string(),
            "--privateterms-fallback-dir".into(),
            self.root().join(".fallback").to_string_lossy().into_owned(),
        ]
    }
    fn cli(&self, args: &[&str]) -> Output {
        self.cli_in(".", args)
    }
    /// The CLI run from `directory`, relative to the repository root.
    fn cli_in(&self, directory: &str, args: &[&str]) -> Output {
        self.run(directory, args, None)
    }
    /// The CLI run from the repository root, `text` its standard input.
    fn cli_with_stdin(&self, args: &[&str], text: &str) -> Output {
        self.run(".", args, Some(text))
    }
    fn run(&self, directory: &str, args: &[&str], stdin: Option<&str>) -> Output {
        self.run_through(Command::new(binary()), directory, args, stdin)
    }
    /// `command` starts the CLI, whose arguments are still to be given.
    fn run_through(
        &self,
        mut command: Command,
        directory: &str,
        args: &[&str],
        stdin: Option<&str>,
    ) -> Output {
        std::fs::create_dir_all(self.root().join(".plugins")).unwrap();
        command
            .current_dir(self.root().join(directory))
            .args(self.flags())
            .args(args)
            .env("XDG_CONFIG_HOME", self.root().join(".config"));
        for key in sdk::SETTING_KEYS {
            command.env_remove(format!(
                "ONEANONYMIZER_{}",
                key.replace('.', "_").to_uppercase()
            ));
        }
        // llmlint: ignore[tests_mirror_real_usage] Fakes are drawn at random and no public setting may steer them, so only this debug-build hook makes a collision certain rather than likely; the command under test is otherwise the real one.
        if let Some(name) = self.draw.get() {
            command.env("ONEANONYMIZER_TEST_DRAW", name);
        }
        let Some(text) = stdin else {
            return command.output().unwrap();
        };
        let mut child = command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), text.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }
    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(self.root())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    fn settings(&self) -> sdk::Settings {
        std::fs::create_dir_all(self.root().join(".plugins")).unwrap();
        let flags = BTreeMap::from([
            (
                "plugins.paths".into(),
                json!([self.root().join(".plugins")]),
            ),
            ("plugins.data_dir".into(), json!(self.root().join(".data"))),
            ("plugins.timeout_secs".into(), json!(self.wait.get())),
            (
                "privateterms.fallback_dir".into(),
                json!(self.root().join(".fallback")),
            ),
        ]);
        sdk::config_show(self.root(), &flags).unwrap()
    }
    fn map(&self) -> BTreeMap<String, String> {
        serde_json::from_str(&self.read("map.json")).unwrap()
    }
    fn snapshot(&self, paths: &[&str]) -> Vec<Vec<u8>> {
        paths.iter().map(|p| self.bytes(p)).collect()
    }
}
fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}
#[track_caller]
fn assert_exit(output: &Output, code: i32) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout={} stderr={}",
        stdout(output),
        String::from_utf8_lossy(&output.stderr)
    );
}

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
fn words(n: u32) -> String {
    match n {
        0..20 => UNITS[n as usize].into(),
        _ if n.is_multiple_of(10) => TENS[n as usize / 10].into(),
        _ => format!("{}-{}", TENS[n as usize / 10], UNITS[n as usize % 10]),
    }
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
        format!("{}-{}", TENS[day as usize / 10], irregular(day % 10))
    }
}
/// A twentieth-century year as said aloud.
fn year_words(year: u32) -> String {
    assert_eq!(
        year / 100,
        19,
        "the journey's fakes stay near their originals"
    );
    match year % 100 {
        0 => "nineteen hundred".into(),
        low @ 1..10 => format!("nineteen oh {}", UNITS[low as usize]),
        low => format!("nineteen {}", words(low)),
    }
}
/// A date that exists, from its ISO form.
fn real_date(iso: &str) -> (u32, u32, u32) {
    let parts: Vec<u32> = iso.split('-').map(|p| p.parse().unwrap()).collect();
    let (y, m, d) = (parts[0], parts[1], parts[2]);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = [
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
    ];
    assert!(
        (1..=12).contains(&m) && (1..=days[m as usize - 1]).contains(&d),
        "{iso} is no date"
    );
    (y, m, d)
}
fn digits_of(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}
fn spoken_digits(text: &str) -> String {
    text.split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(|w| {
            let w = w.to_lowercase();
            if w == "oh" {
                '0'
            } else {
                char::from(b'0' + UNITS.iter().position(|u| *u == w).unwrap() as u8)
            }
        })
        .collect()
}

/// `new`, read against `old` whose `planted` texts it replaced: what each became, in order,
/// failing unless every byte around them is as it was.
fn replaced_in(old: &str, new: &str, planted: &[&str]) -> Vec<(String, String)> {
    let mut sorted: Vec<&str> = planted.to_vec();
    sorted.sort_by_key(|p| std::cmp::Reverse(p.len()));
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for p in sorted {
        for (start, _) in old.match_indices(p) {
            let end = start + p.len();
            if !spans.iter().any(|(s, e)| *s < end && start < *e) {
                spans.push((start, end));
            }
        }
    }
    spans.sort();
    let mut pattern = String::from("(?s)^");
    let mut last = 0;
    for (start, end) in &spans {
        pattern.push_str(&regex::escape(&old[last..*start]));
        pattern.push_str("(.*?)");
        last = *end;
    }
    pattern.push_str(&regex::escape(&old[last..]));
    pattern.push('$');
    let captures = regex::Regex::new(&pattern)
        .unwrap()
        .captures(new)
        .unwrap_or_else(|| panic!("bytes outside the replaced values changed:\n{old}\n---\n{new}"));
    spans
        .iter()
        .enumerate()
        .map(|(i, (s, e))| (old[*s..*e].to_owned(), captures[i + 1].to_owned()))
        .collect()
}

fn journey_workflow() -> Value {
    json!({
        "schema_version": 1,
        "steps": {
            "record": {"uses": "fields", "with": {"fields": [
                {"path": "**.patient.name", "label": "PATIENT"},
                {"path": "**.birth_date", "label": "BIRTH_DATE"},
                {"path": "**.phone", "label": "PHONE"},
                {"path": "**.email", "label": "EMAIL"},
                {"path": "**.record_id", "label": "RECORD_ID"},
                {"path": "**.note", "label": "NOTE"},
                {"path": "**.clinic", "label": "CLINIC"},
                {"path": "**.insurer", "label": "INSURER"}
            ]}},
            "ids": {"uses": "patterns", "with": {"regexes": [
                {"regex": r"member (?<value>\d{9})", "label": "MEMBER_ID"},
                {"regex": r"MRN-\d{6}", "label": "MRN"},
                {"regex": r"\[\[(?<value>[^\]]+)\]\]", "label": "NOTE"}
            ]}}
        },
        "replace": {
            "PATIENT": {"with": "name"},
            "BIRTH_DATE": {"with": "date"},
            "PHONE": {"with": "phone"},
            "EMAIL": {"with": "email"},
            "RECORD_ID": {"with": "pattern", "match": "^rec_(?<value>.+)$", "generate": "[a-z0-9]{12}"},
            "MEMBER_ID": {"with": "pattern", "generate": "[0-9]{9}"},
            "MRN": {"with": "pattern", "generate": r"MRN-\d{6}"},
            "INSURER": {"with": "token", "token": "[INSURER]"},
            "NOTE": {"with": "remove"},
            "CLINIC": {"with": "keep"}
        }
    })
}

const BATCH: [(&str, &str); 8] = [
    (
        "batch/a.json",
        "{\r\n\t\"zeta\": \"\\u00e9t\\u00e9\",\r\n\t\"patient\" :  {\"name\": \"Rowan Thistlecombe\"},\r\n\t\"phone\":\"(415) 732-0198\", \"birth_date\": \"1984-07-09\",\r\n\t\t\"email\": \"rowan.t@mailbox.test\",\r\n\t\"record_id\": \"rec_7f3k2a\", \"memo\": \"member 804512337 seen; MRN-482913\",\r\n\t\"note\": \"prefers mornings\",\r\n\t\"clinic\": \"Harbor Lane Clinic\", \"insurer\": \"Bluefin Mutual\", \"visits\": [1, 2.5, true, null]\r\n}\r\n",
    ),
    (
        "batch/b.yaml",
        "# intake for Imogen Valewright, kept as written\npatients:\n  -   patient:\n        name: 'Imogen Valewright'\n      birth_date: \"03/22/1991\"     # slashes\n      phone: 646.208.3315\n      email: imogen.v@post.test\n      record_id: rec_q81mz0\n      memo: member 557201946 and MRN-118734\n      note: plain note text\n      insurer: Bluefin Mutual\n      clinic: Harbor Lane Clinic\n",
    ),
    (
        "batch/c.yaml",
        "patient:\n  name:\n    given: Rowan\n    family: Thistlecombe\n  birth_date: 1984-07-09\n",
    ),
    (
        "batch/notes.md",
        "# Visit notes\n\nRowan Thistlecombe (born July 9, 1984, or 07/09/1984) called from 415.732.0198.\nSpoken on the line: the ninth of July, nineteen eighty-four; number four one five, seven three two, zero one nine eight.\nThistlecombe, Rowan confirmed; reply to rowan.t@mailbox.test. Rowan said member 804512337 and MRN-482913.\nImogen Valewright, born March 22, 1991, that is March twenty-second, nineteen ninety-one, member 557201946.\nSealed: [[family history withheld]].\n",
    ),
    (
        "batch/visits.csv",
        "member,record,date,phone\r\nmember 804512337,rec_7f3k2a,07/09/1984,(415) 732-0198\r\nmember 557201946,rec_q81mz0,1991-03-22,six four six two zero eight three three one five\r\n",
    ),
    (
        "batch/intake.py",
        "# member 557201946 is a fixture account\nPATIENT = \"Imogen Valewright\"  # spelled out\nDOB = \"1991-03-22\"\n",
    ),
    ("batch/clean.txt", "Nothing identifying here.\n"),
    ("batch/empty.json", "{\"visits\": []}\n"),
];
const PLANTED: [&str; 34] = [
    "Rowan Thistlecombe",
    "Thistlecombe, Rowan",
    "Rowan",
    "Thistlecombe",
    "Imogen Valewright",
    "1984-07-09",
    "07/09/1984",
    "July 9, 1984",
    "the ninth of July, nineteen eighty-four",
    "03/22/1991",
    "March 22, 1991",
    "March twenty-second, nineteen ninety-one",
    "1991-03-22",
    "(415) 732-0198",
    "415.732.0198",
    "four one five, seven three two, zero one nine eight",
    "646.208.3315",
    "six four six two zero eight three three one five",
    "rowan.t@mailbox.test",
    "imogen.v@post.test",
    "rec_7f3k2a",
    "rec_q81mz0",
    "804512337",
    "557201946",
    "MRN-482913",
    "MRN-118734",
    "Bluefin Mutual",
    "prefers mornings",
    "plain note text",
    "family history withheld",
    "Imogen",
    "Valewright",
    "7f3k2a",
    "q81mz0",
];

#[test]
fn a_batch_is_replaced_by_its_rules_in_every_form_with_one_fake_per_value_across_runs() {
    let repo = Repo::new();
    repo.workflow("journey.yaml", journey_workflow());
    for (path, text) in BATCH {
        repo.write(path, text);
    }
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "journey.yaml",
        "--replacement-map",
        "map.json",
        "batch",
    ]);
    assert_exit(&out, 0);
    let printed = format!("{}{}", stdout(&out), String::from_utf8_lossy(&out.stderr));
    let map = repo.map();
    let mut captured: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (path, original) in BATCH {
        let now = repo.read(path);
        for planted in PLANTED {
            assert!(!now.contains(planted), "{planted} left in {path}:\n{now}");
            assert!(!printed.contains(planted), "{planted} printed");
        }
        for (real, fake) in replaced_in(original, &now, &PLANTED) {
            captured.entry(real).or_default().insert(fake);
        }
        if path.ends_with(".json") {
            serde_json::from_str::<Value>(&now).unwrap();
        } else if path.ends_with(".yaml") {
            serde_saphyr::from_str::<Value>(&now).unwrap();
        }
    }
    for path in ["batch/clean.txt", "batch/empty.json"] {
        assert_eq!(
            repo.read(path),
            BATCH.iter().find(|(p, _)| *p == path).unwrap().1
        );
    }
    let only = |real: &str| -> String {
        let fakes = &captured[real];
        assert_eq!(fakes.len(), 1, "{real} got {fakes:?}");
        fakes.iter().next().unwrap().clone()
    };

    // name: the full name, its reversed form and each part alone share one fake person.
    let person = only("Rowan Thistlecombe");
    let (first, last) = person.split_once(' ').unwrap();
    assert_ne!(first, "Rowan");
    assert_ne!(last, "Thistlecombe");
    assert_eq!(only("Rowan"), first);
    assert_eq!(only("Thistlecombe"), last);
    assert_eq!(only("Thistlecombe, Rowan"), format!("{last}, {first}"));
    assert_eq!(map["Rowan Thistlecombe"], person);
    let other = only("Imogen Valewright");
    assert_ne!(other, person);
    assert_eq!(map["Imogen"], other.split_once(' ').unwrap().0);

    // date: each written form keeps its form and names the same real date.
    let iso = only("1984-07-09");
    let (y, m, d) = real_date(&iso);
    assert_ne!(iso, "1984-07-09");
    assert_eq!(only("07/09/1984"), format!("{m:02}/{d:02}/{y}"));
    assert_eq!(
        only("July 9, 1984"),
        format!("{} {d}, {y}", MONTHS[m as usize - 1])
    );
    assert_eq!(
        only("the ninth of July, nineteen eighty-four"),
        format!(
            "the {} of {}, {}",
            ordinal(d),
            MONTHS[m as usize - 1],
            year_words(y)
        )
    );
    let slashes = only("03/22/1991");
    let (m2, d2, y2) = {
        let p: Vec<u32> = slashes.split('/').map(|p| p.parse().unwrap()).collect();
        (p[0], p[1], p[2])
    };
    real_date(&format!("{y2}-{m2:02}-{d2:02}"));
    assert_eq!(only("1991-03-22"), format!("{y2}-{m2:02}-{d2:02}"));
    assert_eq!(
        only("March 22, 1991"),
        format!("{} {d2}, {y2}", MONTHS[m2 as usize - 1])
    );
    assert_eq!(
        only("March twenty-second, nineteen ninety-one"),
        format!(
            "{} {}, {}",
            MONTHS[m2 as usize - 1],
            ordinal(d2),
            year_words(y2)
        )
    );

    // phone: the punctuation or the spoken digits stay, the number is a fictional 555-01xx.
    let phone = only("(415) 732-0198");
    assert!(
        regex::Regex::new(r"^\(\d{3}\) 555-01\d\d$")
            .unwrap()
            .is_match(&phone),
        "{phone}"
    );
    let dotted = only("415.732.0198");
    assert_eq!(digits_of(&dotted), digits_of(&phone));
    assert!(
        regex::Regex::new(r"^\d{3}\.555\.01\d\d$")
            .unwrap()
            .is_match(&dotted)
    );
    let said = only("four one five, seven three two, zero one nine eight");
    assert_eq!(spoken_digits(&said), digits_of(&phone));
    assert_eq!(said.matches(", ").count(), 2, "{said}");
    let second = only("646.208.3315");
    assert!(
        regex::Regex::new(r"^\d{3}\.555\.01\d\d$")
            .unwrap()
            .is_match(&second)
    );
    assert_eq!(
        spoken_digits(&only("six four six two zero eight three three one five")),
        digits_of(&second)
    );

    // email: an address at a reserved domain.
    let email = only("rowan.t@mailbox.test");
    assert!(email.ends_with("@example.com"), "{email}");
    assert!(only("imogen.v@post.test").ends_with("@example.com"));

    // pattern: with match the prefix stays and the rest is new; without it all is new.
    let record = only("rec_7f3k2a");
    let tail = record.strip_prefix("rec_").unwrap();
    assert!(
        regex::Regex::new("^[a-z0-9]{12}$").unwrap().is_match(tail),
        "{record}"
    );
    let member = only("804512337");
    assert!(regex::Regex::new("^[0-9]{9}$").unwrap().is_match(&member));
    assert_ne!(member, "804512337");
    assert_ne!(only("557201946"), member);
    let mrn = only("MRN-482913");
    assert!(regex::Regex::new("^MRN-[0-9]{6}$").unwrap().is_match(&mrn));
    assert_ne!(mrn, "MRN-482913");

    assert_eq!(
        captured["Bluefin Mutual"],
        BTreeSet::from(["[INSURER]".to_owned(), "\"[INSURER]\"".to_owned()])
    );
    assert!(
        repo.read("batch/b.yaml")
            .contains("insurer: \"[INSURER]\"\n")
    );
    assert!(repo.read("batch/a.json").contains("\"note\": \"\",\r\n"));
    assert!(repo.read("batch/b.yaml").contains("note: \"\"\n"));
    assert!(repo.read("batch/notes.md").contains("Sealed: [[]].\n"));
    assert_eq!(map["plain note text"], "[removed]");
    assert!(
        repo.read("batch/a.json")
            .contains("\"clinic\": \"Harbor Lane Clinic\"")
    );
    assert!(
        repo.read("batch/b.yaml")
            .contains("clinic: Harbor Lane Clinic\n")
    );
    assert!(!map.contains_key("Harbor Lane Clinic"));

    // A second run over new files gives every value seen before its fake, in other forms too.
    repo.write(
        "second/more.md",
        "Rowan came back; records say Jul 9, 1984, or July ninth, nineteen eighty-four.\nImogen phoned from six four six, two zero eight, three three one five; mail IMOGEN.V@POST.TEST.\nValewright: member 557201946, rec_q81mz0, MRN-118734, 3/22/1991.\n",
    );
    let before_second = repo.read("second/more.md");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "journey.yaml",
        "--replacement-map",
        "map.json",
        "second",
    ]);
    assert_exit(&out, 0);
    let second_planted = [
        "Rowan",
        "Jul 9, 1984",
        "July ninth, nineteen eighty-four",
        "Imogen",
        "six four six, two zero eight, three three one five",
        "IMOGEN.V@POST.TEST",
        "Valewright",
        "557201946",
        "rec_q81mz0",
        "MRN-118734",
        "3/22/1991",
    ];
    let again: BTreeMap<String, String> = replaced_in(
        &before_second,
        &repo.read("second/more.md"),
        &second_planted,
    )
    .into_iter()
    .collect();
    assert_eq!(again["Rowan"], first);
    assert_eq!(
        again["Jul 9, 1984"],
        format!("{} {d}, {y}", &MONTHS[m as usize - 1][..3])
    );
    assert_eq!(
        again["July ninth, nineteen eighty-four"],
        format!(
            "{} {}, {}",
            MONTHS[m as usize - 1],
            ordinal(d),
            year_words(y)
        )
    );
    assert_eq!(again["Imogen"], map["Imogen"]);
    assert_eq!(
        spoken_digits(&again["six four six, two zero eight, three three one five"]),
        digits_of(&second)
    );
    assert_eq!(
        again["IMOGEN.V@POST.TEST"].to_lowercase(),
        only("imogen.v@post.test")
    );
    assert_eq!(again["Valewright"], map["Valewright"]);
    assert_eq!(again["557201946"], only("557201946"));
    assert_eq!(again["rec_q81mz0"], only("rec_q81mz0"));
    assert_eq!(again["MRN-118734"], only("MRN-118734"));
    assert_eq!(again["3/22/1991"], format!("{m2}/{d2}/{y2}"));

    // Finished files change no more, and today's readers accept the map as it is.
    let finished: Vec<&str> = BATCH
        .iter()
        .map(|(p, _)| *p)
        .chain(["second/more.md"])
        .collect();
    let snapshot = repo.snapshot(&finished);
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "journey.yaml",
        "--replacement-map",
        "map.json",
        "batch",
        "second",
    ]);
    assert_exit(&out, 0);
    assert!(
        stdout(&out).starts_with("0 replacement(s)"),
        "{}",
        stdout(&out)
    );
    assert_eq!(repo.snapshot(&finished), snapshot);
    assert_exit(
        &repo.cli(&["scan", "--replacement-map", "map.json", "batch", "second"]),
        0,
    );
    assert_exit(
        &repo.cli(&["ignores", "sync", "--replacement-map", "map.json"]),
        0,
    );
    let ignores = repo.read(".oneanonymizer-ignore.yaml");
    assert!(ignores.contains(&person) && !ignores.contains("[removed]"));
}

#[test]
fn values_no_rule_can_replace_are_reported_and_the_rest_replaced() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {
                "record": {"uses": "fields", "with": {"fields": [
                    {"path": "patient", "label": "PATIENT"},
                    {"path": "code", "label": "UNRULED"},
                    {"path": "birth_date", "label": "BIRTH_DATE"},
                    {"path": "record_id", "label": "RECORD_ID"},
                    {"path": "alias", "label": "PATIENT"},
                    {"path": "phone", "label": "PHONE"},
                    {"path": "token", "label": "IMPOSSIBLE"}
                ]}},
                "named": {"uses": "patterns", "with": {"values": [{"value": "Harbor Lane Clinic", "label": "CLINIC"}]}}
            },
            "replace": {
                "PATIENT": {"with": "name"},
                "BIRTH_DATE": {"with": "date"},
                "RECORD_ID": {"with": "pattern", "match": "^rec_(?<value>.+)$", "generate": "[a-z]{8}"},
                "PHONE": {"with": "phone"},
                // Too many texts to list, and no draw can match: a word boundary between letters.
                "IMPOSSIBLE": {"with": "pattern", "generate": r"[a-z]{4}\b[a-z]"},
                "CLINIC": {"with": "keep"}
            }
        }),
    );
    repo.write(
        "rec.json",
        r#"{"patient": "Wilder Ashgrove", "code": "ZX-99", "birth_date": "unknown", "record_id": "abc999", "site": "Harbor Lane Clinic", "alias": "room 12", "phone": "12", "token": "T-1"}"#,
    );
    let out = repo.cli(&["replace", "--workflow", "workflow.yaml", "rec.json"]);
    assert_exit(&out, 1);
    let report = stdout(&out);
    for line in [
        "UNRULED fields \"ZX-99\" (no replace rule for label UNRULED)",
        "CLINIC patterns \"Harbor Lane Clinic\" (CLINIC is kept, and keep never leaves a known real value)",
        "BIRTH_DATE fields \"unknown\" (under date, but no date)",
        "RECORD_ID fields \"abc999\" (does not fit its rule's match)",
        "PATIENT fields \"room 12\" (under name, but no person's name)",
        "PHONE fields \"12\" (under phone, but no phone number)",
        "IMPOSSIBLE fields \"T-1\" (its rule's generate gave no unused text)",
    ] {
        assert!(report.contains(line), "{line} missing from {report}");
    }
    assert!(!report.contains("Wilder") && !repo.read("rec.json").contains("Wilder Ashgrove"));
    assert!(repo.read("rec.json").contains("\"code\": \"ZX-99\""));

    // A generate with fewer texts than values gives none twice and reports the rest.
    repo.workflow(
        "few.yaml",
        json!({
            "schema_version": 1,
            "steps": {"codes": {"uses": "patterns", "with": {"regexes": [{"regex": r"code-(?<value>\d)", "label": "CODE"}]}}},
            "replace": {"CODE": {"with": "pattern", "generate": "[ab]"}}
        }),
    );
    repo.write("codes.txt", "code-1 code-2 code-3 code-4\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "few.yaml",
        "codes.txt",
        "--format",
        "json",
    ]);
    assert_exit(&out, 1);
    let left: Vec<Value> = stdout(&out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .filter(|row: &Value| row.get("label").is_some())
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(
        left.iter()
            .all(|row| row["reason"] == "its rule's generate gave no unused text")
    );
    let text = repo.read("codes.txt");
    assert_eq!(
        (
            text.matches("code-a").count(),
            text.matches("code-b").count()
        ),
        (1, 1),
        "{text}"
    );
}

#[test]
fn a_workflow_whose_rules_cannot_load_changes_nothing() {
    let repo = Repo::new();
    repo.write("notes.txt", "id rec_42 here\n");
    for (rule, error) in [
        (
            json!({"with": "pattern", "generate": ".*"}),
            "no length limit",
        ),
        (
            json!({"with": "pattern", "generate": "["}),
            "invalid generate regex",
        ),
        (
            json!({"with": "pattern", "generate": "[a&&b]"}),
            "matches no text",
        ),
        (
            json!({"with": "pattern", "match": "^rec_.+$", "generate": "[a-z]{4}"}),
            "group named value",
        ),
        (
            json!({"with": "pattern", "match": "(", "generate": "[a-z]{4}"}),
            "invalid match regex",
        ),
        (json!({"with": "token", "token": " "}), "empty token"),
        (
            json!({"with": "token", "token": "[removed]"}),
            "what a map records for a deletion",
        ),
        (
            json!({"with": "name", "generate": "[a-z]{4}"}),
            "unknown field",
        ),
    ] {
        repo.workflow(
            "workflow.yaml",
            json!({
                "schema_version": 1,
                "steps": {"ids": {"uses": "patterns", "with": {"regexes": [{"regex": r"rec_\d+", "label": "ID"}]}}},
                "replace": {"ID": rule}
            }),
        );
        let out = repo.cli(&[
            "replace",
            "--workflow",
            "workflow.yaml",
            "--replacement-map",
            "map.json",
            "notes.txt",
        ]);
        assert_exit(&out, 2);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(error),
            "{rule}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(repo.read("notes.txt"), "id rec_42 here\n");
        assert!(!repo.root().join("map.json").exists());
        assert_exit(&repo.cli(&["workflow", "validate", "workflow.yaml"]), 2);
    }
}

#[test]
fn the_scan_after_replacing_reads_the_rewritten_text() {
    let repo = Repo::new();
    repo.workflow(
        "exposed.yaml",
        json!({
            "schema_version": 1,
            "steps": {
                "codes": {"uses": "patterns", "with": {"regexes": [{"regex": "SECRET-[A-Z]+", "label": "CODE"}]}},
                "words": {"uses": "patterns", "needs": ["codes"], "with": {"regexes": [{"regex": "BETA", "label": "WORD"}]}}
            },
            "replace": {"CODE": {"with": "pattern", "match": "^(?<value>SECRET)-[A-Z]+$", "generate": "[a-z]{6}"}}
        }),
    );
    repo.write("note.txt", "id SECRET-BETA\n");
    let out = repo.cli(&["replace", "--workflow", "exposed.yaml", "note.txt"]);
    assert_exit(&out, 1);
    assert!(
        stdout(&out).contains(":1:11 WORD patterns \"BETA\" (found after replacing)"),
        "{}",
        stdout(&out)
    );
    assert!(
        regex::Regex::new(r"^id [a-z]{6}-BETA\n$")
            .unwrap()
            .is_match(&repo.read("note.txt"))
    );

    // A step that succeeds on the original and fails on the rewrite leaves everything as it was.
    repo.workflow(
        "failing.yaml",
        json!({
            "schema_version": 1,
            "steps": {
                "canary": {"uses": "patterns", "with": {"regexes": [{"regex": "CANARY", "label": "TOKEN"}]}},
                "house": {"uses": "script", "with": {"command": [python(), house_rule()], "settings": {"fail_without": "CANARY"}}}
            },
            "replace": {"TOKEN": {"with": "token", "token": "[T]"}}
        }),
    );
    repo.write("canary.txt", "a CANARY sings\n");
    repo.write("map.json", "{\"Old Real\": \"Faye Cresswell\"}\n");
    let before = repo.snapshot(&["canary.txt", "map.json"]);
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "failing.yaml",
        "--replacement-map",
        "map.json",
        "canary.txt",
    ]);
    assert_exit(&out, 2);
    assert_eq!(repo.snapshot(&["canary.txt", "map.json"]), before);
}

#[test]
fn a_script_step_replaces_by_its_own_replacement_or_the_label_rule_and_fails_cleanly() {
    let repo = Repo::new();
    let workflow = |settings: Value| {
        json!({
            "schema_version": 1,
            "steps": {
                "house": {"uses": "script", "with": {"command": [python(), house_rule()], "settings": settings}},
                "after": {"uses": "patterns", "needs": ["house"], "with": {"regexes": [{"regex": "Bramblecote|ZEBRA-7", "label": "SEEN"}]}},
                "beside": {"uses": "patterns", "with": {"regexes": [{"regex": r"member (?<value>\d{4})", "label": "MEMBER"}]}}
            },
            "replace": {"MARKER": {"with": "token", "token": "[marker]"}, "HOUSE": {"with": "remove"}, "MEMBER": {"with": "pattern", "generate": "[0-9]{4}"}}
        })
    };
    let markers = json!({"markers": [
        {"text": "Bramblecote", "label": "HOUSE", "replacement": "Elmsworth"},
        {"text": "ZEBRA-7", "label": "MARKER"}
    ]});
    repo.workflow("workflow.yaml", workflow(markers.clone()));
    repo.write("note.md", "Bramblecote lives near ZEBRA-7, member 1234.\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "note.md",
    ]);
    assert_exit(&out, 0);
    let text = repo.read("note.md");
    assert!(
        regex::Regex::new(r"^Elmsworth lives near \[marker\], member \d{4}\.\n$")
            .unwrap()
            .is_match(&text),
        "{text}"
    );
    assert!(!text.contains("1234"));
    assert_eq!(repo.map()["Bramblecote"], "Elmsworth");
    // A value the map already holds keeps its fake over a plugin's new replacement.
    repo.workflow(
        "workflow.yaml",
        workflow(json!({"markers": [
            {"text": "Bramblecote", "label": "HOUSE", "replacement": "Oakhurst"}
        ]})),
    );
    repo.write("again.md", "Bramblecote again\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "again.md",
    ]);
    assert_exit(&out, 0);
    assert_eq!(repo.read("again.md"), "Elmsworth again\n");
    assert_eq!(repo.map()["Bramblecote"], "Elmsworth");
    let deletion = json!({"markers": [
        {"text": "Bramblecote", "label": "HOUSE", "replacement": "[removed]"}
    ]});
    for settings in ["crash", "malformed", "timeout", "deletion"].map(|mode| {
        if mode == "deletion" {
            return deletion.clone();
        }
        let mut settings = markers.clone();
        settings["mode"] = json!(mode);
        settings
    }) {
        repo.workflow("workflow.yaml", workflow(settings.clone()));
        repo.wait.set(if settings["mode"] == "timeout" {
            HUNG_PLUGIN_WAIT_SECS
        } else {
            PLUGIN_WAIT_SECS
        });
        repo.write("other.md", "Bramblecote again\n");
        let before = repo.snapshot(&["other.md", "map.json"]);
        let out = repo.cli(&[
            "replace",
            "--workflow",
            "workflow.yaml",
            "--replacement-map",
            "map.json",
            "other.md",
        ]);
        assert_exit(&out, 2);
        assert_eq!(
            repo.snapshot(&["other.md", "map.json"]),
            before,
            "{settings}"
        );
    }
}

#[test]
fn finished_text_is_checked_against_the_map_alone_in_every_form() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"record": {"uses": "fields", "with": {"fields": [
                {"path": "**.name", "label": "PATIENT"},
                {"path": "**.born", "label": "BIRTH_DATE"},
                {"path": "**.phone", "label": "PHONE"},
                {"path": "**.remark", "label": "NOTE"}
            ]}}},
            "replace": {"PATIENT": {"with": "name"}, "BIRTH_DATE": {"with": "date"}, "PHONE": {"with": "phone"}, "NOTE": {"with": "remove"}}
        }),
    );
    repo.workflow(
        "forms.yaml",
        json!({"schema_version": 1, "steps": {"known": {"uses": "known-values", "with": {"forms": true}}}}),
    );
    repo.workflow(
        "plain.yaml",
        json!({"schema_version": 1, "steps": {"known": {"uses": "known-values"}}}),
    );
    repo.write(
        "done/record.yaml",
        "name: Wilder Ashgrove\nborn: 1979-11-30\nphone: (312) 448-9071\nremark: sealed remark text\n",
    );
    assert_exit(
        &repo.cli(&[
            "replace",
            "--workflow",
            "workflow.yaml",
            "--replacement-map",
            "map.json",
            "done",
        ]),
        0,
    );
    assert_eq!(repo.map()["sealed remark text"], "[removed]");
    let check = |workflow: &str| {
        repo.cli(&[
            "scan",
            "--workflow",
            workflow,
            "--replacement-map",
            "map.json",
            "done",
        ])
    };
    assert_exit(&check("forms.yaml"), 0);
    let mut ignores = String::from("schema_version: 1\nignores:\n");
    for (text, in_plain) in [
        ("Wilder Ashgrove", true),
        ("Wilder", true),
        ("November 30, 1979", true),
        ("three one two, four four eight, nine zero seven one", false),
        ("sealed remark text", true),
    ] {
        ignores.push_str(&format!(
            "  - {{value: {text:?}, reason: \"synthetic: reviewed\"}}\n"
        ));
        repo.write(".oneanonymizer-ignore.yaml", &ignores);
        repo.write("done/put-back.md", &format!("Line one.\nSaid: {text}.\n"));
        let out = check("forms.yaml");
        assert_exit(&out, 1);
        assert!(
            stdout(&out).contains(&format!(
                "put-back.md:2:7 KNOWN_VALUE known-values {text:?}"
            )),
            "{text}: {}",
            stdout(&out)
        );
        assert_exit(&check("plain.yaml"), if in_plain { 1 } else { 0 });
    }
    std::fs::remove_file(repo.root().join("done/put-back.md")).unwrap();
    assert_exit(&check("plain.yaml"), 0);
    assert_exit(
        &repo.cli(&["ignores", "sync", "--replacement-map", "map.json"]),
        0,
    );
}

#[test]
fn fakes_in_the_map_are_no_finding_and_real_values_win_over_them() {
    let repo = Repo::new();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/fixture");
    for entry in std::fs::read_dir(&fixture).unwrap() {
        let entry = entry.unwrap();
        repo.write(
            &format!(".plugins/fixture/{}", entry.file_name().to_string_lossy()),
            &std::fs::read_to_string(entry.path()).unwrap(),
        );
    }
    assert_exit(&repo.cli(&["plugins", "install", "fixture"]), 0);
    repo.write(
        "map.json",
        "{\"Wilder Ashgrove\": \"Faye Cresswell\", \"Wilder\": \"Faye\", \"Ashgrove\": \"Cresswell\", \"sealed remark\": \"[removed]\"}\n",
    );
    let steps = |marker: &str| {
        [
            json!({"detector": {"uses": "fixture", "with": {"markers": [marker]}}}),
            json!({"regex": {"uses": "patterns", "with": {"regexes": [{"regex": regex::escape(marker), "label": "MARKER"}]}}}),
            json!({"house": {"uses": "script", "with": {"command": [python(), house_rule()], "settings": {"markers": [{"text": marker, "label": "MARKER"}]}}}}),
        ]
    };
    repo.write("seen.txt", "Faye Cresswell, then Cresswell Quorra.\n");
    for (marker, code) in [
        ("Faye Cresswell", 0),
        ("Cresswell", 0),
        ("Cresswell Quorra", 1),
    ] {
        for steps in steps(marker) {
            repo.workflow(
                "workflow.yaml",
                json!({"schema_version": 1, "steps": steps}),
            );
            let out = repo.cli(&[
                "replace",
                "--workflow",
                "workflow.yaml",
                "--replacement-map",
                "map.json",
                "seen.txt",
            ]);
            assert_exit(&out, code);
            if code == 1 {
                assert!(stdout(&out).contains("MARKER"), "{steps}: {}", stdout(&out));
            }
        }
    }
    let out = repo.cli(&["fakes", "--replacement-map", "map.json"]);
    assert_exit(&out, 0);
    assert_eq!(stdout(&out), "Cresswell\nFaye\nFaye Cresswell\n");
    assert_eq!(
        sdk::fakes(repo.root(), Path::new("map.json")).unwrap(),
        ["Cresswell", "Faye", "Faye Cresswell"]
    );

    // An installed plugin's own replacement is written, with no rule for its label.
    repo.workflow(
        "plugin.yaml",
        json!({"schema_version": 1, "steps": {"detector": {"uses": "fixture", "with": {"markers": ["Quorra"], "replacement": "[q]"}}}}),
    );
    repo.write("plugin.txt", "Quorra again\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "plugin.yaml",
        "--replacement-map",
        "map.json",
        "plugin.txt",
    ]);
    assert_exit(&out, 0);
    assert_eq!(repo.read("plugin.txt"), "[q] again\n");
    assert_eq!(repo.map()["Quorra"], "[q]");

    // A real value equal to an earlier fake is replaced, and its earlier owner refaked.
    repo.workflow(
        "real.yaml",
        json!({
            "schema_version": 1,
            "steps": {"named": {"uses": "patterns", "with": {"values": [{"value": "Faye Cresswell", "label": "PATIENT"}]}}},
            "replace": {"PATIENT": {"with": "name"}}
        }),
    );
    repo.write("real.txt", "Faye Cresswell is a real person here.\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "real.yaml",
        "--replacement-map",
        "map.json",
        "real.txt",
    ]);
    assert_exit(&out, 0);
    let map = repo.map();
    let text = repo.read("real.txt");
    assert!(
        !text.contains("Faye") && !text.contains("Cresswell"),
        "{text}"
    );
    let normal = |s: &str| s.to_lowercase();
    let reals: BTreeSet<String> = map.keys().map(|k| normal(k)).collect();
    for (real, fake) in &map {
        assert!(
            !reals.contains(&normal(fake)),
            "{fake} is both real and fake"
        );
        assert!(!text.contains(real.as_str()), "{real} left");
    }
    assert!(map.contains_key("Faye Cresswell") && map["Wilder Ashgrove"] != "Faye Cresswell");
    assert_exit(
        &repo.cli(&["ignores", "sync", "--replacement-map", "map.json"]),
        0,
    );
}

#[test]
fn a_git_diff_replaces_only_added_lines_and_untracked_files_when_asked() {
    let repo = Repo::new();
    let git = |args: &[&str]| repo.git(args);
    git(&["init", "--quiet"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    repo.write(
        ".gitignore",
        ".data/\n.plugins/\n.fallback/\n.config/\nmap.json\n",
    );
    repo.write(
        "notes.txt",
        "Wilder Ashgrove was here before.\nmember\nlast line\n",
    );
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {
                "ids": {"uses": "patterns", "with": {"regexes": [{"regex": r"member\s+(?<value>\d{9})", "label": "MEMBER_ID"}]}},
                "named": {"uses": "patterns", "with": {"values": [{"value": "Wilder Ashgrove", "label": "PATIENT"}]}}
            },
            "replace": {"MEMBER_ID": {"with": "pattern", "generate": "[0-9]{9}"}, "PATIENT": {"with": "name"}}
        }),
    );
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "base"]);
    repo.write(
        "notes.txt",
        "Wilder Ashgrove was here before.\nmember\n804512337 is the new id\nWilder Ashgrove came back\nlast line\n",
    );
    repo.write("new.txt", "member 557201946 untracked\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--git-diff",
        "HEAD",
        "--replacement-map",
        "map.json",
    ]);
    assert_exit(&out, 0);
    let notes = repo.read("notes.txt");
    let lines: Vec<&str> = notes.lines().collect();
    assert_eq!(lines[0], "Wilder Ashgrove was here before.");
    assert_eq!(lines[1], "member");
    assert!(
        regex::Regex::new(r"^\d{9} is the new id$")
            .unwrap()
            .is_match(lines[2])
    );
    assert!(!lines[2].starts_with("804512337"));
    assert_eq!(
        lines[3],
        format!("{} came back", repo.map()["Wilder Ashgrove"])
    );
    assert_eq!(lines[4], "last line");
    assert_eq!(repo.read("new.txt"), "member 557201946 untracked\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--git-diff",
        "HEAD",
        "--include-untracked",
        "--replacement-map",
        "map.json",
    ]);
    assert_exit(&out, 0);
    assert!(
        regex::Regex::new(r"^member \d{9} untracked\n$")
            .unwrap()
            .is_match(&repo.read("new.txt"))
    );
    assert!(!repo.read("new.txt").contains("557201946"));
    assert_eq!(repo.read("notes.txt"), notes);
}

#[test]
fn the_sdk_replaces_reports_and_fails_as_the_command_does() {
    let workflow = json!({
        "schema_version": 1,
        "steps": {
            "record": {"uses": "fields", "with": {"fields": [{"path": "**.name", "label": "PATIENT"}, {"path": "**.note", "label": "NOTE"}, {"path": "**.code", "label": "UNRULED"}]}},
            "codes": {"uses": "patterns", "with": {"regexes": [{"regex": "SECRET-[A-Z]{4}", "label": "CODE"}]}},
            "words": {"uses": "patterns", "needs": ["codes"], "with": {"regexes": [{"regex": "BETA", "label": "WORD"}]}}
        },
        "replace": {
            "PATIENT": {"with": "name"},
            "NOTE": {"with": "remove"},
            "CODE": {"with": "token", "token": "[code]"}
        }
    });
    let map = "{\"Wilder Ashgrove\": \"Faye Cresswell\", \"Wilder\": \"Faye\", \"Ashgrove\": \"Cresswell\"}\n";
    let files = [
        (
            "docs/r.json",
            "{\"name\": \"Wilder Ashgrove\", \"note\": \"x y\", \"code\": \"Q-1\"}\n",
        ),
        (
            "docs/n.md",
            "Ashgrove, Wilder and SECRET-BETABETA here; WILDER.\n",
        ),
    ];
    let (cli, sdk_repo) = (Repo::new(), Repo::new());
    for repo in [&cli, &sdk_repo] {
        repo.workflow("workflow.yaml", workflow.clone());
        repo.write("map.json", map);
        for (path, text) in files {
            repo.write(path, text);
        }
    }
    let out = cli.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "docs",
        "--format",
        "json",
    ]);
    assert_exit(&out, 1);
    let options = sdk::ReplaceOptions {
        workflow: "workflow.yaml".into(),
        replacement_map: Some("map.json".into()),
        input: sdk::ReplaceInput::Paths(vec![sdk_repo.root().join("docs")]),
        known_values: Vec::new(),
    };
    let result = sdk::replace(sdk_repo.root(), &sdk_repo.settings(), &options).unwrap();
    assert_eq!(result.exit_code(), 1);
    let rows: Vec<Value> = stdout(&out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let (summary, printed) = rows.split_last().unwrap();
    assert_eq!(
        printed.to_vec(),
        result
            .findings
            .iter()
            .map(|r| serde_json::to_value(r).unwrap())
            .collect::<Vec<_>>()
    );
    assert_eq!(summary["summary"]["replaced"], result.replaced);
    assert_eq!(summary["summary"]["changed"], json!(result.changed));
    let labels: BTreeSet<&str> = result
        .findings
        .iter()
        .map(|r| r.finding.label.as_str())
        .collect();
    assert_eq!(labels, BTreeSet::from(["UNRULED", "WORD"]));
    for (path, _) in files {
        assert_eq!(cli.read(path), sdk_repo.read(path), "{path}");
    }
    assert_eq!(
        cli.read("docs/n.md"),
        "Cresswell, Faye and [code]BETA here; FAYE.\n"
    );
    assert_eq!(cli.read("map.json"), sdk_repo.read("map.json"));
    let printed_fakes = stdout(&cli.cli(&["fakes", "--replacement-map", "map.json"]));
    assert_eq!(
        printed_fakes.lines().collect::<Vec<_>>(),
        sdk::fakes(sdk_repo.root(), Path::new("map.json")).unwrap()
    );

    let mut broken = workflow.clone();
    broken["replace"]["CODE"] = json!({"with": "pattern", "generate": "[a-z]+"});
    for repo in [&cli, &sdk_repo] {
        repo.workflow("workflow.yaml", broken.clone());
    }
    let out = cli.cli(&["replace", "--workflow", "workflow.yaml", "docs"]);
    assert_exit(&out, 2);
    let error = sdk::replace(sdk_repo.root(), &sdk_repo.settings(), &options)
        .unwrap_err()
        .to_string();
    assert!(
        String::from_utf8_lossy(&out.stderr).starts_with(&error),
        "{error}"
    );
}

/// A workflow that finds nothing itself, so only the map's real values are replaced.
fn map_only() -> Value {
    json!({
        "schema_version": 1,
        "steps": {"none": {"uses": "patterns", "with": {"values": [{"value": "QQQ-ABSENT", "label": "X"}]}}}
    })
}

#[test]
fn every_form_of_a_mapped_value_is_rewritten_and_lookalikes_are_not() {
    let repo = Repo::new();
    repo.workflow("workflow.yaml", map_only());
    repo.write(
        "map.json",
        &json!({
            "1984-07-09": "1990-03-14",
            "2010-05-02": "2012-11-20",
            "732-0198": "555-0142",
            "(415) 732-0198": "(202) 555-0111",
            "rowan.t@mailbox.test": "ava7@example.com",
            "1971-04-03": "2101-01-01",
            "1983-06-01": "2005-03-14",
            "Kirkwood Close": "Elm Row"
        })
        .to_string(),
    );
    repo.write(
        "forms.md",
        "1984-07-09 | 07/09/1984 | 7/9/1984 | 07-09-1984 | 7-9-1984\n\
         July 9, 1984 | Jul 9, 1984 | 9 July 1984 | 9 Jul 1984\n\
         July 9th, 1984 | Jul 9th, 1984 | 9th July 1984\n\
         July ninth, nineteen eighty-four | the ninth of July, nineteen eighty-four\n\
         May second, two thousand ten | the second of May, two thousand ten\n\
         call 732 0198, 415.732.0198, +1 415 732 0198, +14157320198, 1-415-732-0198 or four one five, seven three two, zero one nine eight\n\
         mail ROWAN.T@MAILBOX.TEST\n\
         not 19840709123, 41573201989, xrowan.t@mailbox.test or rowan.t@mailbox.testing\n\
         born 1971-04-03, April third, nineteen seventy-one\n\
         June first, nineteen eighty-three\n\
         KIRKWOOD CLOSE, \u{212A}irkwood Close, Kirkwood Clo\u{17F}e\n",
    );
    // Alone in its file, a value written with letters a case-insensitive match folds to
    // ASCII, KELVIN SIGN and LONG S, is still found.
    repo.write("folded.md", "at \u{212A}irkwood Clo\u{17F}e\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "forms.md",
        "folded.md",
    ]);
    assert_exit(&out, 1);
    assert_eq!(repo.read("folded.md"), "at Elm Row\n");
    assert_eq!(
        repo.read("forms.md"),
        "1990-03-14 | 03/14/1990 | 3/14/1990 | 03-14-1990 | 3-14-1990\n\
         March 14, 1990 | Mar 14, 1990 | 14 March 1990 | 14 Mar 1990\n\
         March 14th, 1990 | Mar 14th, 1990 | 14th March 1990\n\
         March fourteenth, nineteen ninety | the fourteenth of March, nineteen ninety\n\
         November twentieth, two thousand twelve | the twentieth of November, two thousand twelve\n\
         call 555 0142, 202.555.0111, +1 202 555 0111, +12025550111, 1-202-555-0111 or two zero two, five five five, zero one one one\n\
         mail AVA7@EXAMPLE.COM\n\
         not 19840709123, 41573201989, xrowan.t@mailbox.test or rowan.t@mailbox.testing\n\
         born 2101-01-01, April third, nineteen seventy-one\n\
         March fourteenth, two thousand five\n\
         ELM ROW, Elm Row, Elm Row\n"
    );
    // A fake with no spoken year leaves the spoken date as written, reported rather than missed.
    let report = stdout(&out);
    assert!(
        report.contains(
            "KNOWN_VALUE known-values \"April third, nineteen seventy-one\" (its fake cannot be written in this form)"
        ),
        "{report}"
    );
    assert!(
        report.ends_with("1 finding(s) left in 2 source(s)\n"),
        "{report}"
    );
}

#[test]
fn generated_fakes_take_every_shape_their_regex_allows() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"ids": {"uses": "patterns", "with": {"regexes": [
                {"regex": r"ref (?<value>R-\d+)", "label": "REF"},
                {"regex": r"tag (?<value>T\d)", "label": "TAG"},
                {"regex": r"id(?<value>\d+)?", "label": "ID"},
                {"regex": r"seq(?<value>\d*)", "label": "SEQ"}
            ]}}},
            "replace": {
                "REF": {"with": "pattern", "generate": r"(?:ZQ|XK)-(?<n>[0-9]{3,30})\b"},
                "TAG": {"with": "pattern", "generate": "[éü]{2}"},
                "ID": {"with": "pattern", "generate": "[0-9]{3}"},
                "SEQ": {"with": "pattern", "generate": "[0-9]{3}"}
            }
        }),
    );
    repo.write("ids.txt", "ref R-1 ref R-22 tag T1 id id42 seq seq7\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "ids.txt",
    ]);
    // A fake a step finds inside a word, as `id` then digits, is still a fake.
    assert_exit(&out, 0);
    let text = repo.read("ids.txt");
    let shape = regex::Regex::new(
        r"^ref (?:ZQ|XK)-[0-9]{3,30} ref (?:ZQ|XK)-[0-9]{3,30} tag [éü]{2} id id[0-9]{3} seq seq[0-9]{3}\n$",
    )
    .unwrap();
    assert!(shape.is_match(&text), "{text}");
    let map = repo.map();
    // An absent or empty `value` group is no finding: only the digits were replaced.
    assert_eq!(
        map.keys().collect::<BTreeSet<_>>(),
        BTreeSet::from([
            &"R-1".to_owned(),
            &"R-22".to_owned(),
            &"T1".to_owned(),
            &"42".to_owned(),
            &"7".to_owned()
        ])
    );
    assert_ne!(map["R-1"], map["R-22"]);
}

#[test]
fn a_script_that_breaks_the_protocol_fails_the_run_and_changes_nothing() {
    let repo = Repo::new();
    repo.write("note.txt", "MARKER here\n");
    repo.write("map.json", "{\"Old Real\": \"Faye Cresswell\"}\n");
    let before = repo.snapshot(&["note.txt", "map.json"]);
    for (argument, markers, message) in [
        (Some("protocol-2"), json!([]), "no common protocol"),
        (Some("empty-label"), json!([]), "empty pattern label"),
        (
            None,
            json!([{"text": "MARKER", "label": "MARKER", "replacement": "  "}]),
            "empty plugin finding replacement",
        ),
        (
            None,
            json!([{"text": "MARKER", "label": "UNDECLARED"}]),
            "invalid plugin finding span, label or score",
        ),
    ] {
        let mut command = vec![json!(python()), json!(house_rule())];
        command.extend(argument.map(|a| json!(a)));
        repo.workflow(
            "workflow.yaml",
            json!({
                "schema_version": 1,
                "steps": {"house": {"uses": "script", "with": {"command": command, "settings": {"markers": markers}}}},
                "replace": {"MARKER": {"with": "token", "token": "[m]"}}
            }),
        );
        let out = repo.cli(&[
            "replace",
            "--workflow",
            "workflow.yaml",
            "--replacement-map",
            "map.json",
            "note.txt",
        ]);
        assert_exit(&out, 2);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(message), "{message}: {stderr}");
        assert_eq!(repo.snapshot(&["note.txt", "map.json"]), before);
    }
}

#[test]
fn structured_files_stay_valid_or_report_what_cannot_be_written() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {
                "named": {"uses": "patterns", "with": {
                    "values": [
                        {"value": "Wren Halloway", "label": "PATIENT"},
                        {"value": "Quill Lane", "label": "PLACE"},
                        {"value": "Fern Row", "label": "SPOT"},
                        {"value": "Ash Vale", "label": "VALE"}
                    ],
                    "regexes": [{"regex": "Pike\", \"b", "label": "CROSS"}]
                }},
                "record": {"uses": "fields", "with": {"fields": [
                    {"path": "**.code", "label": "CODE"},
                    {"path": "n", "label": "NUMBER"},
                    {"path": "flag", "label": "FLAG"},
                    {"path": "none", "label": "FLAG"}
                ]}},
                "house": {"uses": "script", "with": {"command": [python(), house_rule()], "settings": {
                    "markers": [{"text": "Mira", "label": "HOUSE", "replacement": "two\nlines"}]
                }}}
            },
            "replace": {
                "PATIENT": {"with": "name"},
                "PLACE": {"with": "token", "token": "say \"hi\" \\ there"},
                "CROSS": {"with": "token", "token": "[x]"},
                "CODE": {"with": "token", "token": "[code]"},
                "SPOT": {"with": "token", "token": "O'Neil's"},
                "VALE": {"with": "token", "token": "Vale, Ash [x]"},
                "NUMBER": {"with": "pattern", "generate": "[1-9][0-9]{5}"},
                "FLAG": {"with": "token", "token": "[flag]"}
            }
        }),
    );
    repo.write(
        "r.json",
        "{\"a\": \"Wren Halloway\", \"p\": \"Quill Lane\", \"c\": \"Pike\", \"b\": 1, \"deep\": [{\"code\": \"Z9\"}], \"n\": 123456, \"flag\": true, \"none\": null}\n",
    );
    let out = repo.cli(&["replace", "--workflow", "workflow.yaml", "--json", "r.json"]);
    assert_exit(&out, 1);
    let rewritten: Value = serde_json::from_str(&repo.read("r.json")).unwrap();
    assert_eq!(rewritten["p"], "say \"hi\" \\ there");
    assert_eq!(rewritten["c"], "Pike");
    assert_eq!(rewritten["deep"][0]["code"], "[code]");
    assert!(!rewritten["a"].as_str().unwrap().contains("Wren"));
    // A number stays a number when its fake is one; other primitives become strings.
    let number = rewritten["n"].as_u64().unwrap();
    assert!((100_000..1_000_000).contains(&number) && number != 123_456);
    assert_eq!(rewritten["flag"], "[flag]");
    assert_eq!(rewritten["none"], "[flag]");
    assert!(
        stdout(&out)
            .contains("CROSS patterns \"Pike\\\", \\\"b\" (it crosses the document's structure)"),
        "{}",
        stdout(&out)
    );

    repo.write(
        "y.yaml",
        "flow: {name: Wren Halloway, list: [Wren Halloway, 'Quill Lane']}\n\
         block: |\n  Wren Halloway lives here\n\
         folded: >\n  near Quill Lane\n\
         anchor: &who Wren Halloway\nagain: *who\nempty:\n\
         plain: Quill Lane\nquoted: 'Mira'\nspot: 'Fern Row'\nnote: |\n  Mira here\n\
         vale: {at: Ash Vale, in: [Ash Vale, x]}\nbare: Ash Vale\n",
    );
    let out = repo.cli(&["replace", "--workflow", "workflow.yaml", "y.yaml"]);
    assert_exit(&out, 1);
    let yaml = repo.read("y.yaml");
    let parsed: Value = serde_saphyr::from_str(&yaml).unwrap();
    let fake = parsed["flow"]["name"].as_str().unwrap().to_owned();
    assert!(!fake.contains("Wren"), "{yaml}");
    assert_eq!(parsed["flow"]["list"], json!([fake, "say \"hi\" \\ there"]));
    assert_eq!(parsed["block"], format!("{fake} lives here\n"));
    assert_eq!(parsed["folded"], "near say \"hi\" \\ there\n");
    assert_eq!(parsed["anchor"], fake);
    assert_eq!(parsed["again"], fake);
    assert_eq!(parsed["empty"], Value::Null);
    assert_eq!(parsed["plain"], "say \"hi\" \\ there");
    assert_eq!(parsed["quoted"], "Mira");
    assert_eq!(parsed["spot"], "O'Neil's");
    assert!(yaml.contains("spot: 'O''Neil''s'"), "{yaml}");
    assert_eq!(parsed["note"], "Mira here\n");
    // Inside `{}` or `[]` a comma or bracket ends a plain scalar, so the fake is quoted there.
    assert_eq!(
        parsed["vale"],
        json!({"at": "Vale, Ash [x]", "in": ["Vale, Ash [x]", "x"]})
    );
    assert_eq!(parsed["bare"], "Vale, Ash [x]");
    // A fake with a line break fits neither a single-quoted nor a block scalar.
    assert_eq!(
        stdout(&out)
            .matches("HOUSE script \"Mira\" (its fake cannot be written in this scalar)")
            .count(),
        2,
        "{}",
        stdout(&out)
    );

    // What cannot be read as its format, or from stdin, is refused before anything is written,
    // even where no step reads its structure and nothing in it would be replaced.
    repo.write("bad.json", "{\"a\": \"no value here\",}\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--json",
        "bad.json",
    ]);
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("bad.json; nothing was written"));
    assert_eq!(repo.read("bad.json"), "{\"a\": \"no value here\",}\n");
    repo.write("k.yaml", "? [complex, key]\n: Wren Halloway\n");
    let out = repo.cli(&["replace", "--workflow", "workflow.yaml", "k.yaml"]);
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("as keys are not supported"));
    assert_eq!(repo.read("k.yaml"), "? [complex, key]\n: Wren Halloway\n");
    let out = repo.cli(&["replace", "--workflow", "workflow.yaml", "--json", "-"]);
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot read JSON from stdin"));
}

#[test]
fn a_fake_that_turns_out_real_is_replaced_by_a_fresh_one_of_its_kind() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"named": {"uses": "patterns", "with": {"values": [
                {"value": "1990-03-14", "label": "DATE"},
                {"value": "(202) 555-0111", "label": "PHONE"},
                {"value": "ava7@example.com", "label": "EMAIL"},
                {"value": "QX-2", "label": "CODE"},
                {"value": "Q-7", "label": "CODE"}
            ]}}},
            "replace": {
                "DATE": {"with": "date"},
                "PHONE": {"with": "phone"},
                "EMAIL": {"with": "email"},
                "CODE": {"with": "pattern", "generate": "QX-[3-9]"}
            }
        }),
    );
    // Each earlier fake is one of the values this run finds as real.
    repo.write(
        "map.json",
        &json!({
            "1984-07-09": "1990-03-14",
            "(415) 732-0198": "(202) 555-0111",
            "rowan@mailbox.test": "ava7@example.com",
            "ZK-9": "QX-2",
            "~~~": "Q-7"
        })
        .to_string(),
    );
    repo.write(
        "new.md",
        "new reals: 1990-03-14 (202) 555-0111 ava7@example.com QX-2 Q-7\n",
    );
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "new.md",
    ]);
    assert_exit(&out, 0);
    let map = repo.map();
    let reals: BTreeSet<&String> = map.keys().collect();
    for (old, shape) in [
        ("1984-07-09", r"^\d{4}-\d{2}-\d{2}$"),
        ("(415) 732-0198", r"^\(\d{3}\) 555-01\d{2}$"),
        ("rowan@mailbox.test", r"^[a-z]+\d+@example\.com$"),
        ("ZK-9", r"^[A-Z]{2}-\d$"),
    ] {
        let fake = &map[old];
        assert!(
            regex::Regex::new(shape).unwrap().is_match(fake),
            "{old} -> {fake}"
        );
        assert!(
            !reals.contains(fake),
            "{old} kept the real value {fake} as its fake"
        );
    }
    assert_ne!(map["1984-07-09"], "1990-03-14");
    // A value with no letter or digit to vary has no stand-in left but removal.
    assert_eq!(map["~~~"], "[removed]");
    assert!(!repo.read("new.md").contains("1990-03-14"));
}

#[test]
fn collisions_and_repeats_are_reported_without_echoing_a_replaced_value() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {
                "named": {"uses": "patterns", "with": {"values": [
                    {"value": "Ash", "label": "A"},
                    {"value": "ACME", "label": "ORG"},
                    {"value": "Northwind", "label": "BRAND"},
                    {"value": "Southwind", "label": "BRAND"}
                ], "regexes": [{"regex": "Harbor Lane", "label": "PLACE"}]}},
                "house": {"uses": "script", "with": {"command": [python(), house_rule()], "settings": {"markers": [
                    {"text": "X1", "label": "HOUSE", "replacement": "Ashgrove"},
                    {"text": "X2", "label": "HOUSE", "replacement": "ACME"},
                    {"text": "X3", "label": "HOUSE", "replacement": "Faye Cresswell"}
                ]}}}
            },
            "replace": {
                "A": {"with": "token", "token": "[a]"},
                "BRAND": {"with": "token", "token": "[brand]"},
                "ORG": {"with": "token", "token": "Ash"},
                "PLACE": {"with": "keep"}
            }
        }),
    );
    repo.write(
        "note.md",
        "Ash met X1 at ACME by X2 on Harbor Lane. X3 sells Northwind and Southwind.\n",
    );
    repo.write("map.json", "{\"Old Real\": \"Faye Cresswell\"}\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "note.md",
    ]);
    assert_exit(&out, 1);
    let report = stdout(&out);
    for line in [
        // A step's replacement that is a real value or another value's fake, and a token
        // that is a real value, are refused.
        "HOUSE script \"X2\" (its step's replacement is a real value or another value's fake)",
        "HOUSE script \"X3\" (its step's replacement is a real value or another value's fake)",
        "ORG patterns \"ACME\" (its token is a real value)",
        // `Ash` found again inside a step's replacement is shown without its text.
        "A patterns \"[replaced]\" (found after replacing)",
    ] {
        assert!(report.contains(line), "{line} missing from {report}");
    }
    assert!(!report.contains("Harbor Lane"), "{report}");
    // One token may stand for any number of values.
    assert_eq!(
        repo.read("note.md"),
        "[a] met Ashgrove at ACME by X2 on Harbor Lane. X3 sells [brand] and [brand].\n"
    );
    assert_eq!(repo.map()["Northwind"], "[brand]");
    assert_eq!(repo.map()["Southwind"], "[brand]");

    // A plain scan honors keep as well: the label is left alone, a known real value never.
    let out = repo.cli(&["scan", "--workflow", "workflow.yaml", "note.md"]);
    assert_exit(&out, 1);
    assert!(!stdout(&out).contains("PLACE"), "{}", stdout(&out));
    repo.write("known.txt", "Harbor Lane\n");
    let out = repo.cli(&[
        "scan",
        "--workflow",
        "workflow.yaml",
        "--known-values",
        "known.txt",
        "note.md",
    ]);
    assert!(stdout(&out).contains("\"Harbor Lane\""), "{}", stdout(&out));
}

#[test]
fn built_in_step_settings_are_checked_before_anything_runs() {
    let repo = Repo::new();
    repo.write("note.txt", "nothing to see\n");
    for (step, message) in [
        (
            json!({"uses": "known-values", "with": {"forms": "yes"}}),
            "known-values accepts only",
        ),
        (
            json!({"uses": "fields", "with": {"fields": [{"path": "a..b", "label": "X"}]}}),
            "empty segment",
        ),
        (
            json!({"uses": "fields", "with": {"paths": []}}),
            "fields accepts",
        ),
        (
            json!({"uses": "script", "with": {"command": []}}),
            "script command must not be empty",
        ),
        (
            json!({"uses": "script", "with": {"command": [python(), ""]}}),
            "arguments must not be empty",
        ),
        (
            json!({"uses": "script", "with": {"command": [python()], "env": {}}}),
            "script accepts",
        ),
    ] {
        repo.workflow(
            "workflow.yaml",
            json!({"schema_version": 1, "steps": {"step": step}}),
        );
        for command in ["replace", "scan"] {
            let out = repo.cli(&[command, "--workflow", "workflow.yaml", "note.txt"]);
            assert_exit(&out, 2);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains(message), "{command} {step}: {stderr}");
        }
        assert_eq!(repo.read("note.txt"), "nothing to see\n");
    }
}

#[test]
fn a_write_that_cannot_finish_leaves_every_file_as_it_was() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"named": {"uses": "patterns", "with": {"values": [{"value": "Wren Halloway", "label": "PATIENT"}]}}},
            "replace": {"PATIENT": {"with": "name"}}
        }),
    );
    repo.write("a.md", "Wren Halloway\n");
    repo.write("b.md", "and Wren Halloway\n");
    // The map's directory does not exist, so the last write would fail after the documents.
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "missing/map.json",
        "a.md",
        "b.md",
    ]);
    assert_exit(&out, 2);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("nothing was written"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(repo.read("a.md"), "Wren Halloway\n");
    assert_eq!(repo.read("b.md"), "and Wren Halloway\n");
    assert!(!repo.root().join("missing").exists());
    let leftovers: Vec<_> = std::fs::read_dir(repo.root())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".oneanonymizer-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // A map that is also a document would overwrite the rewritten text with the map.
    repo.write("both.json", "{\"Wren Halloway\": \"Faye Cresswell\"}\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "both.json",
        "a.md",
        "both.json",
    ]);
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("is also a document to replace"));
    assert_eq!(
        repo.read("both.json"),
        "{\"Wren Halloway\": \"Faye Cresswell\"}\n"
    );
    assert_eq!(repo.read("a.md"), "Wren Halloway\n");

    // A rewritten file keeps who may read, write and run it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &str| {
            std::fs::metadata(repo.root().join(path))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        std::fs::set_permissions(
            repo.root().join("a.md"),
            std::fs::Permissions::from_mode(0o751),
        )
        .unwrap();
        let out = repo.cli(&["replace", "--workflow", "workflow.yaml", "a.md"]);
        assert_exit(&out, 0);
        assert!(!repo.read("a.md").contains("Wren"));
        assert_eq!(mode("a.md"), 0o751);
    }
}

#[test]
fn a_git_diff_reports_a_value_that_reaches_into_an_unchanged_line() {
    let repo = Repo::new();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(repo.root())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "--quiet"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    repo.write(".gitignore", ".data/\n.plugins/\n.fallback/\n.config/\n");
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"named": {"uses": "patterns", "with": {"regexes": [{"regex": r"Wilder\s+Ashgrove", "label": "PATIENT"}]}}},
            "replace": {"PATIENT": {"with": "token", "token": "[patient]"}}
        }),
    );
    repo.write("notes.txt", "seen by Wilder\nend\n");
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "base"]);
    repo.write("notes.txt", "seen by Wilder\nAshgrove today\nend\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--git-diff",
        "HEAD",
    ]);
    assert_exit(&out, 1);
    assert!(
        stdout(&out).contains("(it reaches into a line the branch did not add)"),
        "{}",
        stdout(&out)
    );
    assert_eq!(
        repo.read("notes.txt"),
        "seen by Wilder\nAshgrove today\nend\n"
    );
}

#[test]
fn a_rule_out_of_unused_fakes_reports_the_rest_and_keeps_those_it_made() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"named": {"uses": "patterns", "with": {"regexes": [
                {"regex": r"\bZq[a-z]{2}\b", "label": "PATIENT"},
                {"regex": r"\b\d{3}-\d{4}\b", "label": "PHONE"},
                {"regex": r"Tobiah Halloway", "label": "PATIENT"}
            ]}}},
            "replace": {"PATIENT": {"with": "name"}, "PHONE": {"with": "phone"}}
        }),
    );
    // More one-word names than the given names left: the map has the others.
    let names: Vec<String> = (0..45)
        .map(|i| format!("Zq{}{}", (b'a' + i / 26) as char, (b'a' + i % 26) as char))
        .collect();
    // Every fictional seven-digit number is already another value's fake, and `Tobiah`'s
    // fake is a token, which no fake full name can be built from.
    let mut map: BTreeMap<String, String> = (0..100)
        .map(|i| (format!("R{i}"), format!("555-01{i:02}")))
        .collect();
    map.insert("Tobiah".into(), "[t]".into());
    let held = GIVEN_NAMES.lines().skip(40).enumerate();
    map.extend(held.map(|(index, fake)| (format!("held-{index}"), fake.to_owned())));
    repo.write("map.json", &serde_json::to_string(&map).unwrap());
    repo.write(
        "roster.md",
        &format!("{}\ncall 732-0198\nTobiah Halloway\n", names.join(" ")),
    );
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "roster.md",
        "--format",
        "json",
    ]);
    assert_exit(&out, 1);
    let rows: Vec<Value> = stdout(&out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .filter(|row: &Value| row.get("label").is_some())
        .collect();
    let reasons = |reason: &str| rows.iter().filter(|r| r["reason"] == reason).count();
    assert_eq!(reasons("no unused fake name was found"), 5, "{rows:?}");
    assert_eq!(
        reasons("no unused fictional number was found"),
        1,
        "{rows:?}"
    );
    assert_eq!(rows.len(), 6, "{rows:?}");
    let after = repo.map();
    let named: Vec<&String> = names.iter().filter(|n| after.contains_key(*n)).collect();
    assert_eq!(named.len(), 40);
    let fakes: BTreeSet<&String> = named.iter().map(|n| &after[*n]).collect();
    assert_eq!(fakes.len(), 40, "two names share a fake");
    // The full name has no fake of its own, yet each of its words is replaced by its own.
    assert!(!after.contains_key("Tobiah Halloway"));
    let roster = repo.read("roster.md");
    assert!(
        roster.ends_with(&format!("\ncall 732-0198\n[t] {}\n", after["Halloway"])),
        "{roster}"
    );
}

#[test]
fn a_date_whose_every_nearby_date_is_taken_is_reported_and_left() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"born": {"uses": "patterns", "with": {"regexes": [
                {"regex": r"born (?<value>\d{4}-\d{2}-\d{2})", "label": "BIRTH_DATE"}
            ]}}},
            "replace": {"BIRTH_DATE": {"with": "date"}}
        }),
    );
    // Every date a fake is drawn from, 30 to 1500 days either side, is another value's fake.
    let (year, month, day) = (1984, 7, 9);
    let days_from_civil = |y: i64, m: i64, d: i64| {
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy
    };
    let civil_from_days = |z: i64| {
        let z = z + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        (yoe + era * 400 + i64::from(m <= 2), m, d)
    };
    let real = days_from_civil(year, month, day) - 719_468;
    let map: BTreeMap<String, String> = (-1500i64..=1500)
        .filter(|offset| offset.abs() >= 30)
        .map(|offset| {
            let (y, m, d) = civil_from_days(real + offset);
            (format!("R{offset}"), format!("{y:04}-{m:02}-{d:02}"))
        })
        .collect();
    assert_eq!(map["R30"], "1984-08-08");
    repo.write("map.json", &serde_json::to_string(&map).unwrap());
    repo.write("note.md", "born 1984-07-09\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "note.md",
    ]);
    assert_exit(&out, 1);
    assert!(
        stdout(&out)
            .contains("BIRTH_DATE patterns \"1984-07-09\" (no unused fake date was found near it)"),
        "{}",
        stdout(&out)
    );
    assert_eq!(repo.read("note.md"), "born 1984-07-09\n");
}

/// A script named by a path relative to the repository root runs from any directory in it.
#[cfg(unix)]
#[test]
fn a_script_named_by_a_relative_path_runs_from_a_nested_directory() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new();
    let git = Command::new("git")
        .args(["init", "-q"])
        .current_dir(repo.root())
        .output()
        .unwrap();
    assert!(git.status.success());
    repo.write(
        "tools/rule",
        &format!(
            "#!/usr/bin/env python3\n{}",
            std::fs::read_to_string(house_rule()).unwrap()
        ),
    );
    let rule = repo.root().join("tools/rule");
    std::fs::set_permissions(&rule, std::fs::Permissions::from_mode(0o755)).unwrap();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"house": {"uses": "script", "with": {"command": ["tools/rule"], "settings": {
                "markers": [{"text": "Quorra", "label": "MARKER"}]
            }}}},
            "replace": {"MARKER": {"with": "token", "token": "[marker]"}}
        }),
    );
    repo.write("notes/deep/visit.txt", "Quorra came by.\n");
    let out = repo.cli_in(
        "notes/deep",
        &[
            "replace",
            "--workflow",
            "../../workflow.yaml",
            "--replacement-map",
            "../../map.json",
            "visit.txt",
        ],
    );
    assert_exit(&out, 0);
    assert_eq!(repo.read("notes/deep/visit.txt"), "[marker] came by.\n");
}

/// Small `generate` spaces are listed whole, alternatives and optional parts included; a name
/// of three or four words gets a fake of as many, each word its own pair; a spoken number
/// with a country code and `oh` keeps its length and is the same value as its digits.
/// The country code belongs to the number: written straight before it, it neither hides the
/// number from the rewrite nor makes the number's own fake a finding.
#[test]
fn a_phone_is_one_value_with_and_without_its_country_code() {
    let with_code = "+13125550199";
    let without = "(312) 555-0199";
    let local = |fake: &str| digits_of(fake).chars().rev().take(10).collect::<String>();
    for (first, second) in [(with_code, without), (without, with_code)] {
        let repo = Repo::new();
        repo.workflow(
            "workflow.yaml",
            json!({
                "schema_version": 1,
                "steps": {"record": {"uses": "fields", "with": {
                    "fields": [{"path": "**.phone", "label": "PHONE"}]
                }}},
                "replace": {"PHONE": {"with": "phone"}}
            }),
        );
        repo.workflow(
            "check.yaml",
            json!({
                "schema_version": 1,
                "steps": {"known": {"uses": "known-values", "with": {"forms": true}}}
            }),
        );
        let replace = |file: &str| {
            repo.cli(&[
                "replace",
                "--workflow",
                "workflow.yaml",
                "--replacement-map",
                "map.json",
                file,
            ])
        };
        repo.write(
            "call.json",
            &json!({"asked": {"phone": first}, "found": {"phone": second}}).to_string(),
        );
        assert_exit(&replace("call.json"), 0);
        let call: Value = serde_json::from_str(&repo.read("call.json")).unwrap();
        let (asked, found) = (
            call["asked"]["phone"].as_str().unwrap(),
            call["found"]["phone"].as_str().unwrap(),
        );
        assert_eq!(local(asked), local(found));
        assert_ne!(local(asked), local(without));
        assert_eq!(asked.starts_with("+1"), first == with_code);
        assert_eq!(found.starts_with("+1"), second == with_code);

        // Both forms again in a later file, as a field and in what was said.
        repo.write(
            "later.json",
            &json!({
                "phone": first,
                "said": "3125550199, +13125550199, 13125550199, suite 21 3125550199; not 213125550199"
            })
            .to_string(),
        );
        assert_exit(&replace("later.json"), 0);
        let later: Value = serde_json::from_str(&repo.read("later.json")).unwrap();
        let fake = digits_of(found);
        let fake = &fake[fake.len() - 10..];
        assert_eq!(later["phone"].as_str().unwrap(), asked);
        assert_eq!(
            later["said"].as_str().unwrap(),
            format!("{fake}, +1{fake}, 1{fake}, suite 21 {fake}; not 213125550199")
        );
        let finished = repo.cli(&[
            "scan",
            "--workflow",
            "check.yaml",
            "--replacement-map",
            "map.json",
            "call.json",
        ]);
        assert_exit(&finished, 0);
    }
}

#[test]
fn listed_fakes_long_names_and_spoken_country_codes_are_replaced_whole() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"named": {"uses": "patterns", "with": {
                "values": [
                    {"value": "Wren Ada Halloway", "label": "PATIENT"},
                    {"value": "Corin Bea Mae Ashgrove", "label": "PATIENT"},
                    {"value": "one five five five oh one two three four five six", "label": "PHONE"}
                ],
                "regexes": [{"regex": r"code (?<value>q\d)", "label": "CODE"}]
            }}},
            "replace": {
                "PATIENT": {"with": "name"},
                "PHONE": {"with": "phone"},
                "CODE": {"with": "pattern", "generate": "(ab|cd)x?"}
            }
        }),
    );
    let spoken = "one five five five oh one two three four five six";
    let old = format!(
        "Wren Ada Halloway and Halloway, Wren Ada; Corin Bea Mae Ashgrove. Ada.\n\
         Call {spoken} or 555-012-3456.\ncode q1 code q2 code q3 code q4 code q5 code q6\n"
    );
    repo.write("note.txt", &old);
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "note.txt",
    ]);
    assert_exit(&out, 1);
    let report = stdout(&out);
    for code in ["q5", "q6"] {
        assert!(
            report.contains(&format!(
                "CODE patterns \"{code}\" (its rule's generate gave no unused text)"
            )),
            "{report}"
        );
    }
    let map = repo.map();
    let codes: BTreeSet<&str> = ["q1", "q2", "q3", "q4"]
        .iter()
        .map(|code| map[*code].as_str())
        .collect();
    assert_eq!(codes, BTreeSet::from(["ab", "abx", "cd", "cdx"]));

    let three: Vec<&str> = map["Wren Ada Halloway"].split(' ').collect();
    let four: Vec<&str> = map["Corin Bea Mae Ashgrove"].split(' ').collect();
    assert_eq!((three.len(), four.len()), (3, 4), "{map:?}");
    for (real, fake) in ["Wren", "Ada", "Halloway"]
        .iter()
        .zip(&three)
        .chain(["Corin", "Bea", "Mae", "Ashgrove"].iter().zip(&four))
    {
        assert_eq!(map[*real], *fake);
    }
    let phone = &map[spoken];
    let digits = spoken_digits(phone);
    assert!(phone.starts_with("one ") && digits.len() == 11, "{phone}");
    let expected = format!(
        "{} and {}, {} {}; {}. {}.\nCall {phone} or {}-{}-{}.\n\
         code {} code {} code {} code {} code q5 code q6\n",
        three.join(" "),
        three[2],
        three[0],
        three[1],
        four.join(" "),
        three[1],
        &digits[1..4],
        &digits[4..7],
        &digits[7..],
        map["q1"],
        map["q2"],
        map["q3"],
        map["q4"],
    );
    assert_eq!(repo.read("note.txt"), expected);
}

/// `fields` reads whole JSON and YAML files: `replace` always gives it one, while a scan of
/// `--json` leaves, standard input or `--git-diff` lines gives it none to read.
#[test]
fn fields_label_whole_files_and_skip_leaves_and_diff_lines() {
    let repo = Repo::new();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(repo.root())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "--quiet"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    repo.write(
        ".gitignore",
        ".data/\n.plugins/\n.fallback/\n.config/\nmap.json\n",
    );
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"record": {"uses": "fields", "with": {"fields": [{"path": "name", "label": "PATIENT"}]}}},
            "replace": {"PATIENT": {"with": "token", "token": "[patient]"}}
        }),
    );
    repo.write("record.json", "{\"id\": 1}\n");
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "base"]);
    let record = "{\"id\": 1,\n\"name\": \"Wren Halloway\"}\n";
    repo.write("record.json", record);
    for args in [
        &[
            "scan",
            "--workflow",
            "workflow.yaml",
            "--json",
            "record.json",
        ][..],
        &["scan", "--workflow", "workflow.yaml", "--git-diff", "HEAD"],
    ] {
        let out = repo.cli(args);
        assert_exit(&out, 0);
        assert!(
            stdout(&out).starts_with("0 finding(s)"),
            "{args:?}: {}",
            stdout(&out)
        );
    }
    let out = repo.cli_with_stdin(&["scan", "--workflow", "workflow.yaml"], record);
    assert_exit(&out, 0);
    assert!(stdout(&out).starts_with("0 finding(s)"), "{}", stdout(&out));
    let out = repo.cli(&["scan", "--workflow", "workflow.yaml", "record.json"]);
    assert_exit(&out, 1);
    assert!(
        stdout(&out).contains("PATIENT fields \"Wren Halloway\""),
        "{}",
        stdout(&out)
    );
    for args in [
        &[
            "replace",
            "--workflow",
            "workflow.yaml",
            "--git-diff",
            "HEAD",
        ][..],
        &[
            "replace",
            "--workflow",
            "workflow.yaml",
            "--json",
            "record.json",
        ],
    ] {
        repo.write("record.json", record);
        let out = repo.cli(args);
        assert_exit(&out, 0);
        assert_eq!(
            repo.read("record.json"),
            "{\"id\": 1,\n\"name\": \"[patient]\"}\n",
            "{args:?}"
        );
    }
}

/// With a diff, a finding left is reported only on an added line, though replacing earlier
/// on that line or before it moved where every later line now starts.
#[test]
fn a_git_diff_reports_what_is_left_on_added_lines_after_replacing_moved_them() {
    let repo = Repo::new();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(repo.root())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "--quiet"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    repo.write(
        ".gitignore",
        ".data/\n.plugins/\n.fallback/\n.config/\nmap.json\n",
    );
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"found": {"uses": "patterns", "with": {
                "values": [{"value": "Wilder Ashgrove", "label": "PATIENT"}],
                "regexes": [{"regex": r"ZX-\d\d", "label": "UNRULED"}]
            }}},
            "replace": {"PATIENT": {"with": "token", "token": "[p]"}}
        }),
    );
    repo.write("notes.txt", "ZX-10 stays as it was.\nZX-12 old tail\n");
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "base"]);
    repo.write(
        "notes.txt",
        "ZX-10 stays as it was.\nWilder Ashgrove, Wilder Ashgrove, Wilder Ashgrove.\nZX-41 is new.\nZX-12 old tail\n",
    );
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--git-diff",
        "HEAD",
        "--replacement-map",
        "map.json",
    ]);
    assert_exit(&out, 1);
    assert_eq!(
        repo.read("notes.txt"),
        "ZX-10 stays as it was.\n[p], [p], [p].\nZX-41 is new.\nZX-12 old tail\n"
    );
    let report = stdout(&out);
    assert!(report.contains("UNRULED patterns \"ZX-41\""), "{report}");
    // Only ZX-41 is left; a line not added, as ZX-10 and ZX-12 are, is reported in no form.
    assert!(
        report.ends_with("3 replacement(s) in 1 file(s); 1 finding(s) left in 1 source(s)\n"),
        "{report}"
    );
}

/// Replacing through a symbolic link rewrites the file it points to and keeps the link.
#[cfg(unix)]
#[test]
fn replacing_through_a_link_rewrites_its_target_and_keeps_the_link() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"named": {"uses": "patterns", "with": {"values": [{"value": "Wilder Ashgrove", "label": "PATIENT"}]}}},
            "replace": {"PATIENT": {"with": "token", "token": "[p]"}}
        }),
    );
    repo.write("records/real.md", "Wilder Ashgrove\n");
    std::os::unix::fs::symlink("records/real.md", repo.root().join("link.md")).unwrap();
    let out = repo.cli(&["replace", "--workflow", "workflow.yaml", "link.md"]);
    assert_exit(&out, 0);
    assert!(
        std::fs::symlink_metadata(repo.root().join("link.md"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(repo.read("records/real.md"), "[p]\n");
    let left: Vec<_> = std::fs::read_dir(repo.root().join("records"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["real.md"]);
}

/// A Git working tree whose workflow gives each nine-digit member number `[id]`, holding a
/// committed `records/real.md` with two of them.
#[cfg(unix)]
fn member_tree() -> Repo {
    let repo = Repo::new();
    repo.git(&["init", "--quiet"]);
    repo.git(&["config", "user.name", "Fixture"]);
    repo.git(&["config", "user.email", "fixture@example.invalid"]);
    repo.write(
        ".gitignore",
        ".data/\n.plugins/\n.fallback/\n.config/\nmap.json\n",
    );
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"ids": {"uses": "patterns", "with": {"regexes": [{"regex": r"member\s+(?<value>\d{9})", "label": "MEMBER_ID"}]}}},
            "replace": {"MEMBER_ID": {"with": "token", "token": "[id]"}}
        }),
    );
    repo.write("records/real.md", "member 804512337\nmember 557201946\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "--quiet", "-m", "base"]);
    repo
}

#[cfg(unix)]
fn replace_since_head(repo: &Repo, flags: &[&str]) -> Output {
    replace_since_head_through(Command::new(binary()), repo, flags)
}

/// `command` starts the CLI, whose arguments are still to be given.
#[cfg(unix)]
fn replace_since_head_through(command: Command, repo: &Repo, flags: &[&str]) -> Output {
    let mut args = vec![
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "--git-diff",
        "HEAD",
    ];
    args.extend(flags);
    repo.run_through(command, ".", &args, None)
}

/// A command that runs `program` where the null device is mounted over `path`, as a sandbox
/// does it: in a user namespace, and `nodev`, so that opening the device is refused.
#[cfg(target_os = "linux")]
fn beside_device(path: &Path, program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new("unshare");
    command
        .args(["--user", "--map-root-user", "--mount", "sh", "-c"])
        .arg(
            r#"mount --bind /dev/null "$0" &&
            mount -o remount,bind,ro,nosuid,nodev,noexec "$0" && exec "$@""#,
        )
        .arg(path)
        .arg(program);
    command
}

#[cfg(target_os = "linux")]
#[test]
fn an_untracked_path_that_is_a_device_when_opened_is_passed_over() {
    let trees = [member_tree(), member_tree()];
    for repo in &trees {
        repo.workflow(
            "workflow.yaml",
            json!({
                "schema_version": 1,
                "steps": {"ids": {"uses": "patterns", "with": {"regexes": [
                    {"regex": r"member\s+(?<value>\d{9})", "label": "MEMBER_ID"},
                    {"regex": "Q-[0-9]", "label": "UNRULED"}
                ]}}},
                "replace": {"MEMBER_ID": {"with": "token", "token": "[id]"}}
            }),
        );
        repo.git(&["commit", "--quiet", "--all", "-m", "workflow"]);
        repo.write("new.txt", "member 662910458\nQ-7\n");
    }
    let [plain, sandboxed] = &trees;
    sandboxed.write("stand-in", "");
    let device = sandboxed.root().join("stand-in");

    let kind = beside_device(&device, "stat")
        .args(["--format", "%F"])
        .arg(&device)
        .output()
        .expect("this test needs `unshare` to make a user namespace");
    assert!(
        kind.status.success(),
        "this test needs a user namespace it can mount in, and this machine gives none: {}",
        String::from_utf8_lossy(&kind.stderr)
    );
    assert_eq!(stdout(&kind), "character special file\n");
    let listed = beside_device(&device, "git")
        .args(["ls-files", "--others", "--exclude-standard"])
        .current_dir(sandboxed.root())
        .output()
        .unwrap();
    assert_eq!(stdout(&listed), "new.txt\nstand-in\n");

    let flags = ["--include-untracked", "--format", "json"];
    let without = replace_since_head(plain, &flags);
    let beside = replace_since_head_through(beside_device(&device, binary()), sandboxed, &flags);
    // The code no rule covers is left, so there is a finding the device could stand beside.
    assert_exit(&without, 1);
    assert_exit(&beside, 1);
    assert_eq!(sandboxed.read("new.txt"), "member [id]\nQ-7\n");
    assert!(stdout(&beside).contains("new.txt"));
    assert!(!stdout(&beside).contains("stand-in"));
    assert_eq!(stdout(&beside), stdout(&without));
}

/// A tree whose `notes` directory holds a file with a member number, which is replaced, and a
/// code no rule covers, which stays a finding.
#[cfg(unix)]
fn notes_tree() -> Repo {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"ids": {"uses": "patterns", "with": {"regexes": [
                {"regex": r"member\s+(?<value>\d{9})", "label": "MEMBER_ID"},
                {"regex": "Q-[0-9]", "label": "UNRULED"}
            ]}}},
            "replace": {"MEMBER_ID": {"with": "token", "token": "[id]"}}
        }),
    );
    repo.write("notes/new.txt", "member 662910458\nQ-7\n");
    repo
}

/// Runs `command` on the `notes` directory of a [`notes_tree`] without a device, then on one where
/// a device is mounted over `stand_in`, and gives that second tree once both runs agree.
#[cfg(target_os = "linux")]
#[track_caller]
fn same_beside_device(command: &str, stand_in: &str) -> (Repo, Output) {
    let args = [
        command,
        "--workflow",
        "workflow.yaml",
        "--format",
        "json",
        "notes",
    ];
    let without = notes_tree().cli(&args);

    let repo = notes_tree();
    repo.write(stand_in, "");
    let device = repo.root().join(stand_in);
    let kinds = beside_device(&device, python())
        .arg("-c")
        .arg(
            "import os, stat, sys
directory, name = os.path.split(sys.argv[1])
entry = next(e for e in os.scandir(directory) if e.name == name)
print(entry.is_file(follow_symlinks=False), stat.S_ISCHR(os.stat(entry.path).st_mode))",
        )
        .arg(&device)
        .output()
        .expect("this test needs `unshare` to make a user namespace");
    assert!(
        kinds.status.success(),
        "this test needs a user namespace it can mount in, and this machine gives none: {}",
        String::from_utf8_lossy(&kinds.stderr)
    );
    assert_eq!(
        stdout(&kinds),
        "True True\n",
        "the directory must list {stand_in} as a regular file, and it must be a device"
    );

    let beside = repo.run_through(beside_device(&device, binary()), ".", &args, None);
    assert_exit(&without, 1);
    assert_exit(&beside, 1);
    assert!(!stdout(&beside).contains("stand-in"));
    assert_eq!(stdout(&beside), stdout(&without));
    (repo, beside)
}

#[cfg(target_os = "linux")]
#[test]
fn scan_of_a_directory_passes_over_a_device_it_lists_as_a_file() {
    for stand_in in ["notes/stand-in", "notes/below/stand-in"] {
        let (_, out) = same_beside_device("scan", stand_in);
        assert!(stdout(&out).contains("MEMBER_ID"), "{}", stdout(&out));
        assert!(stdout(&out).contains("notes/new.txt"), "{}", stdout(&out));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn replace_of_a_directory_passes_over_a_device_it_lists_as_a_file() {
    for stand_in in ["notes/stand-in", "notes/below/stand-in"] {
        let (repo, out) = same_beside_device("replace", stand_in);
        assert!(stdout(&out).contains("notes/new.txt"), "{}", stdout(&out));
        assert_eq!(repo.read("notes/new.txt"), "member [id]\nQ-7\n");
    }
}

#[cfg(unix)]
#[test]
fn a_file_of_a_directory_that_cannot_be_read_ends_the_run_with_nothing_written() {
    use std::os::unix::fs::PermissionsExt;
    let repo = notes_tree();
    repo.write("notes/below/shut.txt", "member 310774829\n");
    let shut = repo.root().join("notes/below/shut.txt");
    std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o000)).unwrap();
    for command in [
        &["scan"][..],
        &["replace", "--replacement-map", "map.json"][..],
    ] {
        let out = repo.cli(&[command, &["--workflow", "workflow.yaml", "notes"]].concat());
        assert_exit(&out, 2);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            error.contains("reading ") && error.contains("shut.txt"),
            "{error}"
        );
        assert_eq!(stdout(&out), "");
    }
    assert_eq!(repo.read("notes/new.txt"), "member 662910458\nQ-7\n");
    assert!(!repo.root().join("map.json").exists());
}

/// Git lists a repository inside the work tree as one directory, and adds none of its text.
#[cfg(unix)]
#[test]
fn an_untracked_repository_inside_the_tree_is_passed_over() {
    let repo = member_tree();
    let inner = member_tree();
    std::fs::rename(inner.root(), repo.root().join("inner")).unwrap();
    repo.write("new.txt", "member 662910458\n");
    let out = replace_since_head(&repo, &["--include-untracked"]);
    assert_exit(&out, 0);
    assert_eq!(repo.read("new.txt"), "member [id]\n");
    assert_eq!(
        repo.read("inner/records/real.md"),
        "member 804512337\nmember 557201946\n"
    );
}

#[cfg(unix)]
#[test]
fn an_untracked_file_that_cannot_be_read_ends_the_run_with_nothing_written() {
    use std::os::unix::fs::PermissionsExt;
    let repo = member_tree();
    repo.write("new.txt", "member 662910458\n");
    repo.write("shut.txt", "member 310774829\n");
    let shut = repo.root().join("shut.txt");
    std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o000)).unwrap();
    let out = replace_since_head(&repo, &["--include-untracked"]);
    assert_exit(&out, 2);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        error.contains("reading ") && error.contains("shut.txt"),
        "{error}"
    );
    assert_eq!(repo.read("new.txt"), "member 662910458\n");
    assert!(!repo.root().join("map.json").exists());
}

#[cfg(unix)]
#[test]
fn an_untracked_link_to_a_directory_is_not_read_through() {
    let repo = member_tree();
    let outside = tempfile::tempdir().unwrap();
    let behind = outside.path().join("behind.txt");
    std::fs::write(&behind, "member 310774829\n").unwrap();
    let link = repo.root().join("linked");
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    repo.write("new.txt", "member 662910458\n");
    let out = replace_since_head(&repo, &["--include-untracked"]);
    assert_exit(&out, 0);
    assert_eq!(repo.read("new.txt"), "member [id]\n");
    assert_eq!(
        std::fs::read_to_string(&behind).unwrap(),
        "member 310774829\n"
    );
    assert_eq!(std::fs::read_link(&link).unwrap(), outside.path());
    // One replacement, in one source: the file behind the link was never an input.
    assert_eq!(
        stdout(&out),
        "1 replacement(s) in 1 file(s); 0 finding(s) left in 1 source(s)\n"
    );
}

/// A link alone changes its target in as many lines as the path it names has; a target the
/// run covers itself, changed or untracked, is changed by its own lines and not the link's.
#[cfg(unix)]
#[test]
fn an_untracked_link_to_a_file_is_handled_as_a_tracked_one_and_a_broken_one_is_skipped() {
    let two = "member 804512337\nmember 557201946\n";
    let three = "member 804512337\nmember 557201946\nmember 662910458\n";
    for (target, committed, text, expected) in [
        (
            "records/real.md",
            Some(two),
            two,
            "member [id]\nmember 557201946\n",
        ),
        (
            "two\nlines.md",
            Some(three),
            three,
            "member [id]\nmember [id]\nmember 662910458\n",
        ),
        (
            "changed.md",
            Some(two),
            three,
            "member 804512337\nmember 557201946\nmember [id]\n",
        ),
        ("new.md", None, two, "member [id]\nmember [id]\n"),
    ] {
        let [tracked, untracked] = [true, false].map(|tracked| {
            let repo = member_tree();
            if let Some(committed) = committed {
                repo.write(target, committed);
                repo.git(&["add", target]);
                repo.git(&["commit", "--quiet", "--allow-empty", "-m", "target"]);
            }
            repo.write(target, text);
            for (link, to) in [("z-link.md", target), ("z-broken.md", "missing.md")] {
                std::os::unix::fs::symlink(to, repo.root().join(link)).unwrap();
                if tracked {
                    repo.git(&["add", link]);
                }
            }
            let out = replace_since_head(&repo, &["--include-untracked"]);
            assert_exit(&out, 0);
            for (link, to) in [("z-link.md", target), ("z-broken.md", "missing.md")] {
                assert_eq!(
                    std::fs::read_link(repo.root().join(link)).unwrap(),
                    Path::new(to)
                );
            }
            assert!(!repo.root().join("missing.md").exists());
            (stdout(&out), repo.read(target))
        });
        assert_eq!(untracked, tracked, "{target}");
        assert_eq!(untracked.1, expected, "{target}");
    }
}

#[cfg(unix)]
#[test]
fn untracked_links_and_files_are_left_alone_unless_asked_for() {
    let repo = member_tree();
    let outside = tempfile::tempdir().unwrap();
    let behind = outside.path().join("behind.txt");
    std::fs::write(&behind, "member 310774829\n").unwrap();
    repo.write("target.md", "member 662910458\n");
    for (link, to) in [
        ("linked", outside.path()),
        ("link.md", Path::new("target.md")),
        ("broken.md", Path::new("missing.md")),
    ] {
        std::os::unix::fs::symlink(to, repo.root().join(link)).unwrap();
    }
    repo.write(
        "records/real.md",
        "member 804512337\nmember 557201946\nmember 918273645\n",
    );
    let out = replace_since_head(&repo, &[]);
    assert_exit(&out, 0);
    assert_eq!(
        repo.read("records/real.md"),
        "member 804512337\nmember 557201946\nmember [id]\n"
    );
    assert_eq!(repo.read("target.md"), "member 662910458\n");
    assert_eq!(
        std::fs::read_to_string(&behind).unwrap(),
        "member 310774829\n"
    );
    assert_eq!(
        stdout(&out),
        "1 replacement(s) in 1 file(s); 0 finding(s) left in 1 source(s)\n"
    );
}

/// How a run comes to know that a value is real.
#[derive(Debug, Clone, Copy)]
enum Source {
    Known,
    /// Found by a detection step, alone.
    Found,
    /// Found by a detection step as the family name of a full name.
    FoundInName,
    /// An original of the replacement map passed in.
    Mapped,
}
const SOURCES: [Source; 4] = [
    Source::Known,
    Source::Found,
    Source::FoundInName,
    Source::Mapped,
];

/// Finds emails written or said aloud, and `found` as a patient.
fn email_workflow(found: &[&str]) -> Value {
    let values: Vec<Value> = found
        .iter()
        .map(|value| json!({"value": value, "label": "PATIENT"}))
        .collect();
    json!({
        "schema_version": 1,
        "steps": {
            "said": {"uses": "spoken"},
            "named": {"uses": "patterns", "with": {
                "values": values,
                "regexes": [{"regex": r"[a-z.]+\d*@[a-z.]+[a-z]", "label": "EMAIL"}]
            }}
        },
        "replace": {
            "SPOKEN_EMAIL": {"with": "email"},
            "EMAIL": {"with": "email"},
            "PATIENT": {"with": "name"}
        }
    })
}
/// Replace `note.md` with `map.json` and `known.txt`, asserting that nothing is left.
#[track_caller]
fn replace_note(repo: &Repo) {
    let out = replace_note_in_json(repo);
    assert_exit(&out, 0);
    let rows = remaining(&out);
    assert!(rows.is_empty(), "{rows:?}");
}
fn replace_note_in_json(repo: &Repo) -> Output {
    repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "--known-values",
        "known.txt",
        "--format",
        "json",
        "note.md",
    ])
}
fn remaining(out: &Output) -> Vec<Value> {
    stdout(out)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|row: &Value| row.get("label").is_some())
        .collect()
}
/// `text`'s letters alone, lowercase, so a name spelled out or beside digits reads as itself.
fn letters_of(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect()
}
/// Replace `email` where every draw gives the pool's `name`: with no collision its fake has
/// `shape`, which holds `name`, and with `name` real from each source its fake never does.
#[track_caller]
fn assert_fake_avoids(email: &str, name: &'static str, shape: &str) {
    let repo = Repo::new();
    repo.draw.set(Some(name));
    repo.workflow("workflow.yaml", email_workflow(&[]));
    repo.write("known.txt", "");
    repo.write("note.md", &format!("Write to {email}, thanks.\n"));
    replace_note(&repo);
    let fake = repo.map()[email].clone();
    assert!(
        regex::Regex::new(shape).unwrap().is_match(&fake),
        "{email} drew {fake}"
    );
    assert_eq!(repo.read("note.md"), format!("Write to {fake}, thanks.\n"));

    for source in SOURCES {
        let repo = Repo::new();
        repo.draw.set(Some(name));
        let full = format!("Dana {name}");
        let (real, found): (&str, &[&str]) = match source {
            Source::Known | Source::Mapped => (name, &[]),
            Source::Found => (name, &[name]),
            Source::FoundInName => (&full, &[&full]),
        };
        repo.workflow("workflow.yaml", email_workflow(found));
        repo.write(
            "known.txt",
            if matches!(source, Source::Known) {
                name
            } else {
                ""
            },
        );
        if matches!(source, Source::Mapped) {
            repo.write("map.json", &json!({name: "Zorin"}).to_string());
        }
        repo.write("note.md", &format!("Write to {email}, or ask {real}.\n"));
        replace_note(&repo);
        let map = repo.map();
        let fake = &map[email];
        assert!(
            !letters_of(fake).contains(&name.to_lowercase()),
            "{source:?}: {email} drew {fake}"
        );
        assert_ne!(fake, email);
        assert_ne!(map[real], real);
        let note = repo.read("note.md");
        assert_eq!(
            note,
            format!("Write to {fake}, or ask {}.\n", map[real]),
            "{source:?}"
        );
        // The map serves later runs.
        replace_note(&repo);
        assert_eq!(repo.read("note.md"), note, "{source:?}");
        assert_eq!(repo.map(), map, "{source:?}");
    }
}

#[test]
fn a_fake_email_said_aloud_never_holds_a_real_family_name() {
    for (email, shape) in [
        (
            "r dot smithers at mailbox dot net",
            r"^[a-z] dot fenwick at example dot com$",
        ),
        (
            "r smithers at mailbox dot net",
            r"^[a-z] fenwick at example dot com$",
        ),
        (
            "r s m i t h at mailbox dot net",
            r"^[a-z] f e n w i c k at example dot com$",
        ),
    ] {
        assert_fake_avoids(email, "Fenwick", shape);
    }
}

#[test]
fn a_fake_email_written_never_holds_a_real_given_name() {
    assert_fake_avoids(
        "r.smithers@mailbox.net",
        "Avery",
        r"^avery\d{1,3}@example\.com$",
    );
}

#[test]
fn a_fake_email_drawn_before_its_name_was_found_real_is_drawn_again() {
    let repo = Repo::new();
    repo.draw.set(Some("Avery"));
    repo.workflow("workflow.yaml", email_workflow(&["Fenwick", "Avery"]));
    // An earlier run drew `Fenwick` for the first; the second, a known value, draws `Avery`
    // before any step has found that name. The others hold no name found here.
    repo.write(
        "map.json",
        &json!({
            "r dot smithers at mailbox dot net": "d dot fenwick at example dot com",
            "l.park@mailbox.net": "blair7@example.com",
            "k.moss@mailbox.net": "avery@desk.test"
        })
        .to_string(),
    );
    repo.write("known.txt", "t.quill@mailbox.net\n");
    repo.write(
        "note.md",
        "Fenwick: r dot smithers at mailbox dot net. Avery: t.quill@mailbox.net, l.park@mailbox.net\n",
    );
    replace_note(&repo);
    let map = repo.map();
    let spoken = &map["r dot smithers at mailbox dot net"];
    let written = &map["t.quill@mailbox.net"];
    assert!(!letters_of(spoken).contains("fenwick"), "{spoken}");
    assert!(!letters_of(written).contains("avery"), "{written}");
    assert_eq!(map["l.park@mailbox.net"], "blair7@example.com");
    // Not an address `email` draws, so it stays as its author wrote it.
    assert_eq!(map["k.moss@mailbox.net"], "avery@desk.test");
    assert_eq!(
        repo.read("note.md"),
        format!(
            "{}: {spoken}. {}: {written}, blair7@example.com\n",
            map["Fenwick"], map["Avery"]
        )
    );
}

#[test]
fn an_email_whose_every_fake_holds_a_real_value_is_reported_and_left() {
    let initials: Vec<String> = ('a'..='z').map(String::from).collect();
    let suffixes: Vec<String> = (0..1000).map(|n| n.to_string()).collect();
    let spoken = "rowan dot smithers at mailbox dot net";
    let written = "r.smithers@post.net";
    // Each part only one kind of fake has, so the other email is still replaced.
    for (reals, label, left, replaced) in [
        (FAMILY_NAMES.to_owned(), "SPOKEN_EMAIL", spoken, written),
        (initials.join("\n"), "SPOKEN_EMAIL", spoken, written),
        (suffixes.join("\n"), "EMAIL", written, spoken),
    ] {
        let repo = Repo::new();
        repo.workflow("workflow.yaml", email_workflow(&[]));
        repo.write("known.txt", &reals);
        repo.write("note.md", &format!("Write to {left} or {replaced}\n"));
        let out = replace_note_in_json(&repo);
        assert_exit(&out, 1);
        let rows = remaining(&out);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["label"], label);
        assert_eq!(rows[0]["reason"], "no unused fake address was found");
        assert_eq!(
            repo.read("note.md"),
            format!("Write to {left} or {}\n", repo.map()[replaced])
        );
    }
}

/// Finds `Wren Halloway`, her names alone, `Tam Halloway` and `QX-1`, then, with those masked,
/// whatever `house` is set to find. Every text it reads is kept in `scans.jsonl`.
fn labelling_workflow(house: Value) -> Value {
    let mut settings = json!({"log": "scans.jsonl"});
    settings
        .as_object_mut()
        .unwrap()
        .extend(house.as_object().unwrap().clone());
    let people = ["Wren Halloway", "Tam Halloway", "Wren"];
    let mut values: Vec<Value> = people
        .iter()
        .map(|value| json!({"value": value, "label": "PATIENT"}))
        .collect();
    values.push(json!({"value": "QX-1", "label": "CODE"}));
    json!({
        "schema_version": 1,
        "steps": {
            "people": {"uses": "patterns", "with": {"values": values}},
            "house": {"uses": "script", "needs": ["people"], "with": {
                "command": [python(), house_rule()], "settings": settings
            }}
        },
        "replace": {
            "PATIENT": {"with": "name"},
            "CODE": {"with": "pattern", "generate": r"\[x\]"}
        }
    })
}
/// A repository whose names are drawn from `draw` in turn and whose house rule finds `marker`.
fn labelling_repo(draw: &'static str, marker: &str) -> Repo {
    let repo = Repo::new();
    repo.draw.set(Some(draw));
    repo.workflow(
        "workflow.yaml",
        labelling_workflow(json!({"markers": [{"text": marker}]})),
    );
    repo
}
fn replace_files(repo: &Repo, files: &[&str]) -> Output {
    let flags = [
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "--format",
        "json",
    ];
    repo.cli(&[&flags[..], files].concat())
}
/// Every text the house rule read, in order.
fn scans(repo: &Repo) -> Vec<String> {
    repo.read("scans.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
fn map_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(real, fake)| (real.to_string(), fake.to_string()))
        .collect()
}
/// `out` refused over one finding of `value`, seen only after replacing.
#[track_caller]
fn assert_refused(out: &Output, value: &str) {
    assert_exit(out, 1);
    let rows = remaining(out);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["value"], value);
    assert_eq!(rows[0]["reason"], "found after replacing");
}

#[test]
fn a_fake_the_scan_after_replacing_labels_is_drawn_again() {
    let repo = labelling_repo("Avery,Blair", "Avery called");
    repo.write("note.md", "Then Wren called.\n");
    let out = replace_files(&repo, &["note.md"]);
    assert_exit(&out, 0);
    assert!(remaining(&out).is_empty());
    assert_eq!(repo.read("note.md"), "Then Blair called.\n");
    assert_eq!(repo.map(), map_of(&[("Wren", "Blair")]));
    assert_eq!(
        scans(&repo),
        [
            "Then **** called.\n",
            "Then Avery called.\n",
            "Then Blair called.\n"
        ]
    );
    // A later run draws nothing and stays clean.
    assert_exit(&replace_files(&repo, &["note.md"]), 0);
    assert_eq!(repo.read("note.md"), "Then Blair called.\n");
    assert_eq!(repo.map(), map_of(&[("Wren", "Blair")]));
}

#[test]
fn a_redrawn_fake_reaches_every_file_in_each_occurrences_own_form() {
    let repo = labelling_repo("Avery,Ashdown,Blair,Calla,Birchall", "Ashdown, Avery is");
    let files = [
        (
            "full.md",
            "Wren Halloway called.\n",
            "Calla Birchall called.\n",
        ),
        (
            "reversed.md",
            "Halloway, Wren is in.\n",
            "Birchall, Calla is in.\n",
        ),
        (
            "shouted.md",
            "WREN HALLOWAY, halloway, w r e n\n",
            "CALLA BIRCHALL, birchall, c a l l a\n",
        ),
        (
            "record.json",
            "{\"name\": \"Wren Halloway\", \"last\": \"Halloway\"}\n",
            "{\"name\": \"Calla Birchall\", \"last\": \"Birchall\"}\n",
        ),
        // A relative keeps their own given name and takes the redrawn family name.
        (
            "relative.md",
            "Tam Halloway came.\n",
            "Blair Birchall came.\n",
        ),
        ("other.md", "No one came.\n", "No one came.\n"),
    ];
    for (file, text, _) in files {
        repo.write(file, text);
    }
    let out = replace_files(&repo, &files.map(|(file, ..)| file));
    assert_exit(&out, 0);
    assert!(remaining(&out).is_empty());
    let scans = scans(&repo);
    for (file, text, expected) in files {
        assert_eq!(repo.read(file), expected, "{file}");
        // Only a file the new fake changed is scanned again, as it finally stands.
        let last = scans.iter().filter(|scan| *scan == expected).count();
        assert_eq!(last, if text == expected { 2 } else { 1 }, "{file}");
    }
    assert!(scans.contains(&"Ashdown, Avery is in.\n".to_owned()));
    assert_eq!(scans.len(), 3 * files.len() - 1);
    assert_eq!(
        repo.map(),
        map_of(&[
            ("Wren", "Calla"),
            ("Halloway", "Birchall"),
            ("Tam", "Blair"),
            ("Wren Halloway", "Calla Birchall"),
            ("Tam Halloway", "Blair Birchall"),
        ])
    );
}

/// Every kind of fake is redrawn as its own kind, the one labelled first never drawn again.
#[test]
fn a_labelled_fake_of_any_kind_is_drawn_again() {
    for (real, rule, shape) in [
        ("1984-07-09", json!({"with": "date"}), r"\d{4}-\d\d-\d\d"),
        (
            "july ninth nineteen eighty-four",
            json!({"with": "date"}),
            "[a-z, -]+",
        ),
        (
            "(415) 732-0198",
            json!({"with": "phone"}),
            r"\(\d{3}\) 555-01\d\d",
        ),
        ("83920174", json!({"with": "digits"}), r"\d{8}"),
        (
            "rowan@mailbox.test",
            json!({"with": "email"}),
            r"[a-z]+\d+@example\.com",
        ),
        (
            "KV-2",
            json!({"with": "pattern", "generate": "KV-[3-9]"}),
            "KV-[3-9]",
        ),
        // No step finds it: a known value, whose fake is drawn by how it is written.
        ("zk/99b", Value::Null, r"[a-z]{2}/\d\d[a-z]"),
    ] {
        let repo = Repo::new();
        let mut workflow = labelling_workflow(json!({"grudge": {
            "regex": "was [^*]+? then", "file": "labelled.txt"
        }}));
        if rule.is_null() {
            repo.write("known.txt", real);
            // Left unmasked in the first scan, so the rule skips it as written.
            workflow["steps"]["house"]["with"]["settings"]["grudge"]["regex"] =
                json!(format!("was (?!{real})[^*]+? then"));
        } else {
            repo.write("known.txt", "");
            workflow["steps"]["people"]["with"]["values"] =
                json!([{"value": real, "label": "VALUE"}]);
            workflow["replace"] = json!({"VALUE": rule});
        }
        repo.workflow("workflow.yaml", workflow);
        repo.write("note.md", &format!("It was {real} then.\n"));
        replace_note(&repo);
        let fake = repo.map()[real].clone();
        assert!(
            regex::Regex::new(&format!("^{shape}$"))
                .unwrap()
                .is_match(&fake),
            "{real} drew {fake}"
        );
        assert_eq!(repo.read("note.md"), format!("It was {fake} then.\n"));
        assert_ne!(repo.read("labelled.txt"), format!("was {fake} then"));
        assert_eq!(scans(&repo).len(), 3, "{real}");
    }
}

#[test]
fn a_finding_that_only_adjoins_a_fake_has_it_drawn_again() {
    for (regex, text) in [
        ("Avery(?P<value>'s)", "See Wren's chart.\n"),
        ("(?P<value>x-)Avery", "See x-Wren there.\n"),
    ] {
        let repo = Repo::new();
        repo.draw.set(Some("Avery,Blair"));
        let mut workflow = labelling_workflow(json!({}));
        workflow["steps"]["beside"] = json!({"uses": "patterns", "with": {
            "regexes": [{"regex": regex, "label": "PATIENT"}]
        }});
        repo.workflow("workflow.yaml", workflow);
        repo.write("note.md", text);
        assert_exit(&replace_files(&repo, &["note.md"]), 0);
        assert_eq!(repo.read("note.md"), text.replace("Wren", "Blair"));
        assert_eq!(repo.map(), map_of(&[("Wren", "Blair")]));
        assert_eq!(scans(&repo).len(), 3);
    }
}

#[test]
fn a_real_value_left_beside_no_fake_is_refused_without_a_redraw() {
    // `Mapleton` was there to find all along; `Then` stands one space from the fake.
    for marker in ["Mapleton", "Then"] {
        let repo = labelling_repo("Avery", marker);
        repo.write("note.md", "Then Wren called Mapleton.\n");
        let out = replace_files(&repo, &["note.md"]);
        assert_exit(&out, 1);
        let rows = remaining(&out);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["value"], marker);
        assert_eq!(rows[0]["reason"], "no replace rule for label HOUSE");
        assert_eq!(repo.read("note.md"), "Then Avery called Mapleton.\n");
        assert_eq!(repo.map(), map_of(&[("Wren", "Avery")]));
        assert_eq!(scans(&repo).len(), 2);
    }
}

#[test]
fn a_fake_in_a_scalar_quoted_for_it_is_told_from_the_text_around_it() {
    // `[x]` cannot start an unquoted scalar, so the whole of it is quoted and escaped.
    for (marker, code, fake) in [
        ("to", 1, "Avery"),
        ("called", 1, "Avery"),
        ("y called", 0, "Blair"),
    ] {
        let repo = labelling_repo("Avery,Blair", marker);
        repo.write("note.yaml", "note: QX-1 said \"go\" to Wren called\n");
        assert_exit(&replace_files(&repo, &["note.yaml"]), code);
        assert_eq!(
            repo.read("note.yaml"),
            format!("note: \"[x] said \\\"go\\\" to {fake} called\"\n"),
            "{marker}"
        );
        assert_eq!(repo.map(), map_of(&[("QX-1", "[x]"), ("Wren", fake)]));
    }
}

#[test]
fn a_fake_still_labelled_after_the_bounded_redraws_is_refused() {
    let repo = Repo::new();
    let mut workflow = labelling_workflow(json!({}));
    workflow["steps"]["any"] = json!({"uses": "patterns", "needs": ["people"], "with": {
        "regexes": [{"regex": "[A-Z][a-z]+ called", "label": "PATIENT"}]
    }});
    repo.workflow("workflow.yaml", workflow);
    repo.write("note.md", "Wren called.\n");
    let out = replace_files(&repo, &["note.md"]);
    let fake = repo.map()["Wren"].clone();
    assert_refused(&out, &format!("{fake} called"));
    assert_eq!(repo.read("note.md"), format!("{fake} called.\n"));
    // The original, the first fake, and one text for each of the eight redraws.
    let scans = scans(&repo);
    assert_eq!(scans.len(), 10, "{scans:?}");
    assert_eq!(scans.iter().collect::<BTreeSet<_>>().len(), 10);
    assert_eq!(scans[9], format!("{fake} called.\n"));

    // With no other fake to draw, the one drawn stays.
    let repo = labelling_repo("Avery", "[x] came");
    repo.write("note.md", "QX-1 came.\n");
    assert_refused(&replace_files(&repo, &["note.md"]), "[x] came");
    assert_eq!(repo.read("note.md"), "[x] came.\n");
    assert_eq!(repo.map(), map_of(&[("QX-1", "[x]")]));
    assert_eq!(self::scans(&repo).len(), 2);
}

#[test]
fn a_name_that_cannot_be_redrawn_whole_keeps_every_fake_it_had() {
    // The map holds every given name but `Avery`, so only the family name has another fake.
    let given = GIVEN_NAMES.lines().filter(|name| *name != "Avery");
    let mut map: BTreeMap<String, String> = given
        .chain(["Wren"])
        .enumerate()
        .map(|(index, fake)| (format!("held-{index}"), fake.to_owned()))
        .collect();
    let repo = labelling_repo("Avery,Ashdown,Birchall", "Avery Ashdown called");
    repo.write("map.json", &json!(map).to_string());
    repo.write("note.md", "Wren Halloway called.\n");
    repo.write("relative.md", "Halloway came.\n");
    let out = replace_files(&repo, &["note.md", "relative.md"]);
    assert_refused(&out, "Avery Ashdown called");
    assert_eq!(repo.read("note.md"), "Avery Ashdown called.\n");
    assert_eq!(repo.read("relative.md"), "Ashdown came.\n");
    map.extend(map_of(&[
        ("Wren", "Avery"),
        ("Halloway", "Ashdown"),
        ("Wren Halloway", "Avery Ashdown"),
    ]));
    let held = repo.map();
    // `Wren` is real here, so the fake that was `Wren` is drawn anew or removed.
    let stale = map.iter().find(|(_, fake)| *fake == "Wren").unwrap().0;
    for (real, fake) in map.iter().filter(|(real, _)| *real != stale) {
        assert_eq!(held.get(real), Some(fake), "{real}");
    }
    assert_eq!(held.len(), map.len());
    assert_eq!(scans(&repo).len(), 4);
}

#[test]
fn a_labelled_fake_the_map_already_held_is_refused_and_kept() {
    let repo = labelling_repo("Blair", "Avery called");
    repo.write("map.json", "{\"Wren\": \"Avery\"}");
    repo.write("note.md", "Wren called.\n");
    let before = repo.bytes("map.json");
    assert_refused(&replace_files(&repo, &["note.md"]), "Avery called");
    assert_eq!(repo.read("note.md"), "Avery called.\n");
    assert_eq!(repo.bytes("map.json"), before);
    assert_eq!(scans(&repo).len(), 2);

    // Beside a name this run drew, only that one is drawn again.
    let repo = labelling_repo("Avery,Birchall,Blair", "Avery Ashdown called");
    repo.write("map.json", "{\"Halloway\": \"Ashdown\"}");
    repo.write("note.md", "Wren Halloway called.\n");
    assert_exit(&replace_files(&repo, &["note.md"]), 0);
    assert_eq!(repo.read("note.md"), "Blair Ashdown called.\n");
    assert_eq!(
        repo.map(),
        map_of(&[
            ("Halloway", "Ashdown"),
            ("Wren", "Blair"),
            ("Wren Halloway", "Blair Ashdown"),
        ])
    );
}

#[test]
fn fakes_that_scan_clean_are_drawn_and_scanned_once() {
    let repo = labelling_repo("Avery,Ashdown,Blair,Birchall", "never written");
    repo.write("note.md", "Wren Halloway called. Halloway, Wren.\n");
    assert_exit(&replace_files(&repo, &["note.md"]), 0);
    let replaced = "Avery Ashdown called. Ashdown, Avery.\n";
    assert_eq!(repo.read("note.md"), replaced);
    assert_eq!(
        repo.map(),
        map_of(&[
            ("Wren", "Avery"),
            ("Halloway", "Ashdown"),
            ("Wren Halloway", "Avery Ashdown"),
        ])
    );
    let scans = scans(&repo);
    assert_eq!(scans.len(), 2, "{scans:?}");
    assert_eq!(scans[1], replaced);
}

/// Every text a fake is written as, by the real value it stood for before `47` was known.
const WRITTEN_WITH_47: [(&str, &[&str]); 4] = [
    (
        "(415) 732-9981",
        &[
            "(213) 555-0147",
            "213-555-0147",
            "213.555.0147",
            "213 555 0147",
            "2135550147",
            "+1 (213) 555-0147",
            "two one three, five five five, zero one four seven",
            "two one three, five fifty-five, zero one forty-seven",
        ],
    ),
    (
        "88316602",
        &[
            "20479135",
            "2047-9135",
            "2047 9135",
            "two zero four seven, nine one three five",
        ],
    ),
    ("ZT-3108", &["KD-4768", "kd-4768"]),
    (
        "rowan@mailbox.test",
        &[
            "kira147@example.com",
            "k i r a one four seven at example dot com",
        ],
    ),
];
/// Fakes that hold no `47`, however they are written.
const WITHOUT_47: [(&str, &str); 5] = [
    ("(415) 732-6650", "(305) 555-0116"),
    ("1984-03-09", "1981-06-12"),
    ("Wilder Ashgrove", "Faye Cresswell"),
    ("Wilder", "Faye"),
    ("Ashgrove", "Cresswell"),
];
/// A repository whose map holds [`WRITTEN_WITH_47`] and [`WITHOUT_47`], and the workflows of
/// the final check: every known value as written, and in every form.
fn repo_before_47() -> Repo {
    let repo = Repo::new();
    let mut map = map_of(&WITHOUT_47);
    for (real, written) in WRITTEN_WITH_47 {
        map.insert(real.into(), written[0].into());
    }
    repo.write("map.json", &json!(map).to_string());
    for (path, with) in [
        ("plain.yaml", json!({})),
        ("forms.yaml", json!({"forms": true})),
    ] {
        repo.workflow(
            path,
            json!({"schema_version": 1, "steps": {"known": {"uses": "known-values", "with": with}}}),
        );
    }
    repo.workflow("workflow.yaml", map_only());
    repo
}
/// The final check of `path` and of the fakes accepted in it, against the map.
fn final_check(repo: &Repo, workflow: &str, path: &str) -> Output {
    let fakes = repo.cli(&["fakes", "--replacement-map", "map.json"]);
    assert_exit(&fakes, 0);
    repo.write("accepted.txt", &stdout(&fakes));
    repo.cli(&[
        "scan",
        "--workflow",
        workflow,
        "--replacement-map",
        "map.json",
        "--format",
        "json",
        path,
        "accepted.txt",
    ])
}
/// The digits `text` writes or says, and its letters when it does neither.
fn normal(text: &str) -> String {
    let written = digits_of(text);
    if written.is_empty() {
        letters_of(text)
    } else {
        written
    }
}

#[test]
fn a_value_that_joins_the_map_has_every_fake_holding_it_drawn_again() {
    let repo = repo_before_47();
    let before = repo.map();
    repo.write("known.txt", "47\n");
    repo.write("joins.md", "She is 47 today.\n");
    let join = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "--known-values",
        "known.txt",
        "joins.md",
    ]);
    assert_exit(&join, 0);

    let map = repo.map();
    assert_eq!(
        repo.read("joins.md"),
        format!("She is {} today.\n", map["47"])
    );
    assert!(before.keys().all(|real| map.contains_key(real)), "{map:?}");
    for (real, written) in WRITTEN_WITH_47 {
        let old = written[0];
        assert_ne!(map[real], old);
        // The earlier fake is a value to replace, by the fake its own value has now.
        assert_eq!(map[old], map[real], "{old}");
    }
    for (real, fake) in WITHOUT_47 {
        assert_eq!(map[real], fake);
    }
    assert_eq!(
        map.len(),
        before.len() + WRITTEN_WITH_47.len() + 1,
        "{map:?}"
    );
    for fake in map.values() {
        for real in map.keys() {
            assert!(
                !fake.to_lowercase().contains(&real.to_lowercase()),
                "{fake} holds {real}"
            );
        }
        assert!(!digits_of(fake).contains("47"), "{fake}");
    }
    let phone = regex::Regex::new(r"^\(\d{3}\) 555-01\d{2}$").unwrap();
    assert!(phone.is_match(&map["(415) 732-9981"]), "{map:?}");

    // Text an earlier run wrote with the old fakes, in each form.
    let lines: Vec<(&str, &str)> = WRITTEN_WITH_47
        .iter()
        .flat_map(|(real, written)| written.iter().map(move |text| (*real, *text)))
        .collect();
    let text: String = lines
        .iter()
        .map(|(_, text)| format!("Got: {text}.\n"))
        .collect();
    repo.write("earlier.md", &text);
    for run in 0..2 {
        let out = replace_files(&repo, &["earlier.md"]);
        assert_exit(&out, 0);
        assert!(remaining(&out).is_empty(), "run {run}: {}", stdout(&out));
        assert_eq!(repo.map(), map, "run {run}");
    }
    let rewritten = repo.read("earlier.md");
    let flat = rewritten.to_lowercase();
    for (_, old) in &lines {
        assert!(
            !flat.contains(&old.to_lowercase()),
            "{old} left in {rewritten}"
        );
    }
    assert_eq!(rewritten.lines().count(), lines.len());
    for ((real, old), line) in lines.iter().zip(rewritten.lines()) {
        let new = line
            .strip_prefix("Got: ")
            .unwrap()
            .strip_suffix('.')
            .unwrap();
        assert_ne!(normal(new), normal(old), "{line}");
        if new.contains(|c: char| c.is_ascii_digit()) {
            let expected = digits_of(&map[*real]);
            assert!(digits_of(new).ends_with(&expected), "{old} became {new}");
        }
    }
    for workflow in ["plain.yaml", "forms.yaml"] {
        assert_exit(&final_check(&repo, workflow, "earlier.md"), 0);
    }
}

#[test]
fn a_real_short_number_is_still_held_wherever_it_stands() {
    let repo = repo_before_47();
    repo.write("known.txt", "47\n");
    repo.write("joins.md", "47\n");
    assert_exit(
        &repo.cli(&[
            "replace",
            "--workflow",
            "workflow.yaml",
            "--replacement-map",
            "map.json",
            "--known-values",
            "known.txt",
            "joins.md",
        ]),
        0,
    );
    // Alone, inside a phone number that is no fake, and inside an id.
    repo.write(
        "held.md",
        "She is 47 today, on (602) 733-4710, chart Q14790.\n",
    );
    for workflow in ["plain.yaml", "forms.yaml"] {
        let out = repo.cli(&[
            "scan",
            "--workflow",
            workflow,
            "--replacement-map",
            "map.json",
            "--format",
            "json",
            "held.md",
        ]);
        assert_exit(&out, 1);
        let rows = remaining(&out);
        assert_eq!(rows.len(), 3, "{workflow}: {rows:?}");
        for row in &rows {
            assert_eq!(row["label"], "KNOWN_VALUE");
            assert_eq!(row["value"], "47");
        }
    }
}

#[test]
fn a_value_a_step_finds_supersedes_fakes_in_the_same_run_and_again_in_a_later_one() {
    let repo = Repo::new();
    let workflow = |unit: &str| {
        json!({
            "schema_version": 1,
            "steps": {"found": {"uses": "patterns", "with": {"regexes": [
                {"regex": r"QX\d{6}", "label": "CHART"},
                {"regex": format!("unit (?P<value>{unit})"), "label": "UNIT"},
                {"regex": "ward [a-z]+", "label": "WARD"}
            ]}}},
            "replace": {
                "CHART": {"with": "pattern", "match": r"QX(?P<value>\d{6})", "generate": r"\d{6}"},
                "UNIT": {"with": "pattern", "generate": "[A-F]{8}"},
                "WARD": {"with": "token", "token": "[site 47]"}
            }
        })
    };
    repo.write("map.json", &json!({"118833": "204791"}).to_string());
    repo.workflow("workflow.yaml", workflow("47"));
    repo.write("note.md", "QX204791 and QX118833 in unit 47, ward birch.\n");
    let out = replace_files(&repo, &["note.md"]);
    let first = repo.map();
    let chart = &first["118833"];
    assert!(!chart.contains("47"), "{chart}");
    assert_eq!(first["204791"], *chart);
    // A token is the workflow's to choose, so it stays and its number is reported.
    assert_eq!(first["ward birch"], "[site 47]");
    assert_exit(&out, 1);
    let rows = remaining(&out);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["value"], "[replaced]");
    assert_eq!(
        repo.read("note.md"),
        format!(
            "QX{chart} and QX{chart} in unit {}, [site 47].\n",
            first["47"]
        )
    );

    let part = &chart[2..4];
    repo.workflow("workflow.yaml", workflow(part));
    repo.write(
        "later.md",
        &format!("QX{chart} QX204791 QX118833 unit {part}\n"),
    );
    assert_exit(&replace_files(&repo, &["later.md"]), 0);
    let map = repo.map();
    let second = &map["118833"];
    assert!(!second.contains("47") && !second.contains(part), "{second}");
    assert_eq!((&map["204791"], &map[chart]), (second, second));
    assert_eq!(
        repo.read("later.md"),
        format!("QX{second} QX{second} QX{second} unit {}\n", map[part])
    );
}

#[test]
fn a_superseded_name_keeps_its_other_word_and_follows_a_redrawn_fake() {
    // The first name drawn for the family is the one the house rule labels.
    let repo = labelling_repo("Fenwick,Holloway", "Fenwick left");
    repo.write(
        "map.json",
        &json!({"Tamar Smithers": "Kai Everleigh", "Tamar": "Kai", "Smithers": "Everleigh"})
            .to_string(),
    );
    repo.write("known.txt", "Eve\n");
    repo.write(
        "note.md",
        "Eve met Kai Everleigh. Everleigh, Kai spells it k a i. Smithers left.\n",
    );
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "--known-values",
        "known.txt",
        "note.md",
    ]);
    assert_exit(&out, 0);
    let map = repo.map();
    assert_eq!(
        map,
        map_of(&[
            ("Eve", &map["Eve"]),
            ("Tamar", "Kai"),
            ("Smithers", "Holloway"),
            ("Everleigh", "Holloway"),
            ("Tamar Smithers", "Kai Holloway"),
        ])
    );
    assert_eq!(
        repo.read("note.md"),
        format!(
            "{} met Kai Holloway. Holloway, Kai spells it k a i. Holloway left.\n",
            map["Eve"]
        )
    );
}

#[test]
fn a_fake_no_nearby_draw_can_free_of_a_real_value_is_drawn_wider_or_kept_and_held() {
    let run = |reals: &str, fakes: Value| {
        let repo = repo_before_47();
        repo.write("map.json", &fakes.to_string());
        repo.write("known.txt", &reals.replace(' ', "\n"));
        repo.write("note.md", &format!("Known: {reals}.\n"));
        let out = repo.cli(&[
            "replace",
            "--workflow",
            "workflow.yaml",
            "--replacement-map",
            "map.json",
            "--known-values",
            "known.txt",
            "note.md",
        ]);
        (repo, out)
    };

    // Every year near the date begins with one of these, and every fictional number holds 555.
    let (repo, out) = run(
        "19 20 555",
        json!({"1984-03-09": "1981-06-12", "(415) 732-9981": "(213) 555-0147"}),
    );
    assert_exit(&out, 0);
    let map = repo.map();
    let (date, phone) = (&map["1984-03-09"], &map["(415) 732-9981"]);
    let shape = |shape: &str, text: &str| regex::Regex::new(shape).unwrap().is_match(text);
    assert!(shape(r"^\d{4}-\d{2}-\d{2}$", date), "{date}");
    assert!(shape(r"^\(\d{3}\) \d{3}-\d{4}$", phone), "{phone}");
    repo.write("note.md", "Born June 12, 1981, call 213.555.0147.\n");
    assert_exit(&replace_files(&repo, &["note.md"]), 0);
    assert_exit(&final_check(&repo, "plain.yaml", "note.md"), 0);

    // With every digit real, no number is free of one: the fake stays, and is held as before.
    let fake = "(213) 555-0147";
    let (repo, _) = run("0 1 2 3 4 5 6 7 8 9", json!({"(415) 732-9981": fake}));
    let map = repo.map();
    assert_eq!(map["(415) 732-9981"], fake);
    assert!(!map.contains_key(fake), "{map:?}");
    repo.write("note.md", &format!("Call {fake}.\n"));
    let out = final_check(&repo, "plain.yaml", "note.md");
    assert_exit(&out, 1);
    let held = remaining(&out);
    let held = held
        .iter()
        .filter(|row| row["source"].as_str().unwrap().ends_with("note.md"));
    assert_eq!(held.count(), 10);
}

#[test]
fn a_fake_holds_a_value_in_any_form_either_is_written_in_but_no_word_only_spells_one() {
    // The value that joins, the mapped fake, and whether the fake holds it.
    for (joins, real, fake, held) in [
        // Only where a country code is written: `+12135550116`.
        ("121", "(415) 732-9981", "(213) 555-0116", true),
        ("(602) 733-4710", "ZT-1", "KD-6027334710", true),
        ("1979-07-04", "ZT-1", "KD-19790704", true),
        (
            "12 Elm Court, Northfold",
            "9 Oak Road",
            "12 Elm Court",
            true,
        ),
        ("26", "k.moss@mailbox.net", "kira@ward26.test", true),
        ("May", "1984-03-09", "1981-05-12", true),
        // `seven` said aloud, an initial, and the domain every fake address has.
        ("Eve", "(415) 732-9981", "(307) 555-0117", false),
        ("J", "Tamar", "Jory", false),
        ("Ample", "k.moss@mailbox.net", "kira9@example.com", false),
    ] {
        let repo = Repo::new();
        repo.workflow("workflow.yaml", map_only());
        repo.write("map.json", &json!({real: fake}).to_string());
        repo.write("known.txt", joins);
        repo.write("note.md", &format!("{joins}\n"));
        replace_note(&repo);
        let map = repo.map();
        assert!(map.contains_key(joins), "{joins}: {map:?}");
        assert_eq!(map[real] != fake, held, "{joins} in {fake}: {map:?}");
        assert_eq!(
            map.get(fake),
            held.then_some(&map[real]),
            "{joins}: {map:?}"
        );
    }
}

#[test]
fn a_value_added_to_the_map_between_runs_supersedes_a_fake_holding_its_first_line() {
    let repo = Repo::new();
    repo.workflow("workflow.yaml", map_only());
    let joins = "Elm Court\nNorthfold";
    repo.write(
        "map.json",
        &json!({"Oak Road": "Old Elm Court", joins: "Ash Lane\nSouthmere"}).to_string(),
    );
    repo.write("note.md", "Seen at Old Elm Court.\n");
    assert_exit(&replace_files(&repo, &["note.md"]), 0);
    let map = repo.map();
    let fake = &map["Oak Road"];
    assert!(!fake.contains("Elm Court"), "{fake}");
    assert_eq!(map["Old Elm Court"], *fake);
    assert_eq!(map[joins], "Ash Lane\nSouthmere");
    assert_eq!(repo.read("note.md"), format!("Seen at {fake}.\n"));
}

/// A workflow of one `known-values` step per entry of `steps`, each with its settings.
fn known_values_workflow(steps: Value) -> Value {
    let steps: serde_json::Map<String, Value> = steps
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, with)| (id.clone(), json!({"uses": "known-values", "with": with})))
        .collect();
    json!({"schema_version": 1, "steps": steps})
}
/// Where a scan of `path` finds each value, and the value, every one a known value.
fn known_in(repo: &Repo, workflow: &str, path: &str, flags: &[&str]) -> Vec<(u64, String)> {
    let args = ["scan", "--workflow", workflow, "--format", "json", path];
    let out = repo.cli(&[&args[..], flags].concat());
    let found: Vec<(u64, String)> = stdout(&out)
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row.get("summary").is_none())
        .map(|row| {
            assert_eq!(row["label"], "KNOWN_VALUE", "{row}");
            assert_eq!(row["plugin"], "known-values", "{row}");
            assert_eq!(row["score"], 1.0, "{row}");
            let value = row["value"].as_str().unwrap().to_owned();
            (row["start"].as_u64().unwrap(), value)
        })
        .collect();
    assert_exit(&out, i32::from(!found.is_empty()));
    found
}
/// The values `found`, without where.
fn values_of(found: &[(u64, String)]) -> Vec<&str> {
    found.iter().map(|(_, value)| value.as_str()).collect()
}

#[test]
fn one_workflow_checks_one_list_anywhere_and_another_only_as_whole_words() {
    let repo = Repo::new();
    repo.write("lists/anywhere.txt", "Marisol\nQuill id\n");
    repo.write("lists/halves.txt", "id\n\nna na\n");
    repo.workflow(
        "workflow.yaml",
        known_values_workflow(json!({
            "values": {"file": "lists/anywhere.txt"},
            "halves": {"file": "lists/halves.txt", "whole_words": true},
        })),
    );
    for (text, expected) in [
        ("Her id, ID.", vec![(4, "id"), (8, "ID")]),
        ("A valid identity, provided.", vec![]),
        // A mark ends a word, an accent written after its letter does not.
        ("user_id id-card", vec![(5, "id"), (8, "id")]),
        ("id\u{301}e", vec![]),
        (
            "xmarisolx and Marisol",
            vec![(1, "marisol"), (14, "Marisol")],
        ),
        ("Quill id", vec![(0, "Quill id"), (6, "id")]),
        ("Quill idea", vec![(0, "Quill id")]),
        // The first occurrence starts inside a word, the one that overlaps it does not.
        ("bana na na", vec![(5, "na na")]),
        // The `n` of an escaped line break is no part of the word after it.
        (r#"{"note": "Quill\nid, valid"}"#, vec![(17, "id")]),
    ] {
        repo.write("note.md", text);
        let expected: Vec<(u64, String)> = expected
            .into_iter()
            .map(|(start, value)| (start, value.to_owned()))
            .collect();
        assert_eq!(
            known_in(&repo, "workflow.yaml", "note.md", &[]),
            expected,
            "{text}"
        );
    }

    // Without a list of its own, a step checks the values the run is given, which are found
    // anywhere whatever its settings.
    repo.workflow(
        "given.yaml",
        known_values_workflow(json!({"given": {"whole_words": true, "forms": true}})),
    );
    repo.write("note.md", "xmarisolx, m a r i s o l\n");
    assert_eq!(
        values_of(&known_in(
            &repo,
            "given.yaml",
            "note.md",
            &["--known-values", "lists/anywhere.txt"]
        )),
        ["marisol", "m a r i s o l"]
    );
}

#[test]
fn a_known_value_is_found_across_a_line_break_under_every_setting() {
    let repo = Repo::new();
    repo.write("list.txt", "Odile Quill id\n");
    let text = "Seen: Odile Quill\nid today, Odile\r\nQuill  id.\n";
    repo.write("note.md", text);
    for with in [
        json!({"file": "list.txt"}),
        json!({"file": "list.txt", "whole_words": true}),
        json!({"file": "list.txt", "forms": true}),
        json!({"file": "list.txt", "forms": true, "whole_words": true}),
    ] {
        repo.workflow(
            "workflow.yaml",
            known_values_workflow(json!({"known": with})),
        );
        let found = known_in(&repo, "workflow.yaml", "note.md", &[]);
        assert_eq!(
            values_of(&found),
            ["Odile Quill\nid", "Odile\r\nQuill  id"],
            "{with}"
        );
    }
}

#[test]
fn whole_word_values_are_found_in_every_form_and_no_policy_or_ignore_silences_one() {
    let repo = Repo::new();
    repo.write("list.txt", "(415) 555-0177\n1980-03-05\n48213\nOdile\n");
    let policy = json!({"min_score": 2.0, "labels": ["OTHER"], "drop_labels": ["KNOWN_VALUE"]});
    let with = json!({"file": "list.txt", "whole_words": true, "forms": true});
    repo.workflow(
        "workflow.yaml",
        json!({"schema_version": 1, "steps": {
            "known": {"uses": "known-values", "with": with, "policy": policy},
        }}),
    );
    repo.write(
        ".oneanonymizer-ignore.yaml",
        "schema_version: 1\nignores: [{pattern: '.*', reason: synthetic}]\n",
    );
    let forms = [
        "(415) 555-0177",
        "415.555.0177",
        "4155550177",
        "four one five, five five five, zero one seven seven",
        "March 5th, 1980",
        "03/05/1980",
        "19800305",
        "48213",
        "482 13",
        "ODILE",
        "o d i l e",
    ];
    let lines: String = forms.iter().map(|form| format!("Got {form}.\n")).collect();
    repo.write("note.md", &lines);
    let found = known_in(&repo, "workflow.yaml", "note.md", &[]);
    for form in forms {
        assert!(values_of(&found).contains(&form), "{form}: {found:?}");
    }
    // The same characters inside longer words, which the step finds without the setting.
    repo.write("inside.md", "Q4155550177 X03/05/1980Z a48213b Odilette\n");
    assert_eq!(known_in(&repo, "workflow.yaml", "inside.md", &[]), []);
    repo.workflow(
        "anywhere.yaml",
        known_values_workflow(json!({"known": {"file": "list.txt", "forms": true}})),
    );
    assert_eq!(
        values_of(&known_in(&repo, "anywhere.yaml", "inside.md", &[])),
        ["4155550177", "03/05/1980", "48213", "Odile"]
    );
}

#[test]
fn replace_rewrites_whole_word_values_only_as_words_and_the_final_check_agrees() {
    let repo = Repo::new();
    repo.write("anywhere.txt", "Quill id\n");
    repo.write("halves.txt", "id\n48213\nOdile Id\n");
    let listed = |whole_words: bool| {
        known_values_workflow(json!({
            "values": {"file": "anywhere.txt"},
            "halves": {"file": "halves.txt", "whole_words": whole_words},
        }))
    };
    repo.workflow("workflow.yaml", listed(true));
    // A fake that holds `id` inside a word holds no whole-word value, so it stays.
    repo.write("map.json", &json!({"Marta": "David"}).to_string());
    repo.write("record.json", r#"{"note": "Marta\nid is valid"}"#);
    repo.write(
        "note.md",
        "Quill\nid: her id is valid, a48213b, not 48213. Odile Id provided it.\n",
    );
    assert_exit(&replace_files(&repo, &["note.md", "record.json"]), 0);
    let map = repo.map();
    let (id, digits) = (&map["id"], &map["48213"]);
    assert_eq!(map["Marta"], "David");
    assert_ne!(id, "id");
    assert_eq!(
        repo.read("record.json"),
        format!(r#"{{"note": "David\n{id} is valid"}}"#)
    );
    let note = repo.read("note.md");
    let rest = format!(
        ": her {id} is valid, a48213b, not {digits}. {} provided it.\n",
        map["Odile Id"]
    );
    assert!(note.ends_with(&rest), "{note} {map:?}");
    assert!(!note.contains("Quill"), "{note}");

    // The map now holds `id` as real, which the workflow says counts only as a word.
    let map_flags = ["--replacement-map", "map.json"];
    let check = |workflow: &str, flags: &[&str]| known_in(&repo, workflow, "note.md", flags);
    assert_eq!(check("workflow.yaml", &map_flags), []);
    let before = repo.read("map.json");
    assert_exit(&replace_files(&repo, &["note.md", "record.json"]), 0);
    assert_eq!(repo.read("note.md"), note);
    assert_eq!(repo.read("map.json"), before);
    // Any other list that holds it, and a workflow without the setting, still find it anywhere.
    repo.write("known.txt", "id\n");
    let given = [&map_flags[..], &["--known-values", "known.txt"]].concat();
    let held = check("workflow.yaml", &given);
    assert!(values_of(&held).contains(&"id"), "{held:?}");
    repo.workflow("anywhere.yaml", listed(false));
    let held = check("anywhere.yaml", &map_flags);
    assert!(values_of(&held).contains(&"id"), "{held:?}");
    assert!(values_of(&held).contains(&"48213"), "{held:?}");
}

#[test]
fn an_original_the_map_holds_counts_as_the_lists_that_hold_it_say() {
    let repo = Repo::new();
    repo.write("anywhere.txt", "Marisol\nzed\n");
    repo.write("halves.txt", "id\nzed\nOdile Vance\n");
    repo.workflow(
        "workflow.yaml",
        known_values_workflow(json!({
            "values": {"file": "anywhere.txt"},
            "halves": {"file": "halves.txt", "whole_words": true},
        })),
    );
    // No list holds `Tovah`, which an earlier run recorded.
    repo.write("map.json", &json!({"Tovah": "Blair"}).to_string());
    repo.write("note.md", "Her id, zed, Marisol, Odile Vance, Tovah.\n");
    assert_exit(&replace_files(&repo, &["note.md"]), 0);
    let map = repo.map();
    for real in ["id", "zed", "Marisol", "Odile", "Vance", "Tovah"] {
        assert!(map.contains_key(real), "{real}: {map:?}");
    }

    let scan = |text: &str| {
        repo.write("later.md", text);
        let flags = ["--replacement-map", "map.json"];
        known_in(&repo, "workflow.yaml", "later.md", &flags)
    };
    let found = scan("An id, zed, Marisol, Odile, Tovah.\n");
    assert_eq!(
        values_of(&found),
        ["id", "zed", "Marisol", "Odile", "Tovah"]
    );
    // `zed` is on both lists, so it counts anywhere.
    let found = scan("valid xzedx xMarisolx Odilette xTovahx\n");
    assert_eq!(values_of(&found), ["zed", "Marisol", "Tovah"]);
}

#[test]
fn a_step_list_loads_as_its_schema_says_and_one_that_cannot_be_read_fails_the_run() {
    let repo = Repo::new();
    repo.write("list.txt", "id\n");
    repo.write("note.md", "Her id.\n");
    let schema = sdk::schema();
    let validator = jsonschema::validator_for(&schema["workflow"]).unwrap();
    for (with, loads) in [
        (json!({}), true),
        (json!({"whole_words": true}), true),
        (json!({"file": "list.txt"}), true),
        (
            json!({"file": "list.txt", "whole_words": true, "forms": true}),
            true,
        ),
        (json!({"whole_words": "yes"}), false),
        (json!({"file": ["list.txt"]}), false),
        (json!({"list": "list.txt"}), false),
    ] {
        let workflow = known_values_workflow(json!({"known": with}));
        assert_eq!(validator.is_valid(&workflow), loads, "schema: {workflow}");
        repo.workflow("workflow.yaml", workflow);
        let out = repo.cli(&["workflow", "validate", "workflow.yaml"]);
        assert_exit(&out, if loads { 0 } else { 2 });
    }
    // Another detector's settings are its own.
    let other = json!({"schema_version": 1, "steps": {"other": {"uses": "patterns", "with": {"values": []}}}});
    assert!(validator.is_valid(&other));

    repo.workflow(
        "workflow.yaml",
        known_values_workflow(json!({"known": {"file": "absent.txt", "whole_words": true}})),
    );
    for command in ["scan", "replace"] {
        let out = repo.cli(&[command, "--workflow", "workflow.yaml", "note.md"]);
        assert_exit(&out, 2);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("reading known values"), "{stderr}");
        assert!(stderr.contains("absent.txt"), "{stderr}");
    }
    assert_eq!(repo.read("note.md"), "Her id.\n");
}

/// Write one reviewed entry for `value`, with `selectors` beside it.
fn ignore_value(repo: &Repo, value: &str, selectors: Value) {
    let mut entry = json!({"value": value, "reason": "test data"});
    let fields = selectors.as_object().unwrap().clone();
    entry.as_object_mut().unwrap().extend(fields);
    let file = json!({"schema_version": 1, "ignores": [entry]});
    repo.write(".oneanonymizer-ignore.yaml", &file.to_string());
}
/// The findings a `--format json` run printed, each its source, label and value.
fn reported(out: &Output) -> Vec<(String, String, String)> {
    let field = |row: &Value, key: &str| row[key].as_str().unwrap().to_owned();
    remaining(out)
        .iter()
        .map(|row| {
            (
                field(row, "source"),
                field(row, "label"),
                field(row, "value"),
            )
        })
        .collect()
}
fn run_json(repo: &Repo, command: &str, flags: &[&str], paths: &[&str]) -> Output {
    let args = [command, "--workflow", "workflow.yaml", "--format", "json"];
    repo.cli(&[&args[..], flags, paths].concat())
}
fn values_in(out: &Output) -> Vec<String> {
    reported(out)
        .into_iter()
        .map(|(_, _, value)| value)
        .collect()
}

/// Where a run is told of its known values.
#[derive(Debug, Clone, Copy)]
enum Held {
    KnownValues,
    StepList,
    Map,
}
impl Held {
    /// Write what holds `values`, and give the flags a run needs beside the map's.
    fn write(self, repo: &Repo, values: &[(&str, &str)]) -> &'static [&'static str] {
        let list: String = values.iter().map(|(real, _)| format!("{real}\n")).collect();
        let _ = std::fs::remove_file(repo.root().join("map.json"));
        repo.write("known.txt", &list);
        let steps = match self {
            Self::StepList => json!({"mine": {"file": "known.txt"}}),
            Self::KnownValues | Self::Map => json!({}),
        };
        repo.workflow("workflow.yaml", known_values_workflow(steps));
        match self {
            Self::KnownValues => &["--known-values", "known.txt"],
            Self::StepList => &[],
            Self::Map => {
                repo.write("map.json", &json!(map_of(values)).to_string());
                &[]
            }
        }
    }
    fn scan(self, repo: &Repo, flags: &[&str], paths: &[&str]) -> Output {
        let map: &[&str] = match self {
            Self::Map => &MAP_FLAGS,
            Self::KnownValues | Self::StepList => &[],
        };
        run_json(repo, "scan", &[flags, map].concat(), paths)
    }
}
const MAP_FLAGS: [&str; 2] = ["--replacement-map", "map.json"];

#[test]
fn an_entry_silences_a_known_value_only_when_it_says_known() {
    let repo = Repo::new();
    let note = "Faye called. f a y e, FAYE. Then Faye Cresswell left.\n";
    let values = [("Faye", "Juno"), ("Faye Cresswell", "Juno Upton")];
    for held in [Held::KnownValues, Held::StepList, Held::Map] {
        // Without `known`, and with it off, the entry silences nothing.
        for selectors in [json!({}), json!({"known": false})] {
            let flags = held.write(&repo, &values);
            ignore_value(&repo, "Faye", selectors);
            repo.write("note.md", note);
            let found = values_in(&held.scan(&repo, flags, &["note.md"]));
            for value in ["Faye", "FAYE", "Faye Cresswell"] {
                assert!(
                    found.iter().any(|f| f == value),
                    "{held:?} {value}: {found:?}"
                );
            }
            let flags = [flags, &MAP_FLAGS].concat();
            assert_exit(&run_json(&repo, "replace", &flags, &["note.md"]), 0);
            assert!(!repo.read("note.md").to_lowercase().contains("faye"));
            assert!(repo.map().contains_key("Faye"), "{held:?}");
        }

        let flags = held.write(&repo, &values);
        ignore_value(&repo, "faye", json!({"known": true}));
        repo.write("note.md", note);
        let out = held.scan(&repo, flags, &["note.md"]);
        assert_exit(&out, 1);
        assert_eq!(values_in(&out), ["Faye Cresswell"], "{held:?}");

        let before = match held {
            Held::Map => repo.map(),
            Held::KnownValues | Held::StepList => BTreeMap::new(),
        };
        let flags = [flags, &MAP_FLAGS].concat();
        assert_exit(&run_json(&repo, "replace", &flags, &["note.md"]), 0);
        let map = repo.map();
        assert_eq!(map.get("Faye"), before.get("Faye"), "{held:?}");
        let expected = note.replace("Faye Cresswell", &map["Faye Cresswell"]);
        assert_eq!(repo.read("note.md"), expected, "{held:?}");

        // A scan given the map the run wrote agrees, and a second run changes nothing.
        assert_exit(&run_json(&repo, "scan", &flags, &["note.md"]), 0);
        assert_exit(&run_json(&repo, "replace", &flags, &["note.md"]), 0);
        assert_eq!(repo.read("note.md"), expected, "{held:?}");
        assert_eq!(repo.map(), map, "{held:?}");
    }
}

#[test]
fn an_exempted_name_silences_no_other_known_value_inside_it() {
    let repo = Repo::new();
    let values = [
        ("Faye", "Juno"),
        ("Faye Cresswell", "Juno Upton"),
        ("Faye Cresswell Ovw", "Juno Upton Ellery"),
    ];
    let note = "Faye Cresswell met Faye Cresswell Ovw.\n";
    for held in [Held::KnownValues, Held::StepList, Held::Map] {
        let flags = held.write(&repo, &values);
        ignore_value(&repo, "Faye Cresswell", json!({"known": true}));
        repo.write("note.md", note);
        let out = held.scan(&repo, flags, &["note.md"]);
        let mut found = values_in(&out);
        found.sort();
        // `Faye` stands in both names; the exempted one is nowhere, even in the longer one.
        assert_eq!(found, ["Faye", "Faye", "Faye Cresswell Ovw"], "{held:?}");

        let flags = [flags, &MAP_FLAGS].concat();
        assert_exit(&run_json(&repo, "replace", &flags, &["note.md"]), 0);
        let map = repo.map();
        let kept = matches!(held, Held::Map);
        assert_eq!(map.contains_key("Faye Cresswell"), kept, "{held:?}");
        assert!(!map.contains_key("Cresswell"), "{held:?}: {map:?}");
        let expected = format!(
            "{} Cresswell met {}.\n",
            map["Faye"], map["Faye Cresswell Ovw"]
        );
        assert_eq!(repo.read("note.md"), expected, "{held:?}");
        assert_exit(&run_json(&repo, "scan", &flags, &["note.md"]), 0);
    }

    // Where no word of it is known, the exempted name is left as written beside the longer one,
    // whose replacement records no pair for the words the two share.
    let flags = [Held::KnownValues.write(&repo, &values[1..]), &MAP_FLAGS].concat();
    repo.write("note.md", note);
    assert_exit(&run_json(&repo, "replace", &flags, &["note.md"]), 0);
    let map = repo.map();
    assert_eq!(
        map.keys().collect::<Vec<_>>(),
        ["Faye Cresswell Ovw", "Ovw"]
    );
    let expected = format!("Faye Cresswell met {}.\n", map["Faye Cresswell Ovw"]);
    assert_eq!(repo.read("note.md"), expected);
    assert_exit(&run_json(&repo, "scan", &flags, &["note.md"]), 0);
}

#[test]
fn a_part_found_of_an_exempted_address_is_silenced_with_it() {
    let repo = Repo::new();
    let flags = Held::KnownValues.write(&repo, &[("12 Elm Street, Northfold", "")]);
    ignore_value(&repo, "12 Elm Street, Northfold", json!({"known": true}));
    repo.write(
        "note.md",
        "At 12 Elm Street, Northfold, or 12 Elm Street.\n",
    );
    assert_exit(&Held::KnownValues.scan(&repo, flags, &["note.md"]), 0);
}

#[test]
fn an_earlier_fake_that_is_exempted_gets_no_pair_when_it_is_drawn_again() {
    let repo = Repo::new();
    // `aye`, known now, is held by the fake an earlier text was written with.
    Held::Map.write(&repo, &[("Marta", "Faye"), ("aye", "Quinn")]);
    repo.write("note.md", "Marta and Faye.\n");
    ignore_value(&repo, "Faye", json!({"known": true}));
    assert_exit(&run_json(&repo, "replace", &MAP_FLAGS, &["note.md"]), 0);
    let map = repo.map();
    assert_ne!(map["Marta"], "Faye");
    assert!(!map.contains_key("Faye"), "{map:?}");
    assert_eq!(
        repo.read("note.md"),
        format!("{} and Faye.\n", map["Marta"])
    );
}

/// A workflow that knows `Faye`, and whose `patterns` step finds `Marta` as a PERSON.
fn selected_workflow() -> Value {
    json!({
        "schema_version": 1,
        "steps": {
            "known": {"uses": "known-values", "with": {"file": "known.txt"}},
            "people": {"uses": "patterns", "with": {"regexes": [
                {"regex": "Marta", "label": "PERSON"}
            ]}}
        },
        "replace": {"PERSON": {"with": "name"}}
    })
}
/// `path` as the command names a file it found in a directory: with the platform's own separator.
fn as_listed(path: &str) -> String {
    path.replace('/', std::path::MAIN_SEPARATOR_STR)
}
/// Whether an entry for `Faye` with `selectors` leaves it alone in each of `a/note.md` and
/// `b/note.md`, `scan` and `replace` agreeing.
#[track_caller]
fn assert_selected(selectors: Value, silenced: [bool; 2]) {
    let repo = Repo::new();
    repo.write("known.txt", "Faye\n");
    repo.workflow("workflow.yaml", selected_workflow());
    ignore_value(&repo, "Faye", selectors);
    let paths = ["a/note.md", "b/note.md"];
    for path in paths {
        repo.write(path, "Faye and Marta.\n");
    }
    let out = run_json(&repo, "scan", &[], &["a", "b"]);
    assert_exit(&out, 1);
    let found = reported(&out);
    for (path, silenced) in paths.into_iter().zip(silenced) {
        let known = (as_listed(path), "KNOWN_VALUE".into(), "Faye".into());
        assert_eq!(found.contains(&known), !silenced, "{path}: {found:?}");
    }
    assert_exit(&run_json(&repo, "replace", &MAP_FLAGS, &["a", "b"]), 0);
    let map = repo.map();
    assert_eq!(map.contains_key("Faye"), silenced != [true, true]);
    for (path, silenced) in paths.into_iter().zip(silenced) {
        let faye = if silenced { "Faye" } else { &map["Faye"] };
        let expected = format!("{faye} and {}.\n", map["Marta"]);
        assert_eq!(repo.read(path), expected, "{path}");
    }
}

#[test]
fn labels_restrict_an_entry_for_a_known_value() {
    assert_selected(json!({"known": true, "labels": ["KNOWN_VALUE"]}), [true; 2]);
    assert_selected(json!({"known": true, "labels": ["PERSON"]}), [false; 2]);
}

#[test]
fn plugins_restrict_an_entry_for_a_known_value() {
    assert_selected(
        json!({"known": true, "plugins": ["known-values"]}),
        [true; 2],
    );
    assert_selected(json!({"known": true, "plugins": ["patterns"]}), [false; 2]);
}

#[test]
fn paths_restrict_an_entry_for_a_known_value() {
    assert_selected(json!({"known": true, "paths": ["a/**"]}), [true, false]);
}

#[test]
fn an_entry_for_a_known_value_silences_a_detectors_finding_too() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {"people": {"uses": "patterns", "with": {"regexes": [
                {"regex": "Faye Cresswell|Faye|Marta", "label": "PERSON"},
                {"regex": "member QX-\\d{6}", "label": "MEMBER"}
            ]}}},
            "replace": {
                "PERSON": {"with": "name"},
                "MEMBER": {
                    "with": "pattern",
                    "match": "member QX-(?P<value>\\d{6})",
                    "generate": "9\\d{5}"
                }
            }
        }),
    );
    for selectors in [
        json!({"known": true}),
        json!({"known": true, "labels": ["PERSON"]}),
        json!({}),
    ] {
        ignore_value(&repo, "Faye", selectors);
        let _ = std::fs::remove_file(repo.root().join("map.json"));
        repo.write("note.md", "Faye and Marta.\n");
        let out = run_json(&repo, "scan", &[], &["note.md"]);
        assert_eq!(values_in(&out), ["Marta"]);
        assert_exit(&run_json(&repo, "replace", &MAP_FLAGS, &["note.md"]), 0);
        let map = repo.map();
        assert_eq!(map.keys().collect::<Vec<_>>(), ["Marta"]);
        assert_eq!(
            repo.read("note.md"),
            format!("Faye and {}.\n", map["Marta"])
        );
    }

    // A longer name that holds the value is replaced whole, and records no pair for it.
    for selectors in [
        json!({"known": true}),
        json!({"known": true, "labels": ["PERSON"]}),
    ] {
        ignore_value(&repo, "Faye", selectors);
        std::fs::remove_file(repo.root().join("map.json")).unwrap();
        repo.write("note.md", "Faye Cresswell, then Faye.\n");
        assert_exit(&run_json(&repo, "replace", &MAP_FLAGS, &["note.md"]), 0);
        let map = repo.map();
        assert_eq!(
            map.keys().collect::<Vec<_>>(),
            ["Cresswell", "Faye Cresswell"]
        );
        assert_eq!(
            repo.read("note.md"),
            format!("{}, then Faye.\n", map["Faye Cresswell"])
        );
    }

    // The part of a finding that its rule replaces is judged as the value it is.
    ignore_value(&repo, "123456", json!({"known": true}));
    std::fs::remove_file(repo.root().join("map.json")).unwrap();
    repo.write("note.md", "member QX-123456, member QX-654321.\n");
    let out = run_json(&repo, "scan", &[], &["note.md"]);
    assert_eq!(values_in(&out), ["member QX-654321"]);
    assert_exit(&run_json(&repo, "replace", &MAP_FLAGS, &["note.md"]), 0);
    let map = repo.map();
    assert_eq!(map.keys().collect::<Vec<_>>(), ["654321"]);
    let expected = format!("member QX-123456, member QX-{}.\n", map["654321"]);
    assert_eq!(repo.read("note.md"), expected);
}

#[test]
fn known_beside_a_pattern_is_refused_and_a_sync_keeps_it_beside_a_value() {
    let repo = Repo::new();
    let schema = sdk::schema();
    let validator = jsonschema::validator_for(&schema["ignore_file"]).unwrap();
    let entries = |repo: &Repo| -> Value {
        serde_saphyr::from_str(&repo.read(".oneanonymizer-ignore.yaml")).unwrap()
    };
    repo.workflow("workflow.yaml", known_values_workflow(json!({})));
    repo.write("note.md", "Faye.\n");
    let entry = json!({"pattern": "^Fa.e$", "reason": "test data", "known": true});
    let file = json!({"schema_version": 1, "ignores": [entry]});
    repo.write(".oneanonymizer-ignore.yaml", &file.to_string());
    assert!(!validator.is_valid(&entries(&repo)));
    for command in ["scan", "replace"] {
        let out = run_json(&repo, command, &[], &["note.md"]);
        assert_exit(&out, 2);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("^Fa.e$"), "{stderr}");
        assert!(stderr.contains("known: true"), "{stderr}");
    }
    ignore_value(&repo, "Faye", json!({"known": "yes"}));
    assert!(!validator.is_valid(&entries(&repo)));
    assert_exit(&run_json(&repo, "scan", &[], &["note.md"]), 2);

    let selectors = json!({"known": true, "labels": ["KNOWN_VALUE"], "paths": ["a/**"]});
    ignore_value(&repo, "Faye", selectors);
    let written = entries(&repo);
    assert!(validator.is_valid(&written));
    repo.write("map.json", &json!({"Marta": "Juno"}).to_string());
    let sync = ["ignores", "sync", "--replacement-map", "map.json"];
    assert_exit(&repo.cli(&sync), 0);
    let synced = entries(&repo);
    assert_eq!(synced["ignores"][0], written["ignores"][0]);
    let added = json!({"value": "Juno", "reason": "synthetic: replacement map"});
    assert_eq!(synced["ignores"].as_array().unwrap()[1..], [added]);
}

#[test]
fn replacements_are_listed_only_when_asked_for() {
    let repo = Repo::new();
    repo.workflow(
        "workflow.yaml",
        json!({
            "schema_version": 1,
            "steps": {
                "people": {"uses": "patterns", "with": {"regexes": [
                    {"regex": "Marta Ovw", "label": "PERSON"},
                    {"regex": "clinic \\w+", "label": "FACILITY"},
                    {"regex": "room \\d", "label": "ROOM"}
                ]}},
                "house": {"uses": "script", "with": {
                    "command": [python(), house_rule()],
                    "settings": {"markers": [{"text": "Bluebell", "replacement": "Foxglove"}]}
                }}
            },
            "replace": {"PERSON": {"with": "name"}, "ROOM": {"with": "remove"}}
        }),
    );
    repo.write("known.txt", "Odile\n");
    let flags = [&MAP_FLAGS[..], &["--known-values", "known.txt"]].concat();
    let write = || {
        repo.write("a/visit.md", "Odile met\nMarta Ovw, OVW in room 4.\n");
        repo.write(
            "b/visit.yaml",
            "at: Bluebell\nwho: Odile of clinic Quillmere\n",
        );
    };
    let paths = ["a/visit.md", "b/visit.yaml"];
    // One file each: a directory gives its files in whatever order the disk lists them.
    let directories = ["a", "b"];
    // The map this run writes decides every fake of the two compared after it.
    write();
    assert_exit(&run_json(&repo, "replace", &flags, &directories), 1);
    let map = repo.map();

    write();
    let plain = run_json(&repo, "replace", &flags, &directories);
    let rewritten = repo.snapshot(&paths);
    write();
    let asked = [&flags[..], &["--list-replacements"]].concat();
    let listed = run_json(&repo, "replace", &asked, &directories);
    assert_exit(&listed, 1);
    assert_eq!(repo.snapshot(&paths), rewritten);

    let printed = |out: &Output| -> Vec<Value> {
        stdout(out)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let (records, rest): (Vec<Value>, Vec<Value>) = printed(&listed)
        .into_iter()
        .partition(|row| row.get("replacement").is_some());
    let default = printed(&plain);
    assert_eq!(rest, default);
    // The finding with no rule, and the summary.
    assert_eq!(default.len(), 2, "{default:?}");
    assert_eq!(default[0]["label"], "FACILITY");
    let changed = paths.map(as_listed);
    assert_eq!(
        default[1],
        json!({"summary": {"findings": 1, "sources": 2, "replaced": 6, "changed": changed}})
    );

    let row = |source: &str, line: u64, original: &str, fake: &str, found: [&str; 2]| {
        json!({"replacement": {
            "source": as_listed(source), "line": line, "original": original,
            "fake": fake, "label": found[0], "plugin": found[1]
        }})
    };
    let (odile, marta, ovw) = (&map["Odile"], &map["Marta Ovw"], map["Ovw"].to_uppercase());
    let (known, person) = (["KNOWN_VALUE", "known-values"], ["PERSON", "patterns"]);
    assert_eq!(
        records,
        [
            row("a/visit.md", 1, "Odile", odile, known),
            row("a/visit.md", 2, "Marta Ovw", marta, person),
            row("a/visit.md", 2, "OVW", &ovw, person),
            row("a/visit.md", 2, "room 4", "", ["ROOM", "patterns"]),
            row(
                "b/visit.yaml",
                1,
                "Bluebell",
                "Foxglove",
                ["HOUSE", "script"]
            ),
            row("b/visit.yaml", 2, "Odile", odile, known),
        ]
    );
    let schema = sdk::schema();
    let validator = jsonschema::validator_for(&schema["replacement_record"]).unwrap();
    for record in &records {
        assert!(validator.is_valid(&record["replacement"]), "{record}");
    }

    // Values of one plain YAML scalar, which its new text makes a quoted one, are each listed
    // as written before escaping, though the summary counts the scalar as one place.
    let workflow = repo
        .read("workflow.yaml")
        .replace("Bluebell", "Harebell")
        .replace("Foxglove", r#"Fox: \"glove\""#);
    repo.write("workflow.yaml", &workflow);
    repo.write("quoted.yaml", "at: Harebell by Odile\n");
    let out = run_json(&repo, "replace", &asked, &["quoted.yaml"]);
    assert_exit(&out, 0);
    assert_eq!(
        repo.read("quoted.yaml"),
        format!("at: \"Fox: \\\"glove\\\" by {odile}\"\n")
    );
    let printed = printed(&out);
    let of = |row: &Value| {
        let record = &row["replacement"];
        json!([record["line"], record["original"], record["fake"]])
    };
    assert_eq!(printed.len(), 3, "{printed:?}");
    assert_eq!(of(&printed[0]), json!([1, "Harebell", "Fox: \"glove\""]));
    assert_eq!(of(&printed[1]), json!([1, "Odile", odile]));
    assert_eq!(printed[2]["summary"]["replaced"], 1);

    // Text output is for people, so the list is refused beside it before anything is written.
    write();
    let before = repo.snapshot(&paths);
    let args = [
        "replace",
        "--workflow",
        "workflow.yaml",
        "--list-replacements",
    ];
    let out = repo.cli(&[&args[..], &["notes"]].concat());
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("--format json"));
    assert_eq!(repo.snapshot(&paths), before);
}
// llmlint: ignore-end[binary_e2e_is_its_own_crate]
