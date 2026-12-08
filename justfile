set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
export CARGO_TERM_QUIET := "true"
export RUSTFLAGS := "-D warnings"
export ONEANONYMIZER_CHECK_RUN := env_var_or_default("ONEANONYMIZER_CHECK_RUN", uuid())
_base_input := env_var_or_default("NX_BASE", "origin/main")
base := if _base_input =~ '^[A-Za-z0-9._/-]+$' { _base_input } else { error("NX_BASE must be a plain git reference. Next: set NX_BASE=origin/main and rerun the recipe") }
default:
    @just --list
bootstrap: (bootstrap-shell-tools)
    bun install --frozen-lockfile
    cargo fetch --locked
bootstrap-shell-tools:
    @for tool in shellcheck shfmt; do command -v "$tool" >/dev/null || { echo "Missing required executable: $tool. Next: install $tool for the release helper lint gate" >&2; exit 1; }; done
check tier="affected": && (test-e2e tier) (budgets tier)
    {{ if tier == "all" { "bunx nx run-many" } else { "bunx nx affected --base=" + base } }} -t format lint typecheck test build coverage
ci-test tier=env_var_or_default("ONEANONYMIZER_CHECK_TIER", "affected"):
    just check {{if tier == "all" { "all" } else if tier == "affected" { "affected" } else { error("tier must be affected or all") }}}
ci-warm:
    bunx nx run-many --skip-nx-cache -t build test-compile coverage-build
test:
    bunx nx affected --base={{base}} -t test
test-e2e tier="affected":
    {{ if tier == "all" { "bunx nx run-many" } else { "bunx nx affected --base=" + base } }} -t e2e
lint:
    bunx nx affected --base={{base}} -t format lint typecheck
format:
    cargo fmt --all
upgrade:
    cargo update
    bun update --latest
    just check all
supply-chain:
    cargo deny check
    cargo machete
    just msrv
msrv:
    cargo +1.89 check --workspace --locked --all-targets
release job phase:
    bash scripts/release.sh {{quote(job)}} {{quote(phase)}}
budgets tier="affected":
    bunx onebudgetspec check budgets.yaml --exclude-label release-tail --exclude-label host-variable
    {{ if tier == "all" { "bunx nx run-many" } else { "bunx nx affected --base=" + base } }} -t budgets budgets-host
gate:
    bash scripts/gate-time.sh just gate-body
gate-body: check supply-chain
setup-llmlint:
    bash scripts/setup-llmlint.sh
session-setup:
    bash scripts/session-setup.sh
[positional-arguments]
lint-llm *paths:
    llmlint "$@"
lint-llm-diff:
    llmlint --diff --diff-base origin/main
[positional-arguments]
lint-llm-validate *args:
    llmlint validate "$@"
