//! `presidio` then `stanford` on text whose names and identifiers the model labels in pieces.
#[path = "../../../testdata/support.rs"]
mod support;
use serde_json::json;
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
const TOOL_CALL: &str = r#"{"tool":"get_location","res":{"location":{"id":"loc_demo_clinic_01","name":"Demo Clinic Main Office","phone":"+15555550123"}}}"#;

fn within<'a>(findings: &'a [Finding], file: &str) -> Vec<&'a Finding> {
    findings
        .iter()
        .filter(|f| Path::new(&f.source).ends_with(file))
        .collect()
}

#[test]
fn names_and_identifiers_the_model_labels_in_pieces_are_handled_as_whole_words() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let plugins = support::plugin_directory(temp.path(), &["presidio", "stanford"]);
    let cli = Cli::new(support::built_cli(), &data, temp.path()).with_plugins(&plugins);
    assert_success(&cli.run(temp.path(), &["plugins", "install", "presidio", "stanford"]));
    let directory = temp.path().join("notes");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(
        directory.join("workflow.yaml"),
        json!({
            "schema_version": 1,
            "steps": {
                "presidio": {"uses": "presidio@1"},
                "august": {"uses": "patterns", "with": {"regexes": [
                    {"regex": r"August \d+th \d{4}", "label": "DATE"}
                ]}},
                "stanford": {"uses": "stanford@1", "needs": ["presidio", "august"]},
            },
            "replace": {
                "PERSON": {"with": "name"},
                "PATIENT": {"with": "name"},
                "HCW": {"with": "name"},
                "DATE": {"with": "date"},
                "PHONE": {"with": "phone"},
                "ID": {"with": "pattern", "generate": "[A-Z0-9]{9}"},
            }
        })
        .to_string(),
    )
    .unwrap();
    for note in &NOTES {
        std::fs::write(directory.join(note.file), note.text).unwrap();
    }
    std::fs::write(directory.join("call.json"), TOOL_CALL).unwrap();
    let mut args = vec!["--workflow", "workflow.yaml", "call.json"];
    args.extend(NOTES.iter().map(|note| note.file));

    let scan = cli.scan(&directory, &args);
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
    let replaced = cli.run(&directory, &args);
    let stdout = String::from_utf8_lossy(&replaced.stdout);
    // The clinic's name has no rule, so the tool call alone leaves findings.
    assert_eq!(replaced.status.code(), Some(1), "{stdout}");
    let left = support::findings(&stdout);
    assert_eq!(within(&left, "call.json").len(), left.len(), "{stdout}");
    assert!(left.iter().all(|f| f.label != "ID"), "{stdout}");
    assert!(!stdout.contains("found after replacing"), "{stdout}");

    let map: BTreeMap<String, String> =
        serde_json::from_value(support::read_json(&directory.join("map.json"))).unwrap();
    for note in &NOTES {
        let mut expected = note.text.to_owned();
        for real in note.names.iter().chain(note.others) {
            let fake = &map[*real];
            assert!(!fake.trim().is_empty() && fake != real, "{real}: {fake}");
            expected = expected.replace(real, fake);
        }
        let rewritten = std::fs::read_to_string(directory.join(note.file)).unwrap();
        assert_eq!(rewritten, expected, "{}", note.file);
    }
    let call = support::read_json(&directory.join("call.json"));
    assert_eq!(call["tool"], "get_location");
    let location = &call["res"]["location"];
    assert_eq!(location["id"], "loc_demo_clinic_01");
    assert_eq!(location["name"], "Demo Clinic Main Office");
    assert_eq!(location["phone"], map["+15555550123"].as_str());
}
