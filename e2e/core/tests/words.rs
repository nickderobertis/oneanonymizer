//! Findings a plugin reports in pieces of words, made whole before `scan` or `replace` uses
//! them, and findings that are partial by design, kept exact.
// llmlint: ignore-block[binary_e2e_is_its_own_crate] Aligning spans is SDK logic driven through the built command, as replace.rs is, so an SDK-only change must reach these journeys in the shared fixture suite.
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

const MANIFEST: &str = r#"name = "pieces"
version = "1.0.0"
protocols = [1]
labels = ["PATIENT", "HCW", "HOSPITAL", "ID", "EXACT"]
spans = { PATIENT = "name", HCW = "name", HOSPITAL = "word", ID = "word" }
command = ["python", "adapter.py"]
[install]
python = "3.12"
requirements = []
"#;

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

/// A directory with the `pieces` plugin installed and no other settings within reach.
struct Repo {
    temp: TempDir,
}
impl Repo {
    fn new() -> Self {
        let repo = Self {
            temp: tempfile::tempdir().unwrap(),
        };
        let plugin = repo.root().join("plugins/pieces");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/fixture/adapter.py"),
            plugin.join("adapter.py"),
        )
        .unwrap();
        repo.write("plugins/pieces/oneanonymizer-plugin.toml", MANIFEST);
        assert_exit(&repo.cli(&["plugins", "install", "pieces"]), 0);
        repo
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
    /// A workflow whose `pieces` step reports each marker, with `policy`.
    fn workflow(&self, markers: &Value, policy: Value) {
        self.write(
            "workflow.yaml",
            &json!({
                "schema_version": 1,
                "steps": {"pieces": {"uses": "pieces", "with": {"markers": markers}, "policy": policy}},
                "replace": {
                    "PATIENT": {"with": "name"},
                    "HCW": {"with": "name"},
                    "ID": {"with": "pattern", "generate": "[0-9]{9}"},
                    "HOSPITAL": {"with": "token", "token": "site"},
                    "EXACT": {"with": "token", "token": "exactly"}
                }
            })
            .to_string(),
        );
    }
    fn cli(&self, args: &[&str]) -> Output {
        let path = |name: &str| self.root().join(name).to_string_lossy().into_owned();
        let mut command = Command::new(binary());
        command.current_dir(self.root()).args([
            "--plugins-paths",
            &path("plugins"),
            "--plugins-data-dir",
            &path("data"),
            "--plugins-timeout-secs",
            "10",
            "--privateterms-fallback-dir",
            &path("fallback"),
        ]);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ONEANONYMIZER_") {
                command.env_remove(key);
            }
        }
        command
            .args(args)
            .env("XDG_CONFIG_HOME", self.root().join("config"))
            .output()
            .unwrap()
    }
    /// The label and value of each finding `scan` prints for `path`.
    fn scan(&self, path: &str) -> Vec<(String, String)> {
        let out = self.cli(&[
            "scan",
            "--workflow",
            "workflow.yaml",
            path,
            "--format",
            "json",
        ]);
        assert_exit(&out, 1);
        rows(&out)
            .iter()
            .map(|row| (text(&row["label"]), text(&row["value"])))
            .collect()
    }
    fn replace(&self, paths: &[&str]) -> Output {
        let mut args = vec![
            "replace",
            "--workflow",
            "workflow.yaml",
            "--replacement-map",
            "map.json",
            "--format",
            "json",
        ];
        args.extend(paths);
        self.cli(&args)
    }
    fn map(&self) -> BTreeMap<String, String> {
        serde_json::from_str(&self.read("map.json")).unwrap()
    }
}
#[track_caller]
fn assert_exit(output: &Output, code: i32) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
/// The findings of a `--format json` run, without its summary.
fn rows(output: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row.get("summary").is_none())
        .collect()
}
fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}
/// A marker reporting the `piece` group of `pattern`.
fn piece(label: &str, pattern: &str) -> Value {
    json!({"label": label, "pattern": pattern})
}
fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(label, value)| (label.to_string(), value.to_string()))
        .collect()
}
/// `original` with each value in `replaced` written as the map's fake for it.
#[track_caller]
fn with_fakes(original: &str, map: &BTreeMap<String, String>, replaced: &[&str]) -> String {
    let mut expected = original.to_owned();
    for value in replaced {
        let fake = map
            .get(*value)
            .unwrap_or_else(|| panic!("{value} has no fake in {map:?}"));
        assert!(!fake.trim().is_empty(), "{value} has an empty fake");
        assert_ne!(fake, value);
        expected = expected.replace(value, fake);
    }
    expected
}

