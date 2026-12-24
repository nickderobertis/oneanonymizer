"""Offline protocol-v1 detector and observable subprocess rendezvous."""
import json
import os
from pathlib import Path
import re
import sys
import time

mode = None


def fetch(url):
    """Requests `url` through urllib, which honours the proxy variables, recording each address its sockets connect to."""
    import urllib.request
    connects = []
    sys.addaudithook(lambda event, args: connects.append(list(args[1])) if event == "socket.connect" else None)
    try:
        with urllib.request.urlopen(url, timeout=5) as response:
            outcome = f"response {response.status}"
    except OSError as error:
        outcome = "no response: " + type(getattr(error, "reason", error)).__name__
    return dict(proxy=urllib.request.getproxies().get("http"), connects=connects, outcome=outcome)


for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "hello":
        manifest = Path("oneanonymizer-plugin.toml").read_text()
        import tomllib
        manifest = tomllib.loads(manifest)
        protocol = 99 if Path("bad-protocol").exists() else 1
        hello = dict(protocol=protocol, name=manifest["name"], version=manifest["version"], labels=manifest["labels"])
        handshake_mode = Path("handshake-mode").read_text().strip() if Path("handshake-mode").exists() else None
        if handshake_mode == "name":
            hello["name"] = "different"
        elif handshake_mode == "version":
            hello["version"] = "9.0.0"
        elif handshake_mode == "labels":
            hello["labels"] = ["UNDECLARED"]
        elif handshake_mode == "structure":
            hello = {"protocol": 1}
        if handshake_mode == "duplicate":
            print(json.dumps(hello)[:-1] + ", \"protocol\": 1}", flush=True)
        else:
            print(json.dumps(hello), flush=True)
        if handshake_mode == "exit":
            sys.exit("fixture: gave up after its handshake")
    elif request["op"] == "shutdown":
        if mode == "shutdown-crash":
            sys.exit(3)
        if mode == "shutdown-timeout":
            time.sleep(30)
        break
    else:
        settings = request["settings"]
        mode = settings.get("mode")
        if "stderr" in settings:
            sys.stderr.write(settings["stderr"])
            sys.stderr.flush()
        if mode == "crash":
            sys.exit(3)
        if mode == "close-stdout":
            os.close(1)
            time.sleep(30)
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
            Path(settings["record"]).write_text(json.dumps(dict(text=request["text"], settings=settings, pid=os.getpid(), prefix=prefix, package_version=version, python_environment={key: os.environ.get(key) for key in ["PYTHONHOME", "PYTHONPATH", "PYTHONNOUSERSITE"]}, user_site_enabled=__import__("site").ENABLE_USER_SITE, sentinel=Path("sentinel").read_text() if Path("sentinel").exists() else None, proxies={key: os.environ.get(key) for key in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY", "https_proxy", "http_proxy", "all_proxy"]}, no_proxy={key: os.environ.get(key) for key in ["NO_PROXY", "no_proxy"]}, fetch=fetch(settings["fetch"]) if "fetch" in settings else None)))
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
            # A marker is text, or a pattern whose optional `piece` group is the span reported.
            rule = marker if isinstance(marker, dict) else dict(pattern=re.escape(marker))
            if "unless" in rule and rule["unless"] in request["text"]:
                continue
            for match in re.finditer(rule["pattern"], request["text"]):
                start, end = match.span("piece" if "piece" in match.re.groupindex else 0)
                finding = dict(start=start, end=end, label=rule.get("label", settings.get("label", "MARKER")), score=rule.get("score", settings.get("score", 0.9)))
                replacement = rule.get("replacement", settings.get("replacement"))
                if replacement is not None:
                    finding["replacement"] = replacement
                findings.append(finding)
        response = dict(id=request["id"], findings=findings)
        if mode == "duplicate-response":
            print(json.dumps(response)[:-1] + ", \"findings\": []}", flush=True)
            continue
        if mode == "wrong-id":
            response["id"] = "different"
        elif mode == "invalid-structure":
            response["findings"] = "not a list"
        elif mode in ["empty-span", "reversed-span", "outside-span", "negative-score", "high-score", "undeclared-label"]:
            finding = findings[0]
            if mode == "empty-span":
                finding["end"] = finding["start"]
            elif mode == "reversed-span":
                finding["start"], finding["end"] = finding["end"], finding["start"]
            elif mode == "outside-span":
                finding["end"] = len(request["text"]) + 1
            elif mode == "negative-score":
                finding["score"] = -0.1
            elif mode == "high-score":
                finding["score"] = 1.1
            else:
                finding["label"] = "UNDECLARED"
        print(json.dumps(response), flush=True)
