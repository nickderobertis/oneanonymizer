//! The `review` commands over a large invented history, recording what they cost.
//!
//! Linux alone runs it: the figures are budgeted there, and only its way of reading a
//! process's peak memory is written here.
#![cfg(target_os = "linux")]
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

const LINE: usize = 50;
const LARGE: &str = "exports/large.txt";
/// How many `next` and `done` pairs are timed.
const PAIRS: usize = 50;

struct Workload {
    commits: usize,
    versions: usize,
    bytes: usize,
    /// How much of `bytes` one file version holds.
    large: usize,
}

/// Lines of `LINE` bytes. Each revision rewrites one stretch in a hundred of the lines.
fn write_text(name: usize, revision: usize, bytes: usize, out: &mut impl Write) {
    let lines = bytes / LINE;
    writeln!(out, "data {}", lines * LINE).unwrap();
    for line in 0..lines {
        let stretch = line * 100 / lines;
        let written = if stretch < revision { stretch + 1 } else { 0 };
        writeln!(
            out,
            "{name:06} {line:08} {written:04} an invented line of text ..."
        )
        .unwrap();
    }
    writeln!(out).unwrap();
}

/// The large file, whose new version rewrites every fourth line, so that nearly all of it
/// is to be read while the base holds as much again.
fn write_large(version: usize, bytes: usize, out: &mut impl Write) {
    let lines = bytes / LINE;
    writeln!(out, "data {}", lines * LINE).unwrap();
    for line in 0..lines {
        let written = if line % 4 == 0 { version } else { 0 };
        writeln!(
            out,
            "export {line:08} {written:04} an invented line of text ..."
        )
        .unwrap();
    }
    writeln!(out).unwrap();
}

/// Builds the repository through `git fast-import` and gives its range.
fn build(root: &Path, workload: &Workload) -> String {
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    git(&["init", "-q"]);
    let mut child = Command::new("git")
        .args(["-c", "core.compression=1", "fast-import", "--quiet"])
        .current_dir(root)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufWriter::new(child.stdin.take().unwrap());
    let paths = workload.versions / 10;
    let each = (workload.bytes - workload.large) / (workload.versions - 1);
    let path = |number: usize| format!("src/area-{:02}/file-{number:05}.txt", number % 40);
    let commit = |message: &str, out: &mut BufWriter<_>| {
        writeln!(
            out,
            "commit refs/heads/made\ncommitter A Writer <writer@example.com> 1700000000 +0000\n\
             data {}\n{message}",
            message.len()
        )
        .unwrap();
    };
    commit("The base", &mut out);
    writeln!(out, "M 100644 inline {LARGE}").unwrap();
    write_large(0, workload.large, &mut out);
    // The base holds every second path; the range adds the others.
    for number in (0..paths).step_by(2) {
        writeln!(out, "M 100644 inline {}", path(number)).unwrap();
        write_text(number, 0, each, &mut out);
    }
    writeln!(out, "reset refs/tags/base\nfrom refs/heads/made\n").unwrap();
    let mut version = 0;
    for number in 0..workload.commits {
        commit(&format!("Change number {number}"), &mut out);
        while version < (number + 1) * workload.versions / workload.commits {
            if version == workload.versions / 2 {
                writeln!(out, "M 100644 inline {LARGE}").unwrap();
                write_large(1, workload.large, &mut out);
            } else {
                writeln!(out, "M 100644 inline {}", path(version % paths)).unwrap();
                write_text(version % paths, version / paths + 1, each, &mut out);
            }
            version += 1;
        }
    }
    out.into_inner().unwrap();
    assert!(child.wait().unwrap().success());
    let range = "refs/tags/base..refs/heads/made";
    let count = git(&["rev-list", "--count", range]);
    assert_eq!(count.trim(), workload.commits.to_string());
    let changed = git(&["log", "--format=", "--name-only", range]);
    assert_eq!(changed.lines().count(), workload.versions);
    range.into()
}

struct Ran {
    out: String,
    errors: String,
    seconds: f64,
    /// Of the command, or of a git process it started where that is higher.
    peak_mib: f64,
}

struct Reviewer {
    binary: PathBuf,
    root: PathBuf,
    peaks: BTreeMap<String, f64>,
}
impl Reviewer {
    #[expect(
        clippy::zombie_processes,
        reason = "wait4 reaps it, which alone gives the child's own peak memory"
    )]
    fn run(&mut self, args: &[&str]) -> Ran {
        let started = Instant::now();
        let mut child = Command::new(&self.binary)
            .arg("review")
            .args(args)
            .args(["--record", "record"])
            .current_dir(&self.root)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // What a command prints here is far smaller than a pipe holds.
        let (mut out, mut errors) = (String::new(), String::new());
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut errors)
            .unwrap();
        let mut status = 0;
        // SAFETY: `rusage` is plain numbers, for which zero is a value, and `wait4` is given
        // places it may write to and a child nothing else waits for.
        let (waited, usage) = unsafe {
            let mut usage: libc::rusage = std::mem::zeroed();
            let id = child.id() as libc::pid_t;
            (libc::wait4(id, &mut status, 0, &mut usage) == id, usage)
        };
        assert!(waited && status == 0, "{args:?}: {errors}");
        let ran = Ran {
            out,
            errors,
            seconds: started.elapsed().as_secs_f64(),
            peak_mib: usage.ru_maxrss as f64 / 1024.0,
        };
        let peak = self.peaks.entry(args[0].into()).or_default();
        *peak = peak.max(ran.peak_mib);
        ran
    }
}

