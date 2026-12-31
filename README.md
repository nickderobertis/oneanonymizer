# oneanonymizer

A Rust SDK and CLI for finding identifying values in text with a declared detector graph.

Install with `pip install oneanonymizer-cli` once published. To install a downloaded release wheel offline, run `uv pip install --no-index --find-links path/to/downloaded-wheels oneanonymizer-cli` in a Python environment. Or build from source:
`cargo install --path .`. The installed command is `oneanonymizer`.

```sh
oneanonymizer scan --workflow workflow.yaml file.txt
oneanonymizer scan --workflow workflow.yaml --git-diff main
oneanonymizer scan --workflow workflow.yaml --json document.json --format json
oneanonymizer replace --workflow workflow.yaml --replacement-map map.json notes/
oneanonymizer replace --workflow workflow.yaml --replacement-map map.json --git-diff main --include-untracked
oneanonymizer replace --workflow calls.yaml --known-values known.txt --replacement-map map.json calls/
oneanonymizer fakes --replacement-map map.json
oneanonymizer review start --git-range main..HEAD --record review.jsonl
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
```

`replace` rewrites each finding in place by its label's rule in the workflow's `replace:`
map: a fake `name`, `date`, `phone`, `digits` or `email` written in the original's form, a fresh
text of a bounded `pattern`, a `token`, `remove` or `keep`. It then scans the rewritten
text, recording each real value's fake in the replacement map so the next run reuses it.
It exits 0 when nothing is left, 1 when a finding remains, each with its reason, and 2 on
an error, with nothing written. `--format json --list-replacements` also lists each value it
replaced, with its fake and what found it. The SDK does the same:

```rust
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
```

Declare independent steps to run in parallel, or `needs` to mask prior findings.
Built-ins `patterns`, `known-values`, `privateterms`, `fields` (JSON and YAML values by
path) and `script` (a command speaking plugin protocol 1) require no installation.
A `known-values` step can check its own list, and only as whole words: `with: {file:
fragments.txt, whole_words: true}` finds `id` alone and not in `valid`.
Plugin manifests are discovered under the directories in `plugins.paths`, then among
the plugins the installed wheel ships, which a configured plugin of the same name replaces.

## Call transcripts

In a speech-to-text transcript of a call, identifying values arrive said aloud. The
built-in `spoken` step finds them with no known value, and takes no settings:

| Label | What it finds |
| --- | --- |
| `SPOKEN_DATE` | `March fifth, nineteen eighty`, `the fifth of March, two thousand ten`, or month first digit by digit: `oh three oh five nineteen eighty`, `oh three oh five one nine eight oh`, `three five eighty` |
| `SPOKEN_PHONE` | seven or ten spoken digits, or eleven starting with one, one by one or grouped: `four one five, five fifty-five, double one, two three` |
| `SPOKEN_IDENTIFIER` | any other spoken run of six to fifteen digits: member, policy and account numbers |
| `SPELLED_OUT` | three or more single letters said one after another: `d e s m o n d` |
| `SPOKEN_EMAIL` | words, `at`, then words joined by `dot` ending in a domain ending such as `com`, `net`, `org` or `edu`: `j smith at example dot com` |