#[test]
fn pieces_of_words_are_found_and_replaced_as_whole_words() {
    let repo = Repo::new();
    let markers = json!([
        // One name in three pieces under two labels, then one in two.
        piece("HCW", "(?P<piece>Pi)a Larkspur"),
        piece("PATIENT", "Pi(?P<piece>a) Larkspur"),
        piece("HCW", "Pia (?P<piece>Larkspur)"),
        piece("HCW", "(?P<piece>Cle)o Marlowe"),
        piece("PATIENT", "Cle(?P<piece>o Marlowe)"),
        // Marks inside a name are part of it; a possessive ending is not.
        piece("HCW", "Mary-(?P<piece>Jane O'Ne)il"),
        piece("HCW", "(?P<piece>Robin Kell)er's"),
        piece("HCW", "(?P<piece>Rene)\u{301}e"),
        // An identifier reported from one of its connectors, whole and in mixed pieces.
        piece("ID", "bay(?P<piece>_07)"),
        piece("HOSPITAL", "loc_(?P<piece>demo)_clinic_02"),
        piece("HOSPITAL", "loc_demo_(?P<piece>clinic)_02"),
        piece("ID", "loc(?P<piece>_)demo_clinic_02"),
        piece("ID", "loc_demo_clinic(?P<piece>_02)"),
        piece("ID", "get(?P<piece>_)status"),
        // Two labels the plugin reports over the same words are two findings.
        piece("HCW", "Ulric Upton"),
        piece("PATIENT", "Ulric Upton"),
        // A label with no declared span, and a plugin's own replacement, stay exact.
        piece("EXACT", "M(?P<piece>art)let"),
        {"label": "ID", "pattern": "(?P<piece>Dove)tail", "replacement": "Swallow"}
    ]);
    repo.workflow(&markers, json!({}));
    let note = "Pia Larkspur came.\nCleo Marlowe came.\nMary-Jane O'Neil came.\n\
                Robin Keller's visit.\nRene\u{301}e came.\nbay_07 and loc_demo_clinic_02.\n\
                get_status ran.\nUlric Upton came.\nMartlet and Dovetail.\n";
    repo.write("note.txt", note);
    assert_eq!(
        repo.scan("note.txt"),
        pairs(&[
            ("HCW", "Pia Larkspur"),
            ("PATIENT", "Cleo Marlowe"),
            ("HCW", "Mary-Jane O'Neil"),
            ("HCW", "Robin Keller"),
            ("HCW", "Rene\u{301}e"),
            ("ID", "bay_07"),
            ("HOSPITAL", "loc_demo_clinic_02"),
            ("HCW", "Ulric Upton"),
            ("PATIENT", "Ulric Upton"),
            ("EXACT", "art"),
            ("ID", "Dove"),
        ])
    );

    let out = repo.replace(&["note.txt"]);
    assert_exit(&out, 0);
    let map = repo.map();
    assert_eq!(map["loc_demo_clinic_02"], "site");
    assert_eq!(
        repo.read("note.txt"),
        with_fakes(
            note,
            &map,
            &[
                "Pia Larkspur",
                "Cleo Marlowe",
                "Mary-Jane O'Neil",
                "Robin Keller",
                "Rene\u{301}e",
                "bay_07",
                "loc_demo_clinic_02",
                "Ulric Upton",
            ]
        )
        .replace("Martlet and Dovetail", "Mexactlylet and Swallowtail")
    );

    // A piece the step's policy drops widens nothing and lends no label.
    repo.write("dropped.txt", "Cleo Marlowe came.\n");
    repo.workflow(&markers, json!({"drop_labels": ["PATIENT"]}));
    assert_eq!(repo.scan("dropped.txt"), pairs(&[("HCW", "Cleo")]));

    // In JSON, the letter of an escape is no part of the word after it.
    repo.workflow(
        &json!([
            piece("HCW", "(?P<piece>nZane Up)ton"),
            piece("HCW", "(?P<piece>ory) Fenn")
        ]),
        json!({}),
    );
    std::fs::remove_file(repo.root().join("map.json")).unwrap();
    repo.write("note.json", r#"{"note":"seen by\nZane Upton\tJory Fenn"}"#);
    assert_eq!(
        repo.scan("note.json"),
        pairs(&[("HCW", "Zane Upton"), ("HCW", "Jory")])
    );
    assert_exit(&repo.replace(&["note.json"]), 0);
    let map = repo.map();
    let rewritten: Value = serde_json::from_str(&repo.read("note.json")).unwrap();
    assert_eq!(
        rewritten["note"],
        format!("seen by\n{}\t{} Fenn", map["Zane Upton"], map["Jory"])
    );
}

#[test]
fn joined_pieces_take_the_surer_label_and_stop_at_a_line_or_another_word() {
    let repo = Repo::new();
    repo.workflow(
        &json!([
            // Pieces of equal length: the higher score decides the label.
            {"label": "PATIENT", "pattern": "(?P<piece>Tam)sin", "score": 0.4},
            {"label": "HCW", "pattern": "Tam(?P<piece>sin)", "score": 0.8},
            {"label": "HCW", "pattern": "(?P<piece>Isl)a", "score": 0.6},
            {"label": "HCW", "pattern": "Ulric Vane", "score": 0.7},
            {"label": "HCW", "pattern": "(?P<piece>Kir)a", "score": 0.5},
            {"label": "HCW", "pattern": "Noel Fenn", "score": 0.3},
            // A name and a site found in one word stay two findings, each of it whole.
            {"label": "HCW", "pattern": "(?P<piece>Quinn Ell)ery", "score": 0.9},
            {"label": "HOSPITAL", "pattern": "Quinn Ell(?P<piece>ery)", "score": 0.2}
        ]),
        json!({}),
    );
    repo.write(
        "note.txt",
        "Tamsin came with Isla\nUlric Vane met Kira and Noel Fenn\nQuinn Ellery left\n",
    );
    let out = repo.cli(&[
        "scan",
        "--workflow",
        "workflow.yaml",
        "note.txt",
        "--format",
        "json",
    ]);
    assert_exit(&out, 1);
    let found: Vec<Value> = rows(&out)
        .iter()
        .map(|row| json!([row["label"], row["value"], row["score"]]))
        .collect();
    assert_eq!(
        found,
        [
            json!(["HCW", "Tamsin", 0.8]),
            json!(["HCW", "Isla", 0.6]),
            json!(["HCW", "Ulric Vane", 0.7]),
            json!(["HCW", "Kira", 0.5]),
            json!(["HCW", "Noel Fenn", 0.3]),
            json!(["HCW", "Quinn Ellery", 0.9]),
            json!(["HOSPITAL", "Ellery", 0.2]),
        ]
    );
}

#[test]
fn a_name_reported_across_punctuation_is_trimmed_to_the_name_and_replaced() {
    let repo = Repo::new();
    repo.workflow(
        &json!([
            piece("HCW", "Lev Upton, born"),
            piece("HCW", "Zane, let"),
            piece("HCW", "Faye Marlowe\\. she"),
            // The comma left out: the word after it is still no name.
            piece("HCW", "Orrin Vane"),
            piece("HCW", "Orrin Vane, (?P<piece>born)"),
            piece("HCW", "Hugo Fenwick, Esme Ashdown said"),
            piece("PATIENT", "Larkspur, Pia"),
            piece("HCW", "J\\. Kestrel, then"),
        ]),
        json!({}),
    );
    let note = "Lev Upton, born in spring.\nThanks Zane, let me look.\n\
                I saw Faye Marlowe. she left.\nOrrin Vane, born in fall.\n\
                Hugo Fenwick, Esme Ashdown said so.\nLarkspur, Pia called.\n\
                J. Kestrel, then nobody.\n";
    repo.write("note.txt", note);
    assert_eq!(
        repo.scan("note.txt"),
        pairs(&[
            ("HCW", "Lev Upton"),
            ("HCW", "Zane"),
            ("HCW", "Faye Marlowe"),
            ("HCW", "Orrin Vane"),
            ("HCW", "Hugo Fenwick"),
            ("HCW", "Esme Ashdown"),
            ("PATIENT", "Larkspur, Pia"),
            ("HCW", "J. Kestrel"),
        ])
    );
    assert_exit(&repo.replace(&["note.txt"]), 0);
    assert_eq!(
        repo.read("note.txt"),
        with_fakes(
            note,
            &repo.map(),
            &[
                "Lev Upton",
                "Zane",
                "Faye Marlowe",
                "Orrin Vane",
                "Hugo Fenwick",
                "Esme Ashdown",
                "Larkspur, Pia",
                "J. Kestrel",
            ]
        )
    );

    // With no capitalized word, nothing tells the name from its neighbours: it is reported.
    repo.workflow(&json!([piece("HCW", "wren, hello")]), json!({}));
    repo.write("lower.txt", "thanks wren, hello again\n");
    let out = repo.replace(&["lower.txt"]);
    assert_exit(&out, 1);
    let left = rows(&out);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["value"], "wren, hello");
    assert_eq!(left[0]["reason"], "under name, but no person's name");
    assert_eq!(repo.read("lower.txt"), "thanks wren, hello again\n");
}

