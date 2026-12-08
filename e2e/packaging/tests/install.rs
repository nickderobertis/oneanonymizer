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
fn release_wheel_installs_and_both_crates_package_from_a_fresh_clone() {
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
    ] {
        copy(&source.join(path), &root.join(path));
    }
    std::fs::create_dir(root.join("scripts")).unwrap();
    copy(
        &source.join("scripts/release.sh"),
        &root.join("scripts/release.sh"),
    );
    let run = |program: &str, args: &[&str]| {
        let mut cmd = Command::new(program);
        cmd.current_dir(root).args(args);
        for key in [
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
    let out = run(
        "bash",
        &["scripts/release.sh", "build-ci", "build", "--tag", "local"],
    );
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
    run(
        "cargo",
        &[
            "package",
            "--workspace",
            "--exclude",
            "oneanonymizer-core-e2e",
            "--exclude",
            "oneanonymizer-packaging-e2e",
            "--locked",
        ],
    );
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
