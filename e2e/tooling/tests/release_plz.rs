//! Exercise the release planner without registry credentials or remote writes.
#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;

fn run(directory: &Path, program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program)
        .args(arguments)
        .current_dir(directory)
        .env_remove("GIT_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("GH_TOKEN")
        .output()
        .unwrap_or_else(|error| panic!("{program}: {error}"));
    assert!(
        output.status.success(),
        "{program} {arguments:?}: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn write(root: &Path, path: &str, contents: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

#[test]
fn bundled_plugin_history_releases_only_the_cli() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pins = std::fs::read_to_string(root.join(".github/ci-tool-versions")).unwrap();
    let pin = pins
        .lines()
        .find_map(|line| line.strip_prefix("release-plz="))
        .unwrap();
    assert_eq!(
        run(&root, "release-plz", &["--version"]).trim(),
        format!("release-plz {pin}")
    );

    // Keep actual package boundaries, includes, versions, dependencies and release
    // rules. Tiny sources avoid copying unrelated product implementations.
    let scratch = tempfile::tempdir().unwrap();
    let repo = scratch.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let workspace: toml::Value = toml::from_str(&manifest).unwrap();
    for file in ["Cargo.toml", "Cargo.lock", "release-plz.toml"] {
        std::fs::copy(root.join(file), repo.join(file)).unwrap();
    }
    for member in workspace["workspace"]["members"].as_array().unwrap() {
        let member = member.as_str().unwrap();
        write(
            &repo,
            &format!("{member}/Cargo.toml"),
            &std::fs::read_to_string(root.join(member).join("Cargo.toml")).unwrap(),
        );
        write(
            &repo,
            &format!("{member}/src/lib.rs"),
            "pub fn fixture() {}\n",
        );
    }
    write(
        &repo,
        "crates/oneanonymizer-cli/src/main.rs",
        "fn main() {}\n",
    );
    write(
        &repo,
        "crates/oneanonymizer-cli/src/lib.rs",
        "pub fn fixture() {}\n",
    );
    for plugin in ["presidio", "stanford"] {
        write(
            &repo,
            &format!("plugins/{plugin}/adapter.py"),
            "# baseline\n",
        );
    }
    run(&repo, "git", &["init", "-b", "main"]);
    run(
        &repo,
        "git",
        &["config", "user.email", "fixture@example.invalid"],
    );
    run(&repo, "git", &["config", "user.name", "Release fixture"]);
    run(&repo, "git", &["add", "."]);
    run(&repo, "git", &["commit", "-m", "chore: released baseline"]);
    let sdk_version = workspace["workspace"]["package"]["version"]
        .as_str()
        .unwrap();
    let cli_version = workspace["package"]["version"].as_str().unwrap();
    run(&repo, "git", &["tag", &format!("v{cli_version}")]);
    run(
        &repo,
        "git",
        &["tag", &format!("oneanonymizer-v{sdk_version}")],
    );
    let registry = scratch.path().join("released");
    run(
        scratch.path(),
        "git",
        &["clone", repo.to_str().unwrap(), registry.to_str().unwrap()],
    );
    let registry_manifest = registry.join("Cargo.toml");
    let baseline = run(&repo, "git", &["rev-parse", "HEAD"]);

    // Either bundled detector must release, but an unrelated unreleased package
    // must not. Reset also removes the preceding proposal's changelog.
    for path in [
        "plugins/presidio/adapter.py",
        "plugins/stanford/adapter.py",
        "e2e/core/src/lib.rs",
    ] {
        run(&repo, "git", &["reset", "--hard", baseline.trim()]);
        run(&repo, "git", &["clean", "-fd"]);
        write(&repo, path, "// changed fixture\n");
        run(&repo, "git", &["add", path]);
        run(
            &repo,
            "git",
            &["commit", "-m", "fix: handle long detector input"],
        );
        run(
            &repo,
            "release-plz",
            &[
                "update",
                "--registry-manifest-path",
                registry_manifest.to_str().unwrap(),
                "--repo-url",
                "https://github.com/example/release-fixture",
            ],
        );
        let metadata: serde_json::Value = serde_json::from_str(&run(
            &repo,
            "cargo",
            &["metadata", "--no-deps", "--format-version", "1"],
        ))
        .unwrap();
        for name in ["oneanonymizer-cli", "oneanonymizer"] {
            let package = metadata["packages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|package| package["name"] == name)
                .unwrap();
            assert_eq!(
                package["version"]
                    != if name == "oneanonymizer-cli" {
                        cli_version
                    } else {
                        sdk_version
                    },
                name == "oneanonymizer-cli" && path.starts_with("plugins/"),
                "{path}: {name}"
            );
        }
        if path.starts_with("plugins/") {
            let changelog = std::fs::read_to_string(repo.join("CHANGELOG.md")).unwrap();
            assert!(
                changelog.contains("handle long detector input"),
                "{changelog}"
            );
        } else {
            assert!(!repo.join("CHANGELOG.md").exists());
            assert!(run(&repo, "git", &["diff", "--name-only"]).is_empty());
        }
    }
}
