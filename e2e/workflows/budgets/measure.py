# /// script
# requires-python = ">=3.9"
# dependencies = ["onebudgetspec-sdk==0.2.2"]
# ///
"""Report the budget ``ONEBUDGETSPEC_BUDGET_ID`` names from what the suite's run recorded.

The one command of every budget in ``../budgets.yaml``. It measures nothing: the combined
workflow test records its realistic scan to ``dist/telemetry/`` during its normal run, and
this reads that recording back and reports the figure with its breakdown. A missing or
unreadable recording is an error, never a figure. onebudgetspec judges the threshold.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

TELEMETRY = Path(__file__).resolve().parents[3] / "dist" / "telemetry"


class RecordingError(Exception):
    """A recording that is missing, unreadable or not what the suite writes."""


def recording(name: str) -> dict:
    path = TELEMETRY / name
    try:
        document = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise RecordingError(f"no recording at {path}: run the e2e-workflows project's test target, which writes it") from None
    except (OSError, ValueError) as error:
        raise RecordingError(f"{path} is not a readable recording ({error}): delete it and run the e2e-workflows test target") from error
    if not isinstance(document, dict) or document.get("schema_version") != 1:
        raise RecordingError(f"{path} is not a recording this suite wrote: delete it and run the e2e-workflows test target")
    return document


def number(document: dict, key: str, source: str) -> float:
    value = document.get(key)
    if isinstance(value, bool) or not isinstance(value, (int, float)) or value < 0:
        raise RecordingError(f"{source} holds no {key}: delete it and run the e2e-workflows test target")
    return float(value)


def clinical_scan() -> tuple[float, str]:
    """The realistic scan's wall clock, with each plugin's share, peak memory, workload and host load."""
    source = "clinical-scan.json"
    document = recording(source)
    parts = []
    plugins = document.get("plugins")
    for name, share in sorted(plugins.items()) if isinstance(plugins, dict) else []:
        parts.append(f"{name} {number(share, 'seconds', source):.2f} s ({number(share, 'peak_rss_mib', source):.0f} MiB)")
    workload = document.get("workload") if isinstance(document.get("workload"), dict) else {}
    parts.append(f"peak RSS {number(document, 'peak_rss_mib', source):.0f} MiB")
    parts.append(f"{number(workload, 'files', source):.0f} files, {number(workload, 'lines', source):.0f} added lines, "
                 f"{number(workload, 'characters', source):.0f} characters, {number(document, 'known_values', source):.0f} known values")
    parts.append(f"host load {document.get('load_average') or 'unrecorded'} on {number(document, 'cores', source):.0f} cores")
    return number(document, "wall_seconds", source), "; ".join(parts)


BUDGETS = {"phi-export-scan-seconds": clinical_scan}


def main() -> int:
    budget = os.environ.get("ONEBUDGETSPEC_BUDGET_ID", "")
    if budget not in BUDGETS:
        print(f"measure: ONEBUDGETSPEC_BUDGET_ID names no budget of this file ({budget!r}); "
              f"run it through onebudgetspec check, which sets one of {sorted(BUDGETS)}", file=sys.stderr)
        return 2
    try:
        from onebudgetspec_sdk import report
    except ImportError:
        # The reporter is not installed for this interpreter: run again where uv provides the pinned one.
        return subprocess.run(["uv", "run", "--quiet", "--no-project", "--script", __file__], check=False).returncode
    try:
        value, detail = BUDGETS[budget]()
    except RecordingError as error:
        print(f"measure: {error}", file=sys.stderr)
        return 1
    report(value, detail)
    print(f"{budget}: {value:.2f} s; {detail}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
