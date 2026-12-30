//! How many different values one replacement map gives fakes, through the SDK's `replace`.
use oneanonymizer as sdk;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use tempfile::TempDir;

const GIVEN_NAMES: &str = include_str!("../../../crates/oneanonymizer/names/given.txt");
const FAMILY_NAMES: &str = include_str!("../../../crates/oneanonymizer/names/family.txt");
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
const ORDINALS: [&str; 31] = [
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
    "twentieth",
    "twenty-first",
    "twenty-second",
    "twenty-third",
    "twenty-fourth",
    "twenty-fifth",
    "twenty-sixth",
    "twenty-seventh",
    "twenty-eighth",
    "twenty-ninth",
    "thirtieth",
    "thirty-first",
];
const TENS: [&str; 8] = [
    "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

/// One text and one map, whose values stand between `<` and `>` and are answered by `rule`.
struct Repo {
    temp: TempDir,
    rule: &'static str,
}
impl Repo {
    fn new(rule: &'static str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("plugins")).unwrap();
        let workflow = json!({
            "schema_version": 1,
            "steps": {"marked": {"uses": "patterns", "with": {"regexes": [
                {"regex": "<(?P<value>[^>\n]+)>", "label": "VALUE"}
            ]}}},
            "replace": {"VALUE": {"with": rule}}
        });
        std::fs::write(temp.path().join("workflow.yaml"), workflow.to_string()).unwrap();
        std::fs::write(temp.path().join("known.txt"), "").unwrap();
        Self { temp, rule }
    }
    fn root(&self) -> &Path {
        self.temp.path()
    }
    fn text(&self) -> String {
        std::fs::read_to_string(self.root().join("note.md")).unwrap()
    }
    fn map(&self) -> BTreeMap<String, String> {
        let map = std::fs::read_to_string(self.root().join("map.json")).unwrap();
        serde_json::from_str(&map).unwrap()
    }
    fn write_map(&self, map: &BTreeMap<String, String>) {
        let map = serde_json::to_string(map).unwrap();
        std::fs::write(self.root().join("map.json"), map).unwrap();
    }
    fn replace(&self) -> sdk::ReplaceResult {
        let flags: BTreeMap<String, Value> = BTreeMap::from([
            ("plugins.paths".into(), json!([self.root().join("plugins")])),
            ("plugins.data_dir".into(), json!(self.root().join("data"))),
        ]);
        let settings = sdk::config_show(self.root(), &flags).unwrap();
        let options = sdk::ReplaceOptions {
            workflow: "workflow.yaml".into(),
            replacement_map: Some("map.json".into()),
            input: sdk::ReplaceInput::Paths(vec!["note.md".into()]),
            known_values: vec!["known.txt".into()],
        };
        sdk::replace(self.root(), &settings, &options).unwrap()
    }
    /// Replace `text`, asserting that nothing is left for any reason. Gives the new text.
    #[track_caller]
    fn replace_all(&self, text: &str) -> String {
        std::fs::write(self.root().join("note.md"), text).unwrap();
        let left = self.replace().findings;
        let left: Vec<String> = left.iter().map(sdk::Remaining::message).collect();
        assert!(left.is_empty(), "{}: {left:?}", self.rule);
        self.text()
    }
    /// Replace the replaced text with the same map, asserting that nothing changes.
    #[track_caller]
    fn assert_settled(&self) {
        let (text, map) = (self.text(), self.map());
        let again = self.replace();
        assert_eq!((again.replaced, again.findings.len()), (0, 0));
        assert_eq!(self.text(), text);
        assert_eq!(self.map(), map);
    }
}
fn marked<'a>(values: impl IntoIterator<Item = &'a String>) -> String {
    let lines = values.into_iter().map(|value| format!("<{value}>\n"));
    lines.collect()
}
fn marks(text: &str) -> Vec<&str> {
    let lines = text.lines();
    lines.map(|l| &l[1..l.len() - 1]).collect()
}

