#![cfg(unix)]
use serde_json::Value;
use std::{os::unix::fs::PermissionsExt, path::PathBuf, process::Command};

#[test]
fn release_publication_validates_tags_and_recovers_partial_publication() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let bin = root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/release.sh");
    let double =
        std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/release-tools.py"))
            .unwrap();
    for tool in ["cargo", "curl", "gh"] {
        let path = bin.join(tool);
        let mut bytes = b"#!/usr/bin/env python3\n".to_vec();
        bytes.extend(&double);
        std::fs::write(&path, bytes).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut paths = vec![bin];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let path = std::env::join_paths(paths).unwrap();
    let run = |args: &[&str], failure: Option<&str>| {
        let mut cmd = Command::new("bash");
        cmd.arg(&script)
            .args(args)
            .current_dir(root)
            .env("PATH", &path)
            .env("RELEASE_FIXTURE_STATE", root)
            .env("TAG", "v9.9.9");
        if let Some(crate_name) = failure {
            cmd.env("RELEASE_FIXTURE_FAIL_CRATE", crate_name);
        }
        cmd.output().unwrap()
    };
    for args in [
        vec![],
        vec!["unknown", "build"],
        vec!["build-linux", "unknown"],
        vec!["build-linux", "build", "--tag"],
        vec!["build-linux", "build", "--tag", "-bad"],
        vec!["build-linux", "build", "--tag", "v01.2.3"],
        vec!["build-linux", "build", "--tag", "v1.2.3-"],
        vec!["build-linux", "build", "--tag", "v0.1.0", "extra"],
    ] {
        let out = run(&args, None);
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("Next:"));
    }
    std::fs::create_dir(root.join("dist")).unwrap();
    std::fs::write(root.join("dist/fixture.whl"), "external upload fixture").unwrap();
    let out = run(&["build-linux", "publish", "--tag", "v0.1.0"], None);
    assert!(out.status.success());
    let out = run(
        &["publish", "publish", "--tag", "v0.1.0"],
        Some("oneanonymizer-cli"),
    );
    assert!(!out.status.success());
    assert!(root.join("oneanonymizer").is_file());
    assert!(!root.join("oneanonymizer-cli").exists());
    assert!(
        run(&["publish", "publish", "--tag", "v0.1.0"], None)
            .status
            .success()
    );
    assert!(
        run(&["publish", "verify", "--tag", "v0.1.0"], None)
            .status
            .success()
    );
    let calls = std::fs::read_to_string(root.join("calls.jsonl")).unwrap();
    let calls: Vec<Value> = calls
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let publishes: Vec<_> = calls
        .iter()
        .filter(|c| c["tool"] == "cargo" && c["args"][0] == "publish")
        .map(|c| c["args"][2].as_str().unwrap())
        .collect();
    assert_eq!(
        publishes,
        ["oneanonymizer", "oneanonymizer-cli", "oneanonymizer-cli"]
    );
    let upload = calls.iter().find(|c| c["tool"] == "gh").unwrap();
    assert_eq!(upload["args"][2], "v0.1.0");
    assert_eq!(upload["tag"], "v0.1.0");
    std::fs::remove_file(root.join("oneanonymizer-cli")).unwrap();
    assert!(
        !run(&["publish", "verify", "--tag", "v0.1.0"], None)
            .status
            .success()
    );
}
