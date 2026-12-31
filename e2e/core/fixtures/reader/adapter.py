"""A protocol-1 detector that shows which of its processes read which texts at the same moment.

Settings: `directory` is where its processes meet and leave what they saw. `markers` are the
texts it finds, each with its label. In its first `rounds` reads, a process answers only once
`together` processes have come to the same read. A text that holds `slow` is answered late.
`fail` names a `text` and `how` the process that reads it goes wrong. Where it names a text
`beside` it, that happens while another process reads that one, which it holds for longer than
the command should take to end it, and with `late` once another process is starting. `end` is how the process goes wrong when it is told to end.

`READER_STARTS` in the environment is how a process goes wrong as it starts: `broken` is every
one, and `later-broken` or `later-hung` every one but the first, once that one reads a text.
`READER_DIRECTORY` is then where they meet.
"""
import json
import os
import re
import signal
import sys
import time
from pathlib import Path

LABELS = ["PATIENT", "MEMBER", "PLACE"]
# Longer than a failing command needs, and shorter than the wait its tests set.
HELD_SECS = 9


def wait_for(directory, pattern, count):
    """Until `count` files match, which a detector run by too few processes never sees."""
    deadline = time.monotonic() + 8
    while len(list(directory.glob(pattern))) < count:
        if time.monotonic() > deadline:
            sys.exit(f"reader: {count} of {pattern} never came")
        time.sleep(0.01)


def fail(how):
    if how == "crash":
        sys.exit(3)
    if how == "killed":
        os.kill(os.getpid(), getattr(signal, "SIGKILL", signal.SIGTERM))
    if how == "timeout":
        time.sleep(60)
    return "not JSON" if how == "malformed" else json.dumps({"id": "another", "findings": []})


def start(how):
    if how == "broken":
        sys.exit("reader: broken")
    directory = Path(os.environ["READER_DIRECTORY"])
    try:
        (directory / "first").mkdir(parents=True)
    except FileExistsError:
        wait_for(directory, "seen/*", 1)
        (directory / f"late-{os.getpid()}").touch()
        if how == "later-broken":
            sys.exit("reader: a later one is broken")
        time.sleep(60)


def answer(request, read):
    """One answer line; `read` counts this process's reads from 0."""
    settings, text, pid = request["settings"], request["text"], os.getpid()
    directory = Path(settings["directory"])
    reading, arrived, seen = (directory / name for name in ("reading", "arrived", "seen"))
    for each in (reading, arrived, seen):
        each.mkdir(parents=True, exist_ok=True)
    (reading / str(pid)).touch()
    (arrived / f"{pid}-{read}").touch()
    if read < settings.get("rounds", 1):
        wait_for(arrived, f"*-{read}", settings["together"])
        time.sleep(0.1)  # time for one process too many to come as well
    record = dict(
        pid=pid, read=read, text=text, reading=len(list(reading.iterdir())),
        processes=os.environ.get("ONEANONYMIZER_DETECTOR_PROCESSES"),
        threads=os.environ.get("ONEANONYMIZER_DETECTOR_THREADS"))
    # Whole or not at all, since this process may be ended at any moment.
    (directory / f"writing-{pid}").write_text(json.dumps(record), encoding="utf-8")
    os.replace(directory / f"writing-{pid}", seen / f"{pid}-{read}.json")
    failing = settings.get("fail")
    if failing and failing.get("beside", "\0") in text:
        (directory / "held").touch()
        time.sleep(HELD_SECS)
        (directory / "held-to-the-end").touch()
    if failing and failing["text"] in text:
        if failing.get("late"):
            wait_for(directory, "late-*", 1)
        if "beside" in failing:
            wait_for(directory, "held", 1)
        return fail(failing["how"])
    if settings.get("slow", "\0") in text:
        time.sleep(0.3)
    findings = [
        dict(start=match.start(), end=match.end(), label=label, score=0.9)
        for marker, label in settings["markers"].items()
        for match in re.finditer(re.escape(marker), text)]
    (reading / str(pid)).unlink()
    return json.dumps(dict(id=request["id"], findings=findings))


reads, end = 0, None
for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "hello":
        if "READER_STARTS" in os.environ:
            start(os.environ["READER_STARTS"])
        print(json.dumps(dict(protocol=1, name="reader", version="1.0.0", labels=LABELS)), flush=True)
    elif request["op"] == "shutdown":
        if end:
            fail(end)
        break
    else:
        end = request["settings"].get("end")
        print(answer(request, reads), flush=True)
        reads += 1