/// `count` different invented words, each `index` spelled in syllables before one of `ends`,
/// that no fake is or holds.
fn invented(count: usize, ends: &[&str]) -> Vec<String> {
    const STARTS: [&str; 20] = [
        "Bup", "Cug", "Dif", "Fob", "Gup", "Hof", "Jub", "Kig", "Lub", "Mup", "Nug", "Pif", "Rop",
        "Sug", "Tup", "Vob", "Wug", "Yof", "Zug", "Zib",
    ];
    const MIDDLES: [&str; 20] = [
        "ab", "ock", "ud", "eff", "ig", "opp", "ush", "azz", "iv", "ek", "oob", "ung", "ax", "itz",
        "omp", "ubb", "eg", "isk", "owf", "ack",
    ];
    let word = |index: usize| {
        let (index, end) = (index / ends.len(), ends[index % ends.len()]);
        format!("{}{}{end}", STARTS[index % 20], MIDDLES[index / 20 % 20])
    };
    let words: Vec<String> = (0..count).map(word).collect();
    assert_eq!(words.iter().collect::<BTreeSet<_>>().len(), count);
    words
}
fn invented_given(count: usize) -> Vec<String> {
    invented(count, &["i", "u", "o", "ee", "ah", "ix", "oz", "ub"])
}
fn invented_family(count: usize) -> Vec<String> {
    invented(
        count,
        &["sby", "quist", "zak", "kopf", "nik", "vitz", "gupp", "dopp"],
    )
}
fn first(word: &str) -> &str {
    &word[..1]
}

#[test]
fn one_map_replaces_three_thousand_given_and_three_thousand_family_names() {
    let (given, family) = (invented_given(3000), invented_family(3000));
    let people: Vec<String> = given
        .iter()
        .zip(&family)
        .map(|(g, f)| format!("{g} {f}"))
        .collect();
    let repo = Repo::new("name");
    let text = repo.replace_all(&marked(&people));
    let map = repo.map();
    let reals: BTreeSet<String> = given
        .iter()
        .chain(&family)
        .map(|n| n.to_lowercase())
        .collect();
    assert_eq!(reals.len(), 6000);
    let mut fakes = BTreeSet::new();
    for real in given.iter().chain(&family) {
        let fake = map[real].to_lowercase();
        assert!(!fake.is_empty() && !reals.contains(&fake), "{real}: {fake}");
        assert!(fakes.insert(fake), "{real} shares {}", map[real]);
    }
    for (line, (given, family)) in marks(&text).iter().zip(given.iter().zip(&family)) {
        assert_eq!(*line, format!("{} {}", map[given], map[family]));
    }
    let text = text.to_lowercase();
    let mut words = text.split(|c: char| !c.is_alphabetic());
    assert!(!words.any(|word| reals.contains(word)));
    repo.assert_settled();
}

#[test]
fn a_name_with_an_initial_gets_its_persons_fake_with_an_initial() {
    let (given, family) = (invented_given(400), invented_family(400));
    let repo = Repo::new("name");
    let mut names: Vec<String> = Vec::new();
    // Written with an initial before the whole name, and for the second half with no whole name.
    for (index, (given, family)) in given.iter().zip(&family).enumerate() {
        names.push(format!("{given} {}.", first(family)));
        names.push(format!("{}. {family}", first(given)));
        if index < 200 {
            names.push(format!("{given} {family}"));
        }
    }
    let text = repo.replace_all(&marked(&names));
    let map = repo.map();
    let mut written = marks(&text).into_iter();
    let mut started = BTreeSet::new();
    for (index, (given, family)) in given.iter().zip(&family).enumerate() {
        let (given, family) = (&map[given], &map[family]);
        let (whole, last) = written.next().unwrap().rsplit_once(' ').unwrap();
        assert_eq!(whole, given);
        let (start, rest) = written.next().unwrap().split_once(' ').unwrap();
        assert_eq!(rest, family);
        for initial in [last, start] {
            let letter = initial.strip_suffix('.').unwrap();
            assert!(letter.len() == 1 && letter.chars().all(char::is_uppercase));
            started.insert(letter.to_owned());
        }
        if index < 200 {
            assert_eq!(last, format!("{}.", first(family)));
            assert_eq!(start, format!("{}.", first(given)));
            assert_eq!(written.next().unwrap(), format!("{given} {family}"));
        }
    }
    assert!(started.len() > 15, "{started:?}");
    repo.assert_settled();

    // A whole name learned later starts as its initials were written.
    let later: Vec<String> = given[200..300]
        .iter()
        .zip(&family[200..300])
        .map(|(given, family)| format!("{given} {}", family.replace("b", "bb") + "er"))
        .collect();
    let text = repo.replace_all(&marked(&later));
    let after = repo.map();
    for (line, (given, family)) in marks(&text)
        .iter()
        .zip(given[200..].iter().zip(&family[200..]))
    {
        let initial = &map[&format!("{given} {}.", first(family))];
        assert_eq!(
            *line.split(' ').next_back().unwrap().get(..1).unwrap(),
            initial[initial.len() - 2..initial.len() - 1],
            "{line} beside {initial}"
        );
    }
    assert!(map.iter().all(|(real, fake)| after.get(real) == Some(fake)));
    repo.assert_settled();
}
#[test]
fn an_initial_follows_each_form_its_name_is_written_in() {
    let repo = Repo::new("name");
    let text = repo.replace_all(
        "<Marla T.> <Marla Tovey> <Tovey, M.> <marla t.> <MARLA T.> <Marla T> <M. Tovey>\n\
         <Marla Kell> <Marla K.> <Orla Quen Bask> <Orla Q. Bask> <O. Bask> <orla i.>\n",
    );
    let map = repo.map();
    let fake = |name: &str| map[name].clone();
    let (marla, tovey, kell) = (fake("Marla"), fake("Tovey"), fake("Kell"));
    let (orla, quen, bask) = (fake("Orla"), fake("Quen"), fake("Bask"));
    let (m, t, k) = (first(&marla), first(&tovey), first(&kell));
    assert_ne!(t, k, "two people named Marla read as one");
    let i = &fake("orla i.")[orla.len() + 1..];
    assert_eq!(
        text,
        format!(
            "<{marla} {t}.> <{marla} {tovey}> <{tovey}, {m}.> <{} {}.> <{} {t}.> <{marla} {t}> \
             <{m}. {tovey}>\n<{marla} {kell}> <{marla} {k}.> <{orla} {quen} {bask}> \
             <{orla} {}. {bask}> <{}. {bask}> <{} {}>\n",
            marla.to_lowercase(),
            t.to_lowercase(),
            marla.to_uppercase(),
            first(&quen),
            first(&orla),
            orla.to_lowercase(),
            i.to_lowercase(),
        )
    );
    // No initial is a value of its own.
    assert!(map.keys().all(|real| real.trim_end_matches('.').len() > 1));
    repo.assert_settled();
}

