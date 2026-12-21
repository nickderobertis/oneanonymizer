"""A workflow's own protocol-1 rule: finds each configured marker, optionally naming its replacement."""
import json
import re
import sys
import time

for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "hello":
        print(json.dumps(dict(protocol=1, name="house-rule", version="0.0.0", labels=["HOUSE", "MARKER"])), flush=True)
    elif request["op"] == "shutdown":
        break
    else:
        settings = request["settings"]
        mode = settings.get("mode")
        if mode == "crash" or ("fail_without" in settings and settings["fail_without"] not in request["text"]):
            sys.exit(3)
        if mode == "malformed":
            print("not JSON", flush=True)
            continue
        if mode == "timeout":
            time.sleep(30)
        findings = []
        for marker in settings.get("markers", []):
            for match in re.finditer(re.escape(marker["text"]), request["text"]):
                finding = dict(start=match.start(), end=match.end(), label=marker.get("label", "HOUSE"), score=1.0)
                if "replacement" in marker:
                    finding["replacement"] = marker["replacement"]
                findings.append(finding)
        print(json.dumps(dict(id=request["id"], findings=findings)), flush=True)
