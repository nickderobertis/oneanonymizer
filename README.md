# oneanonymizer

A Rust SDK and CLI for finding identifying values in text with a declared detector graph.

Install with `pip install oneanonymizer-cli` once published. To install a downloaded release wheel offline, run `uv pip install --no-index --find-links path/to/downloaded-wheels oneanonymizer-cli` in a Python environment. Or build from source:
`cargo install --path crates/oneanonymizer-cli`. The installed command is `oneanonymizer`.

```sh
oneanonymizer scan --workflow workflow.yaml file.txt
oneanonymizer scan --workflow workflow.yaml --git-diff main
oneanonymizer scan --workflow workflow.yaml --json document.json --format json
oneanonymizer plugins install presidio stanford
oneanonymizer config show
oneanonymizer schema
```

Rust consumers can add the SDK with `cargo add oneanonymizer`. Resolve settings
from the scanned repository root, then pass inputs and scan options to the public API:

```rust
use oneanonymizer::{Input, ScanOptions, config_show, scan};
use std::{collections::BTreeMap, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(".");
    let settings = config_show(root, &BTreeMap::new())?;
    let options = ScanOptions {
        workflow: Some("workflow.yaml".into()),
        ..Default::default()
    };
    let result = scan(root, &settings, &[Input {
        source: "<stdin>".into(),
        text: "synthetic example".into(),
        line: None,
    }], &options)?;
    for finding in &result.findings {
        println!("{}: {}", finding.label, finding.value);
    }
    std::process::exit(result.exit_code());
}
```

Declare independent steps to run in parallel, or `needs` to mask prior findings.
Built-ins `patterns`, `known-values` and `privateterms` require no installation.
Plugin manifests are discovered under the directories in `plugins.paths`.
Detector plugins ship separately; this core ships only its offline test fixture.

The [contract and annotated examples](docs/contract.md) describe workflow schema 1
and plugin protocol 1. Exit 0 means clean, 1 findings, and 2 an error.

Develop with `just bootstrap`, `just check`, and `just test-e2e`. Nx separates the
SDK, CLI and core fixture suite so real detector environments are never needed
for core tests. All test identifiers are synthetic.

Release-plz versions both crates; maturin packages the CLI as native binary wheels.
PyPI publication remains disabled until a person registers its trusted publisher.