fn load() -> String {
    let load = std::fs::read_to_string("/proc/loadavg").unwrap();
    let load: Vec<_> = load.split(' ').take(3).collect();
    let cores = std::thread::available_parallelism().unwrap();
    format!("host load {} on {cores} cores", load.join(" "))
}

/// Runs every command over the workload and gives the figures by name.
fn measure(binary: PathBuf, workload: &Workload) -> Value {
    let temp = tempfile::tempdir().unwrap();
    let range = build(temp.path(), workload);
    let mut reviewer = Reviewer {
        binary,
        root: temp.path().into(),
        peaks: BTreeMap::new(),
    };
    let start_load = load();
    let start = reviewer.run(&["start", "--git-range", &range, "--parts", "4", "--timings"]);
    assert_eq!(start.out.lines().count(), 5, "{}", start.out);

    // llmlint: ignore-block[tests_mirror_real_usage] `done` and its check words are driven for every timed portion here and throughout core-e2e; thousands more calls would only add minutes.
    // All portions but those timed are marked read in the record itself: reading them here
    // would take thousands of calls that show nothing the timed ones do not.
    let record = temp.path().join("record");
    let text = std::fs::read_to_string(&record).unwrap();
    // Parsed whole, it would make this process large, and Linux counts that as the peak of
    // each command it starts.
    let ids: Vec<_> = text
        .split("{\"portion\":{\"id\":\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().to_owned())
        .collect();
    assert!(ids.len() > PAIRS);
    drop(text);
    let timed: Vec<_> = (0..PAIRS)
        .map(|pair| pair * (ids.len() - 1) / (PAIRS - 1))
        .collect();
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&record)
        .unwrap();
    for (place, id) in ids.iter().enumerate() {
        if !timed.contains(&place) {
            writeln!(file, "{}", json!({"done": {"portion": id}})).unwrap();
        }
    }
    drop(file);
    // llmlint: ignore-end[tests_mirror_real_usage]

    let next_load = load();
    let mut of_large = 0;
    let mut pairs: Vec<f64> = timed
        .iter()
        .map(|place| {
            let next = reviewer.run(&["next"]);
            assert!(next.out.starts_with(&format!("portion {},", ids[*place])));
            of_large += usize::from(next.out.contains(LARGE));
            let words: Vec<_> = next
                .out
                .lines()
                .filter_map(|line| line.strip_prefix("[check word ")?.strip_suffix(']'))
                .collect();
            let done = [
                "done",
                "--portion",
                &ids[*place],
                "--words",
                &words.join(" "),
            ];
            next.seconds + reviewer.run(&done).seconds
        })
        .collect();
    assert!(of_large > 0, "one of them is of the large file");
    pairs.sort_by(f64::total_cmp);

    let check = reviewer.run(&["check"]);
    assert_eq!(
        check.out,
        "0 text(s) unread, 0 not covered, 0 file(s) not text\n"
    );
    reviewer.run(&["findings"]);

    let workload = format!(
        "{} commits, {} file versions, {} MB, one of {} MB, {} portions",
        workload.commits,
        workload.versions,
        workload.bytes / 1_000_000,
        workload.large / 1_000_000,
        ids.len()
    );
    let phases = start.errors.trim().replace('\n', ", ");
    let peaks: Vec<_> = reviewer
        .peaks
        .iter()
        .map(|(command, peak)| format!("{command} {peak:.0} MiB"))
        .collect();
    json!({
        "start-time": {
            "value": start.seconds,
            "detail": format!("{phases}; {workload}; {start_load}"),
        },
        "peak-memory": {
            // Megabytes, as the budget counts them.
            "value": reviewer.peaks.values().fold(0.0, |a: f64, b| a.max(*b)) * 1.048_576,
            "detail": format!("{}; {workload}", peaks.join(", ")),
        },
        "next-time": {
            "value": pairs[PAIRS - 1],
            "detail": format!(
                "median {:.2} s of {PAIRS} pairs, {of_large} of the large file; {workload}; {next_load}",
                pairs[PAIRS / 2]
            ),
        },
        "check-time": {"value": check.seconds, "detail": workload},
    })
}