#[test]
fn no_name_the_map_knows_as_real_is_drawn() {
    let supply = GIVEN_NAMES.lines().chain(FAMILY_NAMES.lines());
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    for (index, real) in supply.step_by(4).enumerate() {
        map.insert(real.into(), format!("KD-{index:05}"));
    }
    let repo = Repo::new("name");
    repo.write_map(&map);
    let people: Vec<String> = invented_given(400)
        .iter()
        .zip(invented_family(400))
        .map(|(given, family)| format!("{given} {family}"))
        .collect();
    let text = repo.replace_all(&marked(&people));
    let after = repo.map();
    assert!(map.iter().all(|(real, fake)| after.get(real) == Some(fake)));
    let drawn: Vec<&str> = marks(&text).iter().flat_map(|n| n.split(' ')).collect();
    assert_eq!(drawn.iter().collect::<BTreeSet<_>>().len(), 800);
    for fake in drawn {
        assert!(!map.contains_key(fake), "{fake} is real");
    }
}

#[test]
fn a_map_release_0_5_0_wrote_keeps_its_safe_pairs() {
    // As that release wrote it for `Marla Tovey`, `Marla T.`, `M. Tovey`, `Jorin K.`,
    // `B. Pellow`, `Orla Quen` and `Sable Ruck`.
    let before: BTreeMap<String, String> = [
        ("B.", "Cleo"),
        ("B. Pellow", "Cleo. Ivesdale"),
        ("Jorin", "Milo"),
        ("Jorin K.", "Milo Bellamy."),
        ("K.", "Bellamy"),
        ("M.", "Soren"),
        ("M. Tovey", "Soren. Dunmore"),
        ("Marla", "Tamsin"),
        ("Marla T.", "Tamsin Kestrel."),
        ("Marla Tovey", "Tamsin Dunmore"),
        ("Orla", "Nadia"),
        ("Orla Quen", "Nadia Thistlewood"),
        ("Pellow", "Ivesdale"),
        ("Quen", "Thistlewood"),
        ("Ruck", "Gallant"),
        ("Sable", "Opal"),
        ("Sable Ruck", "Opal Gallant"),
        ("T.", "Kestrel"),
        ("Tovey", "Dunmore"),
    ]
    .map(|(real, fake)| (real.to_owned(), fake.to_owned()))
    .into();
    let repo = Repo::new("name");
    repo.write_map(&before);
    // `Gallant` is a person now, and `Zubin Kvam`, `Marla K.` and `Orla Q.` are new, the last
    // with a fake that holds `T.`, which the map has as real.
    std::fs::write(repo.root().join("known.txt"), "Gallant\n").unwrap();
    let text = repo.replace_all(
        "Marla Tovey, Marla T., M. Tovey, Jorin K., B. Pellow and Sable Ruck.\n\
         <Gallant> <Zubin Kvam> <Marla K.> <Orla Q.>\n",
    );
    let map = repo.map();
    for (real, fake) in &before {
        if !fake.contains("Gallant") {
            assert_eq!(map.get(real), Some(fake), "{real}");
        }
    }
    let ruck = &map["Ruck"];
    let family = FAMILY_NAMES.lines().any(|name| name == ruck);
    assert!(family, "{ruck} is no family name");
    assert_eq!(map["Sable Ruck"], format!("Opal {ruck}"));
    let (gallant, zubin, kvam) = (&map["Gallant"], &map["Zubin"], &map["Kvam"]);
    for new in [ruck, gallant, zubin, kvam] {
        assert!(!before.values().any(|fake| fake == new), "{new}");
        assert!(!before.contains_key(new) && new != "Gallant", "{new}");
    }
    let distinct: BTreeSet<&String> = [ruck, gallant, zubin, kvam].into();
    assert_eq!(distinct.len(), 4);
    let marla_k = &map["Marla K."];
    assert!(marla_k.starts_with("Tamsin ") && marla_k.len() == "Tamsin X.".len());
    assert_eq!(
        text,
        format!(
            "Tamsin Dunmore, Tamsin Kestrel., Soren. Dunmore, Milo Bellamy., Cleo. Ivesdale and \
             Opal {ruck}.\n<{gallant}> <{zubin} {kvam}> <{marla_k}> <Nadia T.>\n"
        )
    );
    repo.assert_settled();
}

