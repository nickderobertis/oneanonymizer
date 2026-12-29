//! The stanford plugin, installed and run through the built CLI on generated exports.
#[path = "../../../testdata/support.rs"]
mod support;
use support::{Cli, STANFORD_GAPS as GAPS, assert_success, flagged, seeds};

const REVISION: &str = "661b9c1c717d3165512d440abc3700c386aefab6";
const KINDS: [&str; 4] = ["PERSON", "MEMBER_ID", "SUBSCRIBER_ID", "INSURANCE_ID"];
const FORMATS: [&str; 9] = [
    "code",
    "yaml_fixture",
    "fhir",
    "hl7",
    "ccda",
    "x12",
    "csv",
    "lab",
    "notes",
];
/// Lists of short values, one a line, whose findings the model starts or ends in the wrong place.
const LISTS: [(&str, &str); 2] = [
    (
        "lists/names.md",
        "- 6016 Kpwirbrnf Ggiq\n- Cresswell\n- Faye\n- Faye Cresswell\n",
    ),
    (
        "lists/versions.md",
        "- oneanonymizer version: 0.4.0\n- onevcs version: 0.80.1\n- oneharness version: 0.42.0\n",
    ),
];
#[test]
fn stanford_flags_seeded_clinical_identifiers_in_every_format_from_the_pinned_revision_offline() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let plugins = support::plugin_directory(temp.path(), &["stanford"]);
    let mut cli = Cli::new(support::built_cli(), &data, temp.path()).with_plugins(&plugins);
    let exports = temp.path().join("exports");
    let names: Vec<String> = FORMATS.iter().map(|f| format!("{f}/300")).collect();
    support::generate(
        &exports,
        &names.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let workflow = temp.path().join("stanford.yaml");
    std::fs::write(
        &workflow,
        "schema_version: 1\nsteps:\n  stanford:\n    uses: stanford@1\n",
    )
    .unwrap();
    let workflow = workflow.to_str().unwrap();

    // A missing environment is an error that names the command to run.
    let missing = cli.scan(&exports, &["lab/300/seeded", "--workflow", workflow]);
    assert_eq!(missing.code, Some(2), "{}", missing.stderr);
    assert!(missing.findings.is_empty());
    assert!(
        missing
            .stderr
            .contains("oneanonymizer plugins install stanford"),
        "{}",
        missing.stderr
    );

    assert_success(&cli.run(&exports, &["plugins", "install", "stanford"]));
    let model = support::environment(&data, "stanford").join("model");
    assert_eq!(
        std::fs::read_to_string(model.join("revision"))
            .unwrap()
            .trim(),
        REVISION
    );
    let connections = support::record_connections(&data, "stanford", &mut cli);

    // One process reads every format, as one workflow step does.
    let directories: Vec<String> = FORMATS.iter().map(|f| format!("{f}/300/seeded")).collect();
    let mut args: Vec<&str> = directories.iter().map(String::as_str).collect();
    std::fs::create_dir(exports.join("lists")).unwrap();
    for (file, text) in LISTS {
        std::fs::write(exports.join(file), text).unwrap();
    }
    args.push("lists");
    args.extend(["--workflow", workflow]);
    let scan = cli.scan(&exports, &args);
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    assert!(scan.findings.iter().all(|f| f.plugin == "stanford"));
    let mut rows = Vec::new();
    for format in FORMATS {
        let prefix = format!("{format}/300/seeded/");
        let seeds = seeds(&exports.join(format).join("300"));
        let mut cells = Vec::new();
        for kind in KINDS {
            let seeded: Vec<_> = seeds.iter().filter(|s| s.kind == kind).collect();
            let missed: Vec<_> = seeded
                .iter()
                .filter(|s| flagged(s, &scan.findings, &prefix, "stanford").is_empty())
                .map(|s| &s.text)
                .collect();
            let hit = seeded.len() - missed.len();
            if GAPS.contains(&(format, kind)) {
                assert!(!missed.is_empty(), "{format} {kind} is no longer a gap");
                assert!(hit > 0, "{format} {kind}: none of {} flagged", seeded.len());
            } else {
                assert!(missed.is_empty(), "{format} {kind} not flagged: {missed:?}");
            }
            cells.push((!seeded.is_empty()).then_some((hit, seeded.len())));
        }
        rows.push((format.to_string(), cells));
    }
    // Every format writes a patient name and a member number, and code writes all four
    // types, so no asserted cell is vacuous.
    assert!(
        rows.iter()
            .all(|(_, cells)| cells[0].is_some() && cells[1].is_some())
    );
    let (code, cells) = &rows[0];
    assert_eq!(code, "code");
    for (kind, cell) in KINDS.iter().zip(cells) {
        let (hit, seeded) = cell.unwrap_or_else(|| panic!("code seeds no {kind}"));
        assert!(seeded > 0 && hit == seeded, "code {kind}: {hit}/{seeded}");
    }
    println!(
        "{}",
        support::recall_table("stanford recall, flagged/seeded", &KINDS, &rows)
    );

    // Every label the manifest declares is one the model reports here, dates of birth as
    // DATE and phones as PHONE among them.
    for label in [
        "PATIENT", "HCW", "HOSPITAL", "VENDOR", "DATE", "ID", "PHONE",
    ] {
        assert!(
            scan.findings.iter().any(|f| f.label == label),
            "no {label} finding"
        );
    }
    for (kind, label) in [("DOB", "DATE"), ("PHONE", "PHONE")] {
        let seeds = seeds(&exports.join("yaml_fixture/300"));
        assert!(
            seeds.iter().filter(|s| s.kind == kind).any(|s| {
                flagged(s, &scan.findings, "yaml_fixture/300/seeded/", "stanford")
                    .iter()
                    .any(|f| f.label == label)
            }),
            "no seeded {kind} labelled {label}"
        );
    }

    let listed: Vec<_> = scan
        .findings
        .iter()
        .filter(|f| LISTS.iter().any(|(file, _)| f.source == *file))
        .collect();
    for finding in &listed {
        let value = &finding.value;
        let characters = value.chars().filter(|c| c.is_alphanumeric()).count();
        assert!(characters >= 2, "{finding:?}");
        assert!(!value.contains(['\n', '\r']), "{finding:?}");
    }
    let found = |file: &str, value: &str| {
        listed
            .iter()
            .any(|finding| finding.source == file && finding.value == value)
    };
    for value in ["Kpwirbrnf Ggiq", "Cresswell", "Faye"] {
        assert!(found("lists/names.md", value), "{value}: {listed:?}");
    }

    // The model was read from the environment with the Hugging Face libraries offline in
    // the adapter's own process: no socket opened, no name looked up.
    // Python writes the log in text mode, so Windows ends its lines with CRLF.
    let log = std::fs::read_to_string(&connections)
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(
        log.trim(),
        "started with HTTPS_PROXY=http://127.0.0.1:9\n\
         loading the model with HF_HUB_OFFLINE=1 TRANSFORMERS_OFFLINE=1"
    );

    // Text with nothing to read is answered without findings.
    std::fs::write(exports.join("blank.txt"), " \n\n").unwrap();
    let scan = cli.scan(&exports, &["blank.txt", "--workflow", workflow]);
    assert_eq!(scan.code, Some(0), "{}", scan.stderr);
    assert!(scan.findings.is_empty());

    support::assert_adapter_holds_its_protocol(
        &data,
        "stanford",
        &[
            "PATIENT", "HCW", "HOSPITAL", "VENDOR", "DATE", "ID", "PHONE",
        ],
    );

    // A model that is not the pinned revision is refused, naming the repair.
    std::fs::write(model.join("revision"), "0000000\n").unwrap();
    let scan = cli.scan(&exports, &["lab/300/seeded", "--workflow", workflow]);
    assert_eq!(scan.code, Some(2), "{}", scan.stderr);

    // The plugin takes no settings.
    std::fs::write(model.join("revision"), format!("{REVISION}\n")).unwrap();
    let configured = temp.path().join("configured.yaml");
    std::fs::write(
        &configured,
        "schema_version: 1\nsteps:\n  stanford:\n    uses: stanford@1\n    with: {threshold: 0.5}\n",
    )
    .unwrap();
    let scan = cli.scan(
        &exports,
        &["lab/300/seeded", "--workflow", configured.to_str().unwrap()],
    );
    assert_eq!(scan.code, Some(2), "{}", scan.stderr);
}
