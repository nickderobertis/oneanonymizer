use oneanonymizer as sdk;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

/// How long the core waits on each fixture reply. A Python start on a busy Windows runner
/// can take more than a second, so a reply that is merely slow must not read as a hang.
const PLUGIN_WAIT_SECS: u64 = 10;
/// The wait a case that exercises a hung fixture sets, so its hang costs about a second.
const HUNG_PLUGIN_WAIT_SECS: u64 = 1;

struct Harness {
    temp: TempDir,
    flags: BTreeMap<String, Value>,
}
impl Harness {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs_copy(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/fixture"),
            &root.join("plugins/fixture"),
        );
        let flags = BTreeMap::from([
            ("plugins.paths".into(), json!([root.join("plugins")])),
            ("plugins.data_dir".into(), json!(root.join("data"))),
            ("plugins.timeout_secs".into(), json!(PLUGIN_WAIT_SECS)),
            (
                "privateterms.fallback_dir".into(),
                json!(root.join("fallback")),
            ),
        ]);
        let h = Self { temp, flags };
        sdk::plugins_install(h.root(), &h.settings(), &["fixture".into()]).unwrap();
        h
    }
    fn root(&self) -> &Path {
        self.temp.path()
    }
    fn settings(&self) -> sdk::Settings {
        sdk::config_show(self.root(), &self.flags).unwrap()
    }
    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.root().join(path), text).unwrap();
    }
    fn workflow(&self, steps: Value) {
        self.write(
            "workflow.yaml",
            &json!({"schema_version":1,"steps":steps}).to_string(),
        );
    }
    fn options(&self) -> sdk::ScanOptions {
        sdk::ScanOptions {
            workflow: Some("workflow.yaml".into()),
            ..Default::default()
        }
    }
    fn cli(&self, args: &[&str], text: &str) -> Output {
        self.cli_with_env(args, text, &[])
    }
    fn cli_with_env(&self, args: &[&str], text: &str, env: &[(&str, &str)]) -> Output {
        let binary = binary();
        let mut cmd = Command::new(binary);
        let wait = self.flags["plugins.timeout_secs"].to_string();
        cmd.current_dir(self.root()).args([
            "--plugins-paths",
            self.root().join("plugins").to_str().unwrap(),
            "--plugins-data-dir",
            self.flags["plugins.data_dir"].as_str().unwrap(),
            "--plugins-timeout-secs",
            &wait,
            "--privateterms-fallback-dir",
            self.root().join("fallback").to_str().unwrap(),
        ]);
        cmd.args(args)
            .env_remove("ONEANONYMIZER_PRIVATETERMS_LEVELS")
            .env("PYTHONIOENCODING", "ascii")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.envs(env.iter().copied());
        let mut child = cmd.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }
    fn sdk(&self, text: &str) -> Result<sdk::ScanResult, Box<dyn std::error::Error>> {
        Ok(sdk::scan(
            self.root(),
            &self.settings(),
            &[sdk::Input {
                source: "<stdin>".into(),
                text: text.into(),
                line: None,
            }],
            &self.options(),
        )?)
    }
}
fn fs_copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs_copy(&entry.path(), &target)
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
fn assert_exit(output: &Output, code: i32) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn graph_concurrency_settings_and_transitive_masking() {
    let h = Harness::new();
    for interface in ["sdk", "cli"] {
        let rendezvous = h.root().join(interface);
        std::fs::create_dir(&rendezvous).unwrap();
        let a = h.root().join(format!("{interface}-a.json"));
        let b = h.root().join(format!("{interface}-b.json"));
        let c = h.root().join(format!("{interface}-c.json"));
        let d = h.root().join(format!("{interface}-d.json"));
        h.workflow(json!({
            "a":{"uses":"fixture@1","with":{"markers":["ALPHA"],"rendezvous":rendezvous,"participant":"a","record":a}},
            "b":{"uses":"fixture@1","with":{"markers":["BETA"],"rendezvous":rendezvous,"participant":"b","record":b}},
            "c":{"uses":"fixture","needs":["a"],"with":{"markers":["GAMMA"],"record":c}},
            "d":{"uses":"fixture","needs":["b","c"],"with":{"markers":["DELTA"],"record":d}}
        }));
        let text = "é ALPHA BETA GAMMA DELTA";
        if interface == "sdk" {
            let result = h.sdk(text).unwrap();
            assert_eq!(result.findings.len(), 4);
            assert_eq!(result.exit_code(), 1);
        } else {
            let output = h.cli(
                &["scan", "--workflow", "workflow.yaml", "--format", "json"],
                text,
            );
            assert_exit(&output, 1);
            assert_eq!(String::from_utf8(output.stdout).unwrap().lines().count(), 5);
        }
        let read = |p| serde_json::from_slice::<Value>(&std::fs::read(p).unwrap()).unwrap();
        let ar = read(a);
        let br = read(b);
        assert_eq!(ar["text"], text);
        assert_eq!(br["text"], text);
        assert_ne!(ar["pid"], br["pid"]);
        assert_eq!(ar["settings"]["markers"], json!(["ALPHA"]));
        assert_eq!(br["settings"]["markers"], json!(["BETA"]));
        assert_eq!(read(c)["text"], "é ***** BETA GAMMA DELTA");
        assert_eq!(read(d)["text"], "é ***** **** ***** DELTA");
    }
}

#[test]
fn invalid_graphs_start_no_plugin_and_runtime_failures_are_errors() {
    let mut h = Harness::new();
    let record = h.root().join("started");
    for steps in [
        json!({"a":{"uses":"known-values","with":{"unsupported":true}}}),
        json!({"a":{"uses":"privateterms","with":{"unsupported":true}}}),
        json!({"a":{"uses":"fixture","needs":["b"],"with":{"record":record}},"b":{"uses":"fixture","needs":["a"]}}),
        json!({"a":{"uses":"fixture","needs":["absent"],"with":{"record":record}}}),
        json!({"a":{"uses":"fixture","with":{"record":record}},"z":{"uses":"absent"}}),
        json!({"a":{"uses":"fixture@2","with":{"record":record}}}),
        json!({"a":{"uses":"patterns","with":{"regexes":[{"regex":"[","label":"BAD"}]}}}),
    ] {
        h.workflow(steps);
        assert!(h.sdk("CANARY").is_err());
        assert_exit(
            &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
            2,
        );
        assert!(!record.exists());
    }
    h.write(
        "workflow.yaml",
        "schema_version: 1\nsteps:\n  a: {uses: fixture}\n  a: {uses: fixture}\n",
    );
    assert!(h.sdk("CANARY").is_err());
    assert_exit(
        &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
        2,
    );
    for mode in ["crash", "timeout", "malformed"] {
        h.workflow(json!({"a":{"uses":"fixture","with":{"mode":mode}}}));
        if mode == "timeout" {
            h.flags
                .insert("plugins.timeout_secs".into(), json!(HUNG_PLUGIN_WAIT_SECS));
        }
        assert!(h.sdk("CANARY").is_err());
        assert_exit(
            &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
            2,
        );
        h.flags
            .insert("plugins.timeout_secs".into(), json!(PLUGIN_WAIT_SECS));
    }
    let bad = h.root().join("plugins/fixture_bad");
    fs_copy(&h.root().join("plugins/fixture"), &bad);
    let manifest = std::fs::read_to_string(bad.join("oneanonymizer-plugin.toml"))
        .unwrap()
        .replace(r#"name = "fixture""#, r#"name = "fixture_bad""#);
    std::fs::write(bad.join("oneanonymizer-plugin.toml"), manifest).unwrap();
    std::fs::write(bad.join("bad-protocol"), "").unwrap();
    sdk::plugins_install(h.root(), &h.settings(), &["fixture_bad".into()]).unwrap();
    h.workflow(json!({"a":{"uses":"fixture_bad"}}));
    let err = h.sdk("CANARY").unwrap_err().to_string();
    assert!(err.contains("core [1]") && err.contains("[99]"), "{err}");
    let output = h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY");
    assert_exit(&output, 2);
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("core [1]") && err.contains("[99]"));
    h.workflow(json!({"a":{"uses":"fixture"}}));
    h.flags.insert(
        "plugins.data_dir".into(),
        json!(h.root().join("not-installed")),
    );
    assert!(
        h.sdk("CANARY")
            .unwrap_err()
            .to_string()
            .contains("plugins install fixture")
    );
    assert_exit(
        &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
        2,
    );
}

#[test]
fn patterns_policy_ignores_and_outputs() {
    let h = Harness::new();
    h.workflow(json!({
        "patterns":{"uses":"patterns","with":{"values":[{"value":"Quillmoss Clinic","label":"FACILITY"}],"regexes":[{"regex":"MRN-\\d{7}","label":"MRN"}]}},
        "low":{"uses":"fixture","with":{"markers":["LOW"],"label":"LOW","score":0.2},"policy":{"min_score":0.5}},
        "labels":{"uses":"fixture","with":{"markers":["LABEL"]},"policy":{"labels":["LOW"]}},
        "drop":{"uses":"fixture","with":{"markers":["DROP"],"label":"DROP"},"policy":{"drop_labels":["DROP"]}}
    }));
    let text = "é QUILLMOSS CLINIC MRN-1234567 LOW LABEL DROP";
    let result = h.sdk(text).unwrap();
    assert_eq!(result.findings.len(), 2);
    assert_eq!(result.findings[0].start, 2);
    assert_eq!(result.findings[0].label, "FACILITY");
    assert_eq!(result.findings[1].label, "MRN");
    let output = h.cli(&["scan", "--workflow", "workflow.yaml"], text);
    assert_exit(&output, 1);
    let out = String::from_utf8(output.stdout).unwrap();
    assert!(out.contains("<stdin>:1:3 FACILITY patterns \"QUILLMOSS CLINIC\""));
    assert!(out.ends_with("2 finding(s) in 1 source(s)\n"));
    let output = h.cli(
        &["scan", "--workflow", "workflow.yaml", "--emit", "values"],
        text,
    );
    assert_exit(&output, 1);
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "MRN-1234567\nQUILLMOSS CLINIC\n"
    );
    for ignore in [
        json!({"value":"quillmoss clinic","reason":"synthetic"}),
        json!({"pattern":"(?i)quillmoss.*","labels":["FACILITY"],"plugins":["patterns"],"paths":["<stdin>"],"reason":"synthetic"}),
    ] {
        h.write(
            ".oneanonymizer-ignore.yaml",
            &json!({"schema_version":1,"ignores":[ignore]}).to_string(),
        );
        assert_eq!(h.sdk(text).unwrap().findings.len(), 1);
        assert_exit(&h.cli(&["scan", "--workflow", "workflow.yaml"], text), 1);
    }
    h.write(".oneanonymizer-ignore.yaml",&json!({"schema_version":1,"ignores":[{"pattern":".*","labels":["OTHER"],"reason":"no match"},{"pattern":".*","plugins":["fixture"],"reason":"no match"},{"pattern":".*","paths":["fixtures/**"],"reason":"no match"}]}).to_string());
    assert_eq!(h.sdk(text).unwrap().findings.len(), 2);
    h.write(
        ".oneanonymizer-ignore.yaml",
        "schema_version: 1\nignores: [{pattern: '[', reason: invalid}]\n",
    );
    assert!(h.sdk(text).is_err());
    assert_exit(&h.cli(&["scan", "--workflow", "workflow.yaml"], text), 2);
    std::fs::remove_file(h.root().join(".oneanonymizer-ignore.yaml")).unwrap();
    let output = h.cli(&["scan", "--workflow", "workflow.yaml"], "clean");
    assert_exit(&output, 0);
    assert_eq!(output.stdout, b"0 finding(s) in 1 source(s)\n");
    let output = h.cli(
        &["scan", "--workflow", "workflow.yaml", "--format", "json"],
        "clean",
    );
    assert_exit(&output, 0);
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["summary"]["findings"],
        0
    );
}

