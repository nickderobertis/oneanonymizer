# /// script
# requires-python = ">=3.9"
# dependencies = ["onebudgetspec-sdk==0.2.2"]
# ///
"""Report the budget ``ONEBUDGETSPEC_BUDGET_ID`` names from what the suite's run recorded.

The one command of every budget in ``../budgets.yaml``. It measures nothing: a test of this
suite records a budget's figure and breakdown under ``dist/telemetry/`` during its normal
run, and this reads the recording naming that budget back and reports it. A missing or
unreadable recording is an error, never a figure. onebudgetspec judges the threshold.
"""

from __future__ import annotations

import json
import math
import os
import subprocess
import sys
from pathlib import Path

TELEMETRY = Path(__file__).resolve().parents[3] / "dist" / "telemetry"
RERUN = "run the e2e-workflows project's test target, which records it"


def recorded(budget: str) -> tuple[float, str]:
    """The figure and breakdown the suite recorded for ``budget``; exits naming the repair when there is none."""
    for path in sorted(TELEMETRY.glob("*.json")):
        try:
            document = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as error:
            raise SystemExit(f"measure: {path} is not a readable recording ({error}): delete it and {RERUN}") from error
        if not isinstance(document, dict) or document.get("budget") != budget:
            continue
        value, detail = document.get("value"), document.get("detail")
        if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) or value < 0:
            raise SystemExit(f"measure: {path} holds no figure for {budget}: delete it and {RERUN}")
        if not isinstance(detail, str):
            raise SystemExit(f"measure: {path} holds no breakdown for {budget}: delete it and {RERUN}")
        return float(value), detail
    raise SystemExit(f"measure: no recording of {budget} under {TELEMETRY}: {RERUN}")


def main() -> int:
    budget = os.environ.get("ONEBUDGETSPEC_BUDGET_ID", "")
    if not budget:
        print("measure: ONEBUDGETSPEC_BUDGET_ID is not set; run this through onebudgetspec check, which sets it", file=sys.stderr)
        return 2
    try:
        from onebudgetspec_sdk import report
    except ImportError:
        # The reporter is not installed for this interpreter: run again where uv provides the pinned one.
        return subprocess.run(["uv", "run", "--quiet", "--no-project", "--script", __file__], check=False).returncode
    value, detail = recorded(budget)
    report(value, detail)
    print(f"{budget}: {value:.2f}; {detail}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
