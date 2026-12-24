//! The shipped plugins on text their model labels in pieces, on words it mistakes for names and
//! dates, and on the fakes `replace` writes.
#[path = "../../../testdata/support.rs"]
mod support;
use std::{collections::BTreeMap, path::Path};
use support::{Cli, Finding, assert_success};

struct Note {
    file: &'static str,
    text: &'static str,
    names: [&'static str; 2],
    /// The date and phone number beside the names.
    others: &'static [&'static str],
}
const NOTES: [Note; 4] = [
    Note {
        file: "larkspur.txt",
        text: "Pia Larkspur, born July 25th 1986, on 702 555 0125. Robin Keller saw me for Hand Follow Up.\n",
        names: ["Pia Larkspur", "Robin Keller"],
        others: &["July 25th 1986", "702 555 0125"],
    },
    Note {
        file: "marlowe.txt",
        text: "Cleo Marlowe, born July 25th 1986, on 702 555 0125. Robin Keller saw me for Hand Follow Up.\n",
        names: ["Cleo Marlowe", "Robin Keller"],
        others: &["July 25th 1986", "702 555 0125"],
    },
    // The `august` step masks this date, and the model then labels "Lev Upton, born" one name.
    Note {
        file: "upton.txt",
        text: "Lev Upton, born August 25th 1986, on 702 555 0125. Robin Keller saw me for Hand Follow Up.\n",
        names: ["Lev Upton", "Robin Keller"],
        others: &["August 25th 1986", "702 555 0125"],
    },
    Note {
        file: "zane.txt",
        text: "Thanks Zane, let me look. Robin Keller saw me for Hand Follow Up.\n",
        names: ["Zane", "Robin Keller"],
        others: &[],
    },
];
/// Added to the shipped clinical workflow: the masking step, and a rule for each label the
/// notes need replaced.
const AUGUST_AND_RULES: &str = r"  august:
    uses: patterns
    with:
      regexes: [{regex: 'August \d+th \d{4}', label: DATE}]
replace:
  PERSON: {with: name}
  PATIENT: {with: name}
  HCW: {with: name}
  DATE: {with: date}
  PHONE: {with: phone}
  ID: {with: pattern, generate: '[A-Z0-9]{9}'}
";
const TOOL_CALL: &str = r#"{"tool":"get_location","res":{"location":{"id":"loc_demo_clinic_01","name":"Demo Clinic Main Office","phone":"+15555550123"}}}"#;

fn within<'a>(findings: &'a [Finding], file: &str) -> Vec<&'a Finding> {
    findings
        .iter()
        .filter(|f| Path::new(&f.source).ends_with(file))
        .collect()
}

/// The journeys share one installation, whose packages and model weights are its slowest part.
#[test]
fn the_shipped_plugins_findings_are_whole_words_that_name_someone_and_never_accepted_fakes() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let plugins = support::plugin_directory(temp.path(), &["presidio", "stanford"]);
    let cli = Cli::new(support::built_cli(), &data, temp.path()).with_plugins(&plugins);
    assert_success(&cli.run(temp.path(), &["plugins", "install", "presidio", "stanford"]));
    let directory = |name: &str| {
        let directory = temp.path().join(name);
        std::fs::create_dir(&directory).unwrap();
        directory
    };
    let [notes, identifiers, calls, texts] =
        ["notes", "identifiers", "calls", "texts"].map(directory);
    std::thread::scope(|scope| {
        scope.spawn(|| names_and_identifiers_are_whole_words(&cli, &notes));
        scope.spawn(|| a_scan_accepts_the_fakes_replace_wrote(&cli, &identifiers));
        scope.spawn(|| timestamps_weekdays_titles_and_greetings_are_told_apart(&cli, &calls));
        scope.spawn(|| texts_and_files_name_only_the_people_in_them(&cli, &texts));
    });
}

fn read_map(directory: &Path) -> BTreeMap<String, String> {
    serde_json::from_value(support::read_json(&directory.join("map.json"))).unwrap()
}
/// `text` with each of `reals` written as the fake `map` holds for it.
#[track_caller]
fn with_fakes(text: &str, map: &BTreeMap<String, String>, reals: &[&str]) -> String {
    let mut expected = text.to_owned();
    for real in reals {
        let fake = map
            .get(*real)
            .unwrap_or_else(|| panic!("{real} has no fake in {map:?}"));
        assert!(!fake.trim().is_empty() && fake != real, "{real}: {fake}");
        assert!(text.contains(real), "{real} is planted");
        expected = expected.replace(real, fake);
    }
    expected
}

