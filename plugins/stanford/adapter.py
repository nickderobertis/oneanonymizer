"""oneanonymizer protocol v1 adapter for the StanfordAIMI de-identifier token classifier.

The model is loaded from `<environment>/model`, where `fetch_model.py` placed the pinned
revision, with the Hugging Face libraries offline. Text longer than the model's 512
tokens is read in overlapping windows (stride 64) and the windows' entities are merged.
"""
import json
import os
import sys
from pathlib import Path

os.environ["HF_HUB_OFFLINE"] = "1"
os.environ["TRANSFORMERS_OFFLINE"] = "1"

NAME, VERSION = "stanford", "1.0.0"
LABELS = ["PATIENT", "HCW", "HOSPITAL", "VENDOR", "DATE", "ID", "PHONE"]
REVISION = "661b9c1c717d3165512d440abc3700c386aefab6"
MODEL = Path(sys.prefix) / "model"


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
                    aggregation_strategy="simple", stride=64, device=-1, batch_size=8)


def detect(pipe, text):
    if not text.strip():
        return []
    import torch

    with torch.inference_mode():
        entities = pipe(text)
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
    pipe = None
    for line in sys.stdin:
        request = read_request(line)
        if request["op"] == "hello":
            response = {"protocol": 1, "name": NAME, "version": VERSION, "labels": LABELS}
        elif request["op"] == "shutdown":
            break
        else:
            if request["settings"]:
                raise ValueError(f"stanford accepts no settings, got {sorted(request['settings'])}")
            pipe = pipe or build_pipeline()
            response = {"id": request["id"], "findings": detect(pipe, request["text"])}
        print(json.dumps(response), flush=True)


if __name__ == "__main__":
    try:
        main()
    except ValueError as error:
        sys.exit(f"stanford: {error}")
