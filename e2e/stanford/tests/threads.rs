//! How the stanford plugin chooses its number of threads, driven through the built CLI and the
//! plugin's own adapter, and what its adapter remembers, with stand-ins for torch,
//! transformers and the clinical model.
// llmlint: ignore-file[e2e_not_mocked,tests_mirror_real_usage] These tests start the plugin dozens of times, on every number of processes up to the processors, and the real torch and transformers take nine seconds of processor time to load each time; the choice under test is the adapter's own and runs for real here, and stanford.rs beside this file drives the same adapter with the real libraries and model.
#[path = "../../../testdata/support.rs"]
mod support;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use support::{Cli, assert_success};

/// The adapter installed as the plugin is, but for what `stand_ins` replaces.
fn installed(temp: &Path) -> Cli {
    let plugins = support::plugin_directory(temp, &["stanford"]);
    let stand_ins = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/stand-ins");
    for name in ["torch.py", "transformers"] {
        copy(
            &stand_ins.join(name),
            &plugins.join("stanford").join("modules").join(name),
        );
    }
    std::fs::copy(
        stand_ins.join("place.py"),
        plugins.join("stanford/place.py"),
    )
    .unwrap();
    let manifest = plugins.join("stanford/oneanonymizer-plugin.toml");
    let mut document: toml::Table =
        toml::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
    let install = document["install"].as_table_mut().unwrap();
    install.insert("requirements".into(), toml::Value::Array(vec![]));
    install.insert(
        "post_install".into(),
        toml::Value::try_from([["python", "place.py"]]).unwrap(),
    );
    std::fs::write(&manifest, document.to_string()).unwrap();
    let cli = Cli::new(support::built_cli(), &temp.join("data"), temp).with_plugins(&plugins);
    assert_success(&cli.run(temp, &["plugins", "install", "stanford"]));
    std::fs::write(
        temp.join("workflow.yaml"),
        "schema_version: 1\nsteps:\n  model:\n    uses: stanford@1\n",
    )
    .unwrap();
    cli
}
fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            copy(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(from, to).unwrap();
    }
}

/// What the stand-in model saw as it read one window.
struct Read {
    text: String,
    pid: u64,
    /// The number torch was set to, on the thread that read the window.
    set: u64,
    /// The windows of its process being read at that moment.
    beside: u64,
}
/// `texts` scanned with `flags` and `env`, and every read of the model.
fn scan(
    cli: &Cli,
    temp: &Path,
    texts: &[String],
    flags: &[&str],
    env: &[(&str, &str)],
) -> (Output, Vec<Read>) {
    let directory = temp.join("texts");
    let log = temp.join("reads");
    let _ = std::fs::remove_dir_all(&directory);
    let _ = std::fs::remove_dir_all(&log);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::create_dir_all(&log).unwrap();
    // Named one by one, since the files of a directory come in its own order.
    let files: Vec<String> = (0..texts.len()).map(|n| format!("texts/{n}.txt")).collect();
    for (file, text) in files.iter().zip(texts) {
        std::fs::write(temp.join(file), text).unwrap();
    }
    let mut command = cli.command(temp);
    command
        .env_remove("OMP_NUM_THREADS")
        .env("STAND_IN_READS", &log)
        .envs(env.iter().copied())
        .args(flags)
        .args(["scan", "--workflow", "workflow.yaml"])
        .args(["--format", "json"])
        .args(&files);
    let output = command.output().unwrap();
    let read = std::fs::read_dir(&log)
        .unwrap()
        .map(|entry| support::read_json(&entry.unwrap().path()))
        .map(|read: Value| {
            assert_eq!(read["wait_policy"], "PASSIVE");
            let number = |key: &str| read[key].as_u64().unwrap();
            Read {
                text: read["text"].as_str().unwrap().into(),
                pid: number("pid"),
                set: number("set"),
                beside: number("beside"),
            }
        })
        .collect();
    (output, read)
}
/// Every read of the model over files each of as many windows as its number, no two alike.
fn reads(
    cli: &Cli,
    temp: &Path,
    files: &[usize],
    flags: &[&str],
    env: &[(&str, &str)],
) -> Vec<Read> {
    let lines = |(file, windows): (usize, &usize)| -> String {
        (0..*windows)
            .map(|n| format!("line {file} {n}\n"))
            .collect()
    };
    let texts: Vec<String> = files.iter().enumerate().map(lines).collect();
    let (output, read) = scan(cli, temp, &texts, flags, env);
    assert_success(&output);
    assert_eq!(read.len(), files.iter().sum::<usize>(), "each window once");
    read
}
/// The processors a process started here may use, as the plugin's own Python counts them.
fn processors() -> u64 {
    let count = "import os; print(len(os.sched_getaffinity(0)) if hasattr(os, 'sched_getaffinity') else os.cpu_count())";
    let output = Command::new(support::python()).args(["-c", count]).output();
    let output = String::from_utf8(output.unwrap().stdout).unwrap();
    output.trim().parse().unwrap()
}