#[test]
fn the_contract_says_how_many_names_a_map_can_replace() {
    let contract = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/contract.md"),
    )
    .unwrap();
    let thousands = |names: &str| {
        let count = names.lines().count();
        format!("{},{:03}", count / 1000, count % 1000)
    };
    let said = format!(
        "{} given names and {} family names",
        thousands(GIVEN_NAMES),
        thousands(FAMILY_NAMES)
    );
    assert!(contract.contains(&said), "{said}");
}

/// How many different values of each kind one map must answer.
const VALUES: usize = 2000;

/// Replace the values `value` gives for the first [`VALUES`] numbers under `rule`, asserting
/// that each has a fake of its own, and that replacing again changes nothing.
#[track_caller]
fn assert_supplied(rule: &'static str, value: impl Fn(usize) -> String) {
    let values: Vec<String> = (0..VALUES).map(value).collect();
    let reals: BTreeSet<&String> = values.iter().collect();
    assert_eq!(reals.len(), VALUES);
    let repo = Repo::new(rule);
    let text = repo.replace_all(&marked(&values));
    let map = repo.map();
    assert_eq!(map.keys().collect::<BTreeSet<_>>(), reals);
    let fakes: BTreeSet<&String> = map.values().collect();
    assert_eq!(fakes.len(), VALUES, "two values share a fake");
    assert!(fakes.is_disjoint(&reals));
    for (written, real) in marks(&text).iter().zip(&values) {
        assert_eq!(*written, map[real], "{real}");
    }
    repo.assert_settled();
}
/// `index` spread over `0..modulus`, a prime, so that values look nothing like a sequence.
fn spread(index: usize, modulus: usize) -> usize {
    (index + 1) * 7_368_787 % modulus
}
fn said_digits(digits: &str) -> String {
    let words = digits.bytes().map(|digit| UNITS[usize::from(digit - b'0')]);
    words.collect::<Vec<_>>().join(" ")
}
fn below_hundred(n: usize) -> String {
    match (n / 10, n % 10) {
        (0 | 1, _) => UNITS[n].into(),
        (tens, 0) => TENS[tens - 2].into(),
        (tens, unit) => format!("{}-{}", TENS[tens - 2], UNITS[unit]),
    }
}
fn phone_digits(index: usize) -> String {
    let line = spread(index, 9973);
    format!("{}{}{line:04}", 210 + index % 700, 320 + index % 611)
}
/// A year, month and day from 1930 through 1998.
fn date(index: usize) -> (usize, usize, usize) {
    let day = spread(index, 23_003);
    (1930 + day / 336, 1 + day % 336 / 28, 1 + day % 28)
}
fn said_year(year: usize) -> String {
    format!("nineteen {}", below_hundred(year % 100))
}
fn said_date(year: usize, month: usize, day: usize) -> String {
    let (month, day) = (MONTHS[month - 1], ORDINALS[day - 1]);
    format!("{month} {day}, {}", said_year(year))
}
/// Six, eight or nine digits. Said aloud none can be read as a date, whose day is never `oh`.
fn digit_run(index: usize) -> String {
    let digits = format!("{}0{:04}", 6 + index % 4, spread(index, 9973));
    digits + ["", "73", "738"][index % 3]
}
/// An initial and a family name for each of the [`VALUES`] numbers.
fn mailboxes() -> Vec<(char, String)> {
    let names = invented_family(VALUES).into_iter();
    let initials = ('a'..='z').cycle();
    initials.zip(names.map(|n| n.to_lowercase())).collect()
}

