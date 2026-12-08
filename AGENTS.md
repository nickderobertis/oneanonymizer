# oneanonymizer

Rust SDK and CLI for declared detector workflows. Keep protocol v1 and schema v1 backward compatible; docs/contract.md is checked against SDK schemas.

## Stack and composition

- Product shape: Rust library with CLI.
- Languages: Rust; Bash release orchestration; pinned upstream bootstrap scripts; Python test subprocesses.
<!-- llmlint: ignore[agents_md_durable_and_terse] The v1.61.3 baseline checker parses this exact inventory to select buildout rules; removing it disables the required stack audit. -->
- References composed: base.md, project-graph.md, shapes/library.md, shapes/cli.md, languages/rust.md, intersections/rust-cli.md, ci.md, releasing.md, tools/onebudgetspec.md, llmlint.md.
- Projects in the graph: sdk, cli, core-e2e; plugin-presidio and plugin-stanford with presidio-e2e and stanford-e2e; workflows with e2e-workflows; wheel-e2e; testdata. A plugin's suite reaches only that plugin, the CLI and testdata.
- Excluded, and why: direnv and asdf are optional; rust-toolchain.toml pins Rust.

## Commands

Use just recipes and the Nx graph. Tests exercise the SDK and built CLI with isolated real subprocess plugins; the plugin, workflow and wheel suites install real detector environments. Never use real health data.

## Commits, releases, and merging

Conventional commits; release-plz release PRs; broader checks at release-prep. Squash-only PR merges with auto-merge, branch deletion and required lint/test/budgets checks; administrators can override. Publication stays dormant until a person performs the README's three release steps.

## Budget reports

Only ordinary verdicts against approved budget thresholds fail the required `budgets` check.
Treat stored measurements as informational comparisons, never additional limits. Preserve
report provenance, retention and coverage; leave budgets a PR cannot measure unchanged.

1. When a performance problem appears that a failing budget check does not already identify (for example a CI timeout), read the PR report first through `onevcs change comments` or the host PR view. If the failing check already identifies it, skip the duplicate read. Read earlier PR comments and job results when several changes may contribute.
2. Never time base versus branch on a shared host. Profile to investigate, and use CI comparisons through the repository's existing publication path.
3. When reading a report or seeing a failing budget check, fix the regression as part of the work. For an adverse change of at least one standard deviation shown in a report being read (a `max` budget rising, a `min` budget falling), make the change cheaper or make room in existing code, profiling to find where. Improvements show numbers without flags, in a row's history too, and are no reason to optimize further, and other figures need no work. Informational flags do not fail a check or start other work.
4. Stay inside existing budgets. Make room for new tests and code by speeding up existing work; never raise limits or timeouts.
5. Suspect the current change first when something degrades, before intermittent slowness or the outside world.
