//! `workflows/clinical.yaml` through the built CLI: both plugins, known values and ignores.
#[path = "../../../testdata/support.rs"]
mod support;
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader},
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
use support::{Cli, assert_success, flagged, seeds};

/// What one plugin process of a scan cost: how long it lived and its peak resident memory.
#[derive(Default, Clone, Copy)]
struct Share {
    seconds: f64,
    peak_rss_kib: u64,
}

/// The plugin processes `scan` has started, by plugin name, with each one's resident
/// memory now and at its peak. Linux only: elsewhere a scan's shares go unrecorded.
fn plugin_processes(scan: u32, data: &Path) -> Vec<(String, u64, u64)> {
    let mut found = Vec::new();
    let Ok(tasks) = std::fs::read_dir(format!("/proc/{scan}/task")) else {
        return found;
    };
    for task in tasks.flatten() {
        let children = std::fs::read_to_string(task.path().join("children")).unwrap_or_default();
        for child in children.split_whitespace() {
            let Ok(directory) = std::fs::read_link(format!("/proc/{child}/cwd")) else {
                continue;
            };
            // A plugin runs in `<data>/plugins/<name>/<version>/adapter`.
            let Ok(tail) = directory.strip_prefix(data.join("plugins")) else {
                continue;
            };
            let Some(name) = tail.iter().next().and_then(|name| name.to_str()) else {
                continue;
            };
            let (now, peak) = memory(child);
            found.push((name.to_owned(), now, peak));
        }
    }
    found
}

/// A process's resident memory now and at its peak, in KiB; zeros once it is gone.
fn memory(process: &str) -> (u64, u64) {
    let status = std::fs::read_to_string(format!("/proc/{process}/status")).unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|value| value.parse().ok())
            .unwrap_or(0)
    };
    (field("VmRSS:"), field("VmHWM:"))
}

/// Run one scan, timing it from process start to its summary line while sampling the
/// plugin processes it starts. Returns its wall clock, each plugin's share and the peak
/// resident memory of the scan and its plugins together.
fn timed_scan(
    cli: &Cli,
    directory: &Path,
    data: &Path,
    args: &[&str],
) -> (f64, BTreeMap<String, Share>, u64) {
    let started = Instant::now();
    let mut child = cli
        .command(directory)
        .arg("scan")
        .args(args)
        .args(["--format", "json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let scan = child.id();
    let stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line.unwrap().starts_with("{\"summary\"") {
                return Some(started.elapsed().as_secs_f64());
            }
        }
        None
    });
    let data = data.canonicalize().unwrap();
    let mut seen: BTreeMap<String, (Instant, Instant, u64)> = BTreeMap::new();
    let mut peak = 0;
    while !reader.is_finished() {
        let now = Instant::now();
        let mut resident = memory(&scan.to_string()).0;
        for (name, rss, high) in plugin_processes(scan, &data) {
            resident += rss;
            let entry = seen.entry(name).or_insert((now, now, 0));
            entry.1 = now;
            entry.2 = entry.2.max(high);
        }
        peak = peak.max(resident);
        std::thread::sleep(Duration::from_millis(10));
    }
    let wall = reader
        .join()
        .unwrap()
        .expect("the scan printed its summary line");
    assert!(child.wait().unwrap().code().is_some());
    let shares = seen
        .into_iter()
        .map(|(name, (first, last, high))| {
            (
                name,
                Share {
                    seconds: (last - first).as_secs_f64(),
                    peak_rss_kib: high,
                },
            )
        })
        .collect();
    (wall, shares, peak)
}

