//! The presidio plugin, installed and run through the built CLI on generated exports.
#[path = "../../../testdata/support.rs"]
mod support;
use std::path::Path;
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
    std::fs::write(&manifest, fixed_manifest.replace("1.0.3", "1.0.0")).unwrap();
    std::fs::write(
        &adapter,
        fixed_adapter.replace("1.0.3", "1.0.0").replace(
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
    assert_eq!(status["version"], "1.0.3");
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
            .join("public_suffix_list.txt")
            .is_file(),
        "the public suffix list is seeded into the environment at install"
    );
    let connections = support::record_connections(&data, "presidio", &mut cli);

    appointments_are_no_address_and_streets_are(&cli, &exports, workflow);
    #[cfg(unix)]
    a_read_only_install_scans_emails_and_urls_offline(
        &cli,
        temp.path(),
        &support::environment(&data, "presidio"),
        &connections,
        workflow,
    );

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

/// A time, or a number beside a doctor's title, opens no street address, and a street
/// address is found capitalized and in lowercase.
fn appointments_are_no_address_and_streets_are(cli: &Cli, directory: &Path, workflow: &str) {
    let spoken = [
        "- agent: You are booked on Tuesday at 10 AM with Dr. Brandvold.",
        "at 3:30 pm with Dr. Ito",
        "at 9 a.m. with dr. okafor",
        "at 9 A.M. with Dr. Okafor",
        "at 4 P.M. with Dr Lane",
        "10 am fernhollow drive",
        "you are number 12 with Dr. Brandvold",
        "room 4 with Dr. Ito",
        "room 4 with dr. okafor",
        "ROOM 4 WITH DR. ITO",
        "you are number 12 with Dr Lane",
        "there are 3 openings before Dr. Ito",
        "we have 3 openings Dr. Ito",
        "we have 3 openings dr. okafor",
        "you have 2 appointments Dr. Ito",
        "be on floor 4 at St. Brannoc's",
    ];
    let streets = [
        ("12 Fernhollow Drive", "12 Fernhollow Drive"),
        ("12 Fernhollow Dr.", "12 Fernhollow Dr."),
        ("i live at 12 fernhollow drive", "12 fernhollow drive"),
        ("i live at 12 fernhollow dr", "12 fernhollow dr"),
        ("i live at 12 fernhollow dr. thanks", "12 fernhollow dr."),
        ("12 Fernhollow Dr. Springfield", "12 Fernhollow Dr."),
        ("12 fernhollow Dr. Springfield", "12 fernhollow Dr."),
        ("12 fernhollow dr. springfield", "12 fernhollow dr."),
        ("5 Amber Court", "5 Amber Court"),
        ("7 Dr Brannoc St", "7 Dr Brannoc St"),
        (
            "at 12 Fernhollow Drive with Dr Lane at 10 AM",
            "12 Fernhollow Drive",
        ),
    ];
    let files = directory.join("appointments");
    std::fs::create_dir(&files).unwrap();
    std::fs::write(files.join("spoken.txt"), spoken.join("\n")).unwrap();
    std::fs::write(
        files.join("streets.txt"),
        streets.map(|(line, _)| line).join("\n"),
    )
    .unwrap();
    let scan = cli.scan(
        &files,
        &["spoken.txt", "streets.txt", "--workflow", workflow],
    );
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    let found: Vec<_> = scan
        .findings
        .iter()
        .filter(|f| f.label == "ADDRESS")
        .map(|f| (f.source.rsplit('/').next().unwrap(), f.value.as_str()))
        .collect();
    let expected = streets.map(|(_, address)| ("streets.txt", address));
    assert_eq!(found, expected);
}

/// Every path under a directory, with what shows a change to it.
#[cfg(unix)]
type Tree = std::collections::BTreeMap<std::path::PathBuf, (u32, u64, std::time::SystemTime)>;

#[cfg(unix)]
fn tree(directory: &Path) -> Tree {
    use std::os::unix::fs::PermissionsExt;
    let mut entries = Tree::new();
    let mut pending = vec![directory.to_owned()];
    while let Some(path) = pending.pop() {
        let metadata = path.symlink_metadata().unwrap();
        if metadata.is_dir() {
            pending.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        }
        let state = (
            metadata.permissions().mode(),
            metadata.len(),
            metadata.modified().unwrap(),
        );
        entries.insert(path, state);
    }
    entries
}

/// Directories that refuse new, renamed and deleted entries until dropped, so a failed
/// assertion leaves nothing the temporary directory cannot delete. Files keep their modes:
/// uv may hard-link them to its shared cache, whose modes would change too.
#[cfg(unix)]
struct ReadOnlyDirectories(Vec<(std::path::PathBuf, u32)>);
#[cfg(unix)]
impl ReadOnlyDirectories {
    fn new(directory: &Path) -> Self {
        let directories = tree(directory)
            .into_iter()
            .filter(|(path, _)| path.symlink_metadata().unwrap().is_dir())
            .map(|(path, (mode, ..))| (path, mode))
            .collect();
        let read_only = Self(directories);
        read_only.set(|mode| mode & !0o222);
        assert!(
            std::fs::write(directory.join("probe"), "").is_err(),
            "the install directory refuses writes; run the suite as an ordinary user"
        );
        read_only
    }
    fn set(&self, mode: impl Fn(u32) -> u32) {
        use std::os::unix::fs::PermissionsExt;
        for (path, original) in &self.0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode(*original)))
                .unwrap();
        }
    }
}
#[cfg(unix)]
impl Drop for ReadOnlyDirectories {
    fn drop(&mut self) {
        self.set(|mode| mode);
    }
}