#[test]
fn known_values_cannot_be_filtered_masked_or_ignored_and_sync_only_writes_fakes() {
    let h = Harness::new();
    h.write(
        "known.txt",
        "Jane Canary\n1980-02-11\n123456789\nQuillmoss Clinic\n123 Canary Street, Synthetic City, ZZ 00000\n",
    );
    h.write("map.json",r#"{"Jane Canary":"Ava Synthetic","1980-02-11":"1979-07-04","123456789":"987654321","Quillmoss Clinic":"Synthetic Clinic","123 Canary Street, Synthetic City, ZZ 00000":"987 Synthetic Avenue, Sample City, ZZ 00000"}"#);
    let text = "Canary, Jane; 02/11/1980; February 11, 1980; 123-45 6789; QUILLMOSS CLINIC; 123 CANARY STREET; Ava Synthetic; 1979-07-04; 987654321; Synthetic Clinic";
    for (named, policy) in [
        (false, json!({})),
        (true, json!({"min_score":2.0})),
        (true, json!({"labels":["NOT_KNOWN"]})),
        (true, json!({"drop_labels":["KNOWN_VALUE"]})),
    ] {
        for ignore_kind in [0, 1, 2, 3] {
            for source in ["known", "map"] {
                let mut steps = json!({"fixture":{"uses":"fixture","with":{"markers":["Canary, Jane","02/11/1980","February 11, 1980","123-45 6789","QUILLMOSS CLINIC","123 CANARY STREET"]}}});
                if named {
                    steps["known"] =
                        json!({"uses":"known-values","needs":["fixture"],"policy":policy});
                }
                h.workflow(steps);
                let mut ignores = vec![];
                if ignore_kind == 1 || ignore_kind == 3 {
                    for value in [
                        "Canary, Jane",
                        "02/11/1980",
                        "February 11, 1980",
                        "123-45 6789",
                        "QUILLMOSS CLINIC",
                        "123 CANARY STREET",
                    ] {
                        ignores.push(json!({"value":value,"reason":"synthetic test"}));
                    }
                }
                if ignore_kind >= 2 {
                    ignores.push(json!({"pattern":".*","reason":"synthetic test"}));
                }
                h.write(
                    ".oneanonymizer-ignore.yaml",
                    &json!({"schema_version":1,"ignores":ignores}).to_string(),
                );
                let mut options = h.options();
                let (flag, file) = if source == "known" {
                    options.known_values.push("known.txt".into());
                    ("--known-values", "known.txt")
                } else {
                    options.replacement_maps.push("map.json".into());
                    ("--replacement-map", "map.json")
                };
                let result = sdk::scan(
                    h.root(),
                    &h.settings(),
                    &[sdk::Input {
                        source: "<stdin>".into(),
                        text: text.into(),
                        line: None,
                    }],
                    &options,
                )
                .unwrap();
                assert_eq!(result.exit_code(), 1);
                let hits: Vec<_> = result
                    .findings
                    .iter()
                    .filter(|f| f.plugin == "known-values")
                    .collect();
                assert_eq!(
                    hits.len(),
                    6,
                    "named={named} ignore={ignore_kind} source={source}"
                );
                assert!(hits.iter().all(|f| !f.value.contains("Synthetic")
                    && !f.value.contains("1979")
                    && !f.value.contains("987")));
                let output = h.cli(
                    &[
                        "scan",
                        "--workflow",
                        "workflow.yaml",
                        flag,
                        file,
                        "--format",
                        "json",
                    ],
                    text,
                );
                assert_exit(&output, 1);
                let hits: Vec<Value> = String::from_utf8(output.stdout)
                    .unwrap()
                    .lines()
                    .map(|l| serde_json::from_str(l).unwrap())
                    .filter(|v: &Value| v["plugin"] == "known-values")
                    .collect();
                assert_eq!(hits.len(), 6);
            }
        }
    }
    h.write(
        ".oneanonymizer-ignore.yaml",
        "schema_version: 1\nignores: []\n",
    );
    for _ in 0..2 {
        sdk::ignores_sync(h.root(), &h.settings(), &["map.json".into()]).unwrap();
        assert_exit(
            &h.cli(&["ignores", "sync", "--replacement-map", "map.json"], ""),
            0,
        );
    }
    let written = std::fs::read_to_string(h.root().join(".oneanonymizer-ignore.yaml")).unwrap();
    assert!(!written.contains("Jane Canary"));
    assert!(!written.contains("1980-02-11"));
    assert_eq!(written.matches("synthetic: replacement map").count(), 5);
    h.write(
        "bad-map.json",
        r#"{"Real Canary":"Other Canary","Other Canary":"Fake Canary"}"#,
    );
    assert!(sdk::ignores_sync(h.root(), &h.settings(), &["bad-map.json".into()]).is_err());
    assert_exit(
        &h.cli(
            &["ignores", "sync", "--replacement-map", "bad-map.json"],
            "",
        ),
        2,
    );
}

#[test]
fn input_adapters_preserve_sources_unicode_offsets_and_diff_lines() {
    let h = Harness::new();
    let invalid_json = h.cli(&["scan", "--json", ""], "");
    assert_exit(&invalid_json, 2);
    assert!(String::from_utf8_lossy(&invalid_json.stderr).contains("JSON input requires a path"));
    h.workflow(json!({"a":{"uses":"fixture"}}));
    h.write("file.txt", "é CANARY");
    let input = sdk::read_inputs(
        h.root(),
        &sdk::InputOptions {
            paths: vec!["file.txt".into()],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(input[0].source, "file.txt");
    let findings = sdk::scan(h.root(), &h.settings(), &input, &h.options())
        .unwrap()
        .findings;
    assert_eq!((findings[0].start, findings[0].end), (2, 8));
    let output = h.cli(
        &[
            "scan",
            "--workflow",
            "workflow.yaml",
            "--format",
            "json",
            "file.txt",
        ],
        "",
    );
    assert_exit(&output, 1);
    h.write("doc.json", r#"{"a/b":["é CANARY",42,{"~":"CANARY"}]}"#);
    let input = sdk::read_inputs(
        h.root(),
        &sdk::InputOptions {
            json: Some("doc.json".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        input.iter().map(|i| i.source.as_str()).collect::<Vec<_>>(),
        ["/a~1b/0", "/a~1b/2/~0"]
    );
    let output = h.cli(
        &[
            "scan",
            "--workflow",
            "workflow.yaml",
            "--json",
            "-",
            "--format",
            "json",
        ],
        r#"{"leaf":"é CANARY"}"#,
    );
    assert_exit(&output, 1);
    let first: Value = serde_json::from_str(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(first["source"], "/leaf");
    assert_eq!(first["start"], 2);
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(h.root())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    git(&["add", "file.txt"]);
    git(&["commit", "-qm", "initial"]);
    h.write("file.txt", "safe\né CANARY\n");
    let input = sdk::read_inputs(
        h.root(),
        &sdk::InputOptions {
            git_diff: Some("HEAD".parse().unwrap()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(input[1].source, "file.txt");
    assert_eq!(input[1].line, Some(2));
    let result = sdk::scan(h.root(), &h.settings(), &input, &h.options()).unwrap();
    assert_eq!(result.findings[0].line, Some(2));
    assert_eq!(result.findings[0].start, 2);
    let output = h.cli(
        &["scan", "--workflow", "workflow.yaml", "--git-diff", "HEAD"],
        "",
    );
    assert_exit(&output, 1);
    assert!(String::from_utf8_lossy(&output.stdout).contains("file.txt:2:3"));
    std::fs::create_dir(h.root().join("walk")).unwrap();
    h.write(".gitignore", "walk/ignored.txt\n");
    h.write("walk/ignored.txt", "CANARY");
    h.write("walk/included.txt", "CANARY");
    let input = sdk::read_inputs(
        h.root(),
        &sdk::InputOptions {
            paths: vec!["walk".into()],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(input.len(), 1);
    assert_eq!(input[0].source, "walk/included.txt");
    assert_eq!(input[0].source, "walk/./included.txt");
    assert_exit(
        &h.cli(&["scan", "--workflow", "workflow.yaml", "missing.txt"], ""),
        2,
    );
}

#[test]
fn private_terms_layers_patterns_exemptions_and_environment_level() {
    let h = Harness::new();
    let checkout = h.root().join("checkout");
    std::fs::create_dir(&checkout).unwrap();
    std::fs::create_dir(h.root().join("fallback")).unwrap();
    h.write(
        "private-terms.yaml",
        "schema_version: 3\nterms: [AncestorCanary]\npatterns: ['ANC-\\d+']\n",
    );
    h.write(
        "fallback/private-terms.yaml",
        "schema_version: 3\nterms: [FallbackCanary]\npatterns: ['FB-\\d+']\n",
    );
    h.write("checkout/private-terms.yaml","schema_version: 3\nterms: [RootCanary, DroppedCanary]\nexceptions: [{term: DroppedCanary, action: drop}]\nphrases: ['public RootCanary phrase']\npatterns: ['ROOT-\\d+']\npublic_patterns: ['PUBLIC ROOT-\\d+']\n");
    h.write(
        "outside.yaml",
        "schema_version: 3\nterms: [OutsideCanary]\npatterns: ['OUT-\\d+']\n",
    );
    h.write(
        "checkout/workflow.yaml",
        r#"{"schema_version":1,"steps":{"private":{"uses":"privateterms"}}}"#,
    );
    let text = "RootCanary AncestorCanary FallbackCanary OutsideCanary DroppedCanary public RootCanary phrase ROOT-123 ANC-123 FB-123 OUT-123 PUBLIC ROOT-456";
    let mut flags = h.flags.clone();
    flags.insert(
        "privateterms.levels".into(),
        json!([h.root().join("outside.yaml")]),
    );
    let options = sdk::ScanOptions {
        workflow: Some("workflow.yaml".into()),
        ..Default::default()
    };
    let inputs = [sdk::Input {
        source: "<stdin>".into(),
        text: text.into(),
        line: None,
    }];
    let result = sdk::scan(
        &checkout,
        &sdk::config_show(&checkout, &flags).unwrap(),
        &inputs,
        &options,
    )
    .unwrap();
    assert_eq!(result.findings.len(), 8);
    assert!(
        !result
            .findings
            .iter()
            .any(|f| f.value == "DroppedCanary" || f.value == "ROOT-456")
    );
    let output = raw_cli(
        &checkout,
        &[
            "--privateterms-fallback-dir",
            h.root().join("fallback").to_str().unwrap(),
            "scan",
            "--workflow",
            "workflow.yaml",
            "--format",
            "json",
        ],
        text,
        &[(
            "ONEANONYMIZER_PRIVATETERMS_LEVELS",
            h.root().join("outside.yaml").to_str().unwrap(),
        )],
    );
    assert_exit(&output, 1);
    assert_eq!(String::from_utf8_lossy(&output.stdout).lines().count(), 9);
    h.write("outside.yaml", "schema_version: 3\npatterns: ['[']\n");
    assert!(
        sdk::scan(
            &checkout,
            &sdk::config_show(&checkout, &flags).unwrap(),
            &inputs,
            &options
        )
        .is_err()
    );
    assert_exit(
        &raw_cli(
            &checkout,
            &["scan", "--workflow", "workflow.yaml"],
            text,
            &[(
                "ONEANONYMIZER_PRIVATETERMS_LEVELS",
                h.root().join("outside.yaml").to_str().unwrap(),
            )],
        ),
        2,
    );
    std::fs::remove_file(h.root().join("outside.yaml")).unwrap();
    assert!(
        sdk::scan(
            &checkout,
            &sdk::config_show(&checkout, &flags).unwrap(),
            &inputs,
            &options
        )
        .is_err()
    );
    assert_exit(
        &raw_cli(
            &checkout,
            &["scan", "--workflow", "workflow.yaml"],
            text,
            &[(
                "ONEANONYMIZER_PRIVATETERMS_LEVELS",
                h.root().join("outside.yaml").to_str().unwrap(),
            )],
        ),
        2,
    );
}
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

fn raw_cli(root: &Path, args: &[&str], text: &str, env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(binary());
    cmd.current_dir(root)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in sdk::SETTING_KEYS {
        cmd.env_remove(format!(
            "ONEANONYMIZER_{}",
            key.replace('.', "_").to_uppercase()
        ));
    }
    for (key, value) in env {
        cmd.env(key, value);
    }
    let mut child = cmd.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn write_fixture_wheel(directory: &Path, version: &str) -> String {
    let wheel = format!("fixture_package-{version}-py3-none-any.whl");
    let output=Command::new("python3").arg("-c").arg(r#"
import sys, zipfile
from pathlib import Path
root, version, wheel = sys.argv[1:]
dist = 'fixture_package-' + version + '.dist-info/'
with zipfile.ZipFile(Path(root) / wheel, 'w') as archive:
    archive.writestr('fixture_package/__init__.py', '__version__ = ' + repr(version))
    archive.writestr(dist + 'METADATA', 'Metadata-Version: 2.1\nName: fixture-package\nVersion: '+version+'\n')
    archive.writestr(dist + 'WHEEL', 'Wheel-Version: 1.0\nGenerator: fixture\nRoot-Is-Purelib: true\nTag: py3-none-any\n')
    archive.writestr(dist + 'RECORD', '')
"#).arg(directory).arg(version).arg(&wheel).output().unwrap();
    assert!(output.status.success());
    wheel
}

#[test]
fn isolated_plugins_have_incompatible_packages_and_independent_sentinels() {
    let h = Harness::new();
    for (name, version) in [("fixture_one", "1.0.0"), ("fixture_two", "2.0.0")] {
        let directory = h.root().join("plugins").join(name);
        fs_copy(&h.root().join("plugins/fixture"), &directory);
        std::fs::write(directory.join("sentinel"), name).unwrap();
        let wheel = write_fixture_wheel(&directory, version);
        std::fs::write(directory.join("oneanonymizer-plugin.toml"),format!("name = \"{name}\"\nversion = \"1.0.0\"\nprotocols = [1]\nlabels = [\"MARKER\", \"LOW\", \"DROP\"]\ncommand = [\"python\", \"adapter.py\"]\n[install]\npython = \"3.12\"\nrequirements = [\"./{wheel}\"]\nindex_urls = []\npost_install = [[\"python\", \"-c\", \"import fixture_package; assert fixture_package.__version__ == '{version}'\"]]\n")).unwrap();
    }
    assert_exit(
        &h.cli(&["plugins", "install", "fixture_one", "fixture_two"], ""),
        0,
    );
    sdk::plugins_install(
        h.root(),
        &h.settings(),
        &["fixture_one".into(), "fixture_two".into()],
    )
    .unwrap();
    assert_exit(&h.cli(&["plugins", "check"], ""), 0);
    assert_eq!(
        sdk::plugins_check(h.root(), &h.settings()).unwrap().len(),
        3
    );
    // An interpreter reports its prefix by its resolved location, which the
    // platform may spell differently from the temporary path.
    let resolved = |path: &Path| path.canonicalize().unwrap();
    for interface in ["sdk", "cli"] {
        let one = h.root().join(format!("{interface}-one"));
        let two = h.root().join(format!("{interface}-two"));
        h.workflow(json!({"one":{"uses":"fixture_one","with":{"record":one}},"two":{"uses":"fixture_two","with":{"record":two}}}));
        if interface == "sdk" {
            assert_eq!(h.sdk("CANARY").unwrap().findings.len(), 2);
        } else {
            assert_exit(
                &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
                1,
            );
        }
        let a: Value = serde_json::from_slice(&std::fs::read(one).unwrap()).unwrap();
        let b: Value = serde_json::from_slice(&std::fs::read(two).unwrap()).unwrap();
        assert_eq!(a["package_version"], "1.0.0");
        assert_eq!(b["package_version"], "2.0.0");
        assert_eq!(a["sentinel"], "fixture_one");
        assert_eq!(b["sentinel"], "fixture_two");
        assert_eq!(
            resolved(Path::new(a["prefix"].as_str().unwrap())),
            resolved(
                &h.root()
                    .join("data")
                    .join("plugins")
                    .join("fixture_one")
                    .join("1.0.0")
            )
        );
        assert_eq!(
            resolved(Path::new(b["prefix"].as_str().unwrap())),
            resolved(
                &h.root()
                    .join("data")
                    .join("plugins")
                    .join("fixture_two")
                    .join("1.0.0")
            )
        );
        assert_ne!(a["prefix"], b["prefix"]);
        assert!(
            a["proxies"]
                .as_object()
                .unwrap()
                .values()
                .all(|v| v == "http://127.0.0.1:9")
        );
    }
}

#[test]
fn config_sdk_probe() {
    let Some(root) = std::env::var_os("ONEANONYMIZER_CONFIG_PROBE") else {
        return;
    };
    let flags: BTreeMap<String, Value> =
        serde_json::from_str(&std::env::var("ONEANONYMIZER_PROBE_FLAGS").unwrap()).unwrap();
    let settings = sdk::config_show(Path::new(&root), &flags).unwrap();
    if let Ok(name) = std::env::var("ONEANONYMIZER_PROBE_INSTALL") {
        sdk::plugins_install(Path::new(&root), &settings, &[name]).unwrap();
    }
    if std::env::var_os("ONEANONYMIZER_PROBE_SCAN").is_some() {
        let result = sdk::scan(
            Path::new(&root),
            &settings,
            &[sdk::Input {
                source: "<stdin>".into(),
                text: "CANARY".into(),
                line: None,
            }],
            &sdk::ScanOptions {
                workflow: Some("workflow.yaml".into()),
                ..Default::default()
            },
        )
        .unwrap();
        std::fs::write(
            Path::new(&root).join("scan-probe.json"),
            serde_json::to_vec(&result).unwrap(),
        )
        .unwrap();
    }
    if std::env::var_os("ONEANONYMIZER_PROBE_PLUGINS").is_some() {
        std::fs::write(
            Path::new(&root).join("plugins-probe.json"),
            serde_json::to_vec(&sdk::plugins_list(Path::new(&root), &settings).unwrap()).unwrap(),
        )
        .unwrap();
    }

    std::fs::write(
        Path::new(&root).join("probe.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
}

#[test]
fn every_setting_precedence_and_provenance() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let user = root.join("user").join("oneanonymizer");
    std::fs::create_dir_all(&user).unwrap();
    let keys = sdk::SETTING_KEYS;
    let values = |layer: &str| -> BTreeMap<String, Value> {
        keys.iter()
            .map(|key| {
                (
                    (*key).into(),
                    if key.ends_with(".levels") || key.ends_with(".paths") {
                        json!([format!("/{layer}")])
                    } else if key.ends_with("timeout_secs") {
                        json!(match layer {
                            "user" => 11,
                            "project" => 22,
                            "env" => 33,
                            _ => 44,
                        })
                    } else if key.ends_with(".processes") || key.ends_with(".threads") {
                        // llmlint: ignore[binary_e2e_is_its_own_crate] This table holds one value for each public setting, checked through SDK and CLI alike by the core suite, which SDK changes select on purpose.
                        json!(match layer {
                            "user" => 2,
                            "project" => 3,
                            "env" => 4,
                            _ => 5,
                        })
                    } else {
                        json!(format!("/{layer}"))
                    },
                )
            })
            .collect()
    };
    let nested = |flat: &BTreeMap<String, Value>| {
        let mut value = json!({});
        for (key, v) in flat {
            let (section, field) = key.split_once('.').unwrap();
            if value.get(section).is_none() {
                value[section] = json!({});
            }
            value[section][field] = v.clone();
        }
        value
    };
    for stage in 0..5 {
        if stage == 1 {
            std::fs::write(
                user.join("config.yaml"),
                nested(&values("user")).to_string(),
            )
            .unwrap();
        }
        if stage == 2 {
            std::fs::write(
                root.join("oneanonymizer.yaml"),
                nested(&values("project")).to_string(),
            )
            .unwrap();
        }
        let expected = match stage {
            0 => None,
            1 => Some(values("user")),
            2 => Some(values("project")),
            3 => Some(values("env")),
            _ => Some(values("flag")),
        };
        let flags = if stage == 4 {
            values("flag")
        } else {
            BTreeMap::new()
        };
        let mut env = vec![(
            "XDG_CONFIG_HOME".to_owned(),
            root.join("user").to_string_lossy().into_owned(),
        )];
        if stage >= 3 {
            for (key, value) in values("env") {
                let text = if let Some(items) = value.as_array() {
                    items[0].as_str().unwrap().to_owned()
                } else if let Some(text) = value.as_str() {
                    text.into()
                } else {
                    value.to_string()
                };
                env.push((
                    format!("ONEANONYMIZER_{}", key.replace('.', "_").to_uppercase()),
                    text,
                ));
            }
        }
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "config_sdk_probe"]);
        for key in keys {
            command.env_remove(format!(
                "ONEANONYMIZER_{}",
                key.replace('.', "_").to_uppercase()
            ));
        }
        command.env("ONEANONYMIZER_CONFIG_PROBE", root).env(
            "ONEANONYMIZER_PROBE_FLAGS",
            serde_json::to_string(&flags).unwrap(),
        );
        for (key, value) in &env {
            command.env(key, value);
        }
        let out = command.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        let sdk: Value =
            serde_json::from_slice(&std::fs::read(root.join("probe.json")).unwrap()).unwrap();
        let mut args = vec!["config".to_owned(), "show".to_owned()];
        for (key, value) in &flags {
            args.push(format!("--{}", key.replace(['.', '_'], "-")));
            args.push(if let Some(array) = value.as_array() {
                array[0].as_str().unwrap().into()
            } else if let Some(text) = value.as_str() {
                text.into()
            } else {
                value.to_string()
            });
        }
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let env: Vec<_> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let out = raw_cli(root, &args, "", &env);
        assert_exit(&out, 0);
        let cli: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(sdk, cli);
        for key in keys {
            let setting = &sdk["values"][key];
            if let Some(values) = &expected {
                assert_eq!(setting["value"], values[*key]);
            }
            let source = setting["source"].as_str().unwrap();
            match stage {
                0 => assert_eq!(source, "default"),
                1 => assert_eq!(
                    source,
                    user.join("config.yaml")
                        .canonicalize()
                        .unwrap()
                        .to_str()
                        .unwrap()
                ),
                2 => assert_eq!(
                    source,
                    root.join("oneanonymizer.yaml")
                        .canonicalize()
                        .unwrap()
                        .to_str()
                        .unwrap()
                ),
                3 => assert_eq!(
                    source,
                    format!("ONEANONYMIZER_{}", key.replace('.', "_").to_uppercase())
                ),
                _ => assert_eq!(source, "flag"),
            };
        }
    }
}

#[test]
fn sdk_cli_verbs_and_generated_contract_cannot_drift() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut actual = Vec::new();
    for entry in std::fs::read_dir(root.join("crates/oneanonymizer/src")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            continue; // A module's own files, whose functions are not public.
        }
        let source = std::fs::read_to_string(path).unwrap();
        for line in source.lines().filter_map(|l| l.strip_prefix("pub fn ")) {
            let name = line.split('(').next().unwrap();
            if !["read_inputs", "repository_root"].contains(&name) {
                actual.push(name.replace('_', " "));
            }
        }
    }
    actual.sort();
    let mut expected: Vec<_> = sdk::OPERATIONS.iter().map(|s| s.to_string()).collect();
    expected.sort();
    assert_eq!(
        actual, expected,
        "new public SDK operation needs a CLI verb"
    );
    fn verbs(root: &Path, prefix: Vec<String>, found: &mut Vec<String>) {
        let mut args = prefix.clone();
        args.push("--help".into());
        let borrowed: Vec<_> = args.iter().map(String::as_str).collect();
        let out = raw_cli(root, &borrowed, "", &[]);
        assert_exit(&out, 0);
        let help = String::from_utf8(out.stdout).unwrap();
        if let Some(commands) = help.split("Commands:\n").nth(1) {
            for line in commands.lines().take_while(|l| !l.is_empty()) {
                let command = line.split_whitespace().next().unwrap();
                if command == "help" {
                    continue;
                }
                let mut next = prefix.clone();
                next.push(command.into());
                verbs(root, next, found);
            }
        } else {
            found.push(prefix.join(" "));
        }
    }
    let mut cli = Vec::new();
    verbs(&root, vec![], &mut cli);
    cli.sort();
    assert_eq!(cli, expected);
    let out = raw_cli(&root, &["schema"], "", &[]);
    assert_exit(&out, 0);
    let schemas: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(schemas, sdk::schema());
    let docs = std::fs::read_to_string(root.join("docs/contract.md")).unwrap();
    let golden = docs
        .split("<!-- generated schemas -->\n```json\n")
        .nth(1)
        .unwrap()
        .split("\n```\n<!-- end schemas -->")
        .next()
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(golden).unwrap(), schemas);
}

/// The README's Rust is the SDK's examples, which every lint compiles, quoted whole.
#[test]
fn the_readme_quotes_the_compiled_sdk_examples() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    // A Windows checkout writes both files with CRLF line endings; compare their text.
    let read = |path: PathBuf| std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let readme = read(root.join("README.md"));
    let quoted: Vec<&str> = readme
        .split("```rust\n")
        .skip(1)
        .map(|block| block.split("```").next().unwrap())
        .collect();
    let examples: Vec<String> = ["scan", "replace"]
        .iter()
        .map(|name| read(root.join(format!("crates/oneanonymizer/examples/{name}.rs"))))
        .collect();
    assert_eq!(quoted, examples);
}

#[test]
fn known_value_date_and_street_variants_follow_spike_evidence() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture","with":{"markers":["ABSENT"]}}}));
    h.write(
        "known.txt",
        "1980-02-11\n123 Canary Street, Synthetic City, ZZ 00000\n",
    );
    let text = "11/02/1980 19800211 123 CANARY STREET";
    let mut options = h.options();
    options.known_values.push("known.txt".into());
    let result = sdk::scan(
        h.root(),
        &h.settings(),
        &[sdk::Input {
            source: "<stdin>".into(),
            text: text.into(),
            line: None,
        }],
        &options,
    )
    .unwrap();
    assert_eq!(result.findings.len(), 3);
    let out = h.cli(
        &[
            "scan",
            "--workflow",
            "workflow.yaml",
            "--known-values",
            "known.txt",
            "--format",
            "json",
        ],
        text,
    );
    assert_exit(&out, 1);
    assert_eq!(String::from_utf8_lossy(&out.stdout).lines().count(), 4);
}

#[test]
fn full_known_address_matches_only_its_street_despite_policy_and_ignore() {
    let h = Harness::new();
    h.write("known.txt", "123 Canary Street, Synthetic City, ZZ 00000\n");
    h.write(
        "map.json",
        r#"{"123 Canary Street, Synthetic City, ZZ 00000":"987 Synthetic Avenue"}"#,
    );
    h.write(
        ".oneanonymizer-ignore.yaml",
        "schema_version: 1\nignores: [{pattern: '.*', reason: synthetic}]\n",
    );
    h.workflow(json!({
        "fixture":{"uses":"fixture","with":{"markers":["123 CANARY STREET"]}},
        "known":{"uses":"known-values","needs":["fixture"],"policy":{"min_score":2.0,"labels":["OTHER"],"drop_labels":["KNOWN_VALUE"]}}
    }));
    let text = "123 CANARY STREET";
    for (flag, file) in [
        ("--known-values", "known.txt"),
        ("--replacement-map", "map.json"),
    ] {
        let mut options = h.options();
        if flag == "--known-values" {
            options.known_values.push(file.into());
        } else {
            options.replacement_maps.push(file.into());
        }
        let result = sdk::scan(
            h.root(),
            &h.settings(),
            &[sdk::Input {
                source: "<stdin>".into(),
                text: text.into(),
                line: None,
            }],
            &options,
        )
        .unwrap();
        assert_eq!(result.exit_code(), 1);
        assert_eq!(result.findings.len(), 1);
        assert_eq!(result.findings[0].plugin, "known-values");
        assert_eq!(result.findings[0].value, text);
        let output = h.cli(
            &[
                "scan",
                "--workflow",
                "workflow.yaml",
                flag,
                file,
                "--format",
                "json",
            ],
            text,
        );
        assert_exit(&output, 1);
        let rows: Vec<Value> = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["plugin"], "known-values");
        assert_eq!(rows[0]["value"], text);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn installed_fixture_scan_makes_no_network_connection() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture"}}));
    h.write("input.txt", "CANARY");
    let trace = h.root().join("network.trace");
    let out = Command::new("strace")
        .args(["-f", "-e", "trace=connect", "-o"])
        .arg(&trace)
        .arg(binary())
        .current_dir(h.root())
        .args([
            "--plugins-paths",
            h.root().join("plugins").to_str().unwrap(),
            "--plugins-data-dir",
            h.root().join("data").to_str().unwrap(),
            "scan",
            "--workflow",
            "workflow.yaml",
            "input.txt",
        ])
        .output()
        .unwrap();
    assert_exit(&out, 1);
    let trace = std::fs::read_to_string(trace).unwrap();
    assert!(
        !trace.contains("AF_INET"),
        "unexpected network connection: {trace}"
    );
}

// llmlint: ignore-block[binary_e2e_is_its_own_crate] Session::start in the SDK sets these proxies, so an SDK-only change must reach this built-CLI journey in the shared fixture suite.
#[test]
fn plugin_requests_go_to_the_closed_proxy_port_whatever_proxies_the_caller_sets() {
    let h = Harness::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let record = h.root().join("record.json");
    h.workflow(json!({"a":{"uses":"fixture","with":{"record":record,"fetch":url}}}));
    // The caller's own proxies and exemptions would each carry the request to the listener.
    let mut env: Vec<(&str, &str)> = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ]
    .into_iter()
    .map(|key| (key, url.as_str()))
    .collect();
    env.extend([
        ("NO_PROXY", "127.0.0.1,localhost"),
        ("no_proxy", "127.0.0.1,localhost"),
    ]);
    let out = raw_cli(
        h.root(),
        &[
            "--plugins-paths",
            h.root().join("plugins").to_str().unwrap(),
            "--plugins-data-dir",
            h.root().join("data").to_str().unwrap(),
            "scan",
            "--workflow",
            "workflow.yaml",
        ],
        "CANARY",
        &env,
    );
    assert_exit(&out, 1);
    let seen: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    let proxies = seen["proxies"].as_object().unwrap();
    assert_eq!(proxies.len(), 6);
    assert!(
        proxies.values().all(|v| v == "http://127.0.0.1:9"),
        "{proxies:?}"
    );
    assert_eq!(seen["no_proxy"], json!({"NO_PROXY": "", "no_proxy": ""}));
    let fetch = &seen["fetch"];
    assert_eq!(fetch["proxy"], "http://127.0.0.1:9");
    assert_eq!(fetch["connects"], json!([["127.0.0.1", 9]]), "{fetch}");
    assert!(
        fetch["outcome"]
            .as_str()
            .unwrap()
            .starts_with("no response"),
        "{fetch}"
    );
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "the plugin reached the loopback listener"
    );
}
// llmlint: ignore-end[binary_e2e_is_its_own_crate]

#[test]
fn ready_dependents_start_without_waiting_for_unrelated_steps() {
    let h = Harness::new();
    for interface in ["sdk", "cli"] {
        let rendezvous = h.root().join(interface);
        std::fs::create_dir(&rendezvous).unwrap();
        h.workflow(json!({"a":{"uses":"fixture","with":{"markers":["ALPHA"]}},"b":{"uses":"fixture","with":{"rendezvous":rendezvous,"participant":"b"}},"c":{"uses":"fixture","needs":["a"],"with":{"rendezvous":rendezvous,"participant":"c"}}}));
        if interface == "sdk" {
            assert_eq!(h.sdk("ALPHA CANARY").unwrap().findings.len(), 2);
        } else {
            assert_exit(
                &h.cli(&["scan", "--workflow", "workflow.yaml"], "ALPHA CANARY"),
                1,
            );
        }
    }
}

#[test]
fn operational_verbs_validate_list_check_and_recover_from_invalid_files() {
    for name in ["", "UPPER", "../escape"] {
        assert!(name.parse::<sdk::PluginName>().is_err());
    }
    for base in ["", "-main", "bad\0base"] {
        assert!(base.parse::<sdk::DiffBase>().is_err());
    }

    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture@1"}}));
    assert_eq!(
        sdk::workflow_validate(h.root(), &h.settings(), Path::new("workflow.yaml"))
            .unwrap()
            .steps
            .len(),
        1
    );
    assert_exit(&h.cli(&["workflow", "validate", "workflow.yaml"], ""), 0);
    let statuses = sdk::plugins_list(h.root(), &h.settings()).unwrap();
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].installed, sdk::InstallationState::Ready);
    let out = h.cli(&["plugins", "list"], "");
    assert_exit(&out, 0);
    let status: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(status["name"], "fixture");
    assert_eq!(status["installed"], true);
    let invalid = sdk::plugins_install(h.root(), &h.settings(), &["../escape".into()]).unwrap_err();
    assert!(invalid.to_string().contains("invalid plugin name"));
    let invalid_name = h.cli(&["plugins", "install", "../escape"], "");
    assert_exit(&invalid_name, 2);
    assert!(String::from_utf8_lossy(&invalid_name.stderr).contains("invalid plugin name"));
    for base in ["--git-diff=", "--git-diff=-main"] {
        let invalid = h.cli(&["scan", base], "");
        assert_exit(&invalid, 2);
        assert!(String::from_utf8_lossy(&invalid.stderr).contains("invalid diff base"));
    }
    let directory = h.root().join("plugins/recovering");
    fs_copy(&h.root().join("plugins/fixture"), &directory);
    let manifest = std::fs::read_to_string(directory.join("oneanonymizer-plugin.toml"))
        .unwrap()
        .replace(r#"name = "fixture""#, r#"name = "recovering""#)
        .replace(
            "post_install = []",
            r#"post_install = [["python", "post_install.py"]]"#,
        );
    std::fs::write(directory.join("oneanonymizer-plugin.toml"), manifest).unwrap();
    std::fs::write(
        directory.join("post_install.py"),
        "import sys\nsys.stderr.write('é diagnostic')\nraise SystemExit(1)\n",
    )
    .unwrap();
    let error = sdk::plugins_install(h.root(), &h.settings(), &["recovering".into()]).unwrap_err();
    assert!(error.to_string().contains("é diagnostic"));
    assert!(sdk::plugins_check(h.root(), &h.settings()).is_err());
    assert_exit(&h.cli(&["plugins", "check"], ""), 2);
    let out = h.cli(&["plugins", "install", "recovering"], "");
    assert_exit(&out, 2);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("é diagnostic"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(sdk::plugins_install(h.root(), &h.settings(), &["missing".into()]).is_err());
    assert_exit(&h.cli(&["plugins", "install", "missing"], ""), 2);
    std::fs::write(directory.join("post_install.py"), "print('é installed')\n").unwrap();
    assert_exit(&h.cli(&["plugins", "install", "recovering"], ""), 0);
    assert_exit(&h.cli(&["plugins", "check"], ""), 0);
    h.write("workflow.yaml", "schema_version: 2\nsteps: {}\n");
    assert!(sdk::workflow_validate(h.root(), &h.settings(), Path::new("workflow.yaml")).is_err());
    assert_exit(&h.cli(&["workflow", "validate", "workflow.yaml"], ""), 2);
    h.workflow(json!({"a":{"uses":"fixture"}}));
    for ignore in [
        "schema_version: 2\nignores: []\n",
        "schema_version: 1\nignores: [{value: synthetic}]\n",
    ] {
        h.write(".oneanonymizer-ignore.yaml", ignore);
        assert!(h.sdk("CANARY").is_err());
        assert_exit(
            &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
            2,
        );
    }
    h.write(
        ".oneanonymizer-ignore.yaml",
        "schema_version: 1\nignores: []\n",
    );
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
    h.write("doc.json", "{invalid");
    assert!(
        sdk::read_inputs(
            h.root(),
            &sdk::InputOptions {
                json: Some("doc.json".into()),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert_exit(&h.cli(&["scan", "--json", "doc.json"], ""), 2);
    h.write("oneanonymizer.yaml", "plugins: {timeout_secs: 0}\n");
    assert!(sdk::config_show(h.root(), &BTreeMap::new()).is_err());
    assert_exit(&raw_cli(h.root(), &["config", "show"], "", &[]), 2);
    h.write("oneanonymizer.yaml", "unknown: {key: value}\n");
    assert!(sdk::config_show(h.root(), &BTreeMap::new()).is_err());
    assert_exit(&raw_cli(h.root(), &["config", "show"], "", &[]), 2);
}

#[test]
fn home_directory_plugin_paths_resolve_through_sdk_and_cli() {
    let h = Harness::new();
    let plugin_home = h.root().join("plugins");
    let flags = BTreeMap::from([("plugins.paths", json!(["~"]))]);
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "config_sdk_probe"])
        .env("ONEANONYMIZER_CONFIG_PROBE", h.root())
        .env(
            "ONEANONYMIZER_PROBE_FLAGS",
            serde_json::to_string(&flags).unwrap(),
        )
        .env("ONEANONYMIZER_PROBE_PLUGINS", "1")
        .env("HOME", &plugin_home)
        .env("USERPROFILE", &plugin_home)
        .output()
        .unwrap();
    assert_exit(&out, 0);
    let statuses: Value =
        serde_json::from_slice(&std::fs::read(h.root().join("plugins-probe.json")).unwrap())
            .unwrap();
    assert_eq!(statuses[0]["name"], "fixture");
    let out = raw_cli(
        h.root(),
        &["--plugins-paths", "~", "plugins", "list"],
        "",
        &[
            ("HOME", plugin_home.to_str().unwrap()),
            ("USERPROFILE", plugin_home.to_str().unwrap()),
        ],
    );
    assert_exit(&out, 0);
    assert!(String::from_utf8_lossy(&out.stdout).contains("fixture"));
    assert_exit(
        &raw_cli(
            h.root(),
            &["--plugins-paths", "~/missing", "plugins", "list"],
            "",
            &[("HOME", plugin_home.to_str().unwrap())],
        ),
        2,
    );
}

// llmlint: ignore-block[binary_e2e_is_its_own_crate] The acceptance criteria require SDK and built CLI journeys in the same fixture suite; core-e2e therefore intentionally depends on both projects.
#[test]
fn delimited_path_flags_preserve_each_plugin_directory_and_private_level() {
    let h = Harness::new();
    let extra = h.root().join("extra");
    let plugin = extra.join("fixture_two");
    fs_copy(&h.root().join("plugins/fixture"), &plugin);
    let manifest = plugin.join("oneanonymizer-plugin.toml");
    let contents = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        contents.replace("\"fixture\"", "\"fixture_two\""),
    )
    .unwrap();
    h.write("first.yaml", "schema_version: 3\nterms: [FirstCanary]\n");
    h.write("second.yaml", "schema_version: 3\nterms: [SecondCanary]\n");
    h.workflow(json!({"private":{"uses":"privateterms"}}));
    let paths = std::env::join_paths([h.root().join("plugins"), extra]).unwrap();
    let levels =
        std::env::join_paths([h.root().join("first.yaml"), h.root().join("second.yaml")]).unwrap();
    let paths = paths.to_str().unwrap();
    let levels = levels.to_str().unwrap();
    let out = raw_cli(
        h.root(),
        &["--plugins-paths", paths, "plugins", "list"],
        "",
        &[],
    );
    assert_exit(&out, 0);
    let listed: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let names: Vec<_> = listed.iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["fixture", "fixture_two"]);
    let scan = || {
        raw_cli(
            h.root(),
            &[
                "--plugins-paths",
                paths,
                "--privateterms-levels",
                levels,
                "--privateterms-fallback-dir",
                h.root().join("fallback").to_str().unwrap(),
                "scan",
                "--workflow",
                "workflow.yaml",
                "--format",
                "json",
            ],
            "FirstCanary SecondCanary",
            &[],
        )
    };
    let out = scan();
    assert_exit(&out, 1);
    let findings: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(findings.iter().any(|f| f["value"] == "FirstCanary"));
    assert!(findings.iter().any(|f| f["value"] == "SecondCanary"));
    std::fs::remove_file(h.root().join("second.yaml")).unwrap();
    assert_exit(&scan(), 2);
}

#[test]
fn manifests_and_config_reject_invalid_boundary_inputs_before_execution() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture","with":{"record":h.root().join("started")}}}));
    let path = h.root().join("plugins/fixture/oneanonymizer-plugin.toml");
    let original = std::fs::read_to_string(&path).unwrap();
    h.write("plugins/fixture/--help", "");
    for invalid in [
        original.replace("requirements = []", "requirements = [\"--help\"]"),
        original.replace(
            "labels = [\"MARKER\", \"LOW\", \"DROP\"]",
            "labels = [\"\"]",
        ),
        original.replace("command = [\"python\"", "command = [\"../python\""),
        original.replace("command = [\"python\"", "command = [\"/python\""),
        original.replace("post_install = []", "post_install = [[\"../python\"]]"),
        original.replace("command = [\"python\", \"adapter.py\"]", "command = []"),
        original.replace(
            "command = [\"python\", \"adapter.py\"]",
            "command = [\"python\", \"\"]",
        ),
        original.replace("post_install = []", "post_install = [[]]"),
        original.replace("protocols = [1]", "protocols = [2]"),
        original.replace(
            "requirements = []",
            "requirements = [\"fixture-package==1.*\"]",
        ),
        original.replace(
            "requirements = []",
            "requirements = [\"fixture-package==\"]",
        ),
        original.replace(
            "requirements = []",
            "requirements = [\"fixture-package>=1\"]",
        ),
        original.replace("[install]", "spans = { UNDECLARED = \"word\" }\n[install]"),
        original.replace("[install]", "spans = { MARKER = \"letter\" }\n[install]"),
    ] {
        std::fs::write(&path, invalid).unwrap();
        assert!(
            sdk::workflow_validate(h.root(), &h.settings(), Path::new("workflow.yaml")).is_err()
        );
        assert_exit(
            &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
            2,
        );
        assert!(!h.root().join("started").exists());
    }
    std::fs::write(&path, original).unwrap();
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
    for steps in [
        json!({"INVALID":{"uses":"fixture"}}),
        json!({"a":{"uses":"fixture@1.2.3.4"}}),
        json!({"a":{"uses":"fixture@x"}}),
        json!({"a":{"uses":"fixture","policy":{"min_score":-0.1}}}),
        json!({"a":{"uses":"patterns@1"}}),
        json!({"a":{"uses":"known-values@1"}}),
        json!({"a":{"uses":"privateterms@1"}}),
        json!({"a":{"uses":"patterns","with":{"values":[{"value":"","label":"MARKER"}]}}}),
        json!({"a":{"uses":"patterns","with":{"values":[{"value":" \t\n","label":"MARKER"}]}}}),
        json!({"a":{"uses":"patterns","with":{"values":[{"value":"CANARY","label":""}]}}}),
    ] {
        h.workflow(steps);
        assert!(h.sdk("CANARY").is_err());
        assert_exit(
            &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
            2,
        );
    }
    for (reference, exit) in [("fixture@1.0", 1), ("fixture@1.1", 2)] {
        h.workflow(json!({"a":{"uses":reference}}));
        let result = h.sdk("CANARY");
        if exit == 1 {
            assert_eq!(result.unwrap().exit_code(), 1);
        } else {
            assert!(result.is_err());
        }
        assert_exit(
            &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
            exit,
        );
    }
    h.workflow(json!({"a":{"uses":"fixture@1.0.0"}}));
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
    assert_exit(
        &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
        1,
    );
    h.workflow(json!({"a":{"uses":"fixture","with":{"label":""}}}));
    assert!(h.sdk("CANARY").is_err());
    assert_exit(
        &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
        2,
    );
    for (invalid, message) in [
        ("unknown: {}\n", "configuration section"),
        ("plugins: {}\n", "configuration section"),
        ("[]\n", "configuration must be a mapping"),
        ("plugins: []\n", "configuration sections must be mappings"),
        ("plugins: {paths: nope}\n", "must be a list of paths"),
        ("plugins: {paths: [1]}\n", "must be a list of paths"),
        ("privateterms: {levels: false}\n", "must be a list of paths"),
        ("ignores: {path: 1}\n", "must be a path"),
        (
            "plugins: {timeout_secs: 1.5}\n",
            "must be a positive integer",
        ),
        ("plugins: {processes: 0}\n", "must be a positive integer"),
        (
            "plugins: {threads: some}\n",
            "must be a positive integer or auto",
        ),
    ] {
        h.write("oneanonymizer.yaml", invalid);
        let error = sdk::config_show(h.root(), &BTreeMap::new()).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
        let out = raw_cli(h.root(), &["config", "show"], "", &[]);
        assert_exit(&out, 2);
        assert!(String::from_utf8_lossy(&out.stderr).contains(message));
    }
    h.write("oneanonymizer.yaml", "{}\n");
    assert!(sdk::config_show(h.root(), &BTreeMap::new()).is_ok());
    let error = sdk::config_show(
        h.root(),
        &BTreeMap::from([("plugins.unknown".into(), json!(true))]),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("unknown setting plugins.unknown")
    );
    assert_exit(
        &raw_cli(h.root(), &["--unknown-setting", "config", "show"], "", &[]),
        2,
    );
    h.write(
        "workflow.yaml",
        "schema_version: 1\nsteps:\n  a:\n    uses: fixture\n    policy: {min_score: .nan}\n",
    );
    assert!(h.sdk("CANARY").is_err());
    assert_exit(
        &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
        2,
    );
    h.workflow(json!({"a":{"uses":"fixture"}}));
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
}

#[cfg(unix)]
#[test]
fn plugin_bin_directory_cannot_link_outside_its_environment() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture"}}));
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
    let environment = h.root().join("data/plugins/fixture/1.0.0");
    let outside = h.root().join("outside-bin");
    std::fs::rename(environment.join("bin"), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, environment.join("bin")).unwrap();
    assert!(
        h.sdk("CANARY")
            .unwrap_err()
            .to_string()
            .contains("bin directory escapes")
    );
    let out = h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY");
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("bin directory escapes"));
    std::fs::remove_file(environment.join("bin")).unwrap();
    std::fs::rename(outside, environment.join("bin")).unwrap();
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
}

#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    // `mklink` reads any `/` in an argument as a switch, and these paths are joined from
    // `/`-separated relative parts, so hand it backslashes only.
    let backslashed = |path: &Path| path.to_str().unwrap().replace('/', "\\");
    let out = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(backslashed(link))
        .arg(backslashed(target))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[cfg(windows)]
#[test]
fn plugin_scripts_directory_cannot_link_outside_its_environment_on_windows() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture"}}));
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
    let environment = h.root().join("data/plugins/fixture/1.0.0");
    let scripts = environment.join("Scripts");
    let outside = h.root().join("outside-scripts");
    std::fs::rename(&scripts, &outside).unwrap();
    for link in ["junction", "symlink"] {
        if link == "junction" {
            junction(&scripts, &outside);
        } else {
            std::os::windows::fs::symlink_dir(&outside, &scripts).unwrap();
        }
        let error = h.sdk("CANARY").unwrap_err().to_string();
        assert!(error.contains("bin directory escapes"), "{link}: {error}");
        let out = h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY");
        assert_exit(&out, 2);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("bin directory escapes"),
            "{link}: {out:?}"
        );
        std::fs::remove_dir(&scripts).unwrap();
    }
    std::fs::rename(outside, &scripts).unwrap();
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
}

