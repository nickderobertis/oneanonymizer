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
    let mut command = bash::command().unwrap();
    command
        .current_dir(root())
        .env_clear()
        .arg(script)
        .arg(id)
        .env("PATH", std::env::var_os("PATH").unwrap())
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

        routes
            .lock()
            .unwrap()
            .insert(route(id), (200, "{\"unexpected\":true}".into()));
        let output = probe(&script, id, &address);
        assert_ne!(output.status.code(), Some(0), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
    }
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
