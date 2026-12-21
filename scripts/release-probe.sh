#!/usr/bin/env bash
# The version a public registry serves now for one target `release-targets.toml` declares.
#
# Another repository runs this from the repository root, with only PATH and HOME, to learn
# whether a release is out. The contract is three answers:
#
#   exit 0, one line on stdout   the version the registry serves now
#   exit 0, nothing on stdout    the registry says it has no release yet
#   any other exit               not answered; the reason and a next action are on stderr
#
# Only a registry's 404 is "no release yet": every other doubt is "not answered", so a
# consumer never reads an outage as an unpublished release. RELEASE_PROBE_CRATES_API and
# RELEASE_PROBE_PYPI_API move each registry's address, which only a test sets. curl runs
# with `--disable`, so a `.curlrc` under HOME cannot turn a 404 into a transport failure.
set -euo pipefail

readonly NOT_ANSWERED=3
readonly USER_AGENT="oneanonymizer-release-probe (https://github.com/nickderobertis/oneanonymizer)"
# One bounded attempt: the caller is already a polling loop.
readonly MAX_TIME=15

not_answered() {
	echo "release-probe: $1" >&2
	echo "ACTION: $2" >&2
	exit "$NOT_ANSWERED"
}

if [ "$#" -ne 1 ]; then
	not_answered "takes exactly one target id, got $# arguments" \
		"run 'scripts/release-probe.sh <id>' with an id from release-targets.toml"
fi
identifier="$1"
declaration="$(dirname "$0")/../release-targets.toml"
[ -f "$declaration" ] || not_answered "no release-targets.toml beside $0" \
	"run the probe from a checkout of this repository"
if ! grep -Eo '^id = "[^"]+"' "$declaration" | sed -E 's/^id = "(.*)"$/\1/' | grep -Fxq -- "$identifier"; then
	not_answered "'$identifier' is not a target release-targets.toml declares" \
		"pass one of: $(grep -Eo '^id = "[^"]+"' "$declaration" | sed -E 's/^id = "(.*)"$/\1/' | paste -sd ' ' -)"
fi
registry="${identifier%%:*}"
name="${identifier#*:}"
# llmlint: ignore-block[contracts_have_one_source_or_a_drift_gate] crates.io and PyPI publish no machine-readable route schema to derive these from; the routes are their documented public JSON APIs.
case "$registry" in
crate) url="${RELEASE_PROBE_CRATES_API:-https://crates.io/api/v1/crates}/$name" ;;
pypi) url="${RELEASE_PROBE_PYPI_API:-https://pypi.org/pypi}/$name/json" ;;
*) not_answered "no reader for registry '$registry'" "add one to $0" ;;
esac
# llmlint: ignore-end[contracts_have_one_source_or_a_drift_gate]

command -v curl >/dev/null 2>&1 || not_answered "no 'curl' on PATH" "install curl"
body=""
curl_error=""
trap 'rm -f "$body" "$curl_error"' EXIT
for temporary in body curl_error; do
	# Named in full, because macOS's mktemp may pass over TMPDIR when it is given no template.
	created="$(mktemp "${TMPDIR:-/tmp}/release-probe.XXXXXX")" || not_answered "could not create a temporary file in ${TMPDIR:-/tmp}" \
		"make TMPDIR a writable directory with free space and re-run"
	printf -v "$temporary" '%s' "$created"
done
if ! status="$(curl --disable --silent --show-error --location --user-agent "$USER_AGENT" \
	--connect-timeout 5 --max-time "$MAX_TIME" --output "$body" --write-out '%{http_code}' \
	"$url" 2>"$curl_error")"; then
	not_answered "could not reach $url: $(tr -d '\r\n' <"$curl_error")" \
		"check network access to the registry and re-run; this is no evidence that nothing is published"
fi
case "$status" in
200) ;;
404) exit 0 ;;
*) not_answered "$url answered HTTP $status" \
	"re-run in a moment; a rate limit or an outage is no evidence that nothing is published" ;;
esac

# llmlint: ignore-block[boundary_inputs_validated, contracts_have_one_source_or_a_drift_gate] A consumer runs the probe with only PATH and HOME, so no JSON parser is guaranteed (Windows has no python3); the body must be one JSON object, the key must occur exactly once and the version must be well formed for its registry. crates.io and PyPI publish no machine-readable schema to derive these fields from.
# The value of the one `"key": "value"` pair in the body, or a failure when there is not
# exactly one: a quoted key cannot occur inside a JSON string value, only as a key.
json_string() {
	local matches
	matches="$(grep -Eo "\"$1\"[[:space:]]*:[[:space:]]*\"[^\"]*\"" "$body" || true)"
	[ "$(printf '%s' "$matches" | grep -c .)" = "1" ] || return 1
	printf '%s' "$matches" | sed -E 's/^.*:[[:space:]]*"(.*)"$/\1/'
}
tr -d ' \t\r\n' <"$body" | grep -Eq '^\{.*\}$' ||
	not_answered "$url answered with something other than one JSON object" \
		"re-run in a moment; if it persists, the registry's response shape changed"
case "$registry" in
# What `cargo add` resolves: the newest stable release, else the newest of all.
crate)
	version="$(json_string max_stable_version || json_string newest_version || true)"
	# Semantic Versioning 2.0.0, which crates.io requires of every published version.
	well_formed='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$'
	;;
# `info.version`, what a bare `pip install` resolves.
pypi)
	version="$(json_string version || true)"
	# A normalized public PEP 440 version, as PyPI serves it.
	well_formed='^([0-9]+!)?[0-9]+(\.[0-9]+)*((a|b|rc)[0-9]+)?(\.post[0-9]+)?(\.dev[0-9]+)?(\+[a-z0-9]+(\.[a-z0-9]+)*)?$'
	;;
esac
[ -n "${version:-}" ] || not_answered "$url answered without one readable version" \
	"the registry's response shape changed; fix this script's reader"
printf '%s' "$version" | grep -Eq "$well_formed" ||
	not_answered "$url answered a malformed version '$version'" \
		"the registry's response shape changed; fix this script's reader"
printf '%s\n' "$version"
# llmlint: ignore-end[boundary_inputs_validated, contracts_have_one_source_or_a_drift_gate]