// llmlint: ignore-end[binary_e2e_is_its_own_crate]

// llmlint: ignore-block[binary_e2e_is_its_own_crate] The acceptance criteria require SDK and built CLI journeys in the same fixture suite, including settings provenance.
#[cfg(unix)]
#[test]
fn walked_directories_report_root_relative_sources_through_directory_aliases() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture"}}));
    std::fs::create_dir(h.root().join("samples")).unwrap();
    h.write("samples/note.txt", "CANARY");
    let temp = tempfile::tempdir().unwrap();
    let alias = temp.path().join("alias");
    std::os::unix::fs::symlink(h.root(), &alias).unwrap();
    let root = h.root().canonicalize().unwrap();
    let inputs = sdk::read_inputs(
        &root,
        &sdk::InputOptions {
            paths: vec![alias.join("samples")],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].source, "samples/note.txt");
    let result = sdk::scan(&root, &h.settings(), &inputs, &h.options()).unwrap();
    assert_eq!(result.findings[0].source, "samples/note.txt");
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("note.txt"), "CANARY").unwrap();
    let inputs = sdk::read_inputs(
        &root,
        &sdk::InputOptions {
            paths: vec![outside.path().to_path_buf()],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        inputs[0].source.as_str(),
        outside.path().join("note.txt").to_str().unwrap()
    );
}

