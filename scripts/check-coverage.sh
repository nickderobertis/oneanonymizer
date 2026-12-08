#!/usr/bin/env bash
set -euo pipefail
# Other platforms run the same tests without producing Linux LCOV reports.
if [ "$(uname -s)" = Linux ]; then
	exec bun scripts/coverage-merge.mjs "$@"
fi
