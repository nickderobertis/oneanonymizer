//! The `oneanonymizer-cli` wheel, built from this tree and used installed alone.
#[path = "../../support/bash.rs"]
mod bash;
#[path = "../../../testdata/support.rs"]
mod support;
use std::process::Command;
use support::{Cli, assert_success, flagged, seeds};

fn succeed(command: &mut Command) {
    assert_success(&command.output().unwrap());
}

#[test]
fn the_wheel_alone_installs_and_runs_both_plugins_and_its_clinical_workflow() {
    let checkout = support::checkout();
    let temp = tempfile::tempdir().unwrap();
    assert!(
        !temp.path().starts_with(&checkout),
        "the wheel is installed and run outside the checkout"
    );

    // Build the wheel the way a release job does: stage its data, then maturin.
    let requirement = std::fs::read_to_string(checkout.join("scripts/release.sh"))
        .unwrap()
        .lines()
        .find_map(|line| line.split("--from '").nth(1))
        .and_then(|tail| tail.split('\'').next())
        .expect("the release helper names its maturin requirement")
        .to_owned();
    succeed(bash::command().unwrap().current_dir(&checkout).args([
        "scripts/release.sh",
        "wheel-data",
        "build",
    ]));
    let wheels = temp.path().join("wheels");
    succeed(
        Command::new("uvx")
            .current_dir(&checkout)
            .args([
                "--from",
                &requirement,
                "maturin",
                "build",
                "--release",
                "--locked",
                "--out",
            ])
            .arg(&wheels)
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("LLVM_PROFILE_FILE"),
    );
    let wheel = std::fs::read_dir(&wheels)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|e| e == "whl"))
        .expect("a built wheel");

    // Installed alone: no index, no other distribution, a fresh environment.
    let prefix = temp.path().join("venv");
    succeed(
        Command::new("uv")
            .current_dir(temp.path())
            .args(["venv", "--python", "3.12"])
            .arg(&prefix),
    );
    succeed(
        Command::new("uv")
            .current_dir(temp.path())
            .args(["pip", "install", "--no-index", "--python"])
            .arg(&prefix)
            .arg(&wheel),
    );
    let binary = prefix.join(if cfg!(windows) {
        "Scripts/oneanonymizer.exe"
    } else {
        "bin/oneanonymizer"
    });
    let installed_workflow = prefix.join("share/oneanonymizer/workflows/clinical.yaml");
    assert_eq!(
        std::fs::read_to_string(&installed_workflow).unwrap(),
        std::fs::read_to_string(checkout.join("workflows/clinical.yaml")).unwrap()
    );

    let data = temp.path().join("data");
    let exports = temp.path().join("exports");
    support::generate(&exports, &["mixed/1500"]);
    let export = exports.join("mixed/1500");
    let work = export.join("seeded");
    let mut cli = Cli::new(binary, &data, temp.path());
    // Nothing of the checkout is the working directory or on a path variable: every
    // entry the test runner put there is taken off before the installed CLI starts.
    assert!(!work.starts_with(&checkout));
    for (key, value) in std::env::vars_os() {
        let key = key.to_string_lossy().into_owned();
        if key.to_uppercase().ends_with("PATH") {
            let kept: Vec<_> = std::env::split_paths(&value)
                .filter(|path| !path.starts_with(&checkout))
                .collect();
            let kept = std::env::join_paths(kept).unwrap();
            cli.env.push((key, kept.to_string_lossy().into_owned()));
        }
    }
    let path = cli.env.iter().find(|(key, _)| key.to_uppercase() == "PATH");
    assert!(path.is_some_and(|(_, value)| !value.is_empty()));
    for (key, value) in &cli.env {
        assert!(
            !value.contains(checkout.to_str().unwrap()),
            "{key} reaches into the checkout: {value}"
        );
    }

    let listed = cli.run(&work, &["plugins", "list"]);
    assert_success(&listed);
    let names = |stdout: &[u8]| -> Vec<(String, bool)> {
        String::from_utf8_lossy(stdout)
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .map(|status| {
                (
                    status["name"].as_str().unwrap().to_owned(),
                    status["installed"].as_bool().unwrap(),
                )
            })
            .collect()
    };
    assert_eq!(
        names(&listed.stdout),
        [
            ("presidio".to_owned(), false),
            ("stanford".to_owned(), false)
        ]
    );
    // Before installation, the check is an error naming the command to run.
    let unhealthy = cli.run(&work, &["plugins", "check"]);
    assert_eq!(unhealthy.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&unhealthy.stderr).contains("oneanonymizer plugins install"));

    let installed = cli.run(&work, &["plugins", "install", "presidio", "stanford"]);
    assert_success(&installed);
    assert_eq!(
        names(&installed.stdout),
        [("presidio".to_owned(), true), ("stanford".to_owned(), true)]
    );
    let healthy = cli.run(&work, &["plugins", "check"]);
    assert_success(&healthy);
    assert_eq!(
        names(&healthy.stdout),
        [("presidio".to_owned(), true), ("stanford".to_owned(), true)]
    );

    let seeds = seeds(&export);
    let write = |name: &str, steps: &str| {
        let path = temp.path().join(name);
        std::fs::write(&path, format!("schema_version: 1\nsteps:\n{steps}")).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let presidio_only = write("presidio.yaml", "  presidio:\n    uses: presidio@1\n");
    let stanford_only = write("stanford.yaml", "  stanford:\n    uses: stanford@1\n");

    let scan = cli.scan(&work, &[".", "--workflow", &presidio_only]);
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    assert!(scan.findings.iter().all(|f| f.plugin == "presidio"));
    let address = seeds
        .iter()
        .find(|s| s.kind == "ADDRESS" && !flagged(s, &scan.findings, "", "presidio").is_empty())
        .expect("presidio flags a seeded street address")
        .clone();

    let scan = cli.scan(&work, &[".", "--workflow", &stanford_only]);
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    assert!(scan.findings.iter().all(|f| f.plugin == "stanford"));
    let name = seeds
        .iter()
        .find(|s| s.kind == "PERSON" && !flagged(s, &scan.findings, "", "stanford").is_empty())
        .expect("stanford flags a seeded patient name")
        .clone();

    // The workflow the wheel installed flags both in one run, each naming its plugin.
    let scan = cli.scan(
        &work,
        &[".", "--workflow", installed_workflow.to_str().unwrap()],
    );
    assert_eq!(scan.code, Some(1), "{}", scan.stderr);
    assert!(!flagged(&address, &scan.findings, "", "presidio").is_empty());
    assert!(!flagged(&name, &scan.findings, "", "stanford").is_empty());
    assert!(
        scan.findings
            .iter()
            .all(|f| f.plugin == "presidio" || f.plugin == "stanford")
    );
}