#[cfg(unix)]
#[test]
fn config_provenance_identifies_files_through_directory_aliases() {
    let h = Harness::new();
    h.write("oneanonymizer.yaml", "plugins: {timeout_secs: 17}\n");
    let temp = tempfile::tempdir().unwrap();
    let alias = temp.path().join("alias");
    std::os::unix::fs::symlink(h.root(), &alias).unwrap();
    let direct =
        serde_json::to_value(sdk::config_show(h.root(), &BTreeMap::new()).unwrap()).unwrap();
    let aliased =
        serde_json::to_value(sdk::config_show(&alias, &BTreeMap::new()).unwrap()).unwrap();
    assert_eq!(direct, aliased);
    let out = raw_cli(&alias, &["config", "show"], "", &[]);
    assert_exit(&out, 0);
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        direct
    );
    std::fs::remove_file(h.root().join("oneanonymizer.yaml")).unwrap();
    let out = raw_cli(&alias, &["config", "show"], "", &[]);
    assert_exit(&out, 0);
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        result["values"]["plugins.timeout_secs"]["source"],
        "default"
    );
}

// llmlint: ignore-end[binary_e2e_is_its_own_crate]

// llmlint: ignore-block[binary_e2e_is_its_own_crate] SDK and built CLI settings errors intentionally share this fixture suite, as required by the acceptance criteria.
#[cfg(unix)]
#[test]
fn invalid_unicode_environment_setting_is_an_error() {
    use std::os::unix::ffi::OsStringExt;
    if std::env::var_os("ONEANONYMIZER_INVALID_ENV_PROBE").is_some() {
        let error = sdk::config_show(Path::new("."), &BTreeMap::new()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("reading ONEANONYMIZER_PLUGINS_TIMEOUT_SECS")
        );
        return;
    }
    let h = Harness::new();
    let invalid = std::ffi::OsString::from_vec(vec![0xff]);
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "invalid_unicode_environment_setting_is_an_error"])
        .current_dir(h.root())
        .env("ONEANONYMIZER_INVALID_ENV_PROBE", "1")
        .env("ONEANONYMIZER_PLUGINS_TIMEOUT_SECS", &invalid)
        .output()
        .unwrap();
    assert_exit(&out, 0);
    let out = Command::new(binary())
        .args(["config", "show"])
        .current_dir(h.root())
        .env("ONEANONYMIZER_PLUGINS_TIMEOUT_SECS", invalid)
        .output()
        .unwrap();
    assert_exit(&out, 2);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("reading ONEANONYMIZER_PLUGINS_TIMEOUT_SECS")
    );
}

