//! `plugins.processes` and `plugins.threads`, driven as a user sets them, with a stand-in
//! detector whose processes answer only once as many as expected read at the same moment.
// llmlint: ignore-block[binary_e2e_is_its_own_crate] The core fixture suite owns SDK and CLI together, and running detectors is the SDK's own work, so an SDK-only change must reach these journeys.
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// How long the core waits on each answer; longer than the stand-in holds a text.
const WAIT_SECS: u64 = 20;
/// The wait where a process hangs: what its hang costs, yet enough for the others to start.
const HUNG_WAIT_SECS: u64 = 5;

/// Seven texts. `Wren Halloway` stands in three of them and `QX-4471` in two, one holds
/// nothing, and the first is answered last.
const TEXTS: [(&str, &str); 7] = [
    ("a.md", "slow: Wren Halloway came first, member QX-4471.\n"),
    ("b.md", "Odalys Fenn, member QX-9020.\n"),
    ("c.md", "Wren Halloway again, at Northfold.\n"),
    ("d.md", "Nothing to find here.\n"),
    ("e.md", "QX-4471 called twice: QX-4471.\n"),
    ("f.md", "Odalys Fenn met Wren Halloway.\n"),
    ("g.md", "Tobin Marsh, member QX-3318.\n"),
];

struct Repo {
    temp: tempfile::TempDir,
}
impl Repo {
    fn new() -> Self {
        let repo = Self {
            temp: tempfile::tempdir().unwrap(),
        };
        // llmlint: ignore[e2e_not_mocked] Only a detector the test controls can hold a text until others are read beside it, or fail at a chosen moment; the core, its processes and the protocol between them are the real ones, and the stanford and presidio suites drive the real detectors.
        let plugin = repo.root().join(".plugins/reader");
        std::fs::create_dir_all(&plugin).unwrap();
        for file in ["adapter.py", "oneanonymizer-plugin.toml"] {
            std::fs::copy(fixture(file), plugin.join(file)).unwrap();
        }
        exits(&repo.cli(&["plugins", "install", "reader"]), 0);
        repo
    }
    fn root(&self) -> &Path {
        self.temp.path()
    }
    fn cli(&self, args: &[&str]) -> Output {
        self.cli_with(args, &[])
    }
    fn cli_with(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let executable = std::env::current_exe().unwrap();
        let built = executable.parent().unwrap().parent().unwrap();
        let flag = |name: &str| self.root().join(name).to_str().unwrap().to_owned();
        let mut command = Command::new(built.join(if cfg!(windows) {
            "oneanonymizer.exe"
        } else {
            "oneanonymizer"
        }));
        for key in oneanonymizer::SETTING_KEYS {
            let key = key.replace('.', "_").to_uppercase();
            command.env_remove(format!("ONEANONYMIZER_{key}"));
        }
        command
            .current_dir(self.root())
            .env("GIT_CEILING_DIRECTORIES", self.root())
            .env("XDG_CONFIG_HOME", flag(".config"))
            // llmlint: ignore[tests_mirror_real_usage] Fakes are drawn at random and no public setting may steer them, so only this debug-build hook lets two runs be compared byte for byte; the command under test is otherwise the real one.
            .env(
                "ONEANONYMIZER_TEST_DRAW",
                "Blair,Stanmore,Elian,Fairbank,Zane,Asterborne",
            )
            .envs(env.iter().copied())
            .args(["--plugins-paths", &flag(".plugins")])
            .args(["--plugins-data-dir", &flag(".data")])
            .args(["--privateterms-fallback-dir", &flag(".fallback")])
            .args(args)
            .output()
            .unwrap()
    }
    /// `texts` written afresh, a workflow whose one step has `settings`, and no map.
    fn prepare(&self, texts: &[(&str, &str)], uses: Uses, settings: &Value, rules: &Value) {
        std::fs::create_dir_all(self.root().join("texts")).unwrap();
        for (file, text) in texts {
            std::fs::write(self.root().join("texts").join(file), text).unwrap();
        }
        let _ = std::fs::remove_file(self.root().join("map.json"));
        let _ = std::fs::remove_dir_all(self.root().join("met"));
        let step = match uses {
            Uses::Plugin => json!({"uses": "reader@1", "with": settings}),
            Uses::Script => json!({"uses": "script", "with": {
                "command": [if cfg!(windows) { "python" } else { "python3" }, fixture("adapter.py")],
                "settings": settings,
            }}),
        };
        let workflow = json!({"schema_version": 1, "steps": {"read": step}, "replace": rules});
        std::fs::write(self.root().join("workflow.yaml"), workflow.to_string()).unwrap();
    }
    fn settings(&self, together: usize) -> Value {
        json!({
            "directory": self.root().join("met"),
            "together": together,
            "slow": "slow:",
            "markers": {
                "Wren Halloway": "PATIENT", "Odalys Fenn": "PATIENT", "Tobin Marsh": "PATIENT",
                "QX-4471": "MEMBER", "QX-9020": "MEMBER", "QX-3318": "MEMBER", "Northfold": "PLACE",
            },
        })
    }
    /// `verb` over every text, by at most `processes` processes.
    fn read(&self, verb: Verb, processes: usize, wait: u64) -> Run {
        let (processes, wait) = (processes.to_string(), wait.to_string());
        let mut args = vec!["--plugins-processes", &processes];
        args.extend(["--plugins-timeout-secs", &wait]);
        args.extend(verb.arguments());
        args.extend(["--workflow", "workflow.yaml", "--format", "json"]);
        // Named one by one, since the files of a directory come in its own order.
        let files: Vec<String> = TEXTS
            .iter()
            .map(|(file, _)| format!("texts/{file}"))
            .collect();
        let exists = |file: &&String| self.root().join(file.as_str()).exists();
        args.extend(files.iter().filter(exists).map(String::as_str));
        let output = self.cli(&args);
        Run {
            code: output.status.code(),
            stdout: output.stdout,
            stderr: String::from_utf8(output.stderr).unwrap(),
            files: self.files(),
        }
    }
    /// Every text and the map, as they now stand.
    fn files(&self) -> BTreeMap<String, Option<Vec<u8>>> {
        let texts = TEXTS.iter().map(|(file, _)| format!("texts/{file}"));
        texts
            .chain(["map.json".into()])
            .map(|file| (file.clone(), std::fs::read(self.root().join(file)).ok()))
            .collect()
    }
    /// What each process of the detector left about each of its reads.
    fn seen(&self) -> Vec<Value> {
        std::fs::read_dir(self.root().join("met/seen"))
            .unwrap()
            .map(|entry| {
                serde_json::from_slice(&std::fs::read(entry.unwrap().path()).unwrap()).unwrap()
            })
            .collect()
    }
    fn most_reading_at_once(&self) -> u64 {
        let seen = self.seen();
        let reading = seen.iter().map(|read| read["reading"].as_u64().unwrap());
        reading.max().unwrap()
    }
    fn pids(&self) -> BTreeSet<u64> {
        let seen = self.seen();
        seen.iter()
            .map(|read| read["pid"].as_u64().unwrap())
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Uses {
    Plugin,
    Script,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Verb {
    Scan,
    Replace,
}
impl Verb {
    fn arguments(self) -> Vec<&'static str> {
        match self {
            Self::Scan => vec!["scan"],
            Self::Replace => vec![
                "replace",
                "--replacement-map",
                "map.json",
                "--list-replacements",
            ],
        }
    }
}

/// Everything one command gave its caller.
#[derive(Debug, PartialEq)]
struct Run {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
    files: BTreeMap<String, Option<Vec<u8>>>,
}

fn fixture(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/reader")
        .join(file)
}
fn exits(output: &Output, code: i32) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "{stderr}");
}
/// Rules for every label but `PLACE`, whose finding a pass leaves and reports.
fn rules() -> Value {
    json!({"PATIENT": {"with": "name"}, "MEMBER": {"with": "token", "token": "[member]"}})
}
fn alive(pid: u64) -> bool {
    let pid = pid.to_string();
    if cfg!(windows) {
        let filter = format!("PID eq {pid}");
        let mut list = Command::new("tasklist");
        let listed = list.args(["/NH", "/FI", &filter]).output().unwrap();
        String::from_utf8_lossy(&listed.stdout).contains(&pid)
    } else {
        let asked = Command::new("ps").args(["-p", &pid]).output().unwrap();
        asked.status.success()
    }
}