#[test]
fn clinical_workflow_combines_both_plugins_known_values_and_reviewed_ignores() {
    let checkout = support::checkout();
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let plugins = support::plugin_directory(temp.path(), &["presidio", "stanford"]);
    let cli = Cli::new(support::built_cli(), &data, temp.path()).with_plugins(&plugins);
    let exports = temp.path().join("exports");
    support::generate(&exports, &["mixed/1500", "fixtures"]);
    let export = exports.join("mixed/1500");
    let workflow = checkout.join("workflows/clinical.yaml");
    let workflow = workflow.to_str().unwrap();
    let known = export.join("known-values.txt");
    let known = known.to_str().unwrap();

    // Before installation the workflow is refused, naming the command to run.
    let refused = cli.run(&exports, &["workflow", "validate", workflow]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("oneanonymizer plugins install"));
    assert_success(&cli.run(&exports, &["plugins", "install", "presidio", "stanford"]));
    assert_success(&cli.run(&exports, &["workflow", "validate", workflow]));

    // The realistic export, seeded: each detector adds what the other lacks.
    let seeded = export.join("seeded");
    let combined = cli.scan(
        &seeded,
        &[".", "--workflow", workflow, "--known-values", known],
    );
    assert_eq!(combined.code, Some(1), "{}", combined.stderr);
    assert!(
        combined
            .findings
            .iter()
            .all(|f| ["presidio", "stanford", "known-values"].contains(&f.plugin.as_str()))
    );
    let stanford_only = temp.path().join("stanford.yaml");
    std::fs::write(
        &stanford_only,
        "schema_version: 1\nsteps:\n  stanford:\n    uses: stanford@1\n",
    )
    .unwrap();
    let alone = cli.scan(
        &seeded,
        &[".", "--workflow", stanford_only.to_str().unwrap()],
    );
    assert_eq!(alone.code, Some(1), "{}", alone.stderr);
    let seeds = seeds(&export);
    let in_pid_field = |seed: &support::Seed| {
        let text = std::fs::read_to_string(seeded.join(&seed.path)).unwrap();
        let before: String = text.chars().take(seed.spans[0].0).collect();
        before.rsplit('\n').next().unwrap().starts_with("PID|")
    };
    let address = seeds
        .iter()
        .find(|s| {
            s.format == "hl7"
                && s.kind == "ADDRESS"
                && in_pid_field(s)
                && !flagged(s, &combined.findings, "", "presidio").is_empty()
                && flagged(s, &combined.findings, "", "stanford").is_empty()
                && flagged(s, &alone.findings, "", "stanford").is_empty()
        })
        .expect(
            "an HL7 PID street address presidio flags and the model, alone or after it, does not",
        );
    assert_eq!(
        flagged(address, &combined.findings, "", "presidio")[0].label,
        "ADDRESS"
    );
    let name = seeds
        .iter()
        .find(|s| {
            s.kind == "PERSON"
                && s.known.is_none()
                && !flagged(s, &combined.findings, "", "stanford").is_empty()
                && flagged(s, &combined.findings, "", "presidio").is_empty()
        })
        .expect("a patient name the model flags and presidio does not");
    assert_eq!(
        flagged(name, &combined.findings, "", "stanford")[0].label,
        "PATIENT"
    );

    // The model reads the text with presidio's findings masked: an SSN it flags on the
    // raw text is presidio's alone in the workflow.
    let masked = seeds
        .iter()
        .find(|s| {
            s.kind == "SSN"
                && s.known.is_none()
                && !flagged(s, &alone.findings, "", "stanford").is_empty()
                && !flagged(s, &combined.findings, "", "presidio").is_empty()
        })
        .expect("an SSN both detectors flag on the raw text");
    assert!(flagged(masked, &combined.findings, "", "stanford").is_empty());

    // The workflow's private-terms step reports a declared term beside the detectors.
    let terms = temp.path().join("terms");
    std::fs::create_dir(&terms).unwrap();
    std::fs::write(
        terms.join("note.txt"),
        "Seen at Quillmoss for a routine visit.\n",
    )
    .unwrap();
    let declaration = temp.path().join("private-terms.yaml");
    std::fs::write(&declaration, "schema_version: 3\nterms: [Quillmoss]\n").unwrap();
    let scan = cli.scan(
        &terms,
        &[
            "note.txt",
            "--workflow",
            workflow,
            "--privateterms-levels",
            declaration.to_str().unwrap(),
        ],
    );
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    assert!(
        scan.findings
            .iter()
            .any(|f| f.plugin == "privateterms" && f.value == "Quillmoss"),
        "{:?}",
        scan.findings
    );

    // Every known value is flagged where it was written in another form than recorded.
    let reformatted: Vec<_> = seeds.iter().filter(|s| s.known.is_some()).collect();
    assert_eq!(reformatted.len(), 40);
    for seed in &reformatted {
        assert_ne!(Some(&seed.text), seed.known.as_ref());
        assert!(
            !flagged(seed, &combined.findings, "", "known-values").is_empty(),
            "known value {:?} not flagged as {:?}",
            seed.known,
            seed.text
        );
    }

    // The cells the model alone is measured to miss in part are covered once their values
    // are known: every seed of each such cell is flagged by known-values, at least one of
    // them a seed the model, run in the same workflow, leaves unflagged.
    let mut gap_formats: Vec<&str> = support::STANFORD_GAPS.iter().map(|(f, _)| *f).collect();
    gap_formats.sort_unstable();
    gap_formats.dedup();
    let gap_exports: Vec<String> = gap_formats.iter().map(|f| format!("{f}/300")).collect();
    support::generate(
        &exports,
        &gap_exports.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let gap_seeds: Vec<(String, support::Seed)> = support::STANFORD_GAPS
        .iter()
        .flat_map(|(format, kind)| {
            support::seeds(&exports.join(format).join("300"))
                .into_iter()
                .filter(move |s| s.kind == *kind)
                .map(move |s| (format!("{format}/300/seeded/"), s))
        })
        .collect();
    let mut gap_values: Vec<&str> = gap_seeds.iter().map(|(_, s)| s.text.as_str()).collect();
    gap_values.sort_unstable();
    gap_values.dedup();
    let gap_known = temp.path().join("gap-known-values.txt");
    std::fs::write(&gap_known, gap_values.join("\n") + "\n").unwrap();
    let directories: Vec<String> = gap_formats
        .iter()
        .map(|f| format!("{f}/300/seeded"))
        .collect();
    let mut args: Vec<&str> = directories.iter().map(String::as_str).collect();
    args.extend(["--workflow", workflow, "--known-values"]);
    args.push(gap_known.to_str().unwrap());
    let gaps = cli.scan(&exports, &args);
    assert_eq!(gaps.code, Some(1), "{}", gaps.stderr);
    for (format, kind) in support::STANFORD_GAPS {
        let prefix = format!("{format}/300/seeded/");
        let cell: Vec<_> = gap_seeds
            .iter()
            .filter(|(p, s)| *p == prefix && s.kind == kind)
            .collect();
        for (_, seed) in &cell {
            assert!(
                !flagged(seed, &gaps.findings, &prefix, "known-values").is_empty(),
                "{format} {kind} {:?} not flagged by known-values",
                seed.text
            );
        }
        assert!(
            cell.iter()
                .any(|(_, s)| flagged(s, &gaps.findings, &prefix, "stanford").is_empty()),
            "{format} {kind}: the model flags every seed, so it is no gap"
        );
    }

    // The scan-time budget's workload: the same export, clean, with the 40 known values.
    let facts = support::read_json(&export.join("export.json"));
    assert_eq!(
        facts["clean"],
        json!({"files": 25, "lines": 1200, "characters": 70272, "files_by_type": {
            "code": 8, "yaml_fixture": 4, "fhir": 6, "hl7": 2, "x12": 1, "csv": 1, "lab": 1, "notes": 2}})
    );
    assert_eq!(facts["changed_lines"], 1500);
    assert_eq!(facts["known_values"], 40);
    let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let (wall, shares, peak) = timed_scan(
        &cli,
        &export.join("clean"),
        &data,
        &[".", "--workflow", workflow, "--known-values", known],
    );
    if cfg!(target_os = "linux") {
        assert!(shares.contains_key("presidio") && shares.contains_key("stanford"));
    }
    let mut breakdown: Vec<String> = shares
        .iter()
        .map(|(name, share)| {
            format!(
                "{name} {:.2} s ({:.0} MiB)",
                share.seconds,
                share.peak_rss_kib as f64 / 1024.0
            )
        })
        .collect();
    breakdown.push(format!("peak RSS {:.0} MiB", peak as f64 / 1024.0));
    breakdown.push(format!(
        "{} files, {} added lines, {} characters, {} known values",
        facts["clean"]["files"],
        facts["clean"]["lines"],
        facts["clean"]["characters"],
        facts["known_values"]
    ));
    breakdown.push(format!(
        "host load {} on {} cores",
        load.split_whitespace()
            .take(3)
            .collect::<Vec<_>>()
            .join(" "),
        std::thread::available_parallelism().map_or(0, usize::from)
    ));
    let telemetry = checkout.join("dist/telemetry");
    std::fs::create_dir_all(&telemetry).unwrap();
    std::fs::write(
        telemetry.join("clinical-scan.json"),
        serde_json::to_string_pretty(&json!({
            "budget": "phi-export-scan-seconds",
            "value": wall,
            "unit": "seconds",
            "detail": breakdown.join("; "),
        }))
        .unwrap(),
    )
    .unwrap();

    // Anonymized fixtures: clean once the ignore file holds their fakes and reviewed ignores.
    let fixtures = exports.join("fixtures");
    let files = fixtures.join("files");
    let map = fixtures.join("replacement-map.json");
    let map = map.to_str().unwrap();
    let ignores = temp.path().join("ignores.yaml");
    let scan_fixtures = || {
        cli.scan(
            &files,
            &[".", "--workflow", workflow, "--replacement-map", map],
        )
    };
    let is_ndc = |value: &str| {
        let parts: Vec<_> = value.split('-').collect();
        parts.len() >= 2
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    };

    assert_success(&cli.run(&files, &["ignores", "sync", "--replacement-map", map]));
    let fakes_only = scan_fixtures();
    assert_eq!(fakes_only.code, Some(1), "{}", fakes_only.stderr);
    let flagged_values: Vec<_> = fakes_only
        .findings
        .iter()
        .map(|f| f.value.as_str())
        .collect();
    assert!(flagged_values.contains(&"1730188542"), "the facility NPI");
    assert!(flagged_values.contains(&"841627395"), "the facility EIN");
    assert!(
        flagged_values.iter().any(|value| is_ndc(value)),
        "an NDC code"
    );
    let replacement = support::read_json(Path::new(map));
    let fakes: Vec<_> = replacement
        .as_object()
        .unwrap()
        .values()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        flagged_values.iter().all(|value| !fakes.contains(value)),
        "synced fakes are ignored"
    );
    assert!(
        fakes_only
            .findings
            .iter()
            .all(|f| f.plugin != "known-values")
    );

    std::fs::copy(
        checkout.join("e2e/workflows/fixtures/reviewed-ignores.yaml"),
        &ignores,
    )
    .unwrap();
    let reviewed_only = cli.scan(&files, &[".", "--workflow", workflow]);
    assert_eq!(
        reviewed_only.code,
        Some(1),
        "reviewed ignores alone leave the fakes flagged"
    );
    assert_success(&cli.run(&files, &["ignores", "sync", "--replacement-map", map]));
    let clean = scan_fixtures();
    assert_eq!(clean.code, Some(0), "{:?}", clean.findings);
    assert!(clean.findings.is_empty());

    // No ignore silences a real value: one written into a fixture is flagged again.
    let real = replacement.as_object().unwrap().keys().next().unwrap();
    let fixture = files.join("fixtures/patients/patients_00.yaml");
    let text = std::fs::read_to_string(&fixture).unwrap();
    std::fs::write(&fixture, format!("{text}note: \"{real}\"\n")).unwrap();
    let leaked = scan_fixtures();
    assert_eq!(leaked.code, Some(1));
    assert!(
        leaked
            .findings
            .iter()
            .any(|f| f.plugin == "known-values" && &f.value == real),
        "{:?}",
        leaked.findings
    );
}