// llmlint: ignore-end[binary_e2e_is_its_own_crate]

// llmlint: ignore-block[binary_e2e_is_its_own_crate] Review-file failures must be exercised through both the SDK and built CLI in the acceptance fixture suite.
#[test]
fn reviewed_files_reject_invalid_values_selectors_and_cross_map_collisions() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture"}}));
    for entry in [
        json!({"value":"CANARY","reason":""}),
        json!({"value":"CANARY","reason":"   "}),
        json!({"value":"   ","reason":"test"}),
        json!({"pattern":"[","reason":"test"}),
        json!({"value":"CANARY","paths":["["],"reason":"test"}),
        json!({"value":"CANARY","lables":["OTHER"],"reason":"test"}),
        json!({"value":"CANARY","pattern":".*","reason":"test"}),
    ] {
        h.write(
            ".oneanonymizer-ignore.yaml",
            &json!({"schema_version":1,"ignores":[entry]}).to_string(),
        );
        assert!(h.sdk("CANARY").is_err());
        assert_exit(
            &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
            2,
        );
    }
    h.write(
        ".oneanonymizer-ignore.yaml",
        "schema_version: 1\nignores: []\n",
    );
    for map in [
        json!({"":"Fake"}),
        json!({"   ":"Fake"}),
        json!({"Real":""}),
        json!({"Real":"   "}),
    ] {
        h.write("map.json", &map.to_string());
        let mut options = h.options();
        options.replacement_maps.push("map.json".into());
        assert!(
            sdk::scan(
                h.root(),
                &h.settings(),
                &[sdk::Input {
                    source: "<stdin>".into(),
                    text: "CANARY".into(),
                    line: None
                }],
                &options
            )
            .is_err()
        );
        assert_exit(
            &h.cli(
                &[
                    "scan",
                    "--workflow",
                    "workflow.yaml",
                    "--replacement-map",
                    "map.json",
                ],
                "CANARY",
            ),
            2,
        );
    }
    h.write("a.json", r#"{"RealA":"FakeA"}"#);
    h.write("b.json", r#"{"FakeA":"FakeB"}"#);
    assert!(
        sdk::ignores_sync(h.root(), &h.settings(), &["a.json".into(), "b.json".into()]).is_err()
    );
    assert_exit(
        &h.cli(
            &[
                "ignores",
                "sync",
                "--replacement-map",
                "a.json",
                "--replacement-map",
                "b.json",
            ],
            "",
        ),
        2,
    );
    let options = sdk::ScanOptions {
        replacement_maps: vec!["a.json".into(), "b.json".into()],
        ..h.options()
    };
    let inputs = [sdk::Input {
        source: "<stdin>".into(),
        text: "CANARY".into(),
        line: None,
    }];
    assert!(sdk::scan(h.root(), &h.settings(), &inputs, &options).is_err());
    assert_exit(
        &h.cli(
            &[
                "scan",
                "--workflow",
                "workflow.yaml",
                "--replacement-map",
                "a.json",
                "--replacement-map",
                "b.json",
            ],
            "CANARY",
        ),
        2,
    );
    h.write("b.json", r#"{"RealB":"FakeB"}"#);
    assert!(
        sdk::ignores_sync(h.root(), &h.settings(), &["a.json".into(), "b.json".into()]).is_ok()
    );
    assert_exit(
        &h.cli(
            &[
                "ignores",
                "sync",
                "--replacement-map",
                "a.json",
                "--replacement-map",
                "b.json",
            ],
            "",
        ),
        0,
    );
}
// llmlint: ignore-end[binary_e2e_is_its_own_crate]

// llmlint: ignore-block[binary_e2e_is_its_own_crate] Protocol boundary failures must be driven through SDK and built CLI with the real fixture plugin, as required by the acceptance criteria.
#[test]
fn plugin_protocol_rejects_bad_identity_responses_and_shutdowns() {
    let mut h = Harness::new();
    let directory = h.root().join("plugins/fixture_handshake");
    fs_copy(&h.root().join("plugins/fixture"), &directory);
    let manifest = directory.join("oneanonymizer-plugin.toml");
    std::fs::write(
        &manifest,
        std::fs::read_to_string(&manifest)
            .unwrap()
            .replace("\"fixture\"", "\"fixture_handshake\""),
    )
    .unwrap();
    for mode in ["name", "version", "labels", "structure", "duplicate"] {
        std::fs::write(directory.join("handshake-mode"), mode).unwrap();
        let env = h.root().join("data/plugins/fixture_handshake/1.0.0");
        if env.exists() {
            std::fs::remove_dir_all(env).unwrap();
        }
        sdk::plugins_install(h.root(), &h.settings(), &["fixture_handshake".into()]).unwrap();
        h.workflow(json!({"a":{"uses":"fixture_handshake"}}));
        let error = h.sdk("CANARY").unwrap_err().to_string();
        assert!(
            error.contains(if mode == "duplicate" {
                "malformed JSON plugin response"
            } else if mode == "structure" {
                "malformed plugin handshake"
            } else {
                "handshake does not match manifest"
            }),
            "{mode}: {error}"
        );
        assert_exit(
            &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
            2,
        );
    }
    for mode in [
        "wrong-id",
        "duplicate-response",
        "invalid-structure",
        "empty-span",
        "reversed-span",
        "outside-span",
        "negative-score",
        "high-score",
        "undeclared-label",
        "shutdown-crash",
        "shutdown-timeout",
    ] {
        h.workflow(json!({"a":{"uses":"fixture","with":{"mode":mode}}}));
        let wait = if mode == "shutdown-timeout" {
            HUNG_PLUGIN_WAIT_SECS
        } else {
            PLUGIN_WAIT_SECS
        };
        h.flags.insert("plugins.timeout_secs".into(), json!(wait));
        let expected = match mode {
            "wrong-id" => "response id mismatch",
            "duplicate-response" => "malformed JSON plugin response",
            "invalid-structure" => "malformed detect response",
            "shutdown-crash" => "crashed on shutdown",
            "shutdown-timeout" => "timed out during shutdown",
            _ => "invalid plugin finding span, label or score",
        };
        let error = h.sdk("CANARY").unwrap_err().to_string();
        assert!(error.contains(expected), "{mode}: {error}");
        assert_exit(
            &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
            2,
        );
    }
    h.workflow(json!({"a":{"uses":"fixture"}}));
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
    assert_exit(
        &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
        1,
    );
}

#[test]
fn a_plugin_that_stops_answering_is_reported_with_its_last_stderr_lines() {
    let mut h = Harness::new();
    let environment = h.root().join("data/plugins/fixture/1.0.0/adapter");
    let mut scan = |step: Value, text: &str| {
        let hangs = step["with"]["mode"] == "timeout";
        let wait = if hangs {
            HUNG_PLUGIN_WAIT_SECS
        } else {
            PLUGIN_WAIT_SECS
        };
        h.flags.insert("plugins.timeout_secs".into(), json!(wait));
        h.workflow(json!({"a": step}));
        let output = h.cli(&["scan", "--workflow", "workflow.yaml"], text);
        assert_exit(&output, 2);
        String::from_utf8(output.stderr).unwrap().replace('\r', "")
    };
    let written: String = (1..=30).map(|n| format!("diagnostic {n}\n")).collect();
    let last: String = (11..=30).map(|n| format!("\n  diagnostic {n}")).collect();
    for (mode, failure) in [
        ("crash", "crashed or closed stdout"),
        // On Windows another handle holds the pipe open, so there this is the hang below.
        #[cfg(unix)]
        ("close-stdout", "crashed or closed stdout"),
        ("timeout", "timed out"),
        ("shutdown-crash", "crashed on shutdown"),
    ] {
        let error = scan(
            json!({"uses":"fixture","with":{"mode":mode,"stderr":written}}),
            "CANARY",
        );
        assert_eq!(
            error,
            format!("plugin fixture {failure}; its last stderr lines:{last}\n"),
            "{mode}"
        );
    }

    // Far more than a pipe holds neither blocks the plugin nor floods the error.
    let flood = format!("{}\nthe cause\n", "x".repeat(1_000_000));
    let error = scan(
        json!({"uses":"fixture","with":{"mode":"crash","stderr":flood}}),
        "CANARY",
    );
    assert!(error.ends_with("x\n  the cause\n"), "{error}");
    assert!(error.len() < 5_000, "{}", error.len());

    let silent = scan(json!({"uses":"fixture","with":{"mode":"crash"}}), "CANARY");
    assert_eq!(silent, "plugin fixture crashed or closed stdout\n");

    // A request larger than a pipe holds fails as it is written to a plugin already gone.
    std::fs::write(environment.join("handshake-mode"), "exit").unwrap();
    let error = scan(json!({"uses":"fixture"}), &"CANARY ".repeat(100_000));
    assert_eq!(
        error,
        "plugin fixture crashed or closed stdout; its last stderr lines:\n  fixture: gave up after its handshake\n"
    );
}

#[cfg(unix)]
#[test]
fn plugin_install_rejects_bundle_symlinks_and_recovers() {
    let h = Harness::new();
    let directory = h.root().join("plugins/fixture_bundle");
    fs_copy(&h.root().join("plugins/fixture"), &directory);
    let manifest = directory.join("oneanonymizer-plugin.toml");
    std::fs::write(
        &manifest,
        std::fs::read_to_string(&manifest)
            .unwrap()
            .replace("\"fixture\"", "\"fixture_bundle\""),
    )
    .unwrap();
    h.write("external", "synthetic");
    std::os::unix::fs::symlink(h.root().join("external"), directory.join("linked")).unwrap();
    assert!(
        sdk::plugins_install(h.root(), &h.settings(), &["fixture_bundle".into()])
            .unwrap_err()
            .to_string()
            .contains("symlinks are not allowed")
    );
    assert_exit(&h.cli(&["plugins", "install", "fixture_bundle"], ""), 2);
    std::fs::remove_file(directory.join("linked")).unwrap();
    assert_exit(&h.cli(&["plugins", "install", "fixture_bundle"], ""), 0);
    h.workflow(json!({"a":{"uses":"fixture_bundle"}}));
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
    assert_exit(
        &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
        1,
    );
}
#[cfg(windows)]
#[test]
fn plugin_install_rejects_bundle_links_on_windows_and_recovers() {
    let h = Harness::new();
    let directory = h.root().join("plugins/fixture_bundle");
    fs_copy(&h.root().join("plugins/fixture"), &directory);
    let manifest = directory.join("oneanonymizer-plugin.toml");
    std::fs::write(
        &manifest,
        std::fs::read_to_string(&manifest)
            .unwrap()
            .replace("\"fixture\"", "\"fixture_bundle\""),
    )
    .unwrap();
    h.write("external", "synthetic");
    std::fs::create_dir(h.root().join("external-directory")).unwrap();
    let linked = directory.join("linked");
    for link in ["file symlink", "directory symlink", "junction"] {
        match link {
            "file symlink" => {
                std::os::windows::fs::symlink_file(h.root().join("external"), &linked).unwrap()
            }
            "directory symlink" => {
                std::os::windows::fs::symlink_dir(h.root().join("external-directory"), &linked)
                    .unwrap()
            }
            _ => junction(&linked, &h.root().join("external-directory")),
        }
        let error = sdk::plugins_install(h.root(), &h.settings(), &["fixture_bundle".into()])
            .unwrap_err()
            .to_string();
        assert!(error.contains("links are not allowed"), "{link}: {error}");
        let out = h.cli(&["plugins", "install", "fixture_bundle"], "");
        assert_exit(&out, 2);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("links are not allowed"),
            "{link}: {out:?}"
        );
        if link == "file symlink" {
            std::fs::remove_file(&linked).unwrap();
        } else {
            std::fs::remove_dir(&linked).unwrap();
        }
    }
    assert_exit(&h.cli(&["plugins", "install", "fixture_bundle"], ""), 0);
    h.workflow(json!({"a":{"uses":"fixture_bundle"}}));
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
    assert_exit(
        &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
        1,
    );
}

// llmlint: ignore-end[binary_e2e_is_its_own_crate]

// llmlint: ignore-block[binary_e2e_is_its_own_crate] Normalization, known values and diff sources are public SDK/CLI journeys required in the shared core fixture suite.
#[test]
fn normalized_values_and_dates_preserve_original_coordinates() {
    let h = Harness::new();
    let mut cases = vec![
        ("CAFÉ", "Cafe\u{301}"),
        ("ffi", "ﬃ"),
        ("foo", "ＦＯＯ"),
        ("CANARY NAME", "CANARY \t  NAME"),
        ("가", "\u{1100}\u{1161}"),
        ("q\u{301}\u{323}", "q\u{323}\u{301}"),
        ("q\u{323}\u{301}", "q\u{301}\u{323}"),
    ];
    for source in [
        "1980-02-11",
        "02/11/1980",
        "02-11-1980",
        "February 11, 1980",
        "Feb 11, 1980",
        "11 February 1980",
        "February 11 1980",
    ] {
        cases.push((source, "Feb. 11th, 1980"));
        cases.push((source, "11 February 1980"));
    }
    for (value, rendered) in cases {
        h.workflow(
            json!({"a":{"uses":"patterns","with":{"values":[{"value":value,"label":"VALUE"}]}}}),
        );
        let text = format!("x {rendered} y");
        let findings = h.sdk(&text).unwrap().findings;
        assert!(
            findings.iter().any(|f| f.start == 2
                && f.end == 2 + rendered.chars().count()
                && f.value == rendered),
            "{value:?}: {findings:?}"
        );
        let out = h.cli(
            &["scan", "--workflow", "workflow.yaml", "--format", "json"],
            &text,
        );
        assert_exit(&out, 1);
        let findings: Vec<Value> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(findings.iter().any(|f| f["start"] == 2
            && f["end"] == 2 + rendered.chars().count()
            && f["value"] == rendered));
    }
    h.workflow(json!({"a":{"uses":"fixture"}}));
    h.write(
        "multiline.json",
        &json!({"12 Canary Road\nTestville, XY 00000":"Synthetic Street"}).to_string(),
    );
    let mut options = h.options();
    options.replacement_maps.push("multiline.json".into());
    let inputs = [sdk::Input {
        source: "<stdin>".into(),
        text: "12 Canary Road".into(),
        line: None,
    }];
    let result = sdk::scan(h.root(), &h.settings(), &inputs, &options).unwrap();
    assert_eq!(result.exit_code(), 1);
    assert!(
        result
            .findings
            .iter()
            .any(|f| f.plugin == "known-values" && f.value == "12 Canary Road")
    );
    let out = h.cli(
        &[
            "scan",
            "--workflow",
            "workflow.yaml",
            "--replacement-map",
            "multiline.json",
        ],
        "12 Canary Road",
    );
    assert_exit(&out, 1);
    assert!(String::from_utf8_lossy(&out.stdout).contains("known-values"));
}

#[test]
fn git_diff_preserves_unicode_paths_and_header_like_added_text() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture"}}));
    let path = "canary é.txt";
    h.write(path, "safe\n");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(h.root())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "--quiet"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    git(&["add", "--", path]);
    git(&["commit", "--quiet", "-m", "fixture"]);
    h.write(path, "safe\n++ b/CANARY\nCANARY\n");
    let inputs = sdk::read_inputs(
        h.root(),
        &sdk::InputOptions {
            git_diff: Some("HEAD".parse().unwrap()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(inputs.len(), 2);
    assert!(inputs.iter().all(|input| input.source == path));
    assert_eq!(inputs[0].text, "++ b/CANARY");
    assert_eq!(inputs[0].line, Some(2));
    assert_eq!(inputs[1].line, Some(3));
    let result = sdk::scan(h.root(), &h.settings(), &inputs, &h.options()).unwrap();
    assert_eq!(result.findings.len(), 2);
    assert!(result.findings.iter().all(|f| f.source == path));
    let out = h.cli(
        &[
            "scan",
            "--workflow",
            "workflow.yaml",
            "--git-diff",
            "HEAD",
            "--format",
            "json",
        ],
        "",
    );
    assert_exit(&out, 1);
    let findings: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|row: &Value| row.get("source").is_some())
        .collect();
    assert_eq!(findings.len(), 2);
    assert!(findings.iter().all(|f| f["source"] == path));
    #[cfg(unix)]
    {
        let special = "canary\t\"é.txt";
        h.write(special, "CANARY\n");
        git(&["add", "--", special]);
        let inputs = sdk::read_inputs(
            h.root(),
            &sdk::InputOptions {
                git_diff: Some("HEAD".parse().unwrap()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(inputs.iter().any(|input| input.source == special
            && input.line == Some(1)
            && input.text == "CANARY"));
        let out = h.cli(
            &[
                "scan",
                "--workflow",
                "workflow.yaml",
                "--git-diff",
                "HEAD",
                "--format",
                "json",
            ],
            "",
        );
        assert_exit(&out, 1);
        assert!(
            String::from_utf8(out.stdout)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .any(|finding| finding["source"] == special)
        );
    }
    let out = h.cli(&["scan", "--workflow", "workflow.yaml"], "\nsafe\né CANARY");
    assert_exit(&out, 1);
    assert!(String::from_utf8_lossy(&out.stdout).contains("<stdin>:3:3 MARKER fixture"));
}
// llmlint: ignore-end[binary_e2e_is_its_own_crate]

// llmlint: ignore-block[binary_e2e_is_its_own_crate] Installation and Python-environment isolation are shared SDK/CLI fixture journeys required by the acceptance criteria.
#[test]
fn discovery_and_environment_corruption_report_errors_and_recover() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture"}}));
    let duplicate = h.root().join("plugins/duplicate");
    fs_copy(&h.root().join("plugins/fixture"), &duplicate);
    assert!(
        h.sdk("CANARY")
            .unwrap_err()
            .to_string()
            .contains("duplicate plugin")
    );
    let out = h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY");
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("duplicate plugin"));
    std::fs::remove_dir_all(duplicate).unwrap();
    let python = h
        .root()
        .join("data/plugins/fixture/1.0.0")
        .join(if cfg!(windows) { "Scripts" } else { "bin" })
        .join(if cfg!(windows) {
            "python.exe"
        } else {
            "python"
        });
    let backup = python.with_file_name("saved-python");
    std::fs::rename(&python, &backup).unwrap();
    assert!(
        h.sdk("CANARY")
            .unwrap_err()
            .to_string()
            .contains("missing from environment")
    );
    let out = h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY");
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("missing from environment"));
    std::fs::rename(backup, python).unwrap();
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
    assert_exit(
        &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
        1,
    );
}

#[test]
fn runtime_plugins_ignore_host_python_configuration() {
    let h = Harness::new();
    std::fs::create_dir(h.root().join("hostile")).unwrap();
    h.write(
        "hostile/tomllib.py",
        "raise RuntimeError('host Python import leaked')\n",
    );
    let hostile = h.root().join("hostile");
    let hostile = hostile.to_str().unwrap();
    let environment = [
        ("PYTHONPATH", hostile),
        ("PYTHONHOME", hostile),
        ("PYTHONUSERBASE", hostile),
    ];
    let record = h.root().join("sdk-environment.json");
    h.workflow(json!({"a":{"uses":"fixture","with":{"record":record}}}));
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "config_sdk_probe"])
        .env("ONEANONYMIZER_CONFIG_PROBE", h.root())
        .env(
            "ONEANONYMIZER_PROBE_FLAGS",
            serde_json::to_string(&h.flags).unwrap(),
        )
        .env("ONEANONYMIZER_PROBE_SCAN", "1")
        .envs(environment.iter().copied())
        .output()
        .unwrap();
    assert_exit(&out, 0);
    let sdk_record: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    let record = h.root().join("cli-environment.json");
    h.workflow(json!({"a":{"uses":"fixture","with":{"record":record}}}));
    assert_exit(
        &h.cli_with_env(
            &["scan", "--workflow", "workflow.yaml"],
            "CANARY",
            &environment,
        ),
        1,
    );
    let cli_record: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    for record in [sdk_record, cli_record] {
        assert!(record["python_environment"]["PYTHONHOME"].is_null());
        assert!(record["python_environment"]["PYTHONPATH"].is_null());
        assert_eq!(record["python_environment"]["PYTHONNOUSERSITE"], "1");
        assert_eq!(record["user_site_enabled"], false);
        assert_eq!(record["text"], "CANARY");
    }
}

