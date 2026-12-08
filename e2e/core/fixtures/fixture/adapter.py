"""Offline protocol-v1 detector and observable subprocess rendezvous."""
import json
import os
from pathlib import Path
import re
import sys
import time

for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "hello":
        manifest = Path("oneanonymizer-plugin.toml").read_text()
        import tomllib
        manifest = tomllib.loads(manifest)
        protocol = 99 if Path("bad-protocol").exists() else 1
        print(json.dumps(dict(protocol=protocol, name=manifest["name"], version=manifest["version"], labels=manifest["labels"])), flush=True)
    elif request["op"] == "shutdown":
        break
    else:
        settings = request["settings"]
        mode = settings.get("mode")
        if mode == "crash":
            sys.exit(3)
        if mode == "malformed":
            print("not JSON", flush=True)
            continue
        if mode == "timeout":
            time.sleep(30)
        if "record" in settings:
            prefix = sys.prefix
            version = None
            try:
                import fixture_package
                version = fixture_package.__version__
            except ImportError:
                pass
            Path(settings["record"]).write_text(json.dumps(dict(text=request["text"], settings=settings, pid=os.getpid(), prefix=prefix, package_version=version, sentinel=Path("sentinel").read_text() if Path("sentinel").exists() else None, proxies={key: os.environ.get(key) for key in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"]})))
        if "rendezvous" in settings:
            directory = Path(settings["rendezvous"])
            directory.mkdir(exist_ok=True)
            (directory / settings["participant"]).write_text(str(os.getpid()))
            deadline = time.monotonic() + 5
            while len(list(directory.iterdir())) < 2:
                if time.monotonic() > deadline:
                    sys.exit(4)
                time.sleep(0.01)
        findings = []
        for marker in settings.get("markers", ["CANARY"]):
            for match in re.finditer(re.escape(marker), request["text"]):
                findings.append(dict(start=match.start(), end=match.end(), label=settings.get("label", "MARKER"), score=settings.get("score", 0.9)))
        print(json.dumps(dict(id=request["id"], findings=findings)), flush=True)