/// An install directory nobody can write, as in a sandbox, changes no result, is left as it
/// was, and has the plugin ask the network for nothing.
#[cfg(unix)]
fn a_read_only_install_scans_emails_and_urls_offline(
    cli: &Cli,
    parent: &Path,
    environment: &Path,
    connections: &Path,
    workflow: &str,
) {
    let files = parent.join("read-only");
    std::fs::create_dir(&files).unwrap();
    // The first file's address is allow-listed once its domain is validated, so the scan is clean.
    std::fs::write(
        files.join("reserved.txt"),
        "write to patient@example.com or see https://www.example.com/visits\n",
    )
    .unwrap();
    std::fs::write(
        files.join("person.txt"),
        "write to ava.fakename@gmail.com or see https://www.clinic.co.uk/visits\n",
    )
    .unwrap();
    let scan = |file: &str| {
        let scan = cli.scan(&files, &[file, "--workflow", workflow]);
        let found: Vec<_> = scan
            .findings
            .into_iter()
            .map(|f| (f.start, f.end, f.label, f.value))
            .collect();
        (scan.code, found, scan.stderr)
    };
    let writable = [scan("reserved.txt"), scan("person.txt")];

    let logged = std::fs::read_to_string(connections).unwrap().len();
    let read_only = ReadOnlyDirectories::new(environment);
    let before = tree(environment);
    let reserved = scan("reserved.txt");
    let person = scan("person.txt");
    let after = tree(environment);
    drop(read_only);

    assert_eq!(reserved.0, Some(0), "{}", reserved.2);
    assert!(reserved.1.is_empty(), "{:?}", reserved.1);
    assert_eq!(person.0, Some(1), "{}", person.2);
    let email = "ava.fakename@gmail.com".to_owned();
    assert_eq!(person.1, [(9, 31, "EMAIL".to_owned(), email)]);
    assert_eq!([reserved, person], writable);
    assert_eq!(after, before);

    let log = std::fs::read_to_string(connections).unwrap();
    assert_eq!(
        log[logged..].lines().collect::<Vec<_>>(),
        ["started with HTTPS_PROXY=http://127.0.0.1:9"; 2],
        "each scan started the plugin, which opened no socket and looked up no name"
    );

    // Without its list the plugin stops and says so, never falling back to another list.
    let list = environment.join("public_suffix_list.txt");
    let aside = parent.join("public_suffix_list.txt");
    std::fs::rename(&list, &aside).unwrap();
    let (code, _, error) = scan("person.txt");
    std::fs::rename(&aside, &list).unwrap();
    assert_eq!(code, Some(2), "{error}");
    assert!(
        error.contains("is missing; reinstall the plugin"),
        "{error}"
    );
}