#[test]
fn pinned_package_installs_from_configured_local_index_offline() {
    let h = Harness::new();
    let directory = h.root().join("plugins/fixture_index");
    fs_copy(&h.root().join("plugins/fixture"), &directory);
    let index = h.root().join("index/fixture-package");
    std::fs::create_dir_all(&index).unwrap();
    let wheel = write_fixture_wheel(&index, "1.0.0");
    std::fs::write(
        index.join("index.html"),
        format!("<a href=\"{wheel}\">{wheel}</a>"),
    )
    .unwrap();
    let out = Command::new("python3")
        .args([
            "-c",
            "from pathlib import Path; import sys; print(Path(sys.argv[1]).absolute().as_uri())",
        ])
        .arg(h.root().join("index"))
        .output()
        .unwrap();
    assert_exit(&out, 0);
    let url = String::from_utf8(out.stdout).unwrap();
    let manifest = std::fs::read_to_string(directory.join("oneanonymizer-plugin.toml"))
        .unwrap()
        .replace("\"fixture\"", "\"fixture_index\"")
        .replace(
            "requirements = []",
            "requirements = [\"fixture-package==1.0.0\"]",
        )
        .replace(
            "index_urls = []",
            &format!(
                "index_urls = [{}]",
                serde_json::to_string(url.trim()).unwrap()
            ),
        );
    std::fs::write(directory.join("oneanonymizer-plugin.toml"), &manifest).unwrap();
    let mut flags = h.flags.clone();
    flags.insert("plugins.data_dir".into(), json!(h.root().join("sdk-data")));
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "config_sdk_probe"])
        .env("ONEANONYMIZER_CONFIG_PROBE", h.root())
        .env(
            "ONEANONYMIZER_PROBE_FLAGS",
            serde_json::to_string(&flags).unwrap(),
        )
        .env("ONEANONYMIZER_PROBE_INSTALL", "fixture_index")
        .env("UV_OFFLINE", "true")
        .output()
        .unwrap();
    assert_exit(&out, 0);
    assert_exit(
        &h.cli_with_env(
            &["plugins", "install", "fixture_index"],
            "",
            &[("UV_OFFLINE", "true")],
        ),
        0,
    );
    for interface in ["sdk", "cli"] {
        let record = h.root().join(format!("{interface}-index.json"));
        h.workflow(json!({"a":{"uses":"fixture_index","with":{"record":record}}}));
        if interface == "sdk" {
            let result = sdk::scan(
                h.root(),
                &sdk::config_show(h.root(), &flags).unwrap(),
                &[sdk::Input {
                    source: "<stdin>".into(),
                    text: "CANARY".into(),
                    line: None,
                }],
                &h.options(),
            )
            .unwrap();
            assert_eq!(result.exit_code(), 1);
        } else {
            assert_exit(
                &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
                1,
            );
        }
        let record: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
        assert_eq!(record["package_version"], "1.0.0");
    }
    let missing = h.root().join("plugins/fixture_missing_version");
    fs_copy(&directory, &missing);
    std::fs::write(
        missing.join("oneanonymizer-plugin.toml"),
        manifest
            .replace("fixture_index", "fixture_missing_version")
            .replace("==1.0.0", "==9.0.0"),
    )
    .unwrap();
    let out = h.cli_with_env(
        &["plugins", "install", "fixture_missing_version"],
        "",
        &[("UV_OFFLINE", "true")],
    );
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("9.0.0"));
    std::fs::write(
        missing.join("oneanonymizer-plugin.toml"),
        manifest.replace("fixture_index", "fixture_missing_version"),
    )
    .unwrap();
    assert_exit(
        &h.cli_with_env(
            &["plugins", "install", "fixture_missing_version"],
            "",
            &[("UV_OFFLINE", "true")],
        ),
        0,
    );
}