#[test]
fn the_scan_after_replacing_accepts_the_fakes_and_reports_a_name_no_map_records() {
    let repo = Repo::new();
    // The plugin reports whatever name stands before "came", cut mid-word, so it reports the
    // fake too, and it misses Robin Keller until Pia is gone.
    repo.workflow(
        &json!([
            piece("HCW", "(?P<piece>[A-Z][a-z]+ [A-Z][a-z]+)[a-z] came"),
            {"label": "PATIENT", "pattern": "(?P<piece>Robin Kell)er", "unless": "Pia"}
        ]),
        json!({}),
    );
    let note = "Pia Larkspur came. Robin Keller waited.\n";
    repo.write("note.txt", note);
    assert_eq!(repo.scan("note.txt"), pairs(&[("HCW", "Pia Larkspur")]));
    let out = repo.replace(&["note.txt"]);
    assert_exit(&out, 1);
    let left = rows(&out);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0]["value"], "Robin Keller");
    assert_eq!(left[0]["reason"], "found after replacing");
    let map = repo.map();
    assert!(!map.contains_key("Robin Keller"), "{map:?}");
    let rewritten = repo.read("note.txt");
    assert_eq!(rewritten, with_fakes(note, &map, &["Pia Larkspur"]));
    // The plugin does still report the fake: only `replace` knows it for one.
    assert_eq!(
        repo.scan("note.txt"),
        pairs(&[("HCW", &map["Pia Larkspur"]), ("PATIENT", "Robin Keller")])
    );
}

#[test]
fn a_regex_with_a_value_group_keeps_the_prefix_around_its_capture() {
    let repo = Repo::new();
    repo.write(
        "workflow.yaml",
        &json!({
            "schema_version": 1,
            "steps": {"records": {"uses": "patterns", "with": {"regexes": [
                {"regex": "rec_(?P<value>[A-Z0-9]{6})", "label": "ID"}
            ]}}},
            "replace": {"ID": {"with": "pattern", "generate": "[A-Z0-9]{6}"}}
        })
        .to_string(),
    );
    repo.write("note.txt", "see rec_ABC123 today\n");
    assert_eq!(repo.scan("note.txt"), pairs(&[("ID", "ABC123")]));
    assert_exit(&repo.replace(&["note.txt"]), 0);
    let map = repo.map();
    assert_eq!(map.keys().collect::<Vec<_>>(), ["ABC123"]);
    assert_eq!(map["ABC123"].len(), 6);
    assert_eq!(
        repo.read("note.txt"),
        format!("see rec_{} today\n", map["ABC123"])
    );
}
// llmlint: ignore-end[binary_e2e_is_its_own_crate]