#[test]
fn three_texts_are_read_at_the_same_moment_and_the_output_is_that_of_one_process() {
    let repo = Repo::new();
    for uses in [Uses::Plugin, Uses::Script] {
        for (verb, rules, code) in [
            (Verb::Scan, rules(), 1),
            (Verb::Replace, rules(), 1),
            (
                Verb::Replace,
                json!({"PATIENT": {"with": "name"}, "MEMBER": {"with": "token", "token": "[member]"}, "PLACE": {"with": "keep"}}),
                0,
            ),
        ] {
            repo.prepare(&TEXTS, uses, &repo.settings(1), &rules);
            let one = repo.read(verb, 1, WAIT_SECS);
            assert_eq!(one.code, Some(code), "{}", one.stderr);
            assert_eq!(repo.most_reading_at_once(), 1);
            assert_eq!(repo.pids().len(), 1, "one process for the whole command");

            repo.prepare(&TEXTS, uses, &repo.settings(3), &rules);
            let three = repo.read(verb, 3, WAIT_SECS);
            assert_eq!(three, one, "{uses:?} {verb:?}");
            assert_eq!(repo.most_reading_at_once(), 3, "{uses:?} {verb:?}");
            assert_eq!(repo.pids().len(), 3);
            assert!(!repo.pids().into_iter().any(alive));

            // The value in three texts has one fake, in each of them and in the map.
            if verb == Verb::Replace {
                let map: BTreeMap<String, String> =
                    serde_json::from_slice(three.files["map.json"].as_ref().unwrap()).unwrap();
                let fake = &map["Wren Halloway"];
                for file in ["a.md", "c.md", "f.md"] {
                    let text = three.files[&format!("texts/{file}")].clone().unwrap();
                    assert!(String::from_utf8(text).unwrap().contains(fake), "{file}");
                }
            } else {
                assert_eq!(
                    String::from_utf8(three.stdout)
                        .unwrap()
                        .matches("Wren Halloway")
                        .count(),
                    3
                );
            }
        }
    }
}