#[test]
fn root_json_string_and_environment_creation_failure_recover() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture"}}));
    let inputs = sdk::read_inputs(
        h.root(),
        &sdk::InputOptions {
            json: Some("-".into()),
            stdin: Some("\"CANARY\"".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let result = sdk::scan(h.root(), &h.settings(), &inputs, &h.options()).unwrap();
    assert_eq!(result.exit_code(), 1);
    assert_eq!(result.findings[0].source, "");
    let out = h.cli(
        &[
            "scan",
            "--workflow",
            "workflow.yaml",
            "--json",
            "-",
            "--format",
            "json",
        ],
        "\"CANARY\"",
    );
    assert_exit(&out, 1);
    let first: Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().next().unwrap()).unwrap();
    assert_eq!(first["source"], "");
    let directory = h.root().join("plugins/broken_python");
    fs_copy(&h.root().join("plugins/fixture"), &directory);
    let path = directory.join("oneanonymizer-plugin.toml");
    let valid = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\"fixture\"", "\"broken_python\"");
    std::fs::write(
        &path,
        valid.replace("python = \"3.12\"", "python = \"0.0.0\""),
    )
    .unwrap();
    let error =
        sdk::plugins_install(h.root(), &h.settings(), &["broken_python".into()]).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("uv environment for broken_python"),
        "{error}"
    );
    let out = h.cli_with_env(
        &["plugins", "install", "broken_python"],
        "",
        &[("UV_OFFLINE", "true")],
    );
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("uv environment for broken_python"));
    std::fs::write(&path, valid).unwrap();
    assert_exit(&h.cli(&["plugins", "install", "broken_python"], ""), 0);
    h.workflow(json!({"a":{"uses":"broken_python"}}));
    assert_eq!(h.sdk("CANARY").unwrap().exit_code(), 1);
    assert_exit(
        &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
        1,
    );
}

#[test]
fn ignore_schema_and_deserializer_agree_on_shared_fixtures() {
    let schema = sdk::schema();
    let validator = jsonschema::validator_for(&schema["ignore_file"]).unwrap();
    for (ignore, accepted) in [
        (json!({"value":"CANARY","reason":"synthetic"}), true),
        (
            json!({"pattern":"CANARY","reason":"synthetic","labels":["MARKER"],"plugins":["fixture"],"paths":["fixtures/**"]}),
            true,
        ),
        (
            json!({"value":"CANARY","pattern":"CANARY","reason":"synthetic"}),
            false,
        ),
        (
            json!({"value":"CANARY","reason":"synthetic","unknown":true}),
            false,
        ),
        (json!({"reason":"synthetic"}), false),
        (json!({"value":"CANARY"}), false),
        (json!({"value":1,"reason":"synthetic"}), false),
        (
            json!({"pattern":"CANARY","reason":"synthetic","labels":"MARKER"}),
            false,
        ),
    ] {
        let document = json!({"schema_version":1,"ignores":[ignore]});
        assert_eq!(
            validator.is_valid(&document),
            accepted,
            "schema: {document}"
        );
        assert_eq!(
            serde_json::from_value::<sdk::IgnoreFile>(document.clone()).is_ok(),
            accepted,
            "deserializer: {document}"
        );
    }
}

#[test]
fn ignored_dependency_findings_are_masked_and_default_workflow_checks_known_values() {
    let h = Harness::new();
    for (source, flag) in [
        ("known.txt", "--known-values"),
        ("map.json", "--replacement-map"),
    ] {
        h.write("known.txt", "Jane Canary\n");
        h.write("map.json", "{\"Jane Canary\":\"Ava Synthetic\"}");
        let options = sdk::ScanOptions {
            known_values: if flag == "--known-values" {
                vec![source.into()]
            } else {
                vec![]
            },
            replacement_maps: if flag == "--replacement-map" {
                vec![source.into()]
            } else {
                vec![]
            },
            ..Default::default()
        };
        let result = sdk::scan(
            h.root(),
            &h.settings(),
            &[sdk::Input {
                source: "<stdin>".into(),
                text: "Canary, Jane".into(),
                line: None,
            }],
            &options,
        )
        .unwrap();
        assert_eq!(result.exit_code(), 1);
        assert_eq!(result.findings[0].plugin, "known-values");
        let out = h.cli(&["scan", flag, source, "--format", "json"], "Canary, Jane");
        assert_exit(&out, 1);
        let finding: Value =
            serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().next().unwrap())
                .unwrap();
        assert_eq!(finding["plugin"], "known-values");
        assert_exit(&h.cli(&["scan", flag, source], "Ava Synthetic"), 0);
    }
    h.write(
        ".oneanonymizer-ignore.yaml",
        "schema_version: 1\nignores: [{value: CANARY, labels: [LOW], reason: synthetic}]\n",
    );
    for interface in ["sdk", "cli"] {
        let record = h
            .root()
            .join(format!("{interface}-ignored-dependency.json"));
        h.workflow(json!({
            "upstream":{"uses":"fixture","with":{"label":"LOW"}},
            "downstream":{"uses":"fixture","needs":["upstream"],"with":{"record":record}}
        }));
        if interface == "sdk" {
            let result = h.sdk("CANARY").unwrap();
            assert_eq!(result.exit_code(), 0, "{:?}", result.findings);
        } else {
            let out = h.cli(
                &["scan", "--workflow", "workflow.yaml", "--format", "json"],
                "CANARY",
            );
            assert_exit(&out, 0);
        }
        let recorded: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
        assert_eq!(recorded["text"], "******");
    }
}

#[test]
fn regex_empty_and_mask_overlap_report_their_actual_input_values() {
    let h = Harness::new();
    h.workflow(json!({"mask":{"uses":"patterns","with":{"values":[{"value":"CANARY","label":"UP"}]}},"after":{"uses":"patterns","needs":["mask"],"with":{"regexes":[{"regex":"^","label":"EMPTY"},{"regex":"\\*{6} tail","label":"OVERLAP"}]}}}));
    let result = h.sdk("CANARY tail").unwrap();
    assert_eq!(result.exit_code(), 1);
    let empty = result.findings.iter().find(|f| f.label == "EMPTY").unwrap();
    assert_eq!((empty.start, empty.end, empty.value.as_str()), (0, 0, ""));
    let overlap = result
        .findings
        .iter()
        .find(|f| f.label == "OVERLAP")
        .unwrap();
    assert_eq!(
        (overlap.start, overlap.end, overlap.value.as_str()),
        (0, 11, "****** tail")
    );
    let out = h.cli(
        &["scan", "--workflow", "workflow.yaml", "--format", "json"],
        "CANARY tail",
    );
    assert_exit(&out, 1);
    let rows: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(rows.iter().any(|row| row["label"] == "EMPTY"
        && row["start"] == 0
        && row["end"] == 0
        && row["value"] == ""));
    assert!(
        rows.iter()
            .any(|row| row["label"] == "OVERLAP" && row["value"] == "****** tail")
    );
}

