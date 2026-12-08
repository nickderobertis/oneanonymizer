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
Plugin manifests are discovered under the directories in `plugins.paths`, then among
the plugins the installed wheel ships, which a configured plugin of the same name replaces.

## Detector plugins

The wheel ships two plugins. `oneanonymizer plugins install presidio stanford` builds
each one's environment with `uv` under `plugins.data_dir`, and `plugins check` starts both.

- `presidio` (277 MB): presidio-analyzer 2.2.366 with no trained model. It labels
  `EMAIL`, `SSN`, `MRN`, `PHONE`, `DATE` and `ADDRESS`, keeping a finding at its label's
  minimum score: `EMAIL` 0.5 (reserved names such as `example.com` and automated senders
  are allowed), `SSN` 0.05, `MRN` 0.4, `PHONE` 0.7, `ADDRESS` 0.6, and `DATE` 0.95, which
  only a date beside a birth word reaches. A step replaces a label's rule with
  `with: {policy: {PHONE: {min: 0.4}}}`.
- `stanford` (1.7 GB): the StanfordAIMI `stanford-deidentifier-base` token classifier at
  revision `661b9c1c717d3165512d440abc3700c386aefab6` on CPU torch. It labels `PATIENT`,
  `HCW`, `HOSPITAL`, `VENDOR`, `DATE`, `ID` and `PHONE` and takes no settings. Installing
  fetches the weights once per machine through the Hugging Face cache and places them in
  the environment; a scan loads them from there, offline.

Each catches what the other misses: Presidio street addresses and phones in segment and
tabular formats, the model names, member, subscriber and policy numbers. The wheel
installs the recommended workflow, Presidio first and the model on the text with
Presidio's findings masked, beside the repository's private terms:

```sh
oneanonymizer scan --workflow "$VIRTUAL_ENV/share/oneanonymizer/workflows/clinical.yaml" \
  --known-values known.txt export/
```

The path is `<environment prefix>/share/oneanonymizer/workflows/clinical.yaml`. Scan
files or a directory with it: the model reads a whole file at once, and finds less in the
single lines `--git-diff` hands it. The model misses most names written as separate
components (HL7, X12, C-CDA, FHIR), so give every real value a session read through
`--known-values` or `--replacement-map`: no policy or ignore silences those. Both
detectors flag harmless codes in healthcare data (NPIs, NDC codes, EINs, service dates);
review those into the ignore file, and let `ignores sync` write an anonymizer's fakes.
From a source build, point `plugins.paths` at this repository's `plugins/` directory.

The [contract and annotated examples](docs/contract.md) describe workflow schema 1
and plugin protocol 1. Exit 0 means clean, 1 findings, and 2 an error.

## Development

Develop with `just bootstrap`, `just check`, and `just test-e2e`. Nx separates the
SDK, CLI and core fixture suite from each plugin's own suite (`e2e/presidio`,
`e2e/stanford`), the combined workflow suite (`e2e/workflows`) and the wheel suite
(`e2e/wheel`), so a change to one plugin installs and tests only that plugin and what
combines it. `testdata/` generates every export they scan; all identifiers are synthetic.

## Releasing

Release-plz versions both crates; maturin packages the CLI as native binary wheels
carrying both plugins and `workflows/clinical.yaml`. Publication stays dormant until a
person performs these three steps, before the first release:

1. Register the PyPI trusted publisher for `oneanonymizer-cli` (this repository, workflow
   `release.yml`, environment `pypi`), then set the repository variable
   `PYPI_TRUSTED_PUBLISHER_READY` to `true`.
2. Set the `RELEASE_PLZ_TOKEN` secret, a token that can open and merge the release pull
   request.
3. Set the `CARGO_REGISTRY_TOKEN` secret, a crates.io token that can publish both crates.