#[test]
fn budget_runner_reports_the_recorded_scan_and_fails_without_a_recording() {
    // The runner reads `dist/telemetry` three directories above itself, so a copy in a
    // tree of the same shape sees only what this test records.
    let temp = tempfile::tempdir().unwrap();
    let budgets = temp.path().join("e2e/workflows/budgets");
    std::fs::create_dir_all(&budgets).unwrap();
    std::fs::copy(
        support::checkout().join("e2e/workflows/budgets/measure.py"),
        budgets.join("measure.py"),
    )
    .unwrap();
    let result = temp.path().join("result.json");
    let run = |budget: &str| {
        std::process::Command::new(support::python())
            .args(["budgets/measure.py"])
            .current_dir(temp.path().join("e2e/workflows"))
            .env("ONEBUDGETSPEC_BUDGET_ID", budget)
            .env("ONEBUDGETSPEC_RESULT", &result)
            .output()
            .unwrap()
    };

    let missing = run("phi-export-scan-seconds");
    assert_eq!(missing.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&missing.stderr)
            .contains("no recording of phi-export-scan-seconds")
    );
    assert!(!result.exists());

    let telemetry = temp.path().join("dist/telemetry");
    std::fs::create_dir_all(&telemetry).unwrap();
    let recording = telemetry.join("clinical-scan.json");
    for (document, complaint) in [
        ("not JSON".to_owned(), "is not a readable recording"),
        (
            json!({"budget": "phi-export-scan-seconds", "value": -1, "detail": ""}).to_string(),
            "holds no figure",
        ),
        (
            json!({"budget": "phi-export-scan-seconds", "value": true, "detail": ""}).to_string(),
            "holds no figure",
        ),
        (
            json!({"budget": "phi-export-scan-seconds", "value": 12.5}).to_string(),
            "holds no breakdown",
        ),
        (
            json!({"budget": "another-budget", "value": 12.5, "detail": ""}).to_string(),
            "no recording of phi-export-scan-seconds",
        ),
    ] {
        std::fs::write(&recording, document).unwrap();
        let refused = run("phi-export-scan-seconds");
        assert_eq!(refused.status.code(), Some(1), "{complaint}");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(stderr.contains(complaint), "{complaint}: {stderr}");
        assert!(!result.exists());
    }

    std::fs::write(
        &recording,
        json!({"budget": "phi-export-scan-seconds", "value": 12.5, "unit": "seconds",
               "detail": "presidio 0.90 s (112 MiB); stanford 10.20 s (960 MiB)"})
        .to_string(),
    )
    .unwrap();
    assert_success(&run("phi-export-scan-seconds"));
    let reported = support::read_json(&result);
    assert_eq!(reported["value"], 12.5);
    assert_eq!(
        reported["detail"],
        "presidio 0.90 s (112 MiB); stanford 10.20 s (960 MiB)"
    );

    let unset = run("");
    assert_eq!(unset.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&unset.stderr).contains("ONEBUDGETSPEC_BUDGET_ID is not set"));
}