#[test]
fn one_map_replaces_two_thousand_phone_numbers() {
    assert_supplied("phone", |index| {
        let digits = phone_digits(index);
        format!("({}) {}-{}", &digits[..3], &digits[3..6], &digits[6..])
    });
}
#[test]
fn one_map_replaces_two_thousand_phone_numbers_said_aloud() {
    assert_supplied("phone", |index| said_digits(&phone_digits(index)));
}
#[test]
fn one_map_replaces_two_thousand_dates() {
    assert_supplied("date", |index| {
        let (year, month, day) = date(index);
        format!("{year}-{month:02}-{day:02}")
    });
}
#[test]
fn one_map_replaces_two_thousand_dates_with_their_month_named() {
    assert_supplied("date", |index| {
        let (year, month, day) = date(index);
        format!("{} {day}, {year}", MONTHS[month - 1])
    });
}
#[test]
fn one_map_replaces_two_thousand_dates_said_aloud() {
    assert_supplied("date", |index| {
        let (year, month, day) = date(index);
        said_date(year, month, day)
    });
}
/// Consecutive days share the days around them, so the last of 2,000 finds all of those taken.
#[test]
fn a_date_said_aloud_has_a_fake_once_every_day_near_it_is_taken() {
    let real = said_date(1985, 7, 9);
    let mut taken = BTreeMap::new();
    for year in 1980..=1990 {
        for month in 1..=12 {
            for day in 1..=31 {
                let fake = said_date(year, month, day);
                if fake != real {
                    taken.insert(format!("Record{year}{month:02}{day:02}"), fake);
                }
            }
        }
    }
    let repo = Repo::new("date");
    repo.write_map(&taken);
    let text = repo.replace_all(&marked([&real]));
    let map = repo.map();
    let fake = &map[&real];
    assert_eq!(marks(&text), [fake]);
    assert_ne!(*fake, real);
    assert!(!taken.values().any(|other| other == fake), "{fake}");
    // It is a date said the same way: a month, an ordinal day, then a year in words.
    let (day, year) = fake.split_once(", ").unwrap();
    let (month, day) = day.split_once(' ').unwrap();
    assert!(MONTHS.contains(&month) && ORDINALS.contains(&day), "{fake}");
    assert!(
        ["nineteen", "twenty", "two thousand"]
            .iter()
            .any(|century| year.starts_with(century)),
        "{fake}"
    );
    repo.assert_settled();
}
#[test]
fn one_map_replaces_two_thousand_dates_said_digit_by_digit() {
    assert_supplied("date", |index| {
        let (year, month, day) = date(index);
        let (month, day) = (below_hundred(month), below_hundred(day));
        format!("{month} {day} {}", said_year(year))
    });
}
#[test]
fn one_map_replaces_two_thousand_runs_of_digits() {
    assert_supplied("digits", digit_run);
}
#[test]
fn one_map_replaces_two_thousand_runs_of_digits_said_aloud() {
    assert_supplied("digits", |index| said_digits(&digit_run(index)));
}
#[test]
fn one_map_replaces_two_thousand_email_addresses() {
    let mailboxes = mailboxes();
    assert_supplied("email", |index| {
        let (initial, name) = &mailboxes[index];
        format!("{initial}.{name}@mailbox.net")
    });
}
#[test]
fn one_map_replaces_two_thousand_email_addresses_said_aloud() {
    let mailboxes = mailboxes();
    assert_supplied("email", |index| {
        let (initial, name) = &mailboxes[index];
        format!("{initial} {name} at mailbox dot net")
    });
}
