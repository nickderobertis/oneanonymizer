//! What the plugin, workflow and wheel suites share: generating exports, driving an
//! `oneanonymizer` executable, and matching its findings against the seeds.
// Each suite compiles this file on its own and uses only part of it.
#![allow(dead_code)]
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

pub fn checkout() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// The CLI the `cli` project's `build` target left beside this test's own executable.
pub fn built_cli() -> PathBuf {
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

pub fn python() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}

/// The (format, identifier type) pairs the model is measured not to flag in full: names
/// written as separate components (FHIR, HL7, C-CDA, X12) or as `Last, First` (CSV), and
/// HL7's subscriber and policy numbers. Known real values cover them in a workflow,
/// which the combined suite shows for every seed of these cells.
/// Code is no gap: every named type seeded in it is flagged.
pub const STANFORD_GAPS: [(&str, &str); 7] = [
    ("fhir", "PERSON"),
    ("hl7", "PERSON"),
    ("ccda", "PERSON"),
    ("x12", "PERSON"),
    ("csv", "PERSON"),
    ("hl7", "SUBSCRIBER_ID"),
    ("hl7", "INSURANCE_ID"),
];

/// Write the named exports of `testdata/generate_hc.py` under `out`.
pub fn generate(out: &Path, exports: &[&str]) {
    let mut command = Command::new(python());
    command
        .arg("-I")
        .arg(checkout().join("testdata/generate_hc.py"))
        .arg("--out")
        .arg(out);
    for export in exports {
        command.args(["--export", export]);
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

pub fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap())
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// One identifier the generator wrote at known offsets of one file.
// llmlint: ignore-block[invalid_states_unrepresentable] The identifier types and formats are the Python generator's vocabulary, read from its JSON; an enum here would restate that list with nothing holding the two together.
#[derive(Debug, Clone)]
pub struct Seed {
    pub kind: String,
    pub text: String,
    pub path: String,
    pub format: String,
    pub spans: Vec<(usize, usize)>,
    /// The canonical known value this seed is a reformatting of.
    pub known: Option<String>,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

pub fn seeds(export: &Path) -> Vec<Seed> {
    read_json(&export.join("export.json"))["seeds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|seed| Seed {
            kind: seed["type"].as_str().unwrap().into(),
            text: seed["text"].as_str().unwrap().into(),
            path: seed["path"].as_str().unwrap().into(),
            format: seed["format"].as_str().unwrap().into(),
            spans: seed["spans"]
                .as_array()
                .unwrap()
                .iter()
                .map(|span| {
                    (
                        span["start"].as_u64().unwrap() as usize,
                        span["end"].as_u64().unwrap() as usize,
                    )
                })
                .collect(),
            known: seed["known"].as_str().map(str::to_owned),
        })
        .collect()
}

// llmlint: ignore-block[invalid_states_unrepresentable] A finding is read as the CLI printed it; these suites depend on the executable alone, never on the SDK crate whose Label and PluginName types validate it.
#[derive(Debug, Clone)]
pub struct Finding {
    pub source: String,
    pub start: usize,
    pub end: usize,
    pub label: String,
    pub plugin: String,
    pub value: String,
}
// llmlint: ignore-end[invalid_states_unrepresentable]

pub struct Scan {
    pub code: Option<i32>,
    pub findings: Vec<Finding>,
    pub stderr: String,
}

/// An `oneanonymizer` executable with the settings every call of a test repeats.
pub struct Cli {
    pub binary: PathBuf,
    pub settings: Vec<String>,
    pub env: Vec<(String, String)>,
}
impl Cli {
    /// `binary` with its plugin environments under `data` and no user or project
    /// configuration within reach.
    pub fn new(binary: PathBuf, data: &Path, isolated: &Path) -> Self {
        let flag = |path: &Path| path.to_str().unwrap().to_owned();
        std::fs::create_dir_all(isolated.join("config")).unwrap();
        Self {
            binary,
            settings: vec![
                "--plugins-data-dir".into(),
                flag(data),
                "--plugins-timeout-secs".into(),
                "600".into(),
                "--privateterms-fallback-dir".into(),
                flag(&isolated.join("privateterms")),
                "--ignores-path".into(),
                flag(&isolated.join("ignores.yaml")),
            ],
            env: vec![("XDG_CONFIG_HOME".into(), flag(&isolated.join("config")))],
        }
    }
    pub fn with_plugins(mut self, directory: &Path) -> Self {
        self.settings.insert(0, directory.to_str().unwrap().into());
        self.settings.insert(0, "--plugins-paths".into());
        self
    }
    pub fn command(&self, directory: &Path) -> Command {
        let mut command = Command::new(&self.binary);
        command.current_dir(directory).args(&self.settings);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ONEANONYMIZER_") {
                command.env_remove(key);
            }
        }
        // Sources are reported relative to the scanned directory, whatever holds it.
        command.env("GIT_CEILING_DIRECTORIES", directory);
        command.envs(self.env.iter().map(|(key, value)| (key, value)));
        command
    }
    pub fn run(&self, directory: &Path, args: &[&str]) -> Output {
        self.command(directory).args(args).output().unwrap()
    }
    /// `scan --format json` with `args`, its findings parsed.
    pub fn scan(&self, directory: &Path, args: &[&str]) -> Scan {
        let output = self
            .command(directory)
            .arg("scan")
            .args(args)
            .args(["--format", "json"])
            .output()
            .unwrap();
        Scan {
            code: output.status.code(),
            findings: findings(&String::from_utf8_lossy(&output.stdout)),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

pub fn findings(stdout: &str) -> Vec<Finding> {
    stdout
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line.get("summary").is_none())
        .map(|line| Finding {
            source: line["source"].as_str().unwrap().replace('\\', "/"),
            start: line["start"].as_u64().unwrap() as usize,
            end: line["end"].as_u64().unwrap() as usize,
            label: line["label"].as_str().unwrap().into(),
            plugin: line["plugin"].as_str().unwrap().into(),
            value: line["value"].as_str().unwrap().into(),
        })
        .collect()
}

pub fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "exit {:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The findings of `plugin` overlapping every span of `seed`, whose file was scanned
/// as `prefix` + its path. Empty when any span went unflagged.
pub fn flagged<'a>(
    seed: &Seed,
    findings: &'a [Finding],
    prefix: &str,
    plugin: &str,
) -> Vec<&'a Finding> {
    let source = format!("{prefix}{}", seed.path);
    let mut hits = Vec::new();
    for (start, end) in &seed.spans {
        let overlapping: Vec<_> = findings
            .iter()
            .filter(|f| {
                f.plugin == plugin && f.source == source && f.start < *end && *start < f.end
            })
            .collect();
        if overlapping.is_empty() {
            return Vec::new();
        }
        hits.extend(overlapping);
    }
    hits
}