fn checkout() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn a_large_history_is_reviewed_and_its_costs_are_recorded() {
    let executable = std::env::current_exe().unwrap();
    let built = executable.parent().unwrap().parent().unwrap();
    let recorded = measure(
        built.join("oneanonymizer"),
        &Workload {
            commits: 400,
            versions: 5_000,
            bytes: 300_000_000,
            large: 85_000_000,
        },
    );
    let telemetry = checkout().join("dist/telemetry");
    std::fs::create_dir_all(&telemetry).unwrap();
    std::fs::write(
        telemetry.join("review-scale.json"),
        format!("{recorded:#}\n"),
    )
    .unwrap();
}

/// Run by hand over the release build, as `cargo test -p oneanonymizer-review-scale-e2e
/// --release -- --ignored --nocapture` after `cargo build --release`.
#[test]
#[ignore = "builds 4 GB of history and takes minutes; its figures are read, not asserted"]
fn a_full_size_history_is_reviewed() {
    let figures = measure(
        checkout().join("target/release/oneanonymizer"),
        &Workload {
            commits: 5_000,
            versions: 60_000,
            bytes: 4_000_000_000,
            large: 85_000_000,
        },
    );
    println!("{figures:#}");
}

#[test]
fn the_budget_runner_reports_a_recorded_figure_and_fails_without_one() {
    // The runner and its reporter resolve from the checkout, so a copy stands inside it.
    let scratch = checkout().join("target/tmp");
    std::fs::create_dir_all(&scratch).unwrap();
    let temp = tempfile::tempdir_in(scratch).unwrap();
    let suite = temp.path().join("e2e/review-scale");
    std::fs::create_dir_all(suite.join("budgets")).unwrap();
    for file in [
        "budgets.yaml",
        "budgets/measure.mjs",
        "budgets/check-host.mjs",
    ] {
        std::fs::copy(
            checkout().join("e2e/review-scale").join(file),
            suite.join(file),
        )
        .unwrap();
    }
    let telemetry = temp.path().join("dist/telemetry");
    std::fs::create_dir_all(&telemetry).unwrap();
    let recording = telemetry.join("review-scale.json");
    let check = || {
        let out = Command::new("node")
            .arg("budgets/check-host.mjs")
            .current_dir(&suite)
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    let record = |start: f64, memory: f64| {
        let figure = |value: f64| json!({"value": value, "detail": "made up"});
        let figures = json!({
            "start-time": figure(start), "peak-memory": figure(memory), "next-time": figure(1.0)
        });
        std::fs::write(&recording, figures.to_string()).unwrap();
    };

    let missing = check();
    assert_eq!(missing.0, 3, "{}", missing.1);
    for unreadable in [
        "not JSON",
        "{}",
        r#"{"peak-memory":{"value":"1","detail":""}}"#,
    ] {
        std::fs::write(&recording, unreadable).unwrap();
        assert_eq!(check().0, 3, "{unreadable}");
    }
    // From the root and given no recording, a figure is read from where the suite records it.
    let measure = |more: &[&str]| {
        Command::new("node")
            .arg("e2e/review-scale/budgets/measure.mjs")
            .args(more)
            .current_dir(temp.path())
            .output()
            .unwrap()
    };
    std::fs::remove_file(&recording).unwrap();
    let without = measure(&["start-time"]);
    assert_eq!(without.status.code(), Some(1), "{without:?}");
    assert!(String::from_utf8_lossy(&without.stderr).contains("test target, which records it"));
    record(2.0, 100.0);
    for (figure, value) in [
        ("start-time", "2.00"),
        ("peak-memory", "100.00"),
        ("next-time", "1.00"),
    ] {
        let out = measure(&[figure]);
        assert!(out.status.success(), "{out:?}");
        let printed = String::from_utf8(out.stdout).unwrap();
        let line = format!("{figure}: {value}; made up");
        assert!(printed.lines().any(|printed| printed == line), "{printed}");
    }
    // One that is named is read in its place.
    assert_eq!(
        measure(&["start-time", "elsewhere.json"]).status.code(),
        Some(1)
    );
    assert_eq!(measure(&[]).status.code(), Some(2));

    // Over its threshold a time only warns, and memory fails.
    record(1.0, 100.0);
    let within = check();
    assert_eq!(within.0, 0, "{}", within.1);
    assert!(!within.1.contains("warning"));
    record(1e6, 100.0);
    let slow = check();
    assert_eq!(slow.0, 0, "{}", slow.1);
    assert!(slow.1.contains("warning: a host-variable budget is over"));
    record(1.0, 1e6);
    assert_eq!(check().0, 1);

    // Each check leaves its verdicts where the test job uploads them from.
    let saved = |name: &str| -> Value {
        let path = temp.path().join("target/budget-results").join(name);
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    };
    let memory = &saved("review-scale-memory.json")["results"];
    assert_eq!(memory[0]["id"], "review-peak-memory");
    assert_eq!(memory[0]["verdict"], "over");
    assert_eq!(memory[0]["detail"], "made up");
    let times = saved("review-scale-times.json");
    let times: Vec<_> = times["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|result| {
            (
                result["id"].as_str().unwrap(),
                result["actual"].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        times,
        [("review-start-time", 1.0), ("review-next-time", 1.0)]
    );
}
