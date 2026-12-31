"""oneanonymizer protocol v1 adapter for the StanfordAIMI de-identifier token classifier.

The model is loaded from `<environment>/model`, where `fetch_model.py` placed the pinned
revision, with the Hugging Face libraries offline. Text longer than the model's 512
tokens is read in overlapping windows (stride 64) and the windows' entities are merged.
Windows are read side by side, one thread each, which costs far less processor time than
many threads on one window; a single window gets every thread.
"""
import json
import os
import sys
from collections import OrderedDict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

os.environ["HF_HUB_OFFLINE"] = "1"
os.environ["TRANSFORMERS_OFFLINE"] = "1"
# OpenMP reads this once, as torch loads it. By default its threads spin while they wait for
# each other, in every operation of every window: on short texts that is most of the cost.
os.environ["OMP_WAIT_POLICY"] = "PASSIVE"

NAME, VERSION = "stanford", "1.1.0"
LABELS = ["PATIENT", "HCW", "HOSPITAL", "VENDOR", "DATE", "ID", "PHONE"]
REVISION = "661b9c1c717d3165512d440abc3700c386aefab6"
MODEL = Path(sys.prefix) / "model"
# About four million characters, and at most 100 MB.
REMEMBERED_WINDOWS = 4096


def count_from(variable):
    """The positive whole number the core set `variable` to, or None where it is not set."""
    text = os.environ.get(variable)
    if text is None:
        return None
    if not (text.isascii() and text.isdigit() and int(text) > 0):
        raise ValueError(f"{variable} must be a positive integer, got {text!r}")
    return int(text)


def usable_processors():
    """The processors this process may run on, fewer than the machine has under `taskset` and the like."""
    if hasattr(os, "sched_getaffinity"):
        return len(os.sched_getaffinity(0))
    return os.cpu_count() or 1


def choose_threads():
    """The caller's number, or this process's share of the processors its detector may use.

    A caller that limits OpenMP for everything it starts is never given more than that.
    """
    own = count_from("ONEANONYMIZER_DETECTOR_THREADS")
    if own:
        return own
    share = max(1, usable_processors() // (count_from("ONEANONYMIZER_DETECTOR_PROCESSES") or 1))
    limit = os.environ.get("OMP_NUM_THREADS", "").split(",")[0].strip()
    return min(share, int(limit)) if limit.isascii() and limit.isdigit() and int(limit) else share


def build_pipeline():
    revision = (MODEL / "revision").read_text().strip() if (MODEL / "revision").is_file() else None
    if revision != REVISION:
        raise ValueError(f"model revision {revision} under {MODEL} is not the pinned {REVISION}; "
                         "reinstall with oneanonymizer plugins install stanford")
    from transformers import AutoModelForTokenClassification, AutoTokenizer, pipeline
    from transformers.utils import logging

    # A progress bar's lock starts Python's resource tracker, a second interpreter, where
    # multiprocessing spawns (macOS).
    logging.disable_progress_bar()
    tokenizer = AutoTokenizer.from_pretrained(MODEL, local_files_only=True)
    tokenizer.model_max_length = 512
    model = AutoModelForTokenClassification.from_pretrained(MODEL, local_files_only=True)
    model.eval()
    return pipeline("token-classification", model=model, tokenizer=tokenizer,
                    aggregation_strategy="simple", stride=64, device=-1)


def without_padding(window):
    """`window`, padded on its right to the longest of its text, cut back to its own tokens."""
    used = int(window["attention_mask"].sum())
    return {key: value[:, :used] if hasattr(value, "shape") else value for key, value in window.items()}


class Model:
    """The classifier, the threads its windows are read on, and what it said of the latest windows.

    An anonymizing pass scans a text again after each change to it, most of its windows
    unchanged, and the same tokens always get the same answer.
    """

    def __init__(self):
        self.threads = choose_threads()
        self.pipe = build_pipeline()
        self.workers = ThreadPoolExecutor(self.threads)
        self.remembered = OrderedDict()

    def entities(self, text):
        """What `self.pipe(text)` returns, each window of tokens not remembered read once."""
        windows = [without_padding(w) for w in self.pipe.preprocess(text, **self.pipe._preprocess_params)]
        keys = [window["input_ids"].numpy().tobytes() for window in windows]
        logits = {key: self.remembered[key] for key in keys if key in self.remembered}
        unread = {key: window for key, window in zip(keys, windows) if key not in logits}
        logits.update(zip(unread, self.read(list(unread.values()))))
        for key in keys:
            self.remembered[key] = logits[key]
            self.remembered.move_to_end(key)
        while len(self.remembered) > REMEMBERED_WINDOWS:
            self.remembered.popitem(last=False)
        outputs = [{**window, "logits": logits[key]} for key, window in zip(keys, windows)]
        return self.pipe.postprocess(outputs, **self.pipe._postprocess_params)

    def read(self, windows):
        """The logits of each window, as many windows side by side as there are threads."""
        import torch

        share = max(1, self.threads // max(1, len(windows)))

        def logits(window):
            # OpenMP holds the number for each thread that calls it.
            torch.set_num_threads(share)
            return self.pipe.forward(window)["logits"]

        # A lone window stays on this thread, so OpenMP keeps one team for all of them.
        return [logits(windows[0])] if len(windows) == 1 else list(self.workers.map(logits, windows))


def detect(model, text):
    if not text.strip():
        return []
    entities = model.entities(text)
    findings = []
    for entity in entities:
        start, end, label = int(entity["start"]), int(entity["end"]), entity["entity_group"]
        if 0 <= start < end <= len(text) and label in LABELS:
            score = min(1.0, max(0.0, float(entity["score"])))
            findings.append({"start": start, "end": end, "label": label, "score": score})
    return findings


def read_request(line):
    """One protocol v1 request, refused unless it has the shape the core sends."""
    try:
        request = json.loads(line)
    except ValueError:
        raise ValueError("a request line is not JSON") from None
    if not isinstance(request, dict) or request.get("op") not in ("hello", "detect", "shutdown"):
        raise ValueError("a request names no operation of protocol 1 (hello, detect, shutdown)")
    offered = request.get("protocols")
    if request["op"] == "hello" and not (isinstance(offered, list) and any(type(p) is int and p == 1 for p in offered)):
        raise ValueError("the core offers no protocol this plugin speaks; it speaks protocol 1")
    protocol = request.get("protocol")
    if request["op"] == "detect" and not (
            type(protocol) is int and protocol == 1 and isinstance(request.get("id"), str)
            and isinstance(request.get("text"), str) and isinstance(request.get("settings"), dict)):
        raise ValueError("a detect request needs protocol 1, a string id, a string text and a settings object")
    return request


def main():
    model = None
    for line in sys.stdin:
        request = read_request(line)
        if request["op"] == "hello":
            response = {"protocol": 1, "name": NAME, "version": VERSION, "labels": LABELS}
        elif request["op"] == "shutdown":
            break
        else:
            if request["settings"]:
                raise ValueError(f"stanford accepts no settings, got {sorted(request['settings'])}")
            model = model or Model()
            response = {"id": request["id"], "findings": detect(model, request["text"])}
        print(json.dumps(response), flush=True)


if __name__ == "__main__":
    try:
        main()
    except ValueError as error:
        sys.exit(f"stanford: {error}")
