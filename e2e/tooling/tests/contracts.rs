#[path = "../../support/bash.rs"]
mod bash;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Command,
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
fn yaml(path: &Path) -> Value {
    serde_saphyr::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn required_checks_match_the_ci_jobs() {
    let root = root();
    let governance: Value =
        serde_json::from_slice(&std::fs::read(root.join(".github/governance.json")).unwrap())
            .unwrap();
    let ci = yaml(&root.join(".github/workflows/ci.yml"));
    let checks: BTreeSet<_> = governance["required_checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    let jobs: BTreeSet<_> = ci["jobs"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, job)| job["name"].as_str().unwrap_or(id))
        .collect();
    assert_eq!(checks, jobs);
}

#[test]
fn publishing_uses_the_pypi_token_and_release_jobs_match_the_real_helper() {
    let root = root();
    let release = yaml(&root.join(".github/workflows/release.yml"));
    let jobs = release["jobs"].as_object().unwrap();
    let publish = &jobs["publish-pypi"];
    assert!(publish.get("if").is_none());
    assert_eq!(publish["environment"], "pypi");
    assert_eq!(
        publish["permissions"],
        serde_json::json!({"contents": "read"})
    );
    let uploads: Vec<_> = publish["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|step| {
            step["uses"]
                .as_str()
                .is_some_and(|action| action.starts_with("pypa/gh-action-pypi-publish@"))
        })
        .collect();
    assert_eq!(uploads.len(), 1);
    assert_eq!(uploads[0]["with"]["password"], "${{ secrets.PYPI_TOKEN }}");
    assert_eq!(uploads[0]["with"]["skip-existing"], true);
    let builds: BTreeSet<_> = jobs
        .keys()
        .filter(|name| name.starts_with("build-"))
        .map(String::as_str)
        .collect();
    let needs: BTreeSet<_> = publish["needs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    assert_eq!(needs, builds);
    let mut oidc = Vec::new();
    for entry in std::fs::read_dir(root.join(".github/workflows")).unwrap() {
        let path = entry.unwrap().path();
        let workflow = yaml(&path);
        assert_ne!(workflow["permissions"], "write-all");
        assert_ne!(workflow["permissions"]["id-token"], "write");
        for (id, job) in workflow["jobs"].as_object().unwrap() {
            assert_ne!(job["permissions"], "write-all");
            if job["permissions"]["id-token"] == "write" {
                oidc.push((
                    path.file_name().unwrap().to_str().unwrap().to_owned(),
                    id.clone(),
                ));
            }
        }
    }
    assert_eq!(oidc, Vec::<(String, String)>::new());
    let release_pr = yaml(&root.join(".github/workflows/release-plz.yml"));
    let steps = release_pr["jobs"]["release-pr"]["steps"]
        .as_array()
        .unwrap();
    let arm = steps
        .iter()
        .find(|step| step["name"] == "Arm auto-merge on the release pull request")
        .unwrap();
    assert_eq!(
        arm["if"],
        "github.event_name == 'push' && github.ref == 'refs/heads/main' && steps.guard.outputs.enabled == 'true'"
    );
    let command = arm["run"].as_str().unwrap();
    assert!(command.contains("gh pr list --state open --json number,headRefName"));
    assert!(command.contains(
        "map(select(.headRefName | startswith(\"release-plz-\"))) | .[0].number // empty"
    ));
    assert!(command.contains("[ -z \"$pr\" ] || gh pr merge \"$pr\" --auto --squash"));
    let script = std::fs::read_to_string(root.join("scripts/release.sh")).unwrap();
    let dispatch = script
        .lines()
        .find_map(|line| line.strip_prefix("case \"$job\" in "))
        .unwrap()
        .split(')')
        .next()
        .unwrap();
    let declared: BTreeSet<_> = dispatch
        .split('|')
        .map(str::trim)
        .filter(|name| !["build-ci", "wheel-data", "publish"].contains(name))
        .collect();
    assert_eq!(declared, builds);
    for job in builds {
        let out = bash::command()
            .unwrap()
            .args(["scripts/release.sh", job, "invalid-phase"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("unknown phase invalid-phase"));
    }
}

#[test]
fn published_path_inventory_covers_actual_crate_and_wheel_inputs() {
    let root = root();
    let inventory = std::fs::read_to_string(root.join(".github/release-published-paths")).unwrap();
    let specs: Vec<_> = inventory
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let out = Command::new("git")
        .args(["ls-files", "--"])
        .args(&specs)
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(out.status.success());
    let listed: BTreeSet<_> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    let pyproject: toml::Value =
        toml::from_str(&std::fs::read_to_string(root.join("pyproject.toml")).unwrap()).unwrap();
    let mut required = BTreeSet::from([
        "Cargo.toml".to_owned(),
        "Cargo.lock".into(),
        "rust-toolchain.toml".into(),
        "pyproject.toml".into(),
        pyproject["project"]["readme"].as_str().unwrap().into(),
    ]);
    let metadata = Command::new("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(metadata.status.success());
    let metadata: Value = serde_json::from_slice(&metadata.stdout).unwrap();
    for package in metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|package| package["publish"] != serde_json::json!([]))
    {
        let name = package["name"].as_str().unwrap();
        let directory = Path::new(package["manifest_path"].as_str().unwrap())
            .parent()
            .unwrap()
            .canonicalize()
            .unwrap();
        let directory = directory.strip_prefix(&root).unwrap();
        let out = Command::new("cargo")
            .args(["package", "--list", "--allow-dirty", "--locked", "-p", name])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        for file in String::from_utf8(out.stdout).unwrap().lines() {
            if [".cargo_vcs_info.json", "Cargo.lock", "Cargo.toml.orig"].contains(&file) {
                continue;
            }
            let input = directory.join(file);
            required.insert(
                input
                    .components()
                    .map(|part| part.as_os_str().to_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("/"),
            );
        }
    }
    let missing: Vec<_> = required.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "published inputs absent from inventory: {missing:?}"
    );
}

#[test]
fn packaging_selection_tracks_release_helper_without_unrelated_tooling() {
    let root = root();
    for (file, expected) in [
        ("scripts/release.sh", true),
        ("scripts/check-coverage.sh", false),
        ("scripts/session-setup.sh", false),
    ] {
        let out = Command::new("bun")
            .args([
                "x",
                "nx",
                "show",
                "projects",
                "--affected",
                "--json",
                &format!("--files={file}"),
            ])
            .env("NX_DAEMON", "false")
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let projects: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            projects.iter().any(|name| name == "packaging-e2e"),
            expected,
            "{file}: {projects:?}"
        );
    }
}

#[test]
fn the_large_review_history_runs_for_the_review_commands_and_no_other_library_change() {
    let root = root();
    let out = Command::new("bun")
        .args([
            "x",
            "nx",
            "show",
            "target",
            "inputs",
            "review-scale-e2e:test",
            "--json",
        ])
        .env("NX_DAEMON", "false")
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let inputs: Value = serde_json::from_slice(&out.stdout).unwrap();
    let inputs: BTreeSet<&str> = inputs["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file.as_str().unwrap())
        .collect();
    let mut library = 0;
    let tracked = Command::new("git")
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "crates",
        ])
        .current_dir(&root)
        .output()
        .unwrap();
    for file in String::from_utf8(tracked.stdout).unwrap().lines() {
        let of_review = file.starts_with("crates/oneanonymizer/src/review/")
            || file.ends_with("/src/review.rs");
        assert_eq!(inputs.contains(file), of_review, "{file}");
        library += usize::from(!of_review);
    }
    assert!(library > 0);
    assert!(inputs.contains("e2e/review-scale/tests/scale.rs"));
    assert!(inputs.contains("rust-toolchain.toml"));
}

#[test]
fn release_builder_uses_the_declared_maturin_requirement() {
    let root = root();
    let project: toml::Value =
        toml::from_str(&std::fs::read_to_string(root.join("pyproject.toml")).unwrap()).unwrap();
    let requirement = project["build-system"]["requires"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .find(|value| value.starts_with("maturin"))
        .unwrap();
    let script = std::fs::read_to_string(root.join("scripts/release.sh")).unwrap();
    assert!(script.contains(&format!("--from '{requirement}'")));
}

#[test]
fn msrv_and_release_declarations_match_their_sources() {
    let root = root();
    let toml = |path: &str| -> toml::Value {
        toml::from_str(&std::fs::read_to_string(root.join(path)).unwrap()).unwrap()
    };
    let workspace = toml("Cargo.toml");
    let msrv = workspace["workspace"]["package"]["rust-version"]
        .as_str()
        .unwrap();
    let recipe = std::fs::read_to_string(root.join("justfile")).unwrap();
    assert!(recipe.lines().any(
        |line| line.trim() == format!("cargo +{msrv} check --workspace --locked --all-targets")
    ));
    let declaration = toml("release-targets.toml");
    let release_plz = toml("release-plz.toml");
    assert_eq!(release_plz["workspace"]["publish"].as_bool(), Some(true));
    let targets = declaration["target"].as_array().unwrap();
    assert_eq!(targets.len(), 3);
    let names: BTreeSet<_> = targets
        .iter()
        .map(|target| target["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, BTreeSet::from(["sdk", "cli-crate", "cli-wheel"]));
    for target in targets {
        let manifest_path = target["manifest"].as_str().unwrap();
        let manifest = toml(manifest_path);
        let publisher = target["published_by"].as_str().unwrap();
        let workflow_path = publisher.split_whitespace().next().unwrap();
        let workflow = yaml(&root.join(workflow_path));
        if manifest_path.ends_with("Cargo.toml") {
            let name = manifest["package"]["name"].as_str().unwrap();
            assert_eq!(target["id"].as_str().unwrap(), format!("crate:{name}"));
            assert!(
                release_plz["package"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|package| package["name"].as_str() == Some(name)
                        && package.get("release").and_then(toml::Value::as_bool) != Some(false))
            );
            assert!(publisher.contains("via release-plz release"));
            assert!(
                workflow["jobs"]["release"]["steps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|step| step["run"]
                        .as_str()
                        .is_some_and(|run| run.starts_with("release-plz release ")))
            );
        } else {
            let name = manifest["project"]["name"].as_str().unwrap();
            assert_eq!(target["id"].as_str().unwrap(), format!("pypi:{name}"));
            let cli_manifest = toml(
                manifest["tool"]["maturin"]["manifest-path"]
                    .as_str()
                    .unwrap(),
            );
            assert_eq!(cli_manifest["package"]["name"].as_str(), Some(name));
            let publish = &workflow["jobs"]["publish-pypi"];
            assert!(publisher.contains("PYPI_TOKEN"));
            assert!(publish["steps"].as_array().unwrap().iter().any(|step| {
                step["uses"]
                    .as_str()
                    .is_some_and(|action| action.starts_with("pypa/gh-action-pypi-publish@"))
                    && step["with"]["password"] == "${{ secrets.PYPI_TOKEN }}"
            }));
        }
    }
}

#[test]
fn every_main_push_publishes_unpublished_versions_and_test_packages_stay_unreleased() {
    let root = root();
    let toml = |path: &str| -> toml::Value {
        toml::from_str(&std::fs::read_to_string(root.join(path)).unwrap()).unwrap()
    };
    let release_plz = toml("release-plz.toml");
    assert_eq!(
        release_plz["workspace"]["release_always"].as_bool(),
        Some(true),
        "release-plz release must publish unpublished versions on every main push"
    );
    let configured = release_plz["package"].as_array().unwrap();
    assert!(
        configured
            .iter()
            .all(|package| package.get("release_always").is_none()),
        "no package overrides the workspace release_always"
    );
    let unreleased: BTreeSet<_> = configured
        .iter()
        .filter(|package| package.get("release").and_then(toml::Value::as_bool) == Some(false))
        .map(|package| package["name"].as_str().unwrap().to_owned())
        .collect();
    let mut members = toml("Cargo.toml")["workspace"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| toml(&format!("{}/Cargo.toml", member.as_str().unwrap())))
        .collect::<Vec<_>>();
    members.push(toml("Cargo.toml"));
    let unpublishable: BTreeSet<_> = members
        .iter()
        .filter(|manifest| {
            manifest["package"]
                .get("publish")
                .and_then(toml::Value::as_bool)
                == Some(false)
        })
        .map(|manifest| manifest["package"]["name"].as_str().unwrap().to_owned())
        .collect();
    let released: BTreeSet<_> = members
        .iter()
        .map(|manifest| manifest["package"]["name"].as_str().unwrap().to_owned())
        .filter(|name| !unreleased.contains(name))
        .collect();
    assert_eq!(
        unreleased, unpublishable,
        "every package release-plz leaves unreleased is one cargo refuses to publish, and the reverse"
    );
    assert_eq!(
        released,
        BTreeSet::from(["oneanonymizer".to_owned(), "oneanonymizer-cli".to_owned()])
    );
}

#[test]
fn cache_headroom_families_match_warm_pruning_and_ci_cache_keys() {
    let root = root();
    let warm = yaml(&root.join(".github/workflows/rust-cache-warm.yml"));
    let mut families = BTreeSet::new();
    let mut warm_keys = BTreeSet::new();
    for job in warm["jobs"].as_object().unwrap().values() {
        let steps = job["steps"].as_array().unwrap();
        let key = steps
            .iter()
            .find_map(|step| step["with"]["cache-shared-key"].as_str())
            .unwrap();
        warm_keys.insert(key.to_owned());
        let family = steps
            .iter()
            .filter_map(|step| step["run"].as_str())
            .find_map(|run| run.strip_prefix("bun scripts/actions-cache-prune.mjs --family "))
            .unwrap()
            .trim();
        assert_eq!(family, format!("v0-rust-{key}-"));
        families.insert(family.to_owned());
    }
    let budgets = yaml(&root.join("budgets.yaml"));
    let budget = budgets["budgets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|budget| budget["id"] == "oneanonymizer-cache-headroom")
        .unwrap();
    let arguments = budget["command"].as_array().unwrap();
    let measured: BTreeSet<_> = arguments
        .windows(2)
        .filter(|pair| pair[0] == "--family")
        .map(|pair| pair[1].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(measured, families);
    let ci = yaml(&root.join(".github/workflows/ci.yml"));
    let ci_keys: BTreeSet<_> = ci["jobs"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|job| job["steps"].as_array())
        .flatten()
        .filter_map(|step| step["with"]["cache-shared-key"].as_str())
        .map(str::to_owned)
        .collect();
    assert_eq!(warm_keys, ci_keys);
}

#[cfg(unix)]
#[test]
fn recipes_preserve_arguments_without_evaluating_shell_syntax() {
    let root = root();
    let found = bash::command()
        .unwrap()
        .args(["-c", "command -v just"])
        .output()
        .unwrap();
    assert!(found.status.success());
    let just = String::from_utf8(found.stdout).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let marker = temp.path().join("unexpected");
    let injection = format!("$(touch {})", marker.display());
    for recipe in ["lint-llm", "lint-llm-validate"] {
        let out = Command::new(just.trim())
            .current_dir(&root)
            .args([recipe, "--help", &injection])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!marker.exists(), "{recipe} evaluated its argument");
    }
    let out = Command::new(just.trim())
        .current_dir(&root)
        .args([
            "release",
            &format!("invalid{injection}"),
            &format!("invalid{injection}"),
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown job"));
    assert!(!marker.exists());
    let out = Command::new(just.trim())
        .current_dir(root)
        .arg("ci-test")
        .env("ONEANONYMIZER_CHECK_TIER", format!("--help {injection}"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("tier must be affected or all"));
    assert!(!marker.exists());
}

#[cfg(unix)]
#[test]
fn one_check_shares_its_run_identity_and_any_other_run_gets_its_own() {
    let root = root();
    let found = bash::command()
        .unwrap()
        .args(["-c", "command -v just"])
        .output()
        .unwrap();
    assert!(found.status.success());
    let just = String::from_utf8(found.stdout).unwrap();
    let identity = |program: &str, arguments: &[&str], given: Option<&str>| {
        let mut command = Command::new(program);
        command
            .current_dir(&root)
            .args(arguments)
            .env_remove("ONEANONYMIZER_CHECK_RUN");
        if let Some(given) = given {
            command.env("ONEANONYMIZER_CHECK_RUN", given);
        }
        let out = command.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let script = "e2e/workflows/budgets/measurement-run.mjs";

    // A recipe exports one identity to every Nx invocation it makes, and a nested `just`
    // (`ci-test` running `check`) keeps its parent's.
    let exported = identity(
        just.trim(),
        &["--evaluate", "ONEANONYMIZER_CHECK_RUN"],
        None,
    );
    assert!(!exported.is_empty());
    assert_ne!(
        exported,
        identity(
            just.trim(),
            &["--evaluate", "ONEANONYMIZER_CHECK_RUN"],
            None
        )
    );
    assert_eq!(
        identity(
            just.trim(),
            &["--evaluate", "ONEANONYMIZER_CHECK_RUN"],
            Some("outer")
        ),
        "outer"
    );

    // The scan's cache key is that identity where a check gave one, and otherwise new on
    // every invocation, so a bare `nx run` never replays an earlier measurement.
    assert_eq!(identity("node", &[script], Some(&exported)), exported);
    let alone = identity("node", &[script], None);
    assert!(!alone.is_empty());
    assert_ne!(alone, identity("node", &[script], None));

    let project: Value =
        serde_json::from_slice(&std::fs::read(root.join("e2e/workflows/project.json")).unwrap())
            .unwrap();
    let scan = &project["targets"]["test"];
    assert_eq!(scan["cache"], true);
    assert!(
        scan["inputs"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!({ "runtime": format!("node {script}") }))
    );
    assert_eq!(project["targets"]["budgets-host"]["dependsOn"][0], "test");
}

#[test]
fn every_coverage_unit_is_cached_per_platform() {
    // Only Linux writes a unit's LCOV report, so a unit keyed alike on every platform lets
    // Linux restore another platform's run, which holds no report for the coverage merge.
    let root = root();
    let read =
        |path: &Path| -> Value { serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap() };
    let merge = read(&root.join("project.json"));
    let merge = merge["targets"]["coverage"]["command"].as_str().unwrap();
    let merged: BTreeSet<&str> = merge
        .split_once("--unit ")
        .unwrap()
        .1
        .split_whitespace()
        .collect();
    assert!(!merged.is_empty());

    let mut units = BTreeSet::new();
    for group in ["crates", "e2e"] {
        for entry in std::fs::read_dir(root.join(group)).unwrap() {
            let path = entry.unwrap().path().join("project.json");
            if !path.is_file() {
                continue;
            }
            let project = read(&path);
            let test = &project["targets"]["test"];
            let Some(unit) = test["command"]
                .as_str()
                .and_then(|command| command.strip_prefix("bash scripts/coverage-unit.sh "))
                .and_then(|arguments| arguments.split_once(" -- "))
                .map(|(unit, _)| unit.to_owned())
            else {
                continue;
            };
            assert!(
                test["inputs"]
                    .as_array()
                    .unwrap()
                    .contains(&serde_json::json!({ "runtime": "node -p process.platform" })),
                "{}: coverage unit {unit} is keyed without the platform",
                path.display()
            );
            assert_eq!(
                test["outputs"],
                serde_json::json!([format!(
                    "{{workspaceRoot}}/target/coverage-units/{unit}.lcov"
                )])
            );
            units.insert(unit);
        }
    }
    assert_eq!(
        units.iter().map(String::as_str).collect::<BTreeSet<_>>(),
        merged
    );
}

#[cfg(unix)]
fn run_scripts(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                match child {
                    Value::String(script) if key == "run" => found.push(script.clone()),
                    _ => run_scripts(child, found),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| run_scripts(item, found)),
        _ => {}
    }
}

#[cfg(unix)]
#[test]
fn every_workflow_just_invocation_resolves_against_the_justfile() {
    let root = root();
    let mut invocations = BTreeSet::new();
    for entry in std::fs::read_dir(root.join(".github/workflows")).unwrap() {
        let mut scripts = Vec::new();
        run_scripts(&yaml(&entry.unwrap().path()), &mut scripts);
        for script in scripts {
            for line in script.lines().map(str::trim) {
                if let Some(arguments) = line.strip_prefix("just ") {
                    invocations.insert(arguments.to_owned());
                }
            }
        }
    }
    for expected in ["lint", "lint-llm-diff", "ci-test"] {
        assert!(
            invocations
                .iter()
                .any(|arguments| arguments.split_whitespace().next() == Some(expected)),
            "CI no longer runs {expected}"
        );
    }
    let resolves = |arguments: &str| {
        Command::new("just")
            .current_dir(&root)
            .arg("--dry-run")
            .args(arguments.split_whitespace())
            .env_remove("NX_BASE")
            .output()
            .unwrap()
    };
    for arguments in &invocations {
        let out = resolves(arguments);
        assert!(
            out.status.success(),
            "workflow runs `just {arguments}`, which the justfile refuses: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn the_host_budget_check_saves_its_result_where_the_budget_report_reads_it() {
    // The budget report's job holds no recording of the scan, so the reading it shows is
    // the one the Linux test job saved and uploaded under the pattern the report downloads.
    // The workflow suite runs the check and reads the file it saves; this holds its place.
    let root = root();
    let script =
        std::fs::read_to_string(root.join("e2e/workflows/budgets/check-host.mjs")).unwrap();
    let saved = script
        .split_once("const saved = \"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0;
    let relative = Path::new("e2e/workflows").join(saved);
    let saved: PathBuf = relative
        .components()
        .fold(PathBuf::new(), |mut path, part| {
            match part {
                std::path::Component::ParentDir => {
                    path.pop();
                }
                part => path.push(part),
            }
            path
        });
    assert_eq!(saved.extension().unwrap(), "json");

    let ci = yaml(&root.join(".github/workflows/ci.yml"));
    let steps = |job: &str| ci["jobs"][job]["steps"].as_array().unwrap().clone();
    let pattern = steps("budgets")
        .iter()
        .find_map(|step| {
            step["with"]["saved-results-artifacts"]
                .as_str()
                .map(str::to_owned)
        })
        .unwrap();
    let upload = steps("test-linux")
        .into_iter()
        .find(|step| {
            step["with"]["name"]
                .as_str()
                .is_some_and(|name| name.starts_with(pattern.trim_end_matches('*')))
        })
        .unwrap();
    assert!(pattern.ends_with('*'));
    assert_eq!(upload["if"], "always()");
    assert_eq!(
        saved.parent().unwrap(),
        Path::new(
            upload["with"]["path"]
                .as_str()
                .unwrap()
                .trim_end_matches('/')
        )
    );
    let scale = std::fs::read_to_string(root.join("e2e/review-scale/budgets/check-host.mjs"));
    let directory = format!("`../../{}/${{saved}}`", saved.parent().unwrap().display());
    assert!(scale.unwrap().contains(&directory.replace('\\', "/")));
}

#[test]
fn release_workflow_steps_run_bun_only_after_the_job_installs_the_pinned_bun() {
    let root = root();
    let runs_bun = |step: &Value| {
        step["run"].as_str().is_some_and(|script| {
            script
                .split(|c: char| !(c.is_ascii_alphanumeric() || "-_./".contains(c)))
                .any(|word| word == "bun" || word == "bunx")
        })
    };
    let mut checked = BTreeSet::new();
    for name in ["release-plz.yml", "release.yml"] {
        let workflow = yaml(&root.join(".github/workflows").join(name));
        for (id, job) in workflow["jobs"].as_object().unwrap() {
            let steps = job["steps"].as_array().unwrap();
            let Some(first_use) = steps.iter().position(runs_bun) else {
                continue;
            };
            let install = steps
                .iter()
                .position(|step| {
                    step["uses"]
                        .as_str()
                        .is_some_and(|action| action.starts_with("oven-sh/setup-bun@"))
                })
                .unwrap_or_else(|| panic!("{name} job {id} runs bun without installing it"));
            assert!(
                install < first_use,
                "{name} job {id} runs bun in step {first_use}, before step {install} installs it"
            );
            assert!(
                steps[install].get("if").is_none(),
                "{name} job {id} installs bun conditionally"
            );
            assert_eq!(
                steps[install]["with"]["bun-version"], "${{ steps.pins.outputs.bun }}",
                "{name} job {id} installs an unpinned bun"
            );
            let pins = steps.iter().position(|step| step["id"] == "pins");
            assert!(
                pins.is_some_and(|pins| pins < install),
                "{name} job {id} installs bun before reading the pinned tool versions"
            );
            checked.insert(format!("{name}:{id}"));
        }
    }
    assert!(
        checked.contains("release-plz.yml:release-pr"),
        "the release-pr job no longer runs bun; this test holds nothing for it: {checked:?}"
    );
}

fn release_workflow() -> Value {
    yaml(&root().join(".github/workflows/release.yml"))
}

fn steps_of(job: &Value) -> &[Value] {
    job["steps"].as_array().unwrap()
}

fn names(list: &Value) -> BTreeSet<&str> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect()
}

const SHELL_TOOLS: [&str; 2] = ["shellcheck", "shfmt"];

/// Each way a job of `workflow` could reach `just bootstrap` without the shell tools it
/// demands, installed at the versions `.github/ci-tool-versions` pins.
fn shell_tool_faults(workflow: &Value) -> Vec<String> {
    let mut faults = Vec::new();
    for (id, job) in workflow["jobs"].as_object().unwrap() {
        let steps = steps_of(job);
        let Some(bootstrap) = steps.iter().position(bootstraps) else {
            continue;
        };
        let certain =
            |step: &Value| step.get("if").is_none() && step.get("continue-on-error").is_none();
        let pins = steps.iter().position(|step| {
            certain(step)
                && step["id"] == "pins"
                && step["run"]
                    .as_str()
                    .is_some_and(|run| run.contains("< .github/ci-tool-versions |"))
        });
        for tool in SHELL_TOOLS {
            let installs: Vec<(usize, &str)> = steps[..bootstrap]
                .iter()
                .enumerate()
                .filter(|(_, step)| {
                    certain(step)
                        && step["uses"]
                            .as_str()
                            .is_some_and(|action| action.starts_with("taiki-e/install-action@"))
                })
                .filter_map(|(index, step)| Some((index, step["with"]["tool"].as_str()?)))
                .flat_map(|(index, list)| list.split(',').map(move |entry| (index, entry.trim())))
                .filter(|(_, entry)| entry.split('@').next() == Some(tool))
                .collect();
            if installs.is_empty() {
                faults.push(format!("{id} does not install {tool} before bootstrapping"));
            }
            let pinned = format!("{tool}@${{{{ steps.pins.outputs.{tool} }}}}");
            for (index, entry) in installs {
                if entry != pinned {
                    faults.push(format!("{id} installs {entry}, not the shared pin"));
                } else if pins.is_none_or(|pins| pins > index) {
                    faults.push(format!("{id} installs {tool} before reading the pins"));
                }
            }
        }
    }
    faults
}

fn bootstraps(step: &Value) -> bool {
    step["run"]
        .as_str()
        .is_some_and(|run| run.lines().any(|line| line.trim() == "just bootstrap"))
}

// llmlint: ignore-block[tests_mirror_real_usage] Only GitHub-hosted runners execute these workflows, and the warm one only on main after landing, so parsing the committed files is the check that can refuse a pull request; bootstrap_names_each_missing_shell_tool_and_recovers drives the recipe itself.
#[test]
fn every_bootstrapping_job_first_installs_the_pinned_shell_tools() {
    let root = root();
    let pins = std::fs::read_to_string(root.join(".github/ci-tool-versions")).unwrap();
    for tool in SHELL_TOOLS {
        let versions: Vec<_> = pins
            .lines()
            .filter_map(|line| line.strip_prefix(tool)?.strip_prefix('='))
            .collect();
        assert!(
            matches!(versions[..], [version] if !version.is_empty()),
            "{tool} needs one shared pin, not {versions:?}"
        );
    }
    let ci = yaml(&root.join(".github/workflows/ci.yml"));
    let warm = yaml(&root.join(".github/workflows/rust-cache-warm.yml"));
    assert!(
        ci["jobs"]
            .as_object()
            .unwrap()
            .values()
            .any(|job| steps_of(job).iter().any(bootstraps)),
        "no ci.yml job bootstraps; this test holds nothing for it"
    );
    for (id, job) in warm["jobs"].as_object().unwrap() {
        assert!(
            steps_of(job).iter().any(bootstraps),
            "{id} does not bootstrap"
        );
    }
    assert_eq!(shell_tool_faults(&ci), Vec::<String>::new());
    assert_eq!(shell_tool_faults(&warm), Vec::<String>::new());
}

#[test]
fn a_warm_job_without_the_pinned_shell_tools_is_refused() {
    let warm = yaml(&root().join(".github/workflows/rust-cache-warm.yml"));
    for (id, job) in warm["jobs"].as_object().unwrap() {
        let install = steps_of(job)
            .iter()
            .position(|step| {
                step["with"]["tool"]
                    .as_str()
                    .is_some_and(|list| list.contains("shellcheck@"))
            })
            .unwrap();
        let faults_after = |change: &dyn Fn(&mut Vec<Value>)| {
            let mut copy = warm.clone();
            change(copy["jobs"][id]["steps"].as_array_mut().unwrap());
            shell_tool_faults(&copy)
        };
        let missing: Vec<_> = SHELL_TOOLS
            .iter()
            .map(|tool| format!("{id} does not install {tool} before bootstrapping"))
            .collect();

        let removed = faults_after(&|steps| {
            steps.remove(install);
        });
        assert_eq!(removed, missing);

        let late = faults_after(&|steps| {
            let step = steps.remove(install);
            steps.push(step);
        });
        assert_eq!(late, missing);

        let conditional = faults_after(&|steps| steps[install]["if"] = "false".into());
        assert_eq!(conditional, missing);

        let unpinned = faults_after(&|steps| {
            steps[install]["with"]["tool"] =
                "shellcheck@0.10.0,shfmt@${{ steps.pins.outputs.shfmt }}".into();
        });
        assert_eq!(
            unpinned,
            [format!(
                "{id} installs shellcheck@0.10.0, not the shared pin"
            )]
        );

        let unread = faults_after(&|steps| steps.retain(|step| step["id"] != "pins"));
        assert_eq!(
            unread,
            SHELL_TOOLS.map(|tool| format!("{id} installs {tool} before reading the pins"))
        );
    }
}

// llmlint: ignore-end[tests_mirror_real_usage]

#[test]
fn release_tail_budgets_report_on_linux_after_publication_and_block_nothing() {
    let release = release_workflow();
    let jobs = release["jobs"].as_object().unwrap();
    for (id, job) in jobs {
        if job["runs-on"].as_str().unwrap().contains("windows") {
            assert!(
                !job.to_string().contains("onebudgetspec"),
                "{id} runs on Windows, where onebudgetspec's bash is the WSL launcher"
            );
        }
        assert!(
            job.get("needs")
                .is_none_or(|needs| !names(needs).contains("release-tail")),
            "{id} waits on the release-tail report"
        );
    }
    let tail = &jobs["release-tail"];
    assert_eq!(tail["runs-on"], "ubuntu-latest");
    assert_eq!(names(&tail["needs"]), BTreeSet::from(["publish-pypi"]));
    assert_eq!(tail["if"], "github.event_name == 'release'");
    let steps = steps_of(tail);
    let position = |holds: &dyn Fn(&Value) -> bool| steps.iter().position(holds).unwrap();
    let checkout = position(&|step| {
        step["uses"]
            .as_str()
            .is_some_and(|action| action.starts_with("actions/checkout@"))
    });
    assert_eq!(
        steps[checkout]["with"]["ref"],
        "refs/tags/${{ inputs.tag || github.event.release.tag_name }}"
    );
    assert_eq!(steps[checkout]["with"]["fetch-depth"], 0);
    let pins = position(&|step| step["id"] == "pins");
    let install = position(&|step| {
        step["run"]
            .as_str()
            .is_some_and(|run| run.contains("bun add "))
    });
    let add = steps[install]["run"]
        .as_str()
        .unwrap()
        .lines()
        .find(|line| line.trim_start().starts_with("bun add "))
        .unwrap();
    assert!(add.contains(" \"onevcs-cli@$ONEVCS_CLI_VERSION\""));
    assert!(add.contains(" \"@onebudgetspec/cli@$ONEBUDGETSPEC_VERSION\""));
    assert_eq!(
        steps[install]["env"],
        serde_json::json!({
            "ONEVCS_CLI_VERSION": "${{ steps.pins.outputs.onevcs-cli }}",
            "ONEBUDGETSPEC_VERSION": "${{ steps.pins.outputs.onebudgetspec-cli }}",
        })
    );
    let report = position(&|step| {
        step["run"]
            .as_str()
            .is_some_and(|run| run.starts_with("onebudgetspec "))
    });
    assert_eq!(
        steps[report]["run"],
        "onebudgetspec check budgets.yaml --label release-tail"
    );
    assert_eq!(steps[report]["env"]["GH_TOKEN"], "${{ github.token }}");
    assert!(checkout < pins && pins < install && install < report);
    let upload = steps_of(&jobs["publish-pypi"])
        .iter()
        .find(|step| step.get("uses").is_some())
        .unwrap();
    assert_eq!(upload["with"]["password"], "${{ secrets.PYPI_TOKEN }}");
    assert_eq!(upload["with"]["skip-existing"], true);
}

/// What a workflow string holds once GitHub evaluates its `${{ a || b }}` expressions
/// against the named contexts: the first operand that is set, as `||` answers.
fn evaluated(text: &str, context: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("${{") {
        let (expression, tail) = after.split_once("}}").unwrap();
        let value = expression
            .split("||")
            .find_map(|operand| {
                context
                    .iter()
                    .find(|(name, _)| *name == operand.trim())
                    .map(|(_, value)| *value)
            })
            .unwrap_or("");
        out.push_str(before);
        out.push_str(value);
        rest = tail;
    }
    out + rest
}

fn strings<'a>(value: &'a Value, found: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => found.push(text),
        Value::Array(items) => items.iter().for_each(|item| strings(item, found)),
        Value::Object(fields) => fields.values().for_each(|field| strings(field, found)),
        _ => {}
    }
}

#[test]
fn a_dispatch_publishes_the_release_its_tag_input_names() {
    let release = release_workflow();
    assert_eq!(
        release["on"]["release"]["types"],
        serde_json::json!(["published"])
    );
    let input = &release["on"]["workflow_dispatch"]["inputs"]["tag"];
    assert_eq!(input["required"], true);
    assert_eq!(input["type"], "string");
    // A dispatch runs on a branch and carries no release; a release event has no inputs.
    let dispatch = [("inputs.tag", "v1.2.3"), ("github.ref", "refs/heads/main")];
    let published = [
        ("github.event.release.tag_name", "v1.2.3"),
        ("github.ref", "refs/tags/v1.2.3"),
    ];
    let resolves = |text: &str, expected: &str, site: &str| {
        for (event, context) in [("dispatch", &dispatch[..]), ("release", &published[..])] {
            assert_eq!(evaluated(text, context), expected, "{site} under a {event}");
        }
    };
    resolves(
        release["concurrency"]["group"].as_str().unwrap(),
        "release-v1.2.3",
        "the concurrency group",
    );
    for (id, job) in release["jobs"].as_object().unwrap() {
        let steps = steps_of(job);
        let mut checkouts = 0;
        for step in steps {
            let action = step["uses"].as_str().unwrap_or_default();
            if action.starts_with("actions/checkout@") {
                checkouts += 1;
                let reference = step["with"]["ref"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{id} checks out the event's ref, not the tag"));
                resolves(reference, "refs/tags/v1.2.3", &format!("{id}'s checkout"));
            }
            if action.starts_with("softprops/action-gh-release@") {
                let tag = step["with"]["tag_name"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{id} uploads to the event's ref, not the tag"));
                resolves(tag, "v1.2.3", &format!("{id}'s upload"));
            }
        }
        // A build refuses a tag naming no published release before it checks anything out.
        if id.starts_with("build-") {
            let guard = steps[0]["run"].as_str().unwrap();
            assert!(
                guard.starts_with(
                    "[ \"$(gh release view \"$TAG\" --repo \"$REPOSITORY\" --json isDraft --jq .isDraft)\" = false ] || {"
                ) && guard.trim_end().ends_with("exit 1\n}"),
                "{id} builds before requiring the published release: {guard}"
            );
            assert_eq!(steps[0]["env"]["REPOSITORY"], "${{ github.repository }}");
        }
        assert_eq!(
            checkouts,
            usize::from(id != "publish-pypi"),
            "{id} checks the released source out once, and publishing needs none"
        );
        // Every `$TAG` a script reads is the tag, from the job's or the step's environment.
        for step in steps {
            if step["run"].as_str().is_some_and(|run| run.contains("$TAG")) {
                let tag = step["env"]
                    .get("TAG")
                    .or_else(|| job["env"].get("TAG"))
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| panic!("{id} reads a TAG nothing sets"));
                resolves(tag, "v1.2.3", &format!("{id}'s TAG"));
            }
        }
        // No other string reads the event's own ref or tag, which a dispatch lacks.
        let mut found = Vec::new();
        strings(job, &mut found);
        for text in found {
            if text.contains("tag_name }}") || text.contains("github.ref") {
                assert!(
                    evaluated(text, &dispatch).contains("v1.2.3"),
                    "{id} reads a ref a dispatch does not carry: {text}"
                );
            }
        }
    }
}
