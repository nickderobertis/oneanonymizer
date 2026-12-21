//! The release probe, run as another repository runs it: found through `release-targets.toml`,
//! started from the repository root with only `PATH` and `HOME`, against a local registry.
#[path = "../../support/bash.rs"]
mod bash;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::PathBuf,
    process::Output,
    sync::{Arc, Mutex},
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// What each request path answers: a status and a body.
type Routes = Arc<Mutex<BTreeMap<String, (u16, String)>>>;

/// A loopback HTTP server standing in for crates.io and PyPI, answering 404 to unknown paths.
fn registry() -> (String, Routes, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let routes: Routes = Arc::default();
    let requests: Arc<Mutex<Vec<String>>> = Arc::default();
    let (served, seen) = (routes.clone(), requests.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            let path = request
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_owned();
            let mut header = String::new();
            while reader.read_line(&mut header).unwrap() > 2 {
                header.clear();
            }
            seen.lock().unwrap().push(path.clone());
            let (status, body) = served
                .lock()
                .unwrap()
                .get(&path)
                .cloned()
                .unwrap_or((404, "{\"errors\":[{\"detail\":\"Not Found\"}]}".into()));
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (address, routes, requests)
}

/// The probe `release-targets.toml` names, and the target ids it declares.
fn declaration() -> (String, Vec<String>) {
    let declaration: toml::Value =
        toml::from_str(&std::fs::read_to_string(root().join("release-targets.toml")).unwrap())
            .unwrap();
    let ids = declaration["target"]
        .as_array()
        .unwrap()
        .iter()
        .map(|target| target["id"].as_str().unwrap().to_owned())
        .collect();
    (declaration["probe"].as_str().unwrap().to_owned(), ids)
}

fn probe(script: &str, id: &str, registry: &str) -> Output {
    run(script, &[id], registry, &std::env::var_os("PATH").unwrap())
}

fn run(script: &str, args: &[&str], registry: &str, path: &std::ffi::OsStr) -> Output {
    run_with(script, args, registry, path, &[])
}

fn run_with(
    script: &str,
    args: &[&str],
    registry: &str,
    path: &std::ffi::OsStr,
    extra: &[(&str, &std::ffi::OsStr)],
) -> Output {
    let mut command = bash::command().unwrap();
    command
        .current_dir(root())
        .env_clear()
        .arg(script)
        .args(args)
        .env("PATH", path)
        .env("HOME", std::env::temp_dir())
        .env(
            "RELEASE_PROBE_CRATES_API",
            format!("{registry}/api/v1/crates"),
        )
        .env("RELEASE_PROBE_PYPI_API", format!("{registry}/pypi"));
    for key in ["SYSTEMROOT", "USERPROFILE"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command.envs(extra.iter().copied());
    command.output().unwrap()
}

fn route(id: &str) -> String {
    match id.split_once(':').unwrap() {
        ("crate", name) => format!("/api/v1/crates/{name}"),
        ("pypi", name) => format!("/pypi/{name}/json"),
        (registry, _) => panic!("no stand-in for registry {registry}"),
    }
}

fn document(id: &str, version: &str) -> String {
    if id.starts_with("crate:") {
        format!(
            r#"{{"crate":{{"id":"{id}","max_stable_version":"{version}","newest_version":"{version}-rc.1"}},"versions":[{{"num":"{version}"}}]}}"#
        )
    } else {
        format!(
            r#"{{"info":{{"name":"{id}","version":"{version}","requires_python":">=3.9"}},"urls":[{{"python_version":"py3"}}]}}"#
        )
    }
}

#[test]
fn each_declared_target_reports_its_version_no_release_or_an_unanswered_failure() {
    let (script, ids) = declaration();
    assert_eq!(
        ids,
        [
            "crate:oneanonymizer",
            "crate:oneanonymizer-cli",
            "pypi:oneanonymizer-cli"
        ]
    );
    let (address, routes, requests) = registry();
    for (index, id) in ids.iter().enumerate() {
        let version = format!("0.{index}.7");
        routes
            .lock()
            .unwrap()
            .insert(route(id), (200, document(id, &version)));
        let output = probe(&script, id, &address);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("{version}\n")
        );

        routes.lock().unwrap().remove(&route(id));
        let output = probe(&script, id, &address);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");

        routes
            .lock()
            .unwrap()
            .insert(route(id), (503, "unavailable".into()));
        let output = probe(&script, id, &address);
        assert_ne!(output.status.code(), Some(0), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("HTTP 503"), "{stderr}");

        for (body, reason) in [
            (
                "{\"unexpected\":true}".to_owned(),
                "without one readable version",
            ),
            (
                format!("[{}]", document(id, &version)),
                "other than one JSON object",
            ),
            (document(id, "latest"), "malformed version 'latest'"),
        ] {
            routes.lock().unwrap().insert(route(id), (200, body));
            let output = probe(&script, id, &address);
            assert_eq!(output.status.code(), Some(3), "{output:?}");
            assert!(output.stdout.is_empty(), "{output:?}");
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(stderr.contains(reason), "{stderr}");
        }
    }
    // A version key given twice is no one readable version.
    let pypi = &ids[2];
    routes.lock().unwrap().insert(
        route(pypi),
        (
            200,
            r#"{"info":{"version":"1.0.0"},"other":{"version":"2.0.0"}}"#.into(),
        ),
    );
    let output = probe(&script, pypi, &address);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("without one readable version")
    );

    // A crate with no stable release reports its newest prerelease.
    let crate_id = &ids[0];
    routes.lock().unwrap().insert(
        route(crate_id),
        (
            200,
            r#"{"crate":{"max_stable_version":null,"newest_version":"0.9.0-rc.1"}}"#.into(),
        ),
    );
    let output = probe(&script, crate_id, &address);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "0.9.0-rc.1\n");
    let before = requests.lock().unwrap().len();
    let output = probe(&script, "crate:not-declared-here", &address);
    assert_ne!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("not a target")
    );
    assert_eq!(
        requests.lock().unwrap().len(),
        before,
        "an undeclared id reached a registry"
    );
}

