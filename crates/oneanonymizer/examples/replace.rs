use oneanonymizer::{ReplaceInput, ReplaceOptions, config_show, fakes, replace};
use std::{collections::BTreeMap, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(".");
    let settings = config_show(root, &BTreeMap::new())?;
    let result = replace(
        root,
        &settings,
        &ReplaceOptions {
            workflow: "workflow.yaml".into(),
            replacement_map: Some("map.json".into()),
            input: ReplaceInput::Paths(vec!["notes".into()]),
            known_values: Vec::new(),
        },
    )?;
    for left in &result.findings {
        println!(
            "{}: {} ({})",
            left.finding.label,
            left.finding.value,
            left.message()
        );
    }
    println!(
        "{} fake(s) in the map",
        fakes(root, Path::new("map.json"))?.len()
    );
    std::process::exit(result.exit_code());
}
