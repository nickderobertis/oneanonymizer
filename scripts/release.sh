#!/usr/bin/env bash
# Native build jobs own wheels; the final job publishes crates in dependency order.
set -euo pipefail
refuse() {
	printf 'release: %s\nNext: run just release <job> <phase> --tag vX.Y.Z\n' "$1" >&2
	exit 2
}
[ "$#" -ge 2 ] || refuse 'job and phase are required'
job=$1
phase=$2
shift 2
case "$job" in build-linux | build-linux-arm64 | build-macos | build-windows | build-ci | publish) ;; *) refuse "unknown job $job" ;; esac
case "$phase" in build | publish | verify | available) ;; *) refuse "unknown phase $phase" ;; esac
selected_tag=${TAG:-}
if [ "$#" -gt 0 ]; then
	[ "$#" -eq 2 ] && [ "$1" = --tag ] || refuse 'expected exactly --tag and a value'
	selected_tag=$2
fi
if [ "$job:$phase:$selected_tag" != build-ci:build:local ]; then
	python3 - "$selected_tag" <<'PYTAG' || refuse 'tag must be a complete v-prefixed semantic version'
import re
import sys
number = r"(?:0|[1-9][0-9]*)"
pre = r"(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
pattern = rf"v{number}\.{number}\.{number}(?:-{pre}(?:\.{pre})*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
sys.exit(0 if re.fullmatch(pattern, sys.argv[1]) else 1)
PYTAG
fi
export TAG=$selected_tag
[ "$job" = publish ] || [ "$phase" != available ] || refuse 'available belongs to the publish job'
metadata=$(cargo metadata --no-deps --format-version 1) || refuse 'cannot read crate versions; repair Cargo manifests'
version_of() {
	printf '%s' "$metadata" | python3 -c 'import json,sys; name=sys.argv[1]; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]==name))' "$1"
}
registry_has() {
	local name=$1 version=$2 code
	code=$(curl --silent --show-error --max-time 30 --output /dev/null --write-out '%{http_code}' "https://crates.io/api/v1/crates/$name/$version") || refuse "cannot read crates.io for $name; check connectivity and retry"
	case "$code" in 200) return 0 ;; 404) return 1 ;; *) refuse "crates.io returned HTTP $code for $name; retry after checking registry status" ;; esac
}
case "$job:$phase" in
build-*:build)
	cargo build --release --locked -p oneanonymizer-cli
	uvx --from 'maturin>=1.7,<2' maturin build --release --locked --out dist
	uv venv --clear dist/smoke
	uv pip install --python dist/smoke --no-index dist/*.whl
	if [ -f dist/smoke/bin/oneanonymizer ]; then
		installed=dist/smoke/bin/oneanonymizer
	else
		installed=dist/smoke/Scripts/oneanonymizer.exe
	fi
	actual=$("$installed" --version) || refuse 'installed wheel did not run; inspect dist/smoke'
	[ "$actual" = "oneanonymizer-cli $(version_of oneanonymizer-cli)" ] || refuse 'installed wheel has the wrong version; rebuild dist'
	printf '%s\n' "$actual"
	;;
build-*:publish)
	gh release upload "$TAG" dist/*.whl --clobber || refuse 'wheel upload failed; retain dist and rerun the publish phase'
	;;
build-*:verify)
	mkdir -p dist/downloaded
	gh release download "$TAG" --pattern '*.whl' --dir dist/downloaded --clobber || refuse 'wheel download failed; check release assets and retry'
	uv pip install --python dist/smoke --reinstall --no-index --find-links dist/downloaded "oneanonymizer-cli==$(version_of oneanonymizer-cli)"
	uv run --python dist/smoke --no-project oneanonymizer --version
	;;
publish:build)
	cargo package --workspace --exclude oneanonymizer-core-e2e --exclude oneanonymizer-packaging-e2e --locked
	;;
publish:publish)
	for name in oneanonymizer oneanonymizer-cli; do
		version=$(version_of "$name")
		if ! registry_has "$name" "$version"; then
			cargo publish -p "$name" --locked || refuse "publication of $name failed; rerun this phase, which skips already-published versions"
		fi
	done
	;;
publish:available)
	mkdir -p dist/available
	gh release download "$TAG" --pattern '*.whl' --dir dist/available --clobber || refuse 'native wheel assets are unavailable; finish the four build jobs first'
	;;
publish:verify)
	for name in oneanonymizer oneanonymizer-cli; do
		version=$(version_of "$name")
		registry_has "$name" "$version" || refuse "$name $version is not available; finish publication and rerun verification"
	done
	;;
esac