/// A plugin search directory holding only the named plugins of this checkout, so a
/// suite reads no other plugin's files.
pub fn plugin_directory(parent: &Path, names: &[&str]) -> PathBuf {
    let directory = parent.join("plugins");
    for name in names {
        let target = directory.join(name);
        std::fs::create_dir_all(&target).unwrap();
        for entry in std::fs::read_dir(checkout().join("plugins").join(name)).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name() != "project.json" {
                std::fs::copy(entry.path(), target.join(entry.file_name())).unwrap();
            }
        }
    }
    directory
}

/// The version the plugin's own manifest declares.
pub fn plugin_version(plugin: &str) -> String {
    let manifest = checkout()
        .join("plugins")
        .join(plugin)
        .join("oneanonymizer-plugin.toml");
    let text = std::fs::read_to_string(manifest).unwrap();
    let version = text
        .lines()
        .find_map(|line| line.strip_prefix("version = "));
    version.unwrap().trim_matches('"').to_owned()
}

pub fn environment(data: &Path, plugin: &str) -> PathBuf {
    data.join("plugins")
        .join(plugin)
        .join(plugin_version(plugin))
}

/// Hand the installed plugin's adapter `stdin` directly, as the core's protocol does.
pub fn adapter(data: &Path, plugin: &str, stdin: &str) -> Output {
    use std::io::Write;
    let directory = environment(data, plugin);
    let python = directory.join(if cfg!(windows) {
        "Scripts/python.exe"
    } else {
        "bin/python"
    });
    let mut child = Command::new(python)
        .arg("adapter.py")
        .current_dir(directory.join("adapter"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// The requests an adapter refuses, each with the words its refusal carries.
pub const MALFORMED_REQUESTS: [(&str, &str); 4] = [
    ("not JSON\n", "is not JSON"),
    ("{\"op\": \"erase\"}\n", "names no operation of protocol 1"),
    (
        "{\"op\": \"hello\", \"protocols\": [2]}\n",
        "it speaks protocol 1",
    ),
    (
        "{\"op\": \"detect\", \"protocol\": 1, \"id\": \"0\", \"text\": 7, \"settings\": {}}\n",
        "a detect request needs",
    ),
];

/// Assert the adapter answers the handshake from its manifest and refuses every
/// malformed request with a nonzero exit and its reason.
pub fn assert_adapter_holds_its_protocol(data: &Path, plugin: &str, labels: &[&str]) {
    let hello = adapter(
        data,
        plugin,
        "{\"op\": \"hello\", \"protocols\": [1]}\n{\"op\": \"shutdown\"}\n",
    );
    assert_success(&hello);
    let answer: Value = serde_json::from_slice(&hello.stdout).unwrap();
    assert_eq!(
        answer,
        serde_json::json!({"protocol": 1, "name": plugin, "version": plugin_version(plugin), "labels": labels})
    );
    for (request, reason) in MALFORMED_REQUESTS {
        let refused = adapter(data, plugin, request);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert_eq!(refused.status.code(), Some(1), "{request}: {stderr}");
        assert!(stderr.contains(reason), "{request}: {stderr}");
        assert!(refused.stdout.is_empty());
    }
}

/// Make the installed plugin's interpreter log every socket connection and name
/// lookup it attempts, with the proxy it was started under, to the returned file. A
/// plugin with a `model` directory in its environment also logs the Hugging Face offline
/// variables its own process holds when it first opens a JSON file there.
pub fn record_connections(data: &Path, plugin: &str, cli: &mut Cli) -> PathBuf {
    fn site_packages(directory: &Path, depth: usize) -> Option<PathBuf> {
        for entry in std::fs::read_dir(directory).ok()?.flatten() {
            let path = entry.path();
            if path.is_dir() && !path.is_symlink() {
                if entry.file_name() == "site-packages" {
                    return Some(path);
                }
                if depth > 0
                    && let Some(found) = site_packages(&path, depth - 1)
                {
                    return Some(found);
                }
            }
        }
        None
    }
    let variable = format!("E2E_CONNECTIONS_{}", plugin.to_uppercase());
    let packages = site_packages(&environment(data, plugin), 2).expect("site-packages");
    // A `.pth` line is run at interpreter start, where a base `sitecustomize` would shadow ours.
    std::fs::write(
        packages.join("e2e_connections.pth"),
        "import e2e_connections\n",
    )
    .unwrap();
    std::fs::write(
        packages.join("e2e_connections.py"),
        format!(
            r#"import os, sys
_log = os.environ.get("{variable}")
if _log:
    def _record(text):
        with open(_log, "a", encoding="utf-8") as stream:
            stream.write(text + "\n")
    def _normal(path):
        return os.path.normcase(os.path.abspath(path))
    _model = os.path.join(_normal(os.path.join(sys.prefix, "model")), "")
    _loading = []
    def _hook(event, args):
        if event in ("socket.connect", "socket.getaddrinfo", "socket.gethostbyname"):
            _record(f"{{event}} {{args!r}}")
        # The model's config and tokenizer files are read with `open`; its weights are not.
        elif event == "open" and not _loading and isinstance(args[0], (str, os.PathLike)):
            path = _normal(args[0])
            if path.startswith(_model) and path.endswith(".json"):
                _loading.append(path)
                _record("loading the model with " + " ".join(
                    f"{{key}}={{os.environ.get(key)}}" for key in ("HF_HUB_OFFLINE", "TRANSFORMERS_OFFLINE")))
    sys.addaudithook(_hook)
    # macOS's default, so a helper interpreter multiprocessing starts there starts everywhere.
    import multiprocessing
    multiprocessing.set_start_method("spawn")
    _record("started with HTTPS_PROXY=" + os.environ.get("HTTPS_PROXY", ""))
"#
        ),
    )
    .unwrap();
    let log = data.join(format!("{plugin}-connections.log"));
    cli.env.push((variable, log.to_str().unwrap().into()));
    log
}

/// One format's row of a recall table: per identifier type, flagged and seeded counts.
pub type RecallRow = (String, Vec<Option<(usize, usize)>>);

/// A fixed-width table of `flagged/seeded` per format (rows) and identifier type (columns).
pub fn recall_table(title: &str, kinds: &[&str], rows: &[RecallRow]) -> String {
    let mut table = format!("{title}\n{:<14}", "format");
    for kind in kinds {
        table.push_str(&format!("{kind:>15}"));
    }
    for (format, cells) in rows {
        table.push_str(&format!("\n{format:<14}"));
        for cell in cells {
            let text = cell.map_or("-".into(), |(hit, total)| format!("{hit}/{total}"));
            table.push_str(&format!("{text:>15}"));
        }
    }
    table
}
