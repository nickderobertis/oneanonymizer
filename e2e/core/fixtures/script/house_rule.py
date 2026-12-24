"""A workflow's own protocol-1 rule: finds each configured marker, optionally naming its replacement.

Its one optional argument breaks the handshake, which comes before any settings:
`protocol-2` offers only protocol 2, and `empty-label` declares an empty label.

The `log` setting appends each text it reads to that file, as JSON lines. `grudge` names a
`regex` and a `file`: the first text the regex matches is kept in the file, and that text alone
is found from then on.
"""
import json
import pathlib
import re
import sys
import time

HELLO = sys.argv[1] if len(sys.argv) > 1 else None


def text_setting(settings, key):
    """`key`'s text, or an exit naming it when it holds none."""
    value = settings.get(key)
    if not isinstance(value, str) or not value:
        sys.exit(f"house_rule: {key} must be text")
    return value


for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "hello":
        labels = ["HOUSE", "MARKER", ""] if HELLO == "empty-label" else ["HOUSE", "MARKER"]
        protocol = 2 if HELLO == "protocol-2" else 1
        print(json.dumps(dict(protocol=protocol, name="house-rule", version="0.0.0", labels=labels)), flush=True)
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
        if "log" in settings:
            with open(text_setting(settings, "log"), "a", encoding="utf-8") as log:
                print(json.dumps(request["text"]), file=log)
        markers = list(settings.get("markers", []))
        if "grudge" in settings:
            grudge = settings["grudge"]
            if not isinstance(grudge, dict):
                sys.exit("house_rule: grudge must name a regex and a file")
            held = pathlib.Path(text_setting(grudge, "file"))
            try:
                match = re.search(text_setting(grudge, "regex"), request["text"])
            except re.error as error:
                sys.exit(f"house_rule: grudge regex: {error}")
            if match and not held.exists():
                held.write_text(match.group(), encoding="utf-8")
            if held.exists():
                markers.append(dict(text=held.read_text(encoding="utf-8")))
        findings = []
        for marker in markers:
            for match in re.finditer(re.escape(marker["text"]), request["text"]):
                finding = dict(start=match.start(), end=match.end(), label=marker.get("label", "HOUSE"), score=1.0)
                if "replacement" in marker:
                    finding["replacement"] = marker["replacement"]
                findings.append(finding)
        print(json.dumps(dict(id=request["id"], findings=findings)), flush=True)