#[test]
fn the_model_runs_on_the_threads_the_plugin_chose_from_its_processors_and_processes() {
    let temp = tempfile::tempdir().unwrap();
    let temp = temp.path();
    let cli = installed(temp);
    let processors = processors();

    // A lone window gets every thread: one process has every processor, and each of several
    // its share, so all of them together have no more threads than there are processors.
    for processes in [1, 2, 3, processors] {
        let flag = processes.to_string();
        let files = vec![1; processes as usize];
        let read = reads(&cli, temp, &files, &["--plugins-processes", &flag], &[]);
        let share = (processors / processes).max(1);
        assert!(read.iter().all(|read| read.set == share), "{processes}");
        let pids: BTreeSet<u64> = read.iter().map(|read| read.pid).collect();
        assert!(processes > processors || pids.len() as u64 * share <= processors);
    }
    // More processes than texts never run, so they take no processor from the one that does.
    let read = reads(&cli, temp, &[1], &["--plugins-processes", "64"], &[]);
    assert_eq!(read[0].set, processors);

    // The caller's own number holds, whatever the processors and the processes.
    for processes in ["1", "2"] {
        let flags = ["--plugins-threads", "6", "--plugins-processes", processes];
        let read = reads(&cli, temp, &[1, 1], &flags, &[]);
        assert!(read.iter().all(|read| read.set == 6));
    }
    // Many windows are read side by side on those threads, sharing them out.
    for (windows, set, beside) in [(9, 1, 6), (3, 2, 3)] {
        let read = reads(&cli, temp, &[windows], &["--plugins-threads", "6"], &[]);
        assert!(read.iter().all(|read| read.set == set), "{windows} windows");
        let most = read.iter().map(|read| read.beside).max().unwrap();
        assert_eq!(most, beside, "{windows} windows");
    }

    // A caller that limits OpenMP is never given more, and its own number still wins.
    // OpenMP takes a list of numbers too, whose first is the one that counts here.
    for (limit, set) in [
        ("1", 1),
        (" 1 ", 1),
        ("1,4", 1),
        ("0", processors),
        ("many", processors),
    ] {
        let read = reads(&cli, temp, &[1], &[], &[("OMP_NUM_THREADS", limit)]);
        assert_eq!(read[0].set, set, "OMP_NUM_THREADS={limit}");
    }
    let limit = [("OMP_NUM_THREADS", "1")];
    let read = reads(&cli, temp, &[1], &["--plugins-threads", "3"], &limit);
    assert_eq!(read[0].set, 3);
}