#[test]
fn an_unreachable_registry_is_not_answered_rather_than_unreleased() {
    let (script, ids) = declaration();
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let output = probe(&script, &ids[0], &address);
    assert_ne!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("could not reach")
    );
}

#[test]
fn a_misused_or_misplaced_probe_answers_nothing_and_says_why() {
    let (script, ids) = declaration();
    let (address, _, requests) = registry();
    let path = std::env::var_os("PATH").unwrap();
    for args in [vec![], vec![ids[0].as_str(), ids[1].as_str()]] {
        let output = run(&script, &args, &address, &path);
        assert_eq!(output.status.code(), Some(3), "{output:?}");
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("takes exactly one target id"), "{stderr}");
    }

    // A copy of the probe with no declaration beside it cannot say what it may probe.
    let away = tempfile::tempdir().unwrap();
    std::fs::create_dir(away.path().join("scripts")).unwrap();
    let copy = away.path().join(&script);
    std::fs::copy(root().join(&script), &copy).unwrap();
    let output = run(copy.to_str().unwrap(), &[&ids[0]], &address, &path);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("no release-targets.toml"), "{stderr}");
    assert!(
        requests.lock().unwrap().is_empty(),
        "a misuse reached a registry"
    );
}

/// Every tool the probe needs except curl, linked into one directory to serve as PATH.
#[cfg(unix)]
#[test]
fn a_host_without_curl_is_not_answered() {
    let (script, ids) = declaration();
    let tools = tempfile::tempdir().unwrap();
    for tool in [
        "bash", "dirname", "grep", "sed", "paste", "mktemp", "rm", "tr",
    ] {
        let found = std::process::Command::new("sh")
            .args(["-c", &format!("command -v {tool}")])
            .output()
            .unwrap();
        let found = String::from_utf8(found.stdout).unwrap();
        std::os::unix::fs::symlink(found.trim(), tools.path().join(tool)).unwrap();
    }
    let (address, _, requests) = registry();
    let output = run(&script, &[&ids[0]], &address, tools.path().as_os_str());
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("no 'curl' on PATH"), "{stderr}");
    assert!(requests.lock().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn a_host_with_no_writable_temporary_directory_is_not_answered() {
    let (script, ids) = declaration();
    let (address, _, requests) = registry();
    let missing = tempfile::tempdir().unwrap().path().join("gone");
    let output = run_with(
        &script,
        &[&ids[0]],
        &address,
        &std::env::var_os("PATH").unwrap(),
        &[("TMPDIR", missing.as_os_str())],
    );
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("could not create a temporary file"),
        "{stderr}"
    );
    assert!(
        stderr.contains("ACTION: make TMPDIR a writable directory"),
        "{stderr}"
    );
    assert!(requests.lock().unwrap().is_empty());
}

#[test]
fn a_curl_configuration_under_home_does_not_change_the_answer() {
    let (script, ids) = declaration();
    let (address, _, _) = registry();
    let home = tempfile::tempdir().unwrap();
    // `fail` would make curl exit nonzero on a 404, which must stay "no release yet".
    std::fs::write(home.path().join(".curlrc"), "fail\n").unwrap();
    let output = run_with(
        &script,
        &[&ids[0]],
        &address,
        &std::env::var_os("PATH").unwrap(),
        &[("HOME", home.path().as_os_str())],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
}