/// `verb` failing in every way as a process reads `text`, while another reads `beside`.
fn failures_end_the_command_as_one_process_does(repo: &Repo, verb: Verb, text: &str, beside: &str) {
    for (how, says) in [
        ("crash", "plugin reader crashed or closed stdout"),
        ("killed", "plugin reader crashed or closed stdout"),
        ("timeout", "plugin reader timed out"),
        ("malformed", "malformed JSON plugin response"),
        ("wrong-id", "plugin response id mismatch"),
    ] {
        let wait = if how == "timeout" {
            HUNG_WAIT_SECS
        } else {
            WAIT_SECS
        };
        let failing = |together: usize| {
            // Each of three processes has one text in every scan, and none answers before all read.
            let mut settings = repo.settings(together);
            settings["rounds"] = json!(9);
            settings["fail"] = json!({"text": text, "how": how});
            if together > 1 {
                settings["fail"]["beside"] = json!(beside);
            }
            repo.prepare(&TEXTS[..3], Uses::Plugin, &settings, &rules());
            let before = repo.files();
            let run = repo.read(verb, together, wait);
            assert_eq!(run.code, Some(2), "{how}: {}", run.stderr);
            assert!(run.stdout.is_empty(), "{how}");
            assert!(run.stderr.contains(says), "{how}: {}", run.stderr);
            assert!(run.stderr.contains("reader"), "{how}: {}", run.stderr);
            assert_eq!(run.files, before, "{how}");
            assert!(!repo.pids().into_iter().any(alive), "{how}");
            let met = repo.root().join("met");
            assert_eq!(met.join("held").exists(), together > 1, "{how}");
            assert!(!met.join("held-to-the-end").exists(), "{how}: waited for");
            run
        };
        assert_eq!(failing(3), failing(1), "{how}");
    }
}

#[test]
fn a_process_that_fails_ends_a_scan_as_one_alone_does_and_leaves_none_behind() {
    let repo = Repo::new();
    failures_end_the_command_as_one_process_does(&repo, Verb::Scan, "Odalys Fenn", "slow: Wren");
}

#[test]
fn a_process_that_fails_before_replacing_leaves_every_file_and_no_process_behind() {
    let repo = Repo::new();
    failures_end_the_command_as_one_process_does(&repo, Verb::Replace, "Odalys Fenn", "slow: Wren");
}

#[test]
fn a_process_that_fails_after_replacing_leaves_every_file_and_no_process_behind() {
    let repo = Repo::new();
    repo.prepare(&TEXTS[..3], Uses::Plugin, &repo.settings(1), &rules());
    let map = repo.read(Verb::Replace, 1, WAIT_SECS).files["map.json"].clone();
    let map: BTreeMap<String, String> = serde_json::from_slice(&map.unwrap()).unwrap();
    // Only the scan after replacing reads the token, and the fake beside it.
    let beside = format!("{} again", map["Wren Halloway"]);
    failures_end_the_command_as_one_process_does(&repo, Verb::Replace, "[member]", &beside);
}

#[test]
fn a_process_that_fails_as_the_pass_ends_leaves_every_file_and_no_process_behind() {
    let repo = Repo::new();
    for (how, wait, says) in [
        ("crash", WAIT_SECS, "plugin reader crashed on shutdown"),
        (
            "timeout",
            HUNG_WAIT_SECS,
            "plugin reader timed out during shutdown",
        ),
    ] {
        for processes in [1, 3] {
            let mut settings = repo.settings(processes);
            settings["end"] = json!(how);
            repo.prepare(&TEXTS[..3], Uses::Plugin, &settings, &rules());
            let before = repo.files();
            let run = repo.read(Verb::Replace, processes, wait);
            assert_eq!(run.code, Some(2), "{how}: {}", run.stderr);
            assert!(run.stderr.contains(says), "{how}: {}", run.stderr);
            assert!(run.stdout.is_empty(), "{how}");
            assert_eq!(run.files, before, "{how}");
            assert!(!repo.pids().into_iter().any(alive), "{how}");
        }
    }
}

