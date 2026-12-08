"""Executable doubles for external registries and build tools; release.sh runs unchanged."""
import json
import os
from pathlib import Path
import sys

name = Path(sys.argv[0]).name
args = sys.argv[1:]
state = Path(os.environ["RELEASE_FIXTURE_STATE"])
with (state / "calls.jsonl").open("a") as stream:
    stream.write(json.dumps(dict(tool=name, args=args, tag=os.environ.get("TAG"))) + "\n")
if name == "cargo" and args[0] == "metadata":
    print(json.dumps(dict(packages=[dict(name="oneanonymizer", version="0.1.0"), dict(name="oneanonymizer-cli", version="0.1.0")])))
elif name == "cargo" and args[0] == "publish":
    crate = args[2]
    if os.environ.get("RELEASE_FIXTURE_FAIL_CRATE") == crate:
        sys.exit(1)
    (state / crate).write_text("published")
elif name == "curl":
    crate = args[-1].split("/")[-2]
    print("503" if os.environ.get("RELEASE_FIXTURE_FAIL_REGISTRY") else "200" if (state / crate).exists() else "404", end="")
