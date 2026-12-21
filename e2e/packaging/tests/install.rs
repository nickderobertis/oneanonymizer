#[path = "../../support/bash.rs"]
mod bash;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            copy(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::copy(from, to).unwrap();
    }
}

#[test]
fn release_wheel_installs_and_both_crates_package_from_a_copied_source_tree() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for path in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo",
        "pyproject.toml",
        "README.md",
        "LICENSE",
        "crates",
        "e2e",
        "plugins",
        "workflows",
    ] {
        copy(&source.join(path), &root.join(path));
    }
    // Exercise Windows checkout line endings on every platform.
    let manifest_path = root.join("Cargo.toml");
    let manifest = std::fs::read_to_string(&manifest_path).unwrap();
    std::fs::write(
        &manifest_path,
        manifest.replace("\r\n", "\n").replace('\n', "\r\n"),
    )
    .unwrap();
    std::fs::create_dir(root.join("scripts")).unwrap();
    copy(
        &source.join("scripts/release.sh"),
        &root.join("scripts/release.sh"),
    );
    let run = |program: &str, args: &[&str]| {
        let mut cmd = if program == "bash" {
            bash::command().unwrap()
        } else {
            Command::new(program)
        };
        cmd.current_dir(root).args(args);
        for key in [
            "CARGO_MANIFEST_PATH",
            "CARGO_MANIFEST_DIR",
            "CARGO_TARGET_DIR",
            "RUSTFLAGS",
            "RUSTDOCFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "LLVM_PROFILE_FILE",
        ] {
            cmd.env_remove(key);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    };
    let metadata = run("cargo", &["metadata", "--no-deps", "--format-version", "1"]);
    let metadata: serde_json::Value = serde_json::from_slice(&metadata.stdout).unwrap();
    let version = |name: &str| {
        metadata["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap()["version"]
            .as_str()
            .unwrap()
    };
    let out = run("bash", &["scripts/release.sh", "build-ci", "build"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains(&format!(
        "oneanonymizer-cli {}",
        version("oneanonymizer-cli")
    )));
    let installed = root.join(if cfg!(windows) {
        "dist/smoke/Scripts/oneanonymizer.exe"
    } else {
        "dist/smoke/bin/oneanonymizer"
    });
    let out = run(installed.to_str().unwrap(), &["scan", "--format", "json"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("summary"));
    std::fs::create_dir(root.join("dist/downloaded")).unwrap();
    for file in std::fs::read_dir(root.join("dist")).unwrap() {
        let file = file.unwrap();
        if file.path().extension().is_some_and(|e| e == "whl") {
            std::fs::copy(
                file.path(),
                root.join("dist/downloaded").join(file.file_name()),
            )
            .unwrap();
        }
    }
    run(
        "python3",
        &[
            "-c",
            r#"
from pathlib import Path
import zipfile, sys
wheels = Path('dist/downloaded')
wheel = next(wheels.glob('*.whl'))
platform = 'manylinux_2_39_aarch64' if sys.platform == 'win32' else 'win_amd64'
other = wheels / (wheel.name.rsplit('-', 1)[0] + '-' + platform + '.whl')
with zipfile.ZipFile(wheel) as src, zipfile.ZipFile(other, 'w') as dst:
    for name in src.namelist():
        data = src.read(name)
        if name.endswith('/WHEEL'):
            data = b'\n'.join((b'Tag: py3-none-' + platform.encode()) if line.startswith(b'Tag:') else line for line in data.split(b'\n'))
        dst.writestr(name, data)
"#,
        ],
    );
    run("bash", &["scripts/release.sh", "build-ci", "verify"]);
    let wheel = std::fs::read_dir(root.join("dist"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "whl"))
        .unwrap();
    let downloaded = root
        .join("dist/downloaded")
        .join(wheel.file_name().unwrap());
    run(
        "python3",
        &[
            "-c",
            r#"
from pathlib import Path
import zipfile
wheel = next(Path('dist').glob('*.whl'))
target = Path('dist/downloaded') / wheel.name
with zipfile.ZipFile(wheel) as src, zipfile.ZipFile(target, 'w') as dst:
    for info in src.infolist():
        data = src.read(info.filename)
        if '.data/scripts/' in info.filename:
            data = b'#!/bin/sh\necho broken-fixture >&2\nexit 7\n'
        dst.writestr(info, data)
"#,
        ],
    );
    let failed = bash::command()
        .unwrap()
        .current_dir(root)
        .args(["scripts/release.sh", "build-ci", "verify"])
        .env_remove("CARGO_MANIFEST_PATH")
        .env_remove("CARGO_MANIFEST_DIR")
        .output()
        .unwrap();
    assert_eq!(
        failed.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&failed.stderr)
    );
    assert!(String::from_utf8_lossy(&failed.stderr).contains("installed CLI failed"));
    std::fs::copy(wheel, downloaded).unwrap();
    run("bash", &["scripts/release.sh", "build-ci", "verify"]);
    std::fs::rename(root.join("Cargo.toml"), root.join("Cargo.toml.saved")).unwrap();
    let missing = bash::command()
        .unwrap()
        .current_dir(root)
        .args(["scripts/release.sh", "build-ci", "verify"])
        .env_remove("CARGO_MANIFEST_PATH")
        .env_remove("CARGO_MANIFEST_DIR")
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&missing.stderr)
            .contains("cannot resolve the CLI manifest version")
    );
    std::fs::rename(root.join("Cargo.toml.saved"), root.join("Cargo.toml")).unwrap();
    let cli_manifest = root.join("Cargo.toml");
    let manifest = std::fs::read_to_string(&cli_manifest).unwrap();
    let original_lock = std::fs::read(root.join("Cargo.lock")).unwrap();
    let (workspace_manifest, package_manifest) = manifest.split_once("[package]").unwrap();
    // Another patch of the same minor, so the workspace's own requirements still accept it.
    let current = version("oneanonymizer-cli");
    let (minor, _) = current.rsplit_once('.').unwrap();
    let changed_package = package_manifest.replacen(
        &format!("\nversion = \"{current}\""),
        &format!("\nversion = \"{minor}.99\""),
        1,
    );
    let changed = format!("{workspace_manifest}[package]{changed_package}");
    assert_ne!(changed, manifest);
    std::fs::write(&cli_manifest, changed).unwrap();
    run("cargo", &["metadata", "--no-deps", "--format-version", "1"]);
    let out = bash::command()
        .unwrap()
        .current_dir(root)
        .args(["scripts/release.sh", "build-ci", "verify"])
        .env_remove("CARGO_MANIFEST_PATH")
        .env_remove("CARGO_MANIFEST_DIR")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("differs from expected"));
    assert_eq!(
        std::fs::read(root.join("Cargo.lock")).unwrap(),
        original_lock
    );
    for job in ["build-ci", "publish"] {
        let locked = bash::command()
            .unwrap()
            .current_dir(root)
            .args(["scripts/release.sh", job, "build"])
            .env_remove("CARGO_MANIFEST_PATH")
            .env_remove("CARGO_MANIFEST_DIR")
            .output()
            .unwrap();
        assert!(!locked.status.success());
        let error = String::from_utf8_lossy(&locked.stderr);
        assert!(error.contains("locked"), "{error}");
        assert!(error.contains("Next: repair"), "{error}");
    }

    std::fs::write(&cli_manifest, manifest).unwrap();
    run("cargo", &["metadata", "--no-deps", "--format-version", "1"]);

    run("bash", &["scripts/release.sh", "publish", "build"]);

    assert!(
        root.join(format!(
            "target/package/oneanonymizer-{}.crate",
            version("oneanonymizer")
        ))
        .is_file()
    );
    assert!(
        root.join(format!(
            "target/package/oneanonymizer-cli-{}.crate",
            version("oneanonymizer-cli")
        ))
        .is_file()
    );
}
