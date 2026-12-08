use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf};

#[test]
fn nx_projects_enforce_the_declared_dependency_boundaries() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let files = [
        "project.json",
        "crates/oneanonymizer/project.json",
        "crates/oneanonymizer-cli/project.json",
        "e2e/core/project.json",
        "scripts/project.json",
        "e2e/packaging/project.json",
        "e2e/tooling/project.json",
        ".github/reporting/project.json",
    ];
    let projects: Vec<Value> = files
        .iter()
        .map(|file| serde_json::from_slice(&std::fs::read(root.join(file)).unwrap()).unwrap())
        .collect();
    let tags: BTreeMap<_, _> = projects
        .iter()
        .map(|p| (p["name"].as_str().unwrap(), p["tags"][0].as_str().unwrap()))
        .collect();
    let allowed = BTreeMap::from([
        ("domain:sdk", vec![]),
        ("domain:cli", vec!["domain:sdk"]),
        (
            "domain:core-e2e",
            vec!["domain:sdk", "domain:cli", "domain:tooling"],
        ),
        ("domain:tooling", vec![]),
        ("domain:tooling-e2e", vec!["domain:tooling"]),
        (
            "domain:packaging-e2e",
            vec!["domain:cli", "domain:sdk", "domain:tooling"],
        ),
        ("domain:reporting", vec![]),
        (
            "domain:workspace",
            vec![
                "domain:sdk",
                "domain:cli",
                "domain:core-e2e",
                "domain:tooling",
                "domain:packaging-e2e",
                "domain:tooling-e2e",
            ],
        ),
    ]);
    for project in &projects {
        let tag = project["tags"][0].as_str().unwrap();
        let permitted = &allowed[tag];
        for dependency in project["implicitDependencies"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let name = dependency.as_str().unwrap();
            assert!(
                permitted.contains(&tags[name]),
                "{} may not depend on {name}",
                project["name"]
            );
        }
    }
}
