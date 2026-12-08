#[path = "../../support/bash.rs"]
mod bash;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

#[test]
fn copied_bootstrap_assets_match_the_pinned_provenance_manifest() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(root.join("scripts/vendor-manifest.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["schema_version"], 2);
    assert_eq!(manifest["release"], "v1.61.3");
    for file in manifest["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        let bytes = std::fs::read(root.join(path)).unwrap();
        let hash = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(
            hash, file["sha256"],
            "{path} changed: repair the upstream skill and adopt its versioned copy"
        );
        if let Some(template) = file["template"].as_str() {
            let bytes = std::fs::read(root.join(template)).unwrap();
            assert_eq!(
                Sha256::digest(&bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>(),
                file["template_sha256"]
            );
            let template = String::from_utf8(bytes).unwrap();
            let rendered = template
                .lines()
                .filter(|line| !line.starts_with("#%"))
                .collect::<Vec<_>>()
                .join("\n")
                .replace("@@NAME@@", "oneanonymizer")
                + "\n";
            assert_eq!(std::fs::read_to_string(root.join(path)).unwrap(), rendered);
        }
        assert!(
            file["source"]
                .as_str()
                .unwrap()
                .starts_with("skills/bootstrap/create-repo/")
        );
    }
    let config = std::fs::read_to_string(root.join("llmlint.yml")).unwrap();
    for rule in manifest["rules"].as_array().unwrap() {
        let fixture =
            std::fs::read_to_string(root.join(rule["fixture"].as_str().unwrap())).unwrap();
        assert_eq!(
            Sha256::digest(fixture.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
            rule["sha256"]
        );
        let name = rule["name"].as_str().unwrap();
        let start = config.find(&format!("  - name: {name}\n")).unwrap();
        let end = config[start..].find("  # llmlint: ignore-end").unwrap() + start;
        let copied = config[start..end].replace("    override: true\n", "");
        assert_eq!(
            copied.trim_end(),
            fixture.trim_end(),
            "{name} must remain identical to {}",
            rule["source"]
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn coverage_entry_point_accepts_real_lcov_and_propagates_missing_report_errors() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let temp = tempfile::tempdir().unwrap();
    let run = || {
        bash::command()
            .unwrap()
            .arg("scripts/check-coverage.sh")
            .arg("scripts/coverage-merge.mjs")
            .args(["--fail-under-lines", "96", "--dir"])
            .arg(temp.path())
            .args(["--unit", "fixture"])
            .current_dir(&root)
            .output()
            .unwrap()
    };
    assert!(!run().status.success());
    std::fs::write(
        temp.path().join("fixture.lcov"),
        "TN:\nSF:fixture.rs\nDA:1,1\nend_of_record\n",
    )
    .unwrap();
    assert!(run().status.success());
}

#[test]
fn artifact_helper_rejects_unknown_jobs_and_phases_before_running_build_tools() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for args in [
        vec![],
        vec!["unknown", "build"],
        vec!["build-ci", "publish"],
        vec!["publish", "verify"],
    ] {
        let out = bash::command()
            .unwrap()
            .arg("scripts/release.sh")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("Next:"));
    }
}

#[test]
fn artifact_install_failure_replays_the_real_tool_diagnostic() {
    let temp = tempfile::tempdir().unwrap();
    let mut child = bash::command()
        .unwrap()
        .args(["-s", "--", "build-ci", "verify"])
        .current_dir(temp.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(include_bytes!("../../../scripts/release.sh"))
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("dist/smoke"), "{error}");
    assert!(error.contains("Next: repair"), "{error}");
}

#[test]
fn unit_test_targets_dispatch_to_cargo_test_on_uninstrumented_platforms() {
    // The uninstrumented branch runs on the native macOS and Windows CI runners.
    if cfg!(target_os = "linux") {
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for project in [
        "crates/oneanonymizer",
        "crates/oneanonymizer-cli",
        "e2e/core",
    ] {
        let config: Value = serde_json::from_slice(
            &std::fs::read(root.join(format!("{project}/project.json"))).unwrap(),
        )
        .unwrap();
        let command = config["targets"]["test"]["command"].as_str().unwrap();
        let out = bash::command()
            .unwrap()
            .args(["-c", &format!("{command} --test missing_dispatch_probe")])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "{project}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stderr)
                .contains("no test target named `missing_dispatch_probe`"),
            "{project}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[cfg(unix)]
#[test]
fn bootstrap_names_each_missing_shell_tool_and_recovers() {
    use std::os::unix::fs::symlink;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = bash::command()
        .unwrap()
        .args(["-c", "command -v just"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let just = String::from_utf8(out.stdout).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    symlink("/bin/bash", bin.join("bash")).unwrap();
    for tool in ["shellcheck", "shfmt"] {
        let out = std::process::Command::new(just.trim())
            .args(["bootstrap-shell-tools"])
            .current_dir(&root)
            .env("PATH", &bin)
            .output()
            .unwrap();
        assert!(!out.status.success());
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            error.contains(&format!(
                "Missing required executable: {tool}. Next: install {tool}"
            )),
            "{error}"
        );
        let found = bash::command()
            .unwrap()
            .args(["-c", "command -v \"$1\"", "bootstrap-tool-test", tool])
            .output()
            .unwrap();
        assert!(
            found.status.success(),
            "real {tool} must be installed for the tooling gate"
        );
        let actual = String::from_utf8(found.stdout).unwrap();
        symlink(actual.trim(), bin.join(tool)).unwrap();
    }
    let out = std::process::Command::new(just.trim())
        .args(["bootstrap-shell-tools"])
        .current_dir(root)
        .env("PATH", bin)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