#[test]
fn a_process_that_starts_beside_a_reading_one_fails_or_ends_with_it() {
    let repo = Repo::new();
    let met = repo.root().join("met");
    // One that cannot start ends the one that holds its text; one that hangs as it starts is
    // ended when the one that reads fails.
    for (starts, fail, says) in [
        (
            "later-broken",
            json!({"text": "never", "how": "crash", "beside": "\n"}),
            "reader: a later one is broken",
        ),
        (
            "later-hung",
            json!({"text": "\n", "how": "malformed", "late": true}),
            "malformed JSON plugin response",
        ),
    ] {
        let mut settings = repo.settings(1);
        settings["fail"] = fail;
        repo.prepare(&TEXTS[..2], Uses::Plugin, &settings, &rules());
        let output = repo.cli_with(
            &[
                "--plugins-processes",
                "2",
                "--plugins-timeout-secs",
                &WAIT_SECS.to_string(),
                "scan",
                "--workflow",
                "workflow.yaml",
                "texts",
            ],
            &[
                ("READER_STARTS", starts),
                ("READER_DIRECTORY", met.to_str().unwrap()),
            ],
        );
        exits(&output, 2);
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(says), "{starts}: {error}");
        assert!(!met.join("held-to-the-end").exists(), "{starts}");
        let late = std::fs::read_dir(&met).unwrap().find_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            name.strip_prefix("late-")?.parse().ok()
        });
        assert!(!alive(late.unwrap()), "{starts}");
        assert!(!repo.pids().into_iter().any(alive), "{starts}");
    }
}

#[test]
fn an_anonymizing_pass_keeps_its_processes_and_gives_each_the_texts_it_read() {
    let repo = Repo::new();
    let mut settings = repo.settings(3);
    // Every scan of the pass has one text for each process, and none answers before all read.
    settings["rounds"] = json!(9);
    repo.prepare(&TEXTS[..3], Uses::Plugin, &settings, &rules());
    let run = repo.read(Verb::Replace, 3, WAIT_SECS);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(repo.pids().len(), 3, "the scan after replacing starts none");
    let mut read_by: BTreeMap<u64, Vec<(u64, String)>> = BTreeMap::new();
    for read in repo.seen() {
        let text = read["text"].as_str().unwrap().to_owned();
        let reads = read_by.entry(read["pid"].as_u64().unwrap()).or_default();
        reads.push((read["read"].as_u64().unwrap(), text));
    }
    for reads in read_by.values_mut() {
        reads.sort();
        let [(_, before), (_, after)] = reads.as_slice() else {
            panic!("two scans: {reads:?}");
        };
        let (file, _) = TEXTS.iter().find(|(_, text)| text == before).unwrap();
        let written = run.files[&format!("texts/{file}")].clone().unwrap();
        assert_eq!(after.as_bytes(), written, "{file}");
    }
}

#[test]
fn a_detector_is_told_how_many_processes_it_has_and_the_threads_the_caller_sets() {
    let repo = Repo::new();
    // A default run, more processes than texts, and a number of threads.
    for (flags, processes, threads) in [
        (vec![], "1", None),
        (vec!["--plugins-processes", "64"], "7", None),
        (
            vec!["--plugins-processes", "2", "--plugins-threads", "5"],
            "2",
            Some("5"),
        ),
        (vec!["--plugins-threads", "auto"], "1", None),
    ] {
        repo.prepare(&TEXTS, Uses::Plugin, &repo.settings(1), &rules());
        let mut args = flags.clone();
        args.extend(["scan", "--workflow", "workflow.yaml", "texts"]);
        exits(&repo.cli(&args), 1);
        for read in repo.seen() {
            assert_eq!(read["processes"], processes, "{flags:?}");
            assert_eq!(read["threads"].as_str(), threads, "{flags:?}");
        }
    }
    // With no text to read, one process still starts, so a broken detector is always reported.
    std::fs::create_dir(repo.root().join("empty")).unwrap();
    let empty = ["scan", "--workflow", "workflow.yaml", "empty"];
    exits(&repo.cli(&empty), 0);
    let broken = repo.cli_with(&empty, &[("READER_STARTS", "broken")]);
    exits(&broken, 2);
    assert!(String::from_utf8_lossy(&broken.stderr).contains("reader: broken"));

    for flag in ["--plugins-processes", "--plugins-threads"] {
        for number in ["0", "-1", "many"] {
            let refused = repo.cli(&[flag, number, "config", "show"]);
            exits(&refused, 2);
        }
    }
}
// llmlint: ignore-end[binary_e2e_is_its_own_crate]