#[test]
fn a_number_the_adapter_cannot_use_is_refused_by_its_name() {
    let temp = tempfile::tempdir().unwrap();
    let temp = temp.path();
    installed(temp);
    let environment = support::environment(&temp.join("data"), "stanford");
    let detect = r#"{"op": "detect", "protocol": 1, "id": "0", "text": "x", "settings": {}}"#;
    std::fs::write(temp.join("request"), format!("{detect}\n")).unwrap();
    for variable in [
        "ONEANONYMIZER_DETECTOR_PROCESSES",
        "ONEANONYMIZER_DETECTOR_THREADS",
    ] {
        for number in ["0", "-2", "many", ""] {
            let python = if cfg!(windows) {
                "Scripts/python.exe"
            } else {
                "bin/python"
            };
            let refused = Command::new(environment.join(python))
                .arg("adapter.py")
                .current_dir(environment.join("adapter"))
                .env(variable, number)
                .stdin(std::fs::File::open(temp.join("request")).unwrap())
                .output()
                .unwrap();
            assert_eq!(refused.status.code(), Some(1), "{variable}={number}");
            let error = String::from_utf8(refused.stderr).unwrap();
            let expected = format!("stanford: {variable} must be a positive integer");
            assert!(error.contains(&expected), "{error}");
        }
    }
}

#[test]
fn a_window_read_before_is_not_read_again_until_many_others_were() {
    let temp = tempfile::tempdir().unwrap();
    let temp = temp.path();
    let cli = installed(temp);
    let others = |count: usize| -> String { (0..count).map(|n| format!("other {n}\n")).collect() };
    let times = |read: &[Read], text: &str| read.iter().filter(|read| read.text == text).count();
    let places = |output: &Output| -> Vec<(String, usize)> {
        let found = support::findings(&String::from_utf8_lossy(&output.stdout));
        assert!(found.iter().all(|finding| finding.value == "Wren Halloway"));
        let place = |finding: support::Finding| {
            let (_, file) = finding.source.rsplit_once('/').unwrap();
            (file.to_owned(), finding.start)
        };
        found.into_iter().map(place).collect()
    };

    // Twice in one text and again in the next, it is read once and found in all three places.
    let texts = [
        "Wren Halloway\nother 0\nWren Halloway\n".to_owned(),
        "other 0\nWren Halloway\n".to_owned(),
    ];
    let (output, read) = scan(&cli, temp, &texts, &[], &[]);
    let found = |file: &str, start: usize| (format!("{file}.txt"), start);
    assert_eq!(
        places(&output),
        [found("0", 0), found("0", 22), found("1", 8)]
    );
    assert_eq!(read.len(), 2);

    // The adapter remembers 4,096 windows: with one fewer in between it still knows the name,
    // and with as many the name is the one forgotten.
    for (between, expected) in [(4_095, 1), (4_096, 2)] {
        let name = "Wren Halloway\n".to_owned();
        let texts = [name.clone(), others(between), name];
        let (output, read) = scan(&cli, temp, &texts, &[], &[]);
        assert_eq!(places(&output), [found("0", 0), found("2", 0)], "{between}");
        assert_eq!(times(&read, "Wren Halloway"), expected, "{between}");
        assert_eq!(times(&read, "other 7"), 1);
    }
    // One found again counts as new, so the next window to forget is another.
    let name = "Wren Halloway\n".to_owned();
    let another = "one more\n".to_owned();
    let texts = [name.clone(), others(4_095), name.clone(), another, name];
    let (_, read) = scan(&cli, temp, &texts, &[], &[]);
    assert_eq!(times(&read, "Wren Halloway"), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn a_process_held_to_some_processors_counts_only_those() {
    let temp = tempfile::tempdir().unwrap();
    let temp = temp.path();
    let mut cli = installed(temp);
    let allowed = "import os; print(sorted(os.sched_getaffinity(0))[0])";
    let output = Command::new("python3").args(["-c", allowed]).output();
    let first = String::from_utf8(output.unwrap().stdout).unwrap();
    // The same command line, started by `taskset` on one processor.
    cli.settings.insert(0, cli.binary.to_str().unwrap().into());
    cli.settings.insert(0, first.trim().into());
    cli.settings.insert(0, "-c".into());
    cli.binary = "taskset".into();
    assert_eq!(reads(&cli, temp, &[1], &[], &[])[0].set, 1);
}
