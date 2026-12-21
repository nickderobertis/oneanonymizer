use oneanonymizer::{Input, ScanOptions, config_show, scan};
use std::{collections::BTreeMap, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(".");
    let settings = config_show(root, &BTreeMap::new())?;
    let options = ScanOptions {
        workflow: Some("workflow.yaml".into()),
        ..Default::default()
    };
    let result = scan(
        root,
        &settings,
        &[Input {
            source: "<stdin>".into(),
            text: "synthetic example".into(),
            line: None,
        }],
        &options,
    )?;
    for finding in &result.findings {
        println!("{}: {}", finding.label, finding.value);
    }
    std::process::exit(result.exit_code());
}