fn a_scan_accepts_the_fakes_replace_wrote(cli: &Cli, directory: &Path) {
    std::fs::write(
        directory.join("ids.yaml"),
        r#"schema_version: 1
steps:
  ids:
    uses: patterns
    with: {regexes: [{regex: '\bconv_(?P<value>[a-z0-9]+)', label: CONVERSATION_ID}]}
  stanford: {uses: stanford@1, needs: [ids]}
replace:
  CONVERSATION_ID: {with: pattern, generate: "[a-z0-9]{12}"}
  ID: {with: pattern, generate: "[A-Z0-9]{9}"}
"#,
    )
    .unwrap();
    let text = "conversation_id: conv_qrs123tuv456\n";
    std::fs::write(directory.join("id.txt"), text).unwrap();
    let workflow = ["--workflow", "ids.yaml", "--replacement-map", "map.json"];
    let replace = [&["replace"], &workflow[..], &["id.txt"]].concat();
    assert_success(&cli.run(directory, &replace));
    assert_eq!(
        std::fs::read_to_string(directory.join("id.txt")).unwrap(),
        with_fakes(text, &read_map(directory), &["qrs123tuv456"])
    );
    let ignores = directory.join("ignores.yaml");
    let ignores = ["--ignores-path", ignores.to_str().unwrap()];
    let sync = [
        &["ignores"],
        &ignores[..],
        &["sync", "--replacement-map", "map.json"],
    ]
    .concat();
    assert_success(&cli.run(directory, &sync));
    let scan = cli.scan(directory, &[&workflow[..], &ignores, &["id.txt"]].concat());
    assert_eq!(scan.code, Some(0), "{:?} {}", scan.findings, scan.stderr);
}

/// Files as short as the lines consumers reported, since the model labels a line by what stands
/// around it, each with the values found and replaced in it.
const CALLS: [(&str, &str, &[&str]); 6] = [
    (
        "zulu.txt",
        "time: '2026-07-14T15:00:00Z'\n",
        &["2026-07-14T15:00:00Z"],
    ),
    (
        "offset.txt",
        "start: 2026-08-19T09:30:00.123456+05:30\nend: 2026-09-21T16:45:10\n",
        &["2026-08-19T09:30:00.123456+05:30", "2026-09-21T16:45:10"],
    ),
    (
        "weekdays.txt",
        "- agent: Dr. Marsh sees new patients on Tuesdays and Thursdays.\n",
        &["Marsh"],
    ),
    (
        "dated.txt",
        "- agent: Dr. Halvorsen is in Tuesday, born July 25th 1986, back Thursdays.\n",
        &["Halvorsen", "July 25th 1986"],
    ),
    (
        "greeting.txt",
        "- caller: Hi, this is about my bill.\nDr. Vance\n",
        &[],
    ),
    (
        "caller.txt",
        "- agent: Dr. Vance sees you.\n- caller: Hi, this is about my bill.\n\
         - caller: Yeah, uh, Pia Larkspur is my name.\n",
        &["Pia Larkspur"],
    ),
];
fn timestamps_weekdays_titles_and_greetings_are_told_apart(cli: &Cli, directory: &Path) {
    std::fs::write(
        directory.join("calls.yaml"),
        r"schema_version: 1
steps:
  kept: {uses: patterns, with: {regexes: [{regex: Vance, label: KEEP}]}}
  presidio: {uses: presidio@1, needs: [kept]}
  stanford: {uses: stanford@1, needs: [kept, presidio]}
replace:
  KEEP: {with: keep}
  PATIENT: {with: name}
  HCW: {with: name}
  DATE: {with: date}
",
    )
    .unwrap();
    for (file, text, _) in CALLS {
        std::fs::write(directory.join(file), text).unwrap();
    }
    let mut args = vec!["--workflow", "calls.yaml"];
    args.extend(CALLS.map(|(file, _, _)| file));
    let scan = cli.scan(directory, &args);
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    for (file, _, reals) in CALLS {
        let found: Vec<&str> = within(&scan.findings, file)
            .iter()
            .map(|f| f.value.as_str())
            .collect();
        assert_eq!(found, reals, "{file}");
    }

    args.splice(0..0, ["replace", "--replacement-map", "map.json"]);
    // Success means the scan after replacing left no finding.
    assert_success(&cli.run(directory, &args));
    let map = read_map(directory);
    let mut recorded = vec!["Pia", "Larkspur"];
    let shape = |text: &str| text.replace(|c: char| c.is_ascii_digit(), "0");
    for (file, text, reals) in CALLS {
        let rewritten = std::fs::read_to_string(directory.join(file)).unwrap();
        assert_eq!(rewritten, with_fakes(text, &map, reals), "{file}");
        recorded.extend(reals);
        for timestamp in reals.iter().filter(|real| real.contains('T')) {
            assert_eq!(shape(&map[*timestamp]), shape(timestamp));
        }
    }
    recorded.sort_unstable();
    assert_eq!(map.keys().collect::<Vec<_>>(), recorded);
}

