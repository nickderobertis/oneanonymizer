# oneanonymizer

Rust SDK and CLI for declared detector workflows. Keep protocol v1 and schema v1 backward compatible; docs/contract.md is checked against SDK schemas.

## Stack and composition

- Product shape: Rust library with CLI.
- Languages: Rust; Bash release orchestration; pinned upstream bootstrap scripts; Python test subprocesses.
<!-- llmlint: ignore[agents_md_durable_and_terse] The v1.61.3 baseline checker parses this exact inventory to select buildout rules; removing it disables the required stack audit. -->
- References composed: base.md, project-graph.md, shapes/library.md, shapes/cli.md, languages/rust.md, intersections/rust-cli.md, ci.md, releasing.md, tools/onebudgetspec.md, llmlint.md.
- Projects in the graph: sdk, cli, core-e2e. Real detector plugin suites belong in separate projects.
- Excluded, and why: direnv and asdf are optional; rust-toolchain.toml pins Rust.

## Commands

Use just recipes and the Nx graph. Tests exercise the SDK and built CLI with isolated real subprocess fixture plugins. Never use real health data.

## Commits, releases, and merging

Conventional commits; release-plz release PRs; broader checks at release-prep. Squash-only PR merges with auto-merge, branch deletion and required lint/test/budgets checks; administrators can override. PyPI publication stays dormant until its trusted publisher is registered.

## Budget reports

Approved budget thresholds alone decide failures: the required `budgets` check goes
red only on an ordinary budget verdict, and the budget stays the requirement. CI
artifacts retain the base branch's recent measurements for informational comparison,
and each report states their provenance, retention and coverage. A stored measurement
is never a line to hold.

A row shows the figure its project's `budgets` target saved in `test-linux`, or a figure
this job measured. A budget labelled `not-measured-on-pr` has no row and one line counts it:
a pull request cannot measure it or move its figure, and its check elsewhere is unchanged. A
base push takes the merged pull request's figures, so a pull request's value and its baseline
are one measurement.

1. When a performance problem appears that a failing budget check does not already identify (for example a CI timeout), read the PR report first through `onevcs change comments` or the host PR view. If the failing check already identifies it, skip the duplicate read. Read earlier PR comments and job results when several changes may contribute.
2. Never time base versus branch on a shared host. Profile to investigate, and use CI comparisons through the repository's existing publication path.
3. When reading a report or seeing a failing budget check, fix the regression as part of the work. For an adverse change of at least one standard deviation shown in a report being read (a `max` budget rising, a `min` budget falling), make the change cheaper or make room in existing code, profiling to find where. Improvements show numbers without flags, in a row's history too, and are no reason to optimize further, and other figures need no work. Informational flags do not fail a check or start other work.
4. Stay inside existing budgets. Make room for new tests and code by speeding up existing work; never raise limits or timeouts.
5. Suspect the current change first when something degrades, before intermittent slowness or the outside world.