Numbers in ordinary speech stay as they are: "two appointments", "at three thirty",
"room four", as do a single letter ("plan b") and `at` outside an address ("at the
office"). Turn the step on, with a rule for each label:

```yaml
schema_version: 1
steps:
  said:
    uses: spoken
replace:
  SPOKEN_DATE: {with: date}
  SPOKEN_PHONE: {with: phone}
  SPOKEN_IDENTIFIER: {with: digits}
  SPELLED_OUT: {with: name}
  SPOKEN_EMAIL: {with: email}
```

Each fake is said the way its original is: a date digit by digit stays digit by digit, a
grouped number keeps its groups where its digits allow, a spelled word is a fake word
spelled out, and an address said aloud stays said aloud. A known value, through
`--known-values` or the map, is also found in these spoken forms, and `replace
--known-values` gives each one found a fake of its kind, recorded in the map.

## Reading a whole history

A scan finds what its rules and models know. For a history that must hold no real value,
`review` lets people or agents read all the text of a git range in portions, stop and go on,
and prove afterwards that nothing was left unread:

```sh
oneanonymizer review start --git-range main..HEAD --record review.jsonl --parts 4
oneanonymizer review next --record review.jsonl --part 1
oneanonymizer review done --record review.jsonl --portion 54975e513bb3911a \
  --words "vogeso mepate" --findings found.jsonl
oneanonymizer review check --record review.jsonl
oneanonymizer review findings --record review.jsonl
```

`start` divides the text, `next` prints the next unread portion, and `done` marks it read,
given every `[check word ...]` the portion shows, so that one cut off on its way to the reader
is never counted. `check` compares what the range holds with what was read, and exits 0 only
when that is all of it. **A record holds the real values of the findings given to `done`: keep
it only where those values may be.** What a portion holds, what is not read, and the exit
codes are in the [contract](docs/contract.md#reviewing).

## Detector plugins

The wheel ships two plugins. `oneanonymizer plugins install presidio stanford` builds
each one's environment with `uv` under `plugins.data_dir`, and `plugins check` starts both.

- `presidio`: presidio-analyzer with no trained model. It labels `EMAIL`, `SSN`, `MRN`,
  `PHONE`, `DATE` and `ADDRESS`, keeping a finding that reaches its label's minimum
  score; reserved names such as `example.com` and automated senders are never an `EMAIL`,
  and only a date beside a birth word is a `DATE`. A step replaces a label's rule with
  `with: {policy: {PHONE: {min: 0.4}}}`; the defaults are `DEFAULT_POLICY` in the
  plugin's `adapter.py`.
- `stanford`: the StanfordAIMI `stanford-deidentifier-base` token classifier, pinned to
  one revision, on CPU torch. It labels `PATIENT`, `HCW`, `HOSPITAL`, `VENDOR`, `DATE`,
  `ID` and `PHONE` and takes no settings. Its findings cover whole words and
  whole dotted numbers on one line, and a name stops at the punctuation after it. Installing
  fetches the weights once per machine through the Hugging Face cache and places them in the
  environment, well over a gigabyte in all; a scan loads them from there, offline.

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
`--known-values` or `--replacement-map`: no policy silences those, and only an ignore entry
that says `known: true` does, for a value that is test data. Both detectors flag harmless
codes in healthcare data (NPIs, NDC codes, EINs, service dates); review those into the ignore file, and let `ignores sync` write an anonymizer's fakes.
From a source build, point `plugins.paths` at this repository's `plugins/` directory.

Nearly all the time of a scan goes to the `stanford` model, which uses every processor it may run
on. For many short texts, let each detector run several processes: `--plugins-processes 4`, or
`plugins: {processes: 4}` in `oneanonymizer.yaml`. The output is the same. Each `stanford` process
needs 0.8 to 1.1 GB. `--plugins-threads` limits the threads of each process; what is chosen
without it is in the [contract](docs/contract.md#speed-and-memory).

The [contract and annotated examples](docs/contract.md) describe workflow schema 1
and plugin protocol 1. Exit 0 means clean, 1 findings, and 2 an error;
`review check` also has 3 for unread text and 4 for text a record lacks.

## Development

Develop with `just bootstrap`, `just check`, and `just test-e2e`. Nx separates the
SDK, CLI and core fixture suite from each plugin's own suite (`e2e/presidio`,
`e2e/stanford`), the combined workflow suite (`e2e/workflows`) and the wheel suite
(`e2e/wheel`), so a change to one plugin installs and tests only that plugin and what
combines it. The large history that `review` is timed on is a suite of its own
(`e2e/review-scale`), which runs only when the review commands change. `testdata/` generates every export they scan; all identifiers are synthetic.

## Releasing

Release-plz versions both crates; maturin packages the CLI as native binary wheels
carrying both plugins and `workflows/clinical.yaml`, which the wheel installs at
`<environment prefix>/share/oneanonymizer/workflows/clinical.yaml`. Versions change only
through release-plz's release pull requests. Every push to `main` publishes any crate
version not yet on its registry (`release_always = true` in `release-plz.toml`), so the
first release and a retry after a partly failed publish need no release pull request.

Publishing a GitHub release starts `release.yml`: each platform's job builds its wheel
from the release's tag, uploads it to the release and installs it back from there, then
`publish-pypi` uploads every wheel to PyPI, skipping files PyPI already has. The
release-tail budgets report after PyPI publication, on Linux, in the `release-tail` job;
nothing waits on that report, so a budget over its line never holds a publication back.

To publish an existing release again, for example when its run failed before PyPI, dispatch
the workflow with the release's tag:

```sh
gh workflow run release.yml --ref main -f tag=v0.1.0
```

Every job then builds and uploads from that tag's commit with the workflow on `main`, and
the budgets are not reported, a republication being no release cycle to measure.

A person sets these three repository secrets before the first release:

1. Set the `PYPI_TOKEN` secret, a PyPI API token that can upload `oneanonymizer-cli`; the
   `publish-pypi` job of `release.yml` uploads the wheels with it.
2. Set the `RELEASE_PLZ_TOKEN` secret, a token that can open and merge the release pull
   request.
3. Set the `CARGO_REGISTRY_TOKEN` secret, a crates.io token that can publish both crates.
