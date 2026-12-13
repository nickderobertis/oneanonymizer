//! The presidio plugin, installed and run through the built CLI on generated exports.
#[path = "../../../testdata/support.rs"]
mod support;
use support::{Cli, assert_success, flagged, seeds};

const KINDS: [&str; 4] = ["SSN", "PHONE", "EMAIL", "ADDRESS"];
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
/// The (format, identifier type) pairs presidio is measured not to flag in full. Empty:
/// it flags every seeded SSN, phone, e-mail address and street address in every format.
const GAPS: [(&str, &str); 0] = [];

#[test]
fn presidio_flags_seeded_identifiers_in_every_format_offline_and_nothing_in_clean_code() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let plugins = support::plugin_directory(temp.path(), &["presidio"]);
    let mut cli = Cli::new(support::built_cli(), &data, temp.path()).with_plugins(&plugins);
    let exports = temp.path().join("exports");
    let names: Vec<String> = FORMATS.iter().map(|f| format!("{f}/300")).collect();
    support::generate(
        &exports,
        &names.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let workflow = temp.path().join("presidio.yaml");
    std::fs::write(
        &workflow,
        "schema_version: 1\nsteps:\n  presidio:\n    uses: presidio@1\n",
    )
    .unwrap();
    let workflow = workflow.to_str().unwrap();

    // Before installation a scan is an error that names the command to run.
    let missing = cli.scan(&exports, &["code/300/clean", "--workflow", workflow]);
    assert_eq!(missing.code, Some(2), "{}", missing.stderr);
    assert!(
        missing
            .stderr
            .contains("oneanonymizer plugins install presidio"),
        "{}",
        missing.stderr
    );

    // Install the previous manifest and adapter through the public command first.
    // Its detect call deliberately bypasses the chunker, as 1.0.0 did.
    let manifest = plugins.join("presidio/oneanonymizer-plugin.toml");
    let adapter = plugins.join("presidio/adapter.py");
    let fixed_manifest = std::fs::read_to_string(&manifest).unwrap();
    let fixed_adapter = std::fs::read_to_string(&adapter).unwrap();
    std::fs::write(&manifest, fixed_manifest.replace("1.0.1", "1.0.0")).unwrap();
    std::fs::write(
        &adapter,
        fixed_adapter.replace("1.0.1", "1.0.0").replace(
            "\"findings\": detect(engine,",
            "\"findings\": detect_piece(engine,",
        ),
    )
    .unwrap();
    assert_success(&cli.run(&exports, &["plugins", "install", "presidio"]));
    assert_success(&cli.run(&exports, &["plugins", "check"]));
    let previous = data.join("plugins/presidio/1.0.0");
    let previous_adapter = std::fs::read(previous.join("adapter/adapter.py")).unwrap();

    std::fs::write(&manifest, fixed_manifest).unwrap();
    std::fs::write(&adapter, fixed_adapter).unwrap();
    let missing = cli.run(&exports, &["plugins", "check"]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("environment missing"));
    let listed = cli.run(&exports, &["plugins", "list"]);
    assert_success(&listed);
    let status: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(status["version"], "1.0.1");
    assert_eq!(status["installed"], false);
    assert_success(&cli.run(&exports, &["plugins", "install", "presidio"]));
    assert_success(&cli.run(&exports, &["plugins", "check"]));
    assert_eq!(
        std::fs::read(previous.join("adapter/adapter.py")).unwrap(),
        previous_adapter,
        "the previous install remains intact while the fixed version installs separately"
    );
    assert!(
        support::environment(&data, "presidio")
            .join("tldextract")
            .is_dir(),
        "the public suffix list is seeded into the environment at install"
    );
    let connections = support::record_connections(&data, "presidio", &mut cli);

    // Short input retains the established labels, offsets and exit semantics.
    let short = "Call (202) 555-0142.\n";
    std::fs::write(exports.join("short.txt"), short).unwrap();
    let scan = cli.scan(&exports, &["short.txt", "--workflow", workflow]);
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    assert_eq!(scan.findings.len(), 1, "{:?}", scan.findings);
    let phone = &scan.findings[0];
    assert_eq!(
        (
            phone.start,
            phone.end,
            phone.label.as_str(),
            phone.value.as_str()
        ),
        (5, 19, "PHONE", "(202) 555-0142")
    );

    // One phone is wholly in the overlap; another crosses the first window's
    // maximum end (999,999). A third is beyond spaCy's original million limit.
    let mut long = " ".repeat(999_500);
    long.push_str("(202) 555-0142");
    long.push_str(&" ".repeat(999_990 - long.len()));
    long.push_str("(303) 555-0143");
    long.push_str(&" ".repeat(1_005_000 - long.len()));
    long.push_str("(404) 555-0144");
    std::fs::write(exports.join("long.txt"), &long).unwrap();
    let scan = cli.scan(&exports, &["long.txt", "--workflow", workflow]);
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    assert_eq!(scan.findings.len(), 3, "{:?}", scan.findings);
    for start in [999_500, 999_990, 1_005_000] {
        let matches: Vec<_> = scan.findings.iter().filter(|f| f.start == start).collect();
        assert_eq!(matches.len(), 1, "{:?}", scan.findings);
        let finding = matches[0];
        assert_eq!(finding.end, start + 14);
        assert_eq!(finding.value, long[start..start + 14]);
        assert_eq!(finding.label, "PHONE");
        assert_eq!(finding.plugin, "presidio");
    }

    // With no whitespace available, splitting still advances and recovers the
    // phone after the oversized token instead of crashing or looping forever.
    let unbroken = format!("{} Call (202) 555-0142.", "x".repeat(1_000_010));
    std::fs::write(exports.join("unbroken.txt"), &unbroken).unwrap();
    let scan = cli.scan(&exports, &["unbroken.txt", "--workflow", workflow]);
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    assert_eq!(scan.findings.len(), 1, "{:?}", scan.findings);
    assert_eq!(scan.findings[0].start, 1_000_016);
    assert_eq!(scan.findings[0].value, "(202) 555-0142");

    let clean = cli.scan(&exports, &["code/300/clean", "--workflow", workflow]);
    assert_eq!(clean.code, Some(0), "{}", clean.stderr);
    assert!(clean.findings.is_empty(), "{:?}", clean.findings);

    let mut rows = Vec::new();
    for format in FORMATS {
        let prefix = format!("{format}/300/seeded/");
        let scan = cli.scan(&exports, &[&prefix, "--workflow", workflow]);
        assert_eq!(scan.code, Some(1), "{format}: {}", scan.stderr);
        assert!(scan.findings.iter().all(|f| f.plugin == "presidio"));
        let seeds = seeds(&exports.join(format).join("300"));
        let mut cells = Vec::new();
        for kind in KINDS {
            let seeded: Vec<_> = seeds.iter().filter(|s| s.kind == kind).collect();
            let missed: Vec<_> = seeded
                .iter()
                .filter(|s| flagged(s, &scan.findings, &prefix, "presidio").is_empty())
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
    // Every format writes a phone, so no column of the table is vacuous.
    assert!(rows.iter().all(|(_, cells)| cells[1].is_some()));
    println!(
        "{}",
        support::recall_table("presidio recall, flagged/seeded", &KINDS, &rows)
    );

    // X12 writes a phone as ten bare digits behind the PER segment's TE qualifier.
    let x12 = temp.path().join("x12");
    std::fs::create_dir(&x12).unwrap();
    std::fs::write(
        x12.join("claim.x12"),
        "PER*IC*BILLING*TE*6145550142~\nREF*D9*6145550142~\n",
    )
    .unwrap();
    let scan = cli.scan(&x12, &["claim.x12", "--workflow", workflow]);
    let phones: Vec<_> = scan
        .findings
        .iter()
        .filter(|f| f.label == "PHONE")
        .collect();
    assert_eq!(phones.len(), 1, "{:?}", scan.findings);
    assert_eq!(
        (phones[0].start, phones[0].value.as_str()),
        (18, "6145550142")
    );

    // A step's policy replaces a label's default rule.
    let with_policy = |policy: &str| {
        let path = temp.path().join("policy.yaml");
        std::fs::write(
            &path,
            format!(
                "schema_version: 1\nsteps:\n  presidio:\n    uses: presidio@1\n    with: {policy}\n"
            ),
        )
        .unwrap();
        path.to_str().unwrap().to_owned()
    };
    std::fs::write(
        x12.join("phones.txt"),
        "PER*IC*BILLING*TE*6145550142~\ncall 614-555-0143\n",
    )
    .unwrap();
    let phones = |policy: &str| -> Vec<String> {
        let scan = cli.scan(&x12, &["phones.txt", "--workflow", &with_policy(policy)]);
        assert_eq!(scan.code, Some(1), "{policy}: {}", scan.stderr);
        scan.findings
            .into_iter()
            .filter(|f| f.label == "PHONE")
            .map(|f| f.value)
            .collect()
    };
    assert_eq!(phones("{}"), ["6145550142", "614-555-0143"]);
    assert_eq!(
        phones("{policy: {PHONE: {min: 0.7, recognizers: [X12TelephoneRecognizer]}}}"),
        ["6145550142"]
    );
    let strict = with_policy("{policy: {PHONE: {min: 1.0}}}");
    let scan = cli.scan(&x12, &["claim.x12", "--workflow", &strict]);
    assert!(
        scan.findings.iter().all(|f| f.label != "PHONE"),
        "{:?}",
        scan.findings
    );
    // Anything the policy cannot mean is an error, never a silent default.
    for refused in [
        "{threshold: 0.5}",
        "{policy: [PHONE]}",
        "{policy: {NAME: {min: 0.5}}}",
        "{policy: {PHONE: {}}}",
        "{policy: {PHONE: {min: high}}}",
        "{policy: {PHONE: {min: 1.5}}}",
        "{policy: {PHONE: {min: 0.7, score: 1}}}",
        "{policy: {PHONE: {min: 0.7, recognizers: X12TelephoneRecognizer}}}",
        "{policy: {PHONE: {min: 0.7, recognizers: [X12TelephonRecognizer]}}}",
        "{policy: {EMAIL: {min: 0.5, allow_list: sometimes}}}",
    ] {
        let scan = cli.scan(&x12, &["claim.x12", "--workflow", &with_policy(refused)]);
        assert_eq!(scan.code, Some(2), "{refused}: {:?}", scan.findings);
    }

    // A date is flagged beside a birth word, a record number behind its prefix or beside a
    // context word, and neither without one.
    std::fs::write(
        x12.join("record.txt"),
        "dob: 1957-03-14\nborn March 14, 1957\nMRN-12345678\npatient chart 23456789\n",
    )
    .unwrap();
    let scan = cli.scan(&x12, &["record.txt", "--workflow", workflow]);
    let found: Vec<_> = scan
        .findings
        .iter()
        .map(|f| (f.label.as_str(), f.value.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("DATE", "1957-03-14"),
            ("DATE", "March 14, 1957"),
            ("MRN", "MRN-12345678"),
            ("MRN", "23456789")
        ]
    );
    std::fs::write(
        x12.join("release.txt"),
        "updated 2024-03-14\nreleased March 14, 2024\nbuild 34567890\n",
    )
    .unwrap();
    let scan = cli.scan(&x12, &["release.txt", "--workflow", workflow]);
    assert_eq!(scan.code, Some(0), "{:?}", scan.findings);

    // Reserved-name and automated-sender addresses are allow-listed; a person's is not.
    std::fs::write(
        x12.join("mail.txt"),
        "to: patient@example.com\nfrom: noreply@clinic.org\ncc: ava.fakename@gmail.com\n",
    )
    .unwrap();
    let scan = cli.scan(&x12, &["mail.txt", "--workflow", workflow]);
    let mail: Vec<_> = scan.findings.iter().map(|f| f.value.as_str()).collect();
    assert_eq!(mail, ["ava.fakename@gmail.com"]);
    let unlisted = with_policy("{policy: {EMAIL: {min: 0.5, allow_list: false}}}");
    let scan = cli.scan(&x12, &["mail.txt", "--workflow", &unlisted]);
    let mail: Vec<_> = scan.findings.iter().map(|f| f.value.as_str()).collect();
    assert_eq!(
        mail,
        [
            "patient@example.com",
            "noreply@clinic.org",
            "ava.fakename@gmail.com"
        ]
    );

    support::assert_adapter_holds_its_protocol(
        &data,
        "presidio",
        &["EMAIL", "SSN", "MRN", "PHONE", "DATE", "ADDRESS"],
    );

    // Every scan above ran with the proxy variables at a closed port and opened no socket.
    let log = std::fs::read_to_string(&connections).unwrap();
    assert!(log.lines().count() >= FORMATS.len(), "{log}");
    for line in log.lines() {
        assert_eq!(line, "started with HTTPS_PROXY=http://127.0.0.1:9", "{log}");
    }
}
