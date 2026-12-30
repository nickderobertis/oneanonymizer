#!/usr/bin/env bash
# Publication is release-plz's; this helper proves the artifacts consumed by its workflow.
set -euo pipefail
refuse() {
	printf 'release: %s\nNext: run just release <build-job|wheel-data|publish> <build|verify>\n' "$1" >&2
	exit 2
}
[ "$#" -eq 2 ] || refuse 'exactly one job and phase are required'
job=$1
phase=$2
case "$job" in build-linux | build-linux-arm64 | build-macos | build-windows | build-ci | wheel-data | publish) ;; *) refuse "unknown job $job" ;; esac
case "$phase" in build | verify) ;; *) refuse "unknown phase $phase" ;; esac
quiet() {
	local output
	if ! output=$("$@" 2>&1); then
		printf '%s\nNext: repair the reported artifact build or install failure and rerun just release.\n' "$output" >&2
		return 1
	fi
}
# The wheel ships each plugin's manifest and scripts and the workflows as data files,
# installed under <prefix>/share/oneanonymizer; pyproject.toml names the staged directory.
stage_wheel_data() {
	local share=target/wheel-data/data/share/oneanonymizer plugin
	rm -rf target/wheel-data || return
	mkdir -p "$share/workflows" || return
	cp workflows/*.yaml "$share/workflows/" || return
	for plugin in plugins/*/; do
		plugin=${plugin%/}
		mkdir -p "$share/$plugin" || return
		cp "$plugin/oneanonymizer-plugin.toml" "$plugin"/*.py "$share/$plugin/" || return
	done
}
case "$job:$phase" in
wheel-data:build)
	quiet stage_wheel_data
	exit 0
	;;
wheel-data:verify) refuse 'staged wheel data is verified by the wheel that ships it; use a build job' ;;
build-*:build)
	quiet stage_wheel_data
	quiet cargo build --release --locked -p oneanonymizer-cli
	quiet uvx --from 'maturin>=1.7,<2.0' maturin build --release --locked --out dist
	quiet uv venv --clear dist/smoke
	quiet uv pip install --python dist/smoke --no-index dist/*.whl
	;;
build-*:verify)
	quiet uv pip install --python dist/smoke --reinstall --no-index --find-links dist/downloaded oneanonymizer-cli
	;;
publish:build)
	quiet cargo package --workspace --exclude oneanonymizer-core-e2e --exclude oneanonymizer-tooling-e2e --exclude oneanonymizer-packaging-e2e --exclude oneanonymizer-presidio-e2e --exclude oneanonymizer-stanford-e2e --exclude oneanonymizer-workflows-e2e --exclude oneanonymizer-wheel-e2e --exclude oneanonymizer-review-scale-e2e --locked
	exit 0
	;;
publish:verify) refuse 'crate verification belongs to release-plz; use publish build to verify packages' ;;
esac
expected=$(cargo metadata --no-deps --format-version 1 | bun -e 'const data = JSON.parse(await Bun.stdin.text()); const pkg = data.packages.find(p => p.name === "oneanonymizer-cli"); if (!pkg) throw new Error("CLI package missing"); console.log(pkg.version)') || refuse 'cannot resolve the CLI manifest version; repair Cargo.toml and rerun cargo metadata'
binary=dist/smoke/bin/oneanonymizer
[ -f "$binary" ] || binary=dist/smoke/Scripts/oneanonymizer.exe
if ! actual=$("$binary" --version 2>&1); then
	refuse "installed CLI failed: $actual; rebuild the wheel and recreate dist/smoke"
fi
[ "$actual" = "oneanonymizer-cli $expected" ] || refuse "installed CLI version $actual differs from expected $expected; rebuild and download the wheel matching Cargo.toml"
printf '%s\n' "$actual"