/// Each file with the people named in it and the dates said in it.
const TEXTS: [(&str, &str, &[&str], &[&str]); 4] = [
    (
        "guys.txt",
        "opening_verbatim: You guys called me but I couldn't pick up.\nask_wordings:\n  \
         - oh three, one three, ninety one.\n- speaker: caller\n  \
         text: You guys called me but I couldn't pick up.\n",
        &[],
        &["oh three, one three, ninety one"],
    ),
    (
        "lowercase.yaml",
        "- caller: yeah this is thaddeus vanhorne\n\
         - caller: my daughter marisela needs a refill\n- caller: its for joe\n",
        &["thaddeus vanhorne", "marisela", "joe"],
        &[],
    ),
    (
        "extension.yaml",
        "files:\n- file: blood-pressure-pills.yaml\n  turns:\n  \
         - caller: Hi, this is Elian Fairbank. I need a refill.\n",
        &["Elian Fairbank"],
        &[],
    ),
    (
        "keys.yaml",
        "name:\n  first: Elian\n  last: Fairbank\n",
        &["Elian", "Fairbank"],
        &[],
    ),
];
fn texts_and_files_name_only_the_people_in_them(cli: &Cli, directory: &Path) {
    std::fs::write(
        directory.join("texts.yaml"),
        r"schema_version: 1
steps:
  spoken: {uses: spoken}
  presidio: {uses: presidio@1, needs: [spoken]}
  stanford: {uses: stanford@1, needs: [spoken, presidio]}
replace:
  PATIENT: {with: name}
  HCW: {with: name}
  SPOKEN_DATE: {with: date}
",
    )
    .unwrap();
    for (file, text, _, _) in TEXTS {
        std::fs::write(directory.join(file), text).unwrap();
    }
    let mut args = vec!["--workflow", "texts.yaml"];
    args.extend(TEXTS.map(|(file, _, _, _)| file));
    let scan = cli.scan(directory, &args);
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    for (file, _, people, dates) in TEXTS {
        let found: Vec<&str> = within(&scan.findings, file)
            .iter()
            .map(|f| f.value.as_str())
            .collect();
        assert_eq!(found, [people, dates].concat(), "{file}");
    }

    args.splice(0..0, ["replace", "--replacement-map", "map.json"]);
    // Success means the scan after replacing left no finding.
    assert_success(&cli.run(directory, &args));
    let map = read_map(directory);
    for (file, text, people, dates) in TEXTS {
        let mut expected = with_fakes(text, &map, dates);
        for person in people {
            let fake = &map[*person];
            assert!(!fake.trim().is_empty(), "{person} has an empty fake");
            let fake = if person.starts_with(char::is_lowercase) {
                fake.to_lowercase()
            } else {
                fake.clone()
            };
            expected = expected.replace(person, &fake);
        }
        let rewritten = std::fs::read_to_string(directory.join(file)).unwrap();
        assert_eq!(rewritten, expected, "{file}");
    }
}

fn names_and_identifiers_are_whole_words(cli: &Cli, directory: &Path) {
    let shipped = std::fs::read_to_string(support::checkout().join("workflows/clinical.yaml"))
        .unwrap()
        .replace("\r\n", "\n");
    let needs = "needs: [presidio]";
    assert!(shipped.contains(needs), "{shipped}");
    std::fs::write(
        directory.join("workflow.yaml"),
        shipped.replace(needs, "needs: [presidio, august]") + AUGUST_AND_RULES,
    )
    .unwrap();
    for note in &NOTES {
        std::fs::write(directory.join(note.file), note.text).unwrap();
    }
    std::fs::write(directory.join("call.json"), TOOL_CALL).unwrap();
    let mut args = vec!["--workflow", "workflow.yaml", "call.json"];
    args.extend(NOTES.iter().map(|note| note.file));

    let scan = cli.scan(directory, &args);
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    for note in &NOTES {
        let names: Vec<&str> = within(&scan.findings, note.file)
            .iter()
            .filter(|f| ["PATIENT", "HCW"].contains(&f.label.as_str()))
            .map(|f| f.value.as_str())
            .collect();
        assert_eq!(names, note.names, "{}", note.file);
    }
    let call = within(&scan.findings, "call.json");
    assert!(!call.is_empty());
    assert!(
        call.iter()
            .all(|f| f.value.chars().any(char::is_alphanumeric)),
        "{call:?}"
    );

    args.extend(["--replacement-map", "map.json", "--format", "json"]);
    args.insert(0, "replace");
    let replaced = cli.run(directory, &args);
    let stdout = String::from_utf8_lossy(&replaced.stdout);
    // The clinic's name has no rule, so the tool call alone leaves findings.
    assert_eq!(replaced.status.code(), Some(1), "{stdout}");
    let left = support::findings(&stdout);
    assert_eq!(within(&left, "call.json").len(), left.len(), "{stdout}");
    assert!(left.iter().all(|f| f.label != "ID"), "{stdout}");
    assert!(!stdout.contains("found after replacing"), "{stdout}");

    let map = read_map(directory);
    for note in &NOTES {
        let reals = [&note.names[..], note.others].concat();
        let rewritten = std::fs::read_to_string(directory.join(note.file)).unwrap();
        assert_eq!(
            rewritten,
            with_fakes(note.text, &map, &reals),
            "{}",
            note.file
        );
    }
    let call = support::read_json(&directory.join("call.json"));
    assert_eq!(call["tool"], "get_location");
    let location = &call["res"]["location"];
    assert_eq!(location["id"], "loc_demo_clinic_01");
    assert_eq!(location["name"], "Demo Clinic Main Office");
    assert_eq!(location["phone"], map["+15555550123"].as_str());
}
