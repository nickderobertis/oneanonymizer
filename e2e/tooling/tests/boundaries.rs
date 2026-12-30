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
        "plugins/presidio/project.json",
        "plugins/stanford/project.json",
        "workflows/project.json",
        "testdata/project.json",
        "e2e/presidio/project.json",
        "e2e/stanford/project.json",
        "e2e/workflows/project.json",
        "e2e/wheel/project.json",
        "e2e/review-scale/project.json",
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
        ("domain:plugin-presidio", vec![]),
        ("domain:plugin-stanford", vec![]),
        ("domain:workflows", vec![]),
        ("domain:testdata", vec![]),
        // A plugin's suite reaches its own plugin and never the other one.
        (
            "domain:presidio-e2e",
            vec!["domain:cli", "domain:plugin-presidio", "domain:testdata"],
        ),
        (
            "domain:stanford-e2e",
            vec!["domain:cli", "domain:plugin-stanford", "domain:testdata"],
        ),
        (
            "domain:e2e-workflows",
            vec![
                "domain:cli",
                "domain:plugin-presidio",
                "domain:plugin-stanford",
                "domain:workflows",
                "domain:testdata",
            ],
        ),
        (
            "domain:wheel-e2e",
            vec![
                "domain:cli",
                "domain:plugin-presidio",
                "domain:plugin-stanford",
                "domain:workflows",
                "domain:testdata",
            ],
        ),
        ("domain:review-scale-e2e", vec!["domain:cli"]),
        (
            "domain:workspace",
            vec![
                "domain:sdk",
                "domain:cli",
                "domain:core-e2e",
                "domain:tooling",
                "domain:packaging-e2e",
                "domain:tooling-e2e",
                "domain:plugin-presidio",
                "domain:plugin-stanford",
                "domain:workflows",
                "domain:testdata",
                "domain:presidio-e2e",
                "domain:stanford-e2e",
                "domain:e2e-workflows",
                "domain:wheel-e2e",
                "domain:review-scale-e2e",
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
