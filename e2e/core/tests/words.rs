//! What `scan` and `replace` make of the findings a model reports, a plugin standing in for the
//! model: pieces made whole, words that name no one dropped, accepted fakes masked for the
//! steps after them, and findings that are partial by design kept exact.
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
labels = ["PATIENT", "HCW", "HOSPITAL", "ID", "DATE", "EXACT"]
spans = { PATIENT = "name", HCW = "name", HOSPITAL = "word", ID = "word", DATE = "date" }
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
                    "DATE": {"with": "date"},
                    "ID": {"with": "pattern", "generate": "[0-9]{9}"},
                    "HOSPITAL": {"with": "token", "token": "site"},
                    "EXACT": {"with": "token", "token": "exactly"}
                }
            })
            .to_string(),
        );
    }
    fn cli(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
    fn command(&self, args: &[&str]) -> Command {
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
            .env("XDG_CONFIG_HOME", self.root().join("config"));
        command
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

// llmlint: ignore-block[e2e_not_mocked] Aligning is judged on exact findings a model gives only by chance, so a real plugin process reports them; e2e/stanford drives the real model over the same texts.
#[test]
fn a_word_finding_is_one_finding_a_line_without_its_outer_punctuation() {
    let repo = Repo::new();
    let markers = json!([
        // The finding of a list whose next line opens with a bullet.
        piece("ID", "Kpwirbrnf Ggiq\n-"),
        // Letters on both lines, and a mark at each outer end.
        piece("HOSPITAL", "\\(Quillmere North,\r?\n\\* Wing 4\\)"),
        // Nothing but marks on the line between.
        piece("ID", "AB-12;\n--\n#CD-34"),
        piece("ID", "\\+15550100123,"),
        piece("ID", "\\(415\\) 555-0177 "),
        // An identifier reported from its connector is still made whole.
        piece("ID", "bay(?P<piece>_07\n- )"),
    ]);
    repo.workflow(&markers, json!({}));
    let note = "- 6016 Kpwirbrnf Ggiq\n- Cresswell\n(Quillmere North,\r\n* Wing 4)\n\
                AB-12;\n--\n#CD-34\nOn +15550100123, (415) 555-0177 now\nbay_07\n- end\n";
    repo.write("note.txt", note);
    let expected = [
        ("ID", "Kpwirbrnf Ggiq"),
        ("HOSPITAL", "Quillmere North"),
        ("HOSPITAL", "Wing 4"),
        ("ID", "AB-12"),
        ("ID", "CD-34"),
        ("ID", "+15550100123"),
        ("ID", "415) 555-0177"),
        ("ID", "bay_07"),
    ];
    assert_eq!(repo.scan("note.txt"), pairs(&expected));

    assert_exit(&repo.replace(&["note.txt"]), 0);
    let map = repo.map();
    let reals = expected.map(|(_, value)| value);
    assert_eq!(map.keys().collect::<Vec<_>>(), {
        let mut reals = reals.to_vec();
        reals.sort();
        reals
    });
    assert_eq!(repo.read("note.txt"), with_fakes(note, &map, &reals));

    // An escaped line break in a JSON string ends a line too.
    repo.workflow(&json!([piece("ID", r"Kpwirbrnf Ggiq\\n- Ovw")]), json!({}));
    repo.write("note.json", r#"{"note":"6016 Kpwirbrnf Ggiq\n- Ovw"}"#);
    assert_eq!(
        repo.scan("note.json"),
        pairs(&[("ID", "Kpwirbrnf Ggiq"), ("ID", "Ovw")])
    );
}

#[test]
fn pieces_of_a_dotted_number_are_one_finding_on_all_of_it() {
    let repo = Repo::new();
    repo.workflow(
        &json!([
            piece("ID", "0(?P<piece>\\.4\\.)0"),
            piece("ID", "0\\.4\\.(?P<piece>0)"),
            // Under two labels, the first piece ending where the second starts.
            piece("ID", "(?P<piece>0)\\.80\\.1"),
            piece("HOSPITAL", "0\\.(?P<piece>80\\.1)"),
            piece("ID", "version: 0(?P<piece>\\.)42"),
            piece("ID", "0\\.42(?P<piece>\\.0)"),
            // A number inside a longer word makes all of that word one value.
            piece("ID", "v2(?P<piece>\\.7)rc1"),
            piece("ID", "Take (?P<piece>0\\.5)"),
            piece("ID", "Give (?P<piece>1\\.5\\. )"),
            piece("ID", "rev (?P<piece>3)\\.\\.4"),
        ]),
        json!({}),
    );
    let note = "- oneanonymizer version: 0.4.0\n- onevcs version: 0.80.1\n\
                - oneharness version: 0.42.0\nBuild v2.7rc1\nTake 0.5. Then rest\n\
                Give 1.5. Then rest\nrev 3..4\n";
    repo.write("note.txt", note);
    let expected = [
        ("ID", "0.4.0"),
        ("HOSPITAL", "0.80.1"),
        ("ID", "0.42.0"),
        ("ID", "v2.7rc1"),
        ("ID", "0.5"),
        ("ID", "1.5"),
        ("ID", "3"),
    ];
    assert_eq!(repo.scan("note.txt"), pairs(&expected));

    // A name or a date is no such number: only a `word` label is widened to one.
    repo.workflow(&json!([piece("DATE", "0\\.(?P<piece>80)")]), json!({}));
    assert_eq!(repo.scan("note.txt"), pairs(&[("DATE", "80")]));
}
// llmlint: ignore-end[e2e_not_mocked]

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

    // With no capitalized word, the ordinary words beside the name still tell it apart.
    repo.workflow(&json!([piece("HCW", "maribel, hello")]), json!({}));
    let lower = "thanks maribel, hello again\n";
    repo.write("lower.txt", lower);
    assert_exit(&repo.replace(&["lower.txt"]), 0);
    assert_eq!(
        repo.read("lower.txt"),
        lower.replace("maribel", &repo.map()["maribel"].to_lowercase())
    );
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

/// Identifiers found by a regex, then a step standing in for the model, which `needs` it. That
/// step reports a whole identifier it can read, and any run of masks.
fn identifiers_then_model(repo: &Repo) {
    repo.write(
        "ids.yaml",
        &json!({
            "schema_version": 1,
            "steps": {
                "ids": {"uses": "patterns", "with": {"regexes": [
                    {"regex": r"\bconv_(?P<value>[a-z0-9]+)", "label": "CONVERSATION_ID"}
                ]}},
                "model": {"uses": "pieces", "needs": ["ids"], "with": {
                    "record": repo.root().join("received.json"),
                    "markers": [piece("ID", "conv_[a-z0-9]+"), piece("EXACT", r"\*+")]
                }}
            },
            "replace": {
                "CONVERSATION_ID": {"with": "pattern", "generate": "[a-z0-9]{12}"},
                "ID": {"with": "pattern", "generate": "[A-Z0-9]{9}"},
                "EXACT": {"with": "pattern", "generate": "[a-z0-9]{12}"}
            }
        })
        .to_string(),
    );
}
/// `scan` of `id.txt` with `flags`, and the text its second step received.
fn scan_identifiers(repo: &Repo, flags: &[&str]) -> (Output, String) {
    let _ = std::fs::remove_file(repo.root().join("received.json"));
    let mut args = vec![
        "scan",
        "--workflow",
        "ids.yaml",
        "--format",
        "json",
        "id.txt",
    ];
    args.extend(flags);
    let out = repo.cli(&args);
    let received: Value = serde_json::from_str(&repo.read("received.json")).unwrap();
    (out, text(&received["text"]))
}

#[test]
fn accepted_fakes_are_masked_for_the_steps_that_need_theirs_and_other_values_reported() {
    let repo = Repo::new();
    identifiers_then_model(&repo);
    repo.write("id.txt", "conversation_id: conv_qrs123tuv456\n");
    let out = repo.cli(&[
        "replace",
        "--workflow",
        "ids.yaml",
        "--replacement-map",
        "map.json",
        "id.txt",
    ]);
    assert_exit(&out, 0);
    let fake = repo.map()["qrs123tuv456"].clone();
    let rewritten = repo.read("id.txt");
    assert_eq!(rewritten, format!("conversation_id: conv_{fake}\n"));
    let sync = repo.cli(&[
        "ignores",
        "--ignores-path",
        "fakes.yaml",
        "sync",
        "--replacement-map",
        "map.json",
    ]);
    assert_exit(&sync, 0);

    let by_ignores = ["--ignores-path", "fakes.yaml"];
    let by_map = ["--replacement-map", "map.json"];
    let by_both = [by_ignores, by_map].concat();
    let masked = "conversation_id: conv_************\n";
    for flags in [&by_ignores[..], &by_map, &by_both] {
        let (out, received) = scan_identifiers(&repo, flags);
        assert_exit(&out, 0);
        assert_eq!(rows(&out), Vec::<Value>::new(), "{flags:?}");
        assert_eq!(received, masked, "{flags:?}");
    }

    // A value nothing accepts is reported by the step that finds it, and masked after it.
    repo.write("id.txt", &format!("{rewritten}also conv_planted77\n"));
    for flags in [&[][..], &by_ignores, &by_map, &by_both] {
        let (out, received) = scan_identifiers(&repo, flags);
        assert_exit(&out, 1);
        let found: Vec<(String, String)> = rows(&out)
            .iter()
            .filter(|row| row["plugin"] == "patterns")
            .map(|row| (text(&row["label"]), text(&row["value"])))
            .collect();
        let mut expected = vec![("CONVERSATION_ID", "planted77")];
        if flags.is_empty() {
            expected.insert(0, ("CONVERSATION_ID", &fake));
        }
        assert_eq!(found, pairs(&expected), "{flags:?}");
        assert_eq!(received, format!("{masked}also conv_*********\n"));
    }
}

#[test]
fn a_date_that_cuts_an_iso_8601_token_covers_and_replaces_all_of_it() {
    let repo = Repo::new();
    repo.workflow(
        &json!([
            piece("DATE", "2026-07-14T15(?=:00:00Z)"),
            piece("DATE", "2031-02-03T(?P<piece>04:05)"),
            // Pieces under two labels, as a model labels a fraction an identifier.
            piece("DATE", "2027-08-15T16(?=:17)"),
            piece("ID", "123456"),
            piece("DATE", "2028-(?P<piece>09)"),
            piece("DATE", "(?P<piece>2029-10)-11"),
            piece("DATE", "(?P<piece>20300405)T06"),
            piece("DATE", "2032-(?P<piece>12)-01"),
            piece("DATE", "2033-05-06T24|2016-12-31T23"),
            // Inside a longer word it is no token, so only the word is made whole.
            piece("DATE", "v(?P<piece>20)33-01-02"),
        ]),
        json!({}),
    );
    let note = "time: '2026-07-14T15:00:00Z'\nend 2031-02-03T04:05.\n\
                at 2027-08-15T16:17:18.123456+05:30, on 2028-09-10 and 2029-10-11;\n\
                compact 20300405T060708,5-0700, short 2032-12-01t07z done\n\
                a day's end 2033-05-06T24:00:00.0Z and a leap second 2016-12-31T23:59:60Z\n";
    let tokens = [
        "2026-07-14T15:00:00Z",
        "2031-02-03T04:05",
        "2027-08-15T16:17:18.123456+05:30",
        "2028-09-10",
        "2029-10-11",
        "20300405T060708,5-0700",
        "2032-12-01t07z",
        "2033-05-06T24:00:00.0Z",
        "2016-12-31T23:59:60Z",
    ];
    repo.write("note.txt", note);
    let expected: Vec<_> = tokens.iter().map(|token| ("DATE", *token)).collect();
    assert_eq!(repo.scan("note.txt"), pairs(&expected));

    repo.write("word.txt", "build v2033-01-02 shipped\n");
    assert_eq!(repo.scan("word.txt"), pairs(&[("DATE", "v2033")]));
    // In JSON, the letter of an escape is no part of the timestamp after it.
    repo.write("note.json", r#"{"note":"from\n2026-07-14T15:00:00Z on"}"#);
    assert_eq!(repo.scan("note.json"), pairs(&[("DATE", tokens[0])]));

    assert_exit(&repo.replace(&["note.txt", "note.json"]), 0);
    let map = repo.map();
    assert_eq!(
        map.keys().collect::<Vec<_>>(),
        {
            let mut sorted = tokens.to_vec();
            sorted.sort_unstable();
            sorted
        },
        "only whole tokens are recorded"
    );
    assert_eq!(repo.read("note.txt"), with_fakes(note, &map, &tokens));
    for token in tokens {
        assert_iso_like(token, &map[token]);
    }
    // The map gives the same timestamp the same fake later, though no step reports it.
    repo.workflow(&json!([]), json!({}));
    repo.write("later.txt", "again 2026-07-14T15:00:00Z\n");
    assert_exit(&repo.replace(&["later.txt"]), 0);
    assert_eq!(
        repo.read("later.txt"),
        format!("again {}\n", map[tokens[0]])
    );
}
/// Assert `fake` is a real date, and time if any, written as `real` is, its zone unchanged.
#[track_caller]
fn assert_iso_like(real: &str, fake: &str) {
    let shape = |text: &str| -> String {
        text.chars()
            .map(|c| if c.is_ascii_digit() { '0' } else { c })
            .collect()
    };
    assert_eq!(shape(fake), shape(real));
    let digits = |text: &str| text.replace(|c: char| !c.is_ascii_digit(), "");
    let field = |at: std::ops::Range<usize>| digits(fake)[at].parse::<u32>().unwrap();
    assert!((1..=12).contains(&field(4..6)) && (1..=31).contains(&field(6..8)));
    assert_ne!(digits(fake)[..8], digits(real)[..8], "the date changes");
    if let Some((_, time)) = real.split_once(['T', 't']) {
        assert!(field(8..10) < 24, "{fake}");
        assert!(digits(fake).len() < 12 || field(10..12) < 60, "{fake}");
        let zone = time.find(['Z', 'z', '+', '-']).map_or("", |at| &time[at..]);
        assert!(fake.ends_with(zone), "{fake} keeps {zone}");
    }
}

#[test]
fn a_timestamp_of_no_real_moment_is_left_and_reported_whole() {
    let repo = Repo::new();
    repo.workflow(&json!([piece("DATE", r"2026-\d\d-\d\dT\d\d")]), json!({}));
    let unreal = [
        "2026-13-40T15:00:00Z",
        "2026-07-14T25:00Z",
        "2026-07-14T24:30Z",
        "2026-07-14T24:00:00.5Z",
        "2026-07-14T15:60",
        "2026-07-14T15:00:61Z",
        "2026-07-14T15:00+24:00",
        "2026-07-14T15:00-05:60",
    ];
    let note: String = unreal.iter().map(|value| format!("at {value}\n")).collect();
    repo.write("note.txt", &note);
    let out = repo.replace(&["note.txt"]);
    assert_exit(&out, 1);
    let left: Vec<(String, String)> = rows(&out)
        .iter()
        .map(|row| (text(&row["reason"]), text(&row["value"])))
        .collect();
    let expected = unreal.map(|value| ("under date, but no date", value));
    assert_eq!(left, pairs(&expected));
    assert_eq!(repo.read("note.txt"), note);
}

#[test]
fn a_date_made_only_of_weekday_names_is_no_finding() {
    let repo = Repo::new();
    repo.workflow(
        &json!([
            piece("DATE", "Tuesdays|Thursdays|Monday(?= at)|friday"),
            // Pieces of one weekday, and a list of them as one finding.
            piece("DATE", "(?P<piece>Satur)day"),
            piece("DATE", "Wednesday's|Mon, Wed and Fri"),
            piece("DATE", r"July 9th, 1984|Sunday the ninth"),
        ]),
        json!({}),
    );
    let weekdays = "- agent: Dr. Vance sees new patients on Tuesdays and Thursdays.\n\
                    Monday at nine, or friday, Saturday, Wednesday's slot, Mon, Wed and Fri.\n";
    repo.write("week.txt", weekdays);
    let scan = repo.cli(&["scan", "--workflow", "workflow.yaml", "week.txt"]);
    assert_exit(&scan, 0);
    assert_exit(&repo.replace(&["week.txt"]), 0);
    assert_eq!(repo.read("week.txt"), weekdays);

    let dated = "Back on Tuesdays, born July 9th, 1984, and Thursdays.\n";
    repo.write("dated.txt", dated);
    assert_eq!(repo.scan("dated.txt"), pairs(&[("DATE", "July 9th, 1984")]));
    assert_exit(&repo.replace(&["dated.txt"]), 0);
    assert_eq!(
        repo.read("dated.txt"),
        with_fakes(dated, &repo.map(), &["July 9th, 1984"])
    );
    // A weekday beside any other word is still a finding.
    repo.write("beside.txt", "Sunday the ninth\n");
    assert_eq!(
        repo.scan("beside.txt"),
        pairs(&[("DATE", "Sunday the ninth")])
    );
}

#[test]
fn a_name_rule_keeps_the_title_a_name_opens_with() {
    let repo = Repo::new();
    let titled = [
        ("Dr. ", "Vance"),
        ("Mr. ", "Halvorsen"),
        ("Mrs. ", "Lindqvist"),
        ("Ms. ", "Okafor"),
        ("Mx. ", "Tremblay"),
        ("Prof. ", "Castellan"),
        ("DR ", "MARCHETTI"),
        ("Prof. Dr. ", "Ingrid Solberg"),
        ("Mr. and Mrs. ", "Abernathy"),
    ];
    let markers: Vec<Value> = titled
        .iter()
        .map(|(title, name)| piece("HCW", &format!("{title}{name}").replace('.', "\\.")))
        .collect();
    repo.workflow(&json!(markers), json!({}));
    let note: String = titled
        .iter()
        .map(|(title, name)| format!("- agent: {title}{name} is in.\n"))
        .collect();
    repo.write("note.txt", &note);
    let names = titled.map(|(_, name)| name);
    let expected: Vec<_> = names.iter().map(|name| ("HCW", *name)).collect();
    assert_eq!(repo.scan("note.txt"), pairs(&expected));

    assert_exit(&repo.replace(&["note.txt"]), 0);
    let map = repo.map();
    assert_eq!(repo.read("note.txt"), with_fakes(&note, &map, &names));
    let recorded: Vec<&String> = map.keys().collect();
    let mut words: Vec<&str> = names.to_vec();
    words.extend(["Ingrid", "Solberg"]);
    words.sort_unstable();
    assert_eq!(recorded, words, "no title is recorded");

    // An ignore written for the name with its title still accepts it, and one written for
    // the name alone accepts it under a title.
    repo.write("one.txt", "Dr. Vance is in.\n");
    for value in ["Dr. Vance", "Vance"] {
        repo.write(
            "reviewed.yaml",
            &json!({"schema_version": 1, "ignores": [{"value": value, "reason": "reviewed"}]})
                .to_string(),
        );
        let out = repo.cli(&[
            "scan",
            "--ignores-path",
            "reviewed.yaml",
            "--workflow",
            "workflow.yaml",
            "one.txt",
        ]);
        assert_exit(&out, 0);
    }
}

#[test]
fn a_title_stays_whatever_step_or_known_value_brings_the_name() {
    let repo = Repo::new();
    repo.write(
        "workflow.yaml",
        &json!({
            "schema_version": 1,
            "steps": {"people": {"uses": "patterns", "with": {"regexes": [
                {"regex": r"(?:Dr|Ms)\. \w+|Prof\.", "label": "HCW"}
            ]}}},
            "replace": {"HCW": {"with": "name"}}
        })
        .to_string(),
    );
    repo.write("real.txt", "Dr. Ada Quillfeather\n");
    let note = "Dr. Vance, Ms. Okafor.\nDr. Ada Quillfeather and Dr. Halvorsen.\n";
    repo.write("note.txt", note);
    let known = ["--known-values", "real.txt"];
    assert_exit(&repo.replace(&["note.txt", known[0], known[1]]), 0);
    let map = repo.map();
    assert!(!map.contains_key("Dr."), "{map:?}");
    let full = &map["Dr. Ada Quillfeather"];
    assert_eq!(*full, format!("Dr. {} {}", map["Ada"], map["Quillfeather"]));
    assert_eq!(
        repo.read("note.txt"),
        with_fakes(
            note,
            &map,
            &["Dr. Ada Quillfeather", "Vance", "Okafor", "Halvorsen"]
        )
    );

    // A regex that finds a title alone is reported as no name, never written over.
    repo.write("title.txt", "Prof. nobody\n");
    let out = repo.replace(&["title.txt"]);
    assert_exit(&out, 1);
    assert_eq!(rows(&out)[0]["reason"], "under name, but no person's name");
    assert_eq!(repo.read("title.txt"), "Prof. nobody\n");
}

#[test]
fn a_name_made_only_of_titles_greetings_or_fillers_is_no_finding() {
    let repo = Repo::new();
    repo.write(
        "workflow.yaml",
        &json!({
            "schema_version": 1,
            "steps": {
                "kept": {"uses": "patterns", "with": {"regexes": [
                    {"regex": "Vance", "label": "KEEP"}
                ]}},
                "model": {"uses": "pieces", "needs": ["kept"], "with": {"markers": [
                    piece("HCW", "Hi|Yeah, uh|Uh|Good morning|Thank you|Dr(?=\\. \\*)"),
                    piece("HCW", "(?P<piece>Hel)lo"),
                    piece("HCW", "Mr\\. \\*+"),
                    piece("PATIENT", "Wren Tolliver"),
                    piece("HCW", "Dr\\. Oh|(?<=Ms\\. )So"),
                ]}}
            },
            "replace": {
                "KEEP": {"with": "keep"},
                "HCW": {"with": "name"},
                "PATIENT": {"with": "name"}
            }
        })
        .to_string(),
    );
    let call = "- caller: Hi, this is about my bill.\n- agent: Good morning. Thank you.\n\
                - caller: Yeah, uh, Hello? Uh, Dr. Vance or Mr. Vance.\n";
    repo.write("call.txt", call);
    let scan = repo.cli(&["scan", "--workflow", "workflow.yaml", "call.txt"]);
    assert_exit(&scan, 0);
    assert_eq!(
        String::from_utf8_lossy(&scan.stdout).trim_end(),
        "0 finding(s) in 1 source(s)"
    );

    // Real names in the same call are found; after a title, a filler word is a surname.
    let named = format!("{call}- caller: Hi, Wren Tolliver for Dr. Oh and Ms. So.\n");
    repo.write("named.txt", &named);
    assert_eq!(
        repo.scan("named.txt"),
        pairs(&[("PATIENT", "Wren Tolliver"), ("HCW", "Oh"), ("HCW", "So")])
    );
    assert_exit(&repo.replace(&["named.txt", "call.txt"]), 0);
    assert_eq!(repo.read("call.txt"), call);
    assert_eq!(
        repo.read("named.txt"),
        with_fakes(&named, &repo.map(), &["So", "Oh", "Wren Tolliver"])
    );
}

/// The shipped steps as their consumers order them, `spoken` before both, the plugin standing
/// in for the model and reporting `markers`.
fn call_workflow(repo: &Repo, markers: &Value) {
    repo.write(
        "workflow.yaml",
        &json!({
            "schema_version": 1,
            "steps": {
                "spoken": {"uses": "spoken"},
                "presidio": {"uses": "pieces", "needs": ["spoken"], "with": {"markers": []}},
                "stanford": {
                    "uses": "pieces", "needs": ["spoken", "presidio"], "with": {"markers": markers}
                }
            },
            "replace": {
                "PATIENT": {"with": "name"},
                "HCW": {"with": "name"},
                "SPOKEN_DATE": {"with": "date"}
            }
        })
        .to_string(),
    );
}

#[test]
fn words_that_address_people_in_general_are_never_a_name_whatever_date_is_drawn() {
    let repo = Repo::new();
    call_workflow(
        &repo,
        &json!([
            piece("PATIENT", "You guys|guys|(?i:folks|everyone|you all)"),
            piece("PATIENT", "y'(?P<piece>all)"),
            piece("PATIENT", "Y’all"),
            piece("PATIENT", "Wren Tolliver"),
        ]),
    );
    let call = "opening_verbatim: You guys called me but I couldn't pick up.\nask_wordings:\n  \
                - oh three, one three, ninety one.\n- speaker: caller\n  \
                text: You guys called me but I couldn't pick up.\n";
    let others = "- speaker: caller\n  text: Thanks folks, y'all and Y’all. Folks, tell everyone, you all.\n";
    let text = format!("{call}{others}- speaker: caller\n  text: This is Wren Tolliver.\n");
    repo.write("call.txt", &text);
    let date = "oh three, one three, ninety one";
    assert_eq!(
        repo.scan("call.txt"),
        pairs(&[("SPOKEN_DATE", date), ("PATIENT", "Wren Tolliver")])
    );
    for _ in 0..5 {
        repo.write("call.txt", &text);
        let _ = std::fs::remove_file(repo.root().join("map.json"));
        assert_exit(&repo.replace(&["call.txt"]), 0);
        assert_eq!(
            repo.read("call.txt"),
            with_fakes(&text, &repo.map(), &[date, "Wren Tolliver"])
        );
    }
}

#[test]
fn a_name_typed_in_lowercase_is_trimmed_to_the_name_and_replaced_in_lowercase() {
    let repo = Repo::new();
    call_workflow(
        &repo,
        &json!([
            piece("HCW", "thaddeus vanhorne"),
            piece("PATIENT", "marisela"),
            piece("HCW", "its for joe|Its for wendell|its from Orson"),
            piece("HCW", "ines and tobias"),
            piece("HCW", "dr\\. okafor"),
            piece("HCW", "Thaddeus Vanhorne|MARISELA|odalys Brandt"),
            // Ordinary words with no name among them.
            piece("HCW", "my daughter"),
        ]),
    );
    let text = "- caller: yeah this is thaddeus vanhorne\n\
                - caller: my daughter marisela needs a refill\n- caller: its for joe\n\
                - caller: Its for wendell, ines and tobias\n- caller: its from Orson\n\
                - caller: i saw dr. okafor with odalys Brandt\n";
    let names = [
        ("HCW", "thaddeus vanhorne"),
        ("PATIENT", "marisela"),
        ("HCW", "joe"),
        ("HCW", "wendell"),
        ("HCW", "ines"),
        ("HCW", "tobias"),
        ("HCW", "Orson"),
        ("HCW", "okafor"),
        ("HCW", "odalys Brandt"),
    ];
    repo.write("texts.yaml", text);
    assert_eq!(repo.scan("texts.yaml"), pairs(&names));
    // Success means the scan after replacing left no finding.
    assert_exit(&repo.replace(&["texts.yaml"]), 0);
    let map = repo.map();
    let mut recorded: Vec<&str> = names.iter().map(|(_, name)| *name).collect();
    recorded.extend(["thaddeus", "vanhorne", "odalys", "Brandt"]);
    recorded.sort_unstable();
    assert_eq!(map.keys().collect::<Vec<_>>(), recorded);
    let mut expected = text.to_owned();
    for name in recorded.iter().filter(|name| !name.contains(' ')) {
        let fake = &map[*name];
        assert!(!fake.trim().is_empty(), "{name} has an empty fake");
        let fake = if name.starts_with(char::is_lowercase) {
            fake.to_lowercase()
        } else {
            fake.clone()
        };
        assert_ne!(fake, *name);
        expected = expected.replace(name, &fake);
    }
    assert_eq!(repo.read("texts.yaml"), expected);

    // The same people written in another case get the same fakes, in that case.
    repo.write("later.txt", "Thaddeus Vanhorne and MARISELA came.\n");
    assert_exit(&repo.replace(&["later.txt"]), 0);
    assert_eq!(
        repo.read("later.txt"),
        format!(
            "{} and {} came.\n",
            map["thaddeus vanhorne"],
            map["marisela"].to_uppercase()
        )
    );
}

#[test]
fn a_lowercase_name_whose_fake_turns_out_real_gets_another_name() {
    let repo = Repo::new();
    repo.workflow(&json!([piece("PATIENT", "avery quillfeather")]), json!({}));
    repo.write(
        "map.json",
        &json!({"thaddeus vanhorne": "Avery Ashdown", "thaddeus": "Avery", "vanhorne": "Ashdown"})
            .to_string(),
    );
    repo.write("note.txt", "avery quillfeather met thaddeus vanhorne\n");
    assert_exit(&repo.replace(&["note.txt"]), 0);
    let map = repo.map();
    let full = &map["thaddeus vanhorne"];
    assert_eq!(*full, format!("{} Ashdown", map["thaddeus"]));
    assert_ne!(map["thaddeus"], "Avery");
    assert_eq!(
        repo.read("note.txt"),
        format!("{} met {full}\n", map["avery quillfeather"]).to_lowercase()
    );
}

#[test]
fn an_ordinary_lowercase_word_no_span_trims_is_reported_and_never_written_over() {
    let repo = Repo::new();
    repo.write(
        "workflow.yaml",
        &json!({
            "schema_version": 1,
            "steps": {"people": {"uses": "patterns", "with": {"regexes": [
                {"regex": "its for joe", "label": "HCW"}
            ]}}},
            "replace": {"HCW": {"with": "name"}}
        })
        .to_string(),
    );
    repo.write("note.txt", "its for joe\n");
    let out = repo.replace(&["note.txt"]);
    assert_exit(&out, 1);
    assert_eq!(rows(&out)[0]["reason"], "under name, but no person's name");
    assert_eq!(repo.read("note.txt"), "its for joe\n");
}

#[test]
fn a_file_name_extension_is_no_name() {
    let repo = Repo::new();
    repo.workflow(
        &json!([piece("HCW", "yaml|PDF"), piece("PATIENT", "Elian Fairbank")]),
        json!({}),
    );
    let text = "files:\n- file: blood-pressure-pills.yaml\n  turns:\n  \
                - caller: Hi, this is Elian Fairbank. I need a refill.\n- file: intake_2.PDF\n";
    repo.write("files.yaml", text);
    assert_eq!(
        repo.scan("files.yaml"),
        pairs(&[("PATIENT", "Elian Fairbank")])
    );
    assert_exit(&repo.replace(&["files.yaml"]), 0);
    assert_eq!(
        repo.read("files.yaml"),
        with_fakes(text, &repo.map(), &["Elian Fairbank"])
    );
}

#[test]
fn an_extension_no_list_would_hold_is_no_name_beside_a_real_one() {
    let repo = Repo::new();
    repo.workflow(
        &json!([
            piece("HCW", "qzvault|KWX|Rmdx|wendell"),
            piece("PATIENT", "Elian Fairbank"),
        ]),
        json!({}),
    );
    let text = "files:\n- file: blood-pressure-pills.qzvault\n  turns:\n  \
                - caller: Hi, this is Elian Fairbank. I need a refill.\n\
                - file: notes.qzvault\n- file: calls/INTAKE.KWX\n- file: visit_2.Rmdx\n\
                - file: patient.wendell\n";
    repo.write("files.yaml", text);
    assert_eq!(
        repo.scan("files.yaml"),
        pairs(&[("PATIENT", "Elian Fairbank")])
    );
    assert_exit(&repo.replace(&["files.yaml"]), 0);
    assert_eq!(
        repo.read("files.yaml"),
        with_fakes(text, &repo.map(), &["Elian Fairbank"])
    );
}

#[test]
fn a_name_typed_right_after_a_period_or_in_an_address_is_no_extension() {
    let repo = Repo::new();
    repo.workflow(
        &json!([piece(
            "HCW",
            "Okafor|Castellan|Orson|marisela|tolliver|brandt"
        )]),
        json!({}),
    );
    let text = "Dr.Okafor and J.Castellan left.Orson stayed, call me.marisela\n\
                ines.tolliver@example.com or desk@clinic.brandt\n";
    repo.write("note.txt", text);
    let names = [
        "Okafor",
        "Castellan",
        "Orson",
        "marisela",
        "tolliver",
        "brandt",
    ];
    assert_eq!(
        repo.scan("note.txt"),
        pairs(&names.map(|name| ("HCW", name)))
    );
    assert_exit(&repo.replace(&["note.txt"]), 0);
    let map = repo.map();
    let expected = names.iter().fold(text.to_owned(), |text, name| {
        let fake = if name.starts_with(char::is_lowercase) {
            map[*name].to_lowercase()
        } else {
            map[*name].clone()
        };
        text.replace(name, &fake)
    });
    assert_eq!(repo.read("note.txt"), expected);
}

#[test]
fn a_name_in_a_file_name_or_after_another_dot_is_still_found() {
    let repo = Repo::new();
    repo.workflow(
        &json!([
            piece("HCW", "Fairbank\\.yaml|marisela\\.txt"),
            // An extension's letters in the stem, and a name after a dot that ends a sentence.
            piece("HCW", "Doc(?=\\.notes)|joe"),
        ]),
        json!({}),
    );
    let text = "- Fairbank.yaml\n- marisela.txt\n- a.Doc.notes\n- call me.joe\n";
    repo.write("files.txt", text);
    let names = ["Fairbank", "marisela", "Doc", "joe"];
    assert_eq!(
        repo.scan("files.txt"),
        pairs(&names.map(|name| ("HCW", name)))
    );
    assert_exit(&repo.replace(&["files.txt"]), 0);
    let map = repo.map();
    let expected = text
        .replace("Fairbank", &map["Fairbank"])
        .replace("marisela", &map["marisela"].to_lowercase())
        .replace("Doc", &map["Doc"])
        .replace("joe", &map["joe"].to_lowercase());
    assert_eq!(repo.read("files.txt"), expected);
}

#[test]
fn a_name_span_stops_at_a_line_break_before_the_next_key() {
    let repo = Repo::new();
    repo.workflow(
        &json!([
            piece("PATIENT", r"Elian\s+last|Fairbank"),
            // Lowercase, a key cut short, a quoted key, a key of two words, and a value too.
            piece("PATIENT", r"marisela\s+dos(?=age)"),
            piece("PATIENT", r#"Orson",\s+"last": "Brandt"#),
            piece("PATIENT", r"Wendell\r\n +Last Name: Okafor"),
            // A name wrapped over two lines is a name on each.
            piece("PATIENT", r"Ines\s+Castellan"),
        ]),
        json!({}),
    );
    let yaml = "name:\n  first: Elian\n  last: Fairbank\nnext:\n  first: marisela\n  dosage: two\n";
    let wrapped = "Name: Wendell\r\n  Last Name: Okafor\r\nseen by Ines\nCastellan today\n";
    let json = "{\"first\": \"Orson\",\n \"last\": \"Brandt\"}";
    repo.write("name.yaml", yaml);
    repo.write("wrapped.txt", wrapped);
    repo.write("name.json", json);
    let patients = |names: &[&str]| -> Vec<(String, String)> {
        names
            .iter()
            .map(|name| ("PATIENT".to_owned(), (*name).to_owned()))
            .collect()
    };
    assert_eq!(
        repo.scan("name.yaml"),
        patients(&["Elian", "Fairbank", "marisela"])
    );
    let split = ["Wendell", "Okafor", "Ines", "Castellan"];
    assert_eq!(repo.scan("wrapped.txt"), patients(&split));
    assert_eq!(repo.scan("name.json"), patients(&["Orson", "Brandt"]));

    assert_exit(&repo.replace(&["name.yaml", "wrapped.txt", "name.json"]), 0);
    let map = repo.map();
    assert!(!map.keys().any(|real| real.contains('\n')), "{map:?}");
    assert_eq!(
        repo.read("name.yaml"),
        with_fakes(yaml, &map, &["Elian", "Fairbank"])
            .replace("marisela", &map["marisela"].to_lowercase())
    );
    assert_eq!(repo.read("wrapped.txt"), with_fakes(wrapped, &map, &split));
    assert_eq!(
        repo.read("name.json"),
        with_fakes(json, &map, &["Orson", "Brandt"])
    );

    // An escaped line break in a JSON string ends a line too.
    repo.workflow(&json!([piece("PATIENT", r"Tobias\\nOdalys")]), json!({}));
    repo.write("escaped.json", r#"{"note": "Tobias\nOdalys"}"#);
    assert_eq!(repo.scan("escaped.json"), patients(&["Tobias", "Odalys"]));
}

#[test]
fn a_name_on_one_line_is_found_whole_beside_a_line_break() {
    let repo = Repo::new();
    repo.workflow(
        &json!([piece("PATIENT", r"Elian Fairbank\s+Wren Tolliver")]),
        json!({}),
    );
    let text = "Elian Fairbank\nWren Tolliver: here\n";
    repo.write("note.txt", text);
    let names = ["Elian Fairbank", "Wren Tolliver"];
    assert_eq!(
        repo.scan("note.txt"),
        pairs(&names.map(|name| ("PATIENT", name)))
    );
    assert_exit(&repo.replace(&["note.txt"]), 0);
    assert_eq!(repo.read("note.txt"), with_fakes(text, &repo.map(), &names));
}

/// The map a call was replaced with before, and the fakes it gives.
const CALL_MAP: &str = r#"{"Odalys": "Elian", "Marisol": "Zane"}"#;

/// Known names found first, then the plugin standing in for the model, which reports each of
/// `spans` under `label`, a name by its manifest for `HCW` and by its rule alone for `EXACT`.
fn known_names_then_model(repo: &Repo, label: &str, spans: &[&str]) {
    let markers: Vec<Value> = spans
        .iter()
        .map(|span| piece(label, &span.replace('.', r"\.")))
        .collect();
    repo.write(
        "workflow.yaml",
        &json!({
            "schema_version": 1,
            "steps": {
                "known": {"uses": "patterns", "with": {"regexes": [
                    {"regex": r"\b(?:Odalys|Marisol)\b", "label": "PERSON"}
                ]}},
                "model": {"uses": "pieces", "needs": ["known"], "with": {"markers": markers}}
            },
            "replace": {
                "PERSON": {"with": "name"},
                "HCW": {"with": "name"},
                "EXACT": {"with": "name"}
            }
        })
        .to_string(),
    );
    repo.write("map.json", CALL_MAP);
}
fn scan_with_map(repo: &Repo, path: &str) -> Output {
    repo.cli(&[
        "scan",
        "--workflow",
        "workflow.yaml",
        "--replacement-map",
        "map.json",
        "--format",
        "json",
        path,
    ])
}

#[test]
fn a_name_made_only_of_fakes_titles_and_listed_words_is_accepted() {
    let repo = Repo::new();
    let call = "events:\n\
                - kind: agent\n  content: Sure, Odalys. What's your date of birth?\n\
                - kind: patient\n  content: Hi, this is Odalys.\n\
                - kind: agent\n  content: Thanks, Odalys. Hi, Odalys. Thank you Odalys.\n\
                - kind: agent\n  content: Odalys, okay. Dr. Odalys called. Odalys, guys.\n\
                - kind: agent\n  content: Odalys and Marisol left. Sure, Dr. Marisol, okay.\n\
                - kind: agent\n  content: Yes, sir. Alright, Odalys.\n";
    let spans = [
        "Sure, Elian",
        "Thanks, Elian",
        "Hi, Elian",
        "Thank you Elian",
        "Elian, okay",
        "Dr. Elian",
        "Elian, guys",
        "Elian and Zane",
        "Sure, Dr. Zane, okay",
        // The period after `sir` ends a sentence, so `Alright` is no surname.
        "Alright, Elian",
    ];
    for label in ["HCW", "EXACT"] {
        known_names_then_model(&repo, label, &spans);
        repo.write("call.yaml", call);
        let out = repo.replace(&["call.yaml"]);
        assert_exit(&out, 0);
        assert_eq!(rows(&out), Vec::<Value>::new(), "{label}");
        let replaced = call.replace("Odalys", "Elian").replace("Marisol", "Zane");
        assert_eq!(repo.read("call.yaml"), replaced);

        let out = scan_with_map(&repo, "call.yaml");
        assert_exit(&out, 0);
        assert_eq!(rows(&out), Vec::<Value>::new(), "{label}");
        // Without the map, the same step does report them: each whole where the label's
        // manifest trims no words, but for the title a name rule leaves out.
        let found = repo.scan("call.yaml");
        assert!(found.len() >= spans.len(), "{found:?}");
        if label == "EXACT" {
            for span in spans {
                let value = span.strip_prefix("Dr. ").unwrap_or(span);
                assert!(found.contains(&(label.into(), value.into())), "{span}");
            }
        }
    }
}

#[test]
fn a_name_holding_any_word_but_fakes_titles_and_listed_words_is_reported() {
    let repo = Repo::new();
    // A name the map holds as real is reported by a scan, and replaced.
    known_names_then_model(&repo, "HCW", &["Sure, Elian"]);
    let original = "content: Sure, Odalys. What's your date of birth?\n";
    repo.write("call.yaml", original);
    let out = scan_with_map(&repo, "call.yaml");
    assert_exit(&out, 1);
    assert!(rows(&out).iter().any(|row| row["value"] == "Odalys"));
    assert_exit(&repo.replace(&["call.yaml"]), 0);
    assert_eq!(repo.read("call.yaml"), original.replace("Odalys", "Elian"));

    for (original, reported) in [
        ("Sure, Odalys Castellan", "Sure, Elian Castellan"),
        ("Odalys marisela", "Elian marisela"),
        // A name beside a fake, joined to it or not.
        ("Odalys and Castellan", "Elian and Castellan"),
        // A listed word right after a title is a surname.
        ("Dr. Oh, Odalys", "Oh, Elian"),
    ] {
        // The model reports the span once the fake is written, with its title left out.
        let span = original.replace("Odalys", "Elian");
        known_names_then_model(&repo, "EXACT", &[&span]);
        repo.write("note.txt", &format!("{original}\n"));
        let out = repo.replace(&["note.txt"]);
        assert_exit(&out, 1);
        let left = rows(&out);
        assert_eq!(left.len(), 1, "{left:?}");
        assert_eq!(left[0]["value"], reported);
        assert_eq!(left[0]["reason"], "found after replacing");
        assert_eq!(repo.read("note.txt"), format!("{span}\n"));

        let out = scan_with_map(&repo, "note.txt");
        assert_exit(&out, 1);
        let found = rows(&out);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0]["value"], reported);
    }

    // A listed word alone, with no fake beside it, is not excused by the map.
    known_names_then_model(&repo, "EXACT", &["Sure"]);
    repo.write("note.txt", "Sure thing\n");
    let out = scan_with_map(&repo, "note.txt");
    assert_exit(&out, 1);
    assert_eq!(rows(&out)[0]["value"], "Sure");
}

/// Text a `patterns` step matches first, then the plugin standing in for the model, which
/// reports each of `names` and of `ids`, and a piece of the word `patients`.
fn pattern_then_model(repo: &Repo, pattern: &str, names: &str, ids: &str) {
    repo.write(
        "workflow.yaml",
        &json!({
            "schema_version": 1,
            "steps": {
                "house": {"uses": "patterns", "with": {"regexes": [
                    {"regex": pattern, "label": "HOUSE"}
                ]}},
                "model": {"uses": "pieces", "needs": ["house"], "with": {"markers": [
                    piece("HCW", names),
                    piece("HCW", "(?P<piece>pati)ents"),
                    piece("ID", ids)
                ]}}
            },
            "replace": {
                "HOUSE": {"with": "token", "token": "house"},
                "ID": {"with": "digits"},
                "HCW": {"with": "name"}
            }
        })
        .to_string(),
    );
}
/// The plugin, value and start of each finding of a scan of `path` given known values.
fn scan_known(repo: &Repo, path: &str) -> Vec<(String, String, u64)> {
    let out = repo.cli(&[
        "scan",
        "--workflow",
        "workflow.yaml",
        "--known-values",
        "known.txt",
        "--format",
        "json",
        path,
    ]);
    assert_exit(&out, 1);
    rows(&out)
        .iter()
        .map(|row| {
            (
                text(&row["plugin"]),
                text(&row["value"]),
                row["start"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_model_finding_on_a_lowercase_identifier_key_is_structure_and_any_other_is_reported() {
    let repo = Repo::new();
    repo.write("known.txt", "Marisol\n");
    let names = r"\b(?:vars|call_2|marisol|Odalys Ramirez|Odalys)\b";
    let ids = r"\b(?:48213377|2nd_call|member_id|Case_Notes)\b";
    // The masked `house_key` opens its line with `*`, which YAML reads as an alias.
    pattern_then_model(&repo, r"\bhouse_key\b", names, ids);

    let structure = [
        (
            "case.yaml",
            "house: plain\ncase:\n  vars:\n    call_2: {vars: 1}\n  \"call_2\": yes\n  member_id: 1\n  patients: 1\n",
        ),
        (
            "case.json",
            "{\"case\": {\"vars\": {\"call_2\": 1, \"patients\": 1}, \"list\": [{\"vars\" : null}]}}\n",
        ),
    ];
    for (path, document) in structure {
        repo.write(path, document);
        let out = repo.cli(&["scan", "--workflow", "workflow.yaml", path]);
        assert_exit(&out, 0);
        let out = repo.replace(&[path]);
        assert_exit(&out, 0);
        assert_eq!(rows(&out), Vec::<Value>::new());
        assert_eq!(repo.read(path), document);
    }

    let reported = [
        (
            "kept.yaml",
            "vars:\n  marisol: 1\n  48213377: 1\n  2nd_call: 1\n  house_key: 1\n  Odalys Ramirez: 1\n  Odalys: 1\n  Case_Notes: 1\n  note: vars\n",
        ),
        (
            "kept.json",
            "{\"vars\": {\"marisol\": 1, \"48213377\": 1, \"2nd_call\": 1, \"house_key\": 1, \"Odalys Ramirez\": 1, \"Odalys\": 1, \"Case_Notes\": 1, \"note\": \"vars\"}}\n",
        ),
    ];
    for (path, document) in reported {
        repo.write(path, document);
        let found = scan_known(&repo, path);
        let of = |plugin: &str| -> Vec<&str> {
            let mine = found.iter().filter(|(by, ..)| by == plugin);
            mine.map(|(_, value, _)| value.as_str()).collect()
        };
        assert_eq!(of("patterns"), ["house_key"], "{path}");
        assert_eq!(of("known-values"), ["marisol"], "{path}");
        let by_model = [
            "48213377",
            "2nd_call",
            "Odalys Ramirez",
            "Odalys",
            "Case_Notes",
            "vars",
        ];
        assert_eq!(of("pieces"), by_model, "{path}");
        let value = document.rfind("vars").unwrap() as u64;
        assert_eq!(found.last().unwrap().2, value, "the value, not the key");

        // Once `replace` records the value as real, its key is a known value too.
        repo.replace(&[path]);
        let fake = repo.map()["vars"].to_lowercase();
        let replaced = repo.read(path);
        assert_eq!(replaced.matches(&fake).count(), 2, "{replaced}");
        assert!(!replaced.contains("vars"), "{replaced}");
        assert!(!replaced.contains("Odalys"), "{replaced}");
    }
}

#[test]
fn only_a_model_label_in_a_whole_document_that_parses_drops_an_identifier_key() {
    let repo = Repo::new();
    let replaced = json!({"label": "HCW", "pattern": "with_own", "replacement": "other"});
    repo.workflow(
        &json!([piece("HCW", "vars"), piece("EXACT", "undeclared"), replaced]),
        json!({}),
    );
    // `EXACT` declares no span, so its plugin is no model for it.
    repo.write("labels.yaml", "vars: 1\nundeclared: 1\nwith_own: 1\n");
    assert_eq!(repo.scan("labels.yaml"), pairs(&[("EXACT", "undeclared")]));

    let vars = pairs(&[("HCW", "vars")]);
    for (path, document) in [("vars.txt", "vars:\n"), ("broken.json", "{\"vars\": \n")] {
        repo.write(path, document);
        assert_eq!(repo.scan(path), vars, "{path}");
    }

    let scan = ["scan", "--workflow", "workflow.yaml", "--format", "json"];
    let found = |command: &mut Command| {
        let out = command.output().unwrap();
        assert_exit(&out, 1);
        let found = rows(&out);
        let found = found
            .iter()
            .map(|row| (text(&row["label"]), text(&row["value"])));
        found.collect::<Vec<_>>()
    };
    // A JSON leaf is a value alone, and its key is not read.
    repo.write("leaves.json", "{\"vars\": \"vars\"}\n");
    let leaves = [&scan[..], &["--json", "leaves.json"]].concat();
    assert_eq!(found(&mut repo.command(&leaves)), vars);

    repo.write("case.yaml", "vars:\n");
    let stdin = std::fs::File::open(repo.root().join("case.yaml")).unwrap();
    assert_eq!(found(repo.command(&scan).stdin(stdin)), vars);

    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        command.current_dir(repo.root()).args(args);
        assert_exit(&command.output().unwrap(), 0);
    };
    let identity = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];
    git(&["init", "--quiet"]);
    git(&["add", "case.yaml"]);
    git(&[&identity[..], &["commit", "--quiet", "-m", "base"]].concat());
    let diff = [&scan[..], &["--git-diff", "HEAD"]].concat();
    repo.write("case.yaml", "vars:\nother:\n  vars:\n");
    assert_eq!(found(&mut repo.command(&diff)), vars);
}
// llmlint: ignore-end[binary_e2e_is_its_own_crate]