#[test]
fn git_diff_literal_paths_and_revision_failure_recover() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture"}}));
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(h.root())
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "--quiet"]);
    git(&["config", "user.name", "Fixture"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    for path in ["canary[1].txt", "canary1.txt"] {
        h.write(path, "safe\n");
    }
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "fixture"]);
    h.write("canary[1].txt", "CANARY\n");
    h.write("canary1.txt", "CANARY CANARY\n");
    let options = |base: &str| sdk::InputOptions {
        git_diff: Some(base.parse().unwrap()),
        ..Default::default()
    };
    let error = sdk::read_inputs(h.root(), &options("missing-canary-revision")).unwrap_err();
    assert!(error.to_string().contains("git diff failed"));
    let out = h.cli(
        &[
            "scan",
            "--workflow",
            "workflow.yaml",
            "--git-diff",
            "missing-canary-revision",
        ],
        "",
    );
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("git diff failed"));
    let inputs = sdk::read_inputs(h.root(), &options("HEAD")).unwrap();
    assert_eq!(inputs.len(), 2);
    assert!(
        inputs
            .iter()
            .any(|input| input.source == "canary[1].txt" && input.text == "CANARY")
    );
    assert!(
        inputs
            .iter()
            .any(|input| input.source == "canary1.txt" && input.text == "CANARY CANARY")
    );
    let result = sdk::scan(h.root(), &h.settings(), &inputs, &h.options()).unwrap();
    assert_eq!(result.findings.len(), 3);
    let out = h.cli(
        &[
            "scan",
            "--workflow",
            "workflow.yaml",
            "--git-diff",
            "HEAD",
            "--format",
            "json",
        ],
        "",
    );
    assert_exit(&out, 1);
    let rows: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        rows.iter()
            .filter(|row| row["source"] == "canary[1].txt")
            .count(),
        1
    );
    assert_eq!(
        rows.iter()
            .filter(|row| row["source"] == "canary1.txt")
            .count(),
        2
    );
}

#[test]
fn plugin_check_rejects_manifest_protocol_mismatch_and_scoped_sync_adds_global_ignore() {
    let h = Harness::new();
    let manifest = h.root().join("plugins/fixture/oneanonymizer-plugin.toml");
    let original = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        original.replace("protocols = [1]", "protocols = [2]"),
    )
    .unwrap();
    let error = sdk::plugins_check(h.root(), &h.settings()).unwrap_err();
    assert!(error.to_string().contains("no common protocol"), "{error}");
    let out = h.cli(&["plugins", "check"], "");
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("no common protocol"));
    std::fs::write(&manifest, original).unwrap();
    assert!(sdk::plugins_check(h.root(), &h.settings()).is_ok());
    assert_exit(&h.cli(&["plugins", "check"], ""), 0);
    h.write("map.json", "{\"Jane Canary\":\"Ava Synthetic\"}");
    for selector in [
        json!({"labels":["OTHER"]}),
        json!({"plugins":["other"]}),
        json!({"paths":["other/**"]}),
    ] {
        for interface in ["sdk", "cli"] {
            let mut scoped = json!({"value":"Ava Synthetic","reason":"reviewed scope"});
            scoped
                .as_object_mut()
                .unwrap()
                .extend(selector.as_object().unwrap().clone());
            h.write(
                ".oneanonymizer-ignore.yaml",
                &json!({"schema_version":1,"ignores":[scoped]}).to_string(),
            );
            h.workflow(json!({"a":{"uses":"fixture","with":{"markers":["Ava Synthetic"]}}}));
            assert_eq!(h.sdk("Ava Synthetic").unwrap().exit_code(), 1);
            for _ in 0..2 {
                if interface == "sdk" {
                    sdk::ignores_sync(h.root(), &h.settings(), &["map.json".into()]).unwrap();
                } else {
                    assert_exit(
                        &h.cli(&["ignores", "sync", "--replacement-map", "map.json"], ""),
                        0,
                    );
                }
            }
            let written =
                std::fs::read_to_string(h.root().join(".oneanonymizer-ignore.yaml")).unwrap();
            let file: sdk::IgnoreFile = serde_saphyr::from_str(&written).unwrap();
            assert_eq!(file.ignores.len(), 2);
            assert!(!written.contains("Jane Canary"));
            assert_eq!(h.sdk("Ava Synthetic").unwrap().exit_code(), 0);
            assert_exit(
                &h.cli(&["scan", "--workflow", "workflow.yaml"], "Ava Synthetic"),
                0,
            );
        }
    }
}

#[test]
fn maximum_timeout_scans_and_plugin_failures_do_not_overflow() {
    let h = Harness::new();
    h.write("oneanonymizer.yaml", &json!({"plugins":{"paths":[h.root().join("plugins")],"data_dir":h.root().join("data"),"timeout_secs":u64::MAX}}).to_string());
    let settings = sdk::config_show(h.root(), &BTreeMap::new()).unwrap();
    assert!(sdk::plugins_check(h.root(), &settings).is_ok());
    assert_exit(&raw_cli(h.root(), &["plugins", "check"], "", &[]), 0);
    for mode in [json!({}), json!({"mode":"crash"})] {
        h.workflow(json!({"a":{"uses":"fixture","with":mode}}));
        let result = sdk::scan(
            h.root(),
            &settings,
            &[sdk::Input {
                source: "<stdin>".into(),
                text: "CANARY".into(),
                line: None,
            }],
            &h.options(),
        );
        let output = raw_cli(
            h.root(),
            &["scan", "--workflow", "workflow.yaml"],
            "CANARY",
            &[],
        );
        if mode.get("mode").is_none() {
            assert_eq!(result.unwrap().exit_code(), 1);
            assert_exit(&output, 1);
        } else {
            assert!(result.is_err());
            assert_exit(&output, 2);
        }
    }
}

#[test]
fn hidden_inputs_git_metadata_and_subdirectory_paths_use_their_real_sources() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture"}}));
    assert!(
        Command::new("git")
            .current_dir(h.root())
            .args(["init", "--quiet"])
            .status()
            .unwrap()
            .success()
    );
    std::fs::create_dir_all(h.root().join("samples/.git")).unwrap();
    h.write("samples/.hidden", "CANARY");
    h.write("samples/.git/synthetic", "CANARY");
    let inputs = sdk::read_inputs(
        h.root(),
        &sdk::InputOptions {
            paths: vec!["samples".into()],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].source, "samples/.hidden");
    assert_eq!(
        sdk::scan(h.root(), &h.settings(), &inputs, &h.options())
            .unwrap()
            .exit_code(),
        1
    );
    let out = h.cli(
        &[
            "scan",
            "--workflow",
            "workflow.yaml",
            "--format",
            "json",
            "samples",
        ],
        "",
    );
    assert_exit(&out, 1);
    let rows: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    // Compared as a path: the CLI prints the platform's own separator.
    assert_eq!(
        Path::new(rows[0]["source"].as_str().unwrap()),
        Path::new("samples/.hidden")
    );
    h.write("samples/note.txt", "CANARY");
    h.write("samples/note.json", "{\"leaf\":\"CANARY\"}");
    h.write("oneanonymizer.yaml", &json!({"plugins":{"paths":[h.root().join("plugins")],"data_dir":h.root().join("data"),"timeout_secs":PLUGIN_WAIT_SECS},"privateterms":{"fallback_dir":h.root().join("fallback")}}).to_string());
    let cwd = h.root().join("samples");
    for args in [
        vec![
            "scan",
            "--workflow",
            "workflow.yaml",
            "--format",
            "json",
            "note.txt",
        ],
        vec![
            "scan",
            "--workflow",
            "workflow.yaml",
            "--format",
            "json",
            "--json",
            "note.json",
        ],
    ] {
        let out = raw_cli(&cwd, &args, "", &[]);
        assert_exit(&out, 1);
        let finding: Value =
            serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().next().unwrap())
                .unwrap();
        if args.contains(&"--json") {
            assert_eq!(finding["source"], "/leaf");
        } else {
            // The CLI reports the file under its own working directory, which
            // the platform may spell differently from the temporary path.
            assert_eq!(
                Path::new(finding["source"].as_str().unwrap())
                    .canonicalize()
                    .unwrap(),
                cwd.join("note.txt").canonicalize().unwrap()
            );
        }
    }
    assert_exit(
        &raw_cli(
            &cwd,
            &["scan", "--workflow", "workflow.yaml", "missing.txt"],
            "",
            &[],
        ),
        2,
    );
}

#[test]
fn duplicate_json_members_maps_and_ignore_fields_are_errors_then_recover() {
    let h = Harness::new();
    h.workflow(json!({"a":{"uses":"fixture"}}));
    for text in [
        r#"{"leaf":"CANARY","leaf":"safe"}"#,
        r#"{"nested":[{"leaf":"CANARY","leaf":"safe"}]}"#,
    ] {
        let error = sdk::read_inputs(
            h.root(),
            &sdk::InputOptions {
                json: Some("-".into()),
                stdin: Some(text.into()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("duplicate object key"));
        let out = h.cli(
            &["scan", "--workflow", "workflow.yaml", "--json", "-"],
            text,
        );
        assert_exit(&out, 2);
        assert!(String::from_utf8_lossy(&out.stderr).contains("duplicate object key"));
    }
    h.write(
        "map.json",
        r#"{"Jane Canary":"Ava Synthetic","Jane Canary":"Bea Synthetic"}"#,
    );
    let options = sdk::ScanOptions {
        replacement_maps: vec!["map.json".into()],
        ..h.options()
    };
    let inputs = [sdk::Input {
        source: "<stdin>".into(),
        text: "Jane Canary".into(),
        line: None,
    }];
    assert!(
        sdk::scan(h.root(), &h.settings(), &inputs, &options)
            .unwrap_err()
            .to_string()
            .contains("duplicate object key")
    );
    assert!(sdk::ignores_sync(h.root(), &h.settings(), &["map.json".into()]).is_err());
    assert_exit(
        &h.cli(
            &[
                "scan",
                "--workflow",
                "workflow.yaml",
                "--replacement-map",
                "map.json",
            ],
            "Jane Canary",
        ),
        2,
    );
    assert_exit(
        &h.cli(&["ignores", "sync", "--replacement-map", "map.json"], ""),
        2,
    );
    for entry in [
        r#"{"value":"CANARY","value":"safe","reason":"synthetic"}"#,
        r#"{"value":"CANARY","reason":"first","reason":"second"}"#,
        r#"{"value":"CANARY","labels":["MARKER"],"labels":["OTHER"],"reason":"synthetic"}"#,
    ] {
        assert!(serde_json::from_str::<sdk::Ignore>(entry).is_err());
        h.write(
            ".oneanonymizer-ignore.yaml",
            &format!("{{\"schema_version\":1,\"ignores\":[{entry}]}}"),
        );
        assert!(h.sdk("CANARY").is_err());
        assert_exit(
            &h.cli(&["scan", "--workflow", "workflow.yaml"], "CANARY"),
            2,
        );
    }
    h.write(
        ".oneanonymizer-ignore.yaml",
        "schema_version: 1\nignores: []\n",
    );
    h.write("map.json", r#"{"Jane Canary":"Ava Synthetic"}"#);
    assert_eq!(
        sdk::scan(h.root(), &h.settings(), &inputs, &options)
            .unwrap()
            .exit_code(),
        1
    );
    assert_exit(
        &h.cli(
            &[
                "scan",
                "--workflow",
                "workflow.yaml",
                "--replacement-map",
                "map.json",
            ],
            "Jane Canary",
        ),
        1,
    );
    assert_exit(
        &h.cli(
            &["scan", "--workflow", "workflow.yaml", "--json", "-"],
            r#"{"leaf":"CANARY","number":1.5,"flag":true,"nil":null,"array":[1,-2,3.5]}"#,
        ),
        1,
    );
}

// llmlint: ignore-end[binary_e2e_is_its_own_crate]

// llmlint: ignore-block[binary_e2e_is_its_own_crate] Discovery beside the executable is reachable only through the built CLI; it stays here because this suite owns the fixture plugin it bundles and is in the coverage union that measures the SDK lines it drives.
#[test]
fn plugins_bundled_beside_the_executable_are_discovered_and_yield_to_configured_ones() {
    let temp = tempfile::tempdir().unwrap();
    let prefix = temp.path().join("prefix");
    let bin = prefix.join(if cfg!(windows) { "Scripts" } else { "bin" });
    std::fs::create_dir_all(&bin).unwrap();
    let installed = bin.join(binary().file_name().unwrap());
    std::fs::copy(binary(), &installed).unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/fixture");
    let work = temp.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let data = temp.path().join("data");
    let run = |args: &[&str]| {
        Command::new(&installed)
            .current_dir(&work)
            .args(["--plugins-data-dir", data.to_str().unwrap()])
            .args(args)
            .env_remove("ONEANONYMIZER_PLUGINS_PATHS")
            .output()
            .unwrap()
    };

    // A bare executable with nothing beside it knows no plugin.
    let out = run(&["plugins", "list"]);
    assert_exit(&out, 0);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");

    fs_copy(
        &fixture,
        &prefix.join("share/oneanonymizer/plugins/fixture"),
    );
    let out = run(&["plugins", "install", "fixture"]);
    assert_exit(&out, 0);
    let status: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(status["name"], "fixture");
    assert_eq!(status["version"], "1.0.0");
    assert_eq!(status["installed"], true);
    assert_exit(&run(&["plugins", "check"]), 0);

    // The same name in a configured directory replaces the bundled plugin, version and all.
    let configured = temp.path().join("configured");
    fs_copy(&fixture, &configured.join("fixture"));
    let manifest = configured.join("fixture/oneanonymizer-plugin.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, text.replace("1.0.0", "1.2.0")).unwrap();
    let out = run(&[
        "--plugins-paths",
        configured.to_str().unwrap(),
        "plugins",
        "list",
    ]);
    assert_exit(&out, 0);
    let listed = String::from_utf8_lossy(&out.stdout);
    assert_eq!(listed.lines().count(), 1, "{listed}");
    let status: Value = serde_json::from_str(listed.trim()).unwrap();
    assert_eq!(status["version"], "1.2.0");
    assert_eq!(status["installed"], false);
}
// llmlint: ignore-end[binary_e2e_is_its_own_crate]