#[test]
fn host_budget_check_saves_the_verdict_the_budget_report_reads_and_only_warns_when_over() {
    // The check reads `budgets.yaml` beside its directory and saves two directories above
    // it, so a copy under the checkout's `target/` resolves the checkout's onebudgetspec
    // and writes only inside its own tree.
    let scratch = support::checkout().join("target/tmp");
    std::fs::create_dir_all(&scratch).unwrap();
    let temp = tempfile::tempdir_in(scratch).unwrap();
    let suite = temp.path().join("e2e/workflows");
    std::fs::create_dir_all(suite.join("budgets")).unwrap();
    for file in [
        "budgets.yaml",
        "budgets/measure.py",
        "budgets/check-host.mjs",
    ] {
        std::fs::copy(
            support::checkout().join("e2e/workflows").join(file),
            suite.join(file),
        )
        .unwrap();
    }
    let saved = temp
        .path()
        .join("target/budget-results/e2e-workflows-host.json");
    let check = || {
        std::process::Command::new("node")
            .args(["budgets/check-host.mjs"])
            .current_dir(&suite)
            .output()
            .unwrap()
    };

    // No recording is a failed measurement, never a pass.
    let missing = check();
    assert_eq!(missing.status.code(), Some(3), "{missing:?}");

    let telemetry = temp.path().join("dist/telemetry");
    std::fs::create_dir_all(&telemetry).unwrap();
    for (seconds, verdict, warned) in [(12.5, "within", false), (45.0, "over", true)] {
        std::fs::write(
            telemetry.join("clinical-scan.json"),
            json!({"budget": "phi-export-scan-seconds", "value": seconds, "detail": "presidio 0.90 s"})
                .to_string(),
        )
        .unwrap();
        let ran = check();
        assert_success(&ran);
        assert_eq!(
            String::from_utf8_lossy(&ran.stderr)
                .contains("warning: a host-variable budget is over"),
            warned,
            "{ran:?}"
        );
        let result = &support::read_json(&saved)["results"][0];
        assert_eq!(result["id"], "phi-export-scan-seconds");
        assert_eq!(result["verdict"], verdict);
        assert_eq!(result["actual"], seconds);
        assert_eq!(result["threshold"], 30.0);
        assert_eq!(result["detail"], "presidio 0.90 s");
    }
}
