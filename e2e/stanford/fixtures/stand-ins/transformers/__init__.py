# llmlint: ignore-file[e2e_not_mocked] The adapter under test is the real one. Its tests start it dozens of times, and the real libraries and model take nine seconds of processor time to load each time; stanford.rs drives the same adapter with them.
"""The part of transformers the stanford adapter calls, with a model that records its reads.

Each line of a text is one window, and one that starts with `Wren` is a patient's name. The
model leaves one file for each window it reads under the directory `STAND_IN_READS` names, and
takes long enough over one that starts with `line` for those beside it to begin.
"""
import itertools
import json
import os
import threading
import time
from pathlib import Path

import torch


class Tensor:
    """A row of whole numbers, with the few operations the adapter applies to one."""

    def __init__(self, row):
        self.row, self.shape = row, (1, len(row))

    def __getitem__(self, index):
        return Tensor(self.row[index[1]])

    def sum(self):
        return sum(self.row)

    def numpy(self):
        return self

    def tobytes(self):
        return bytes(self.row)


class Pipeline:
    _preprocess_params, _postprocess_params = {"stride": 64}, {"aggregation_strategy": "simple"}

    def __init__(self):
        self.lock, self.reading, self.count = threading.Lock(), 0, itertools.count()

    def preprocess(self, text, stride):
        start = 0
        for line in text.splitlines():
            row = list(line.encode())
            yield {"input_ids": Tensor(row + [0] * 8), "attention_mask": Tensor([1] * len(row) + [0] * 8), "start": start}
            start += len(line) + 1

    def forward(self, window):
        text = window["input_ids"].tobytes().decode()
        assert not text.endswith("\0"), "padding is never read"
        slow = text.startswith("line")
        with self.lock:
            self.reading += 1
        time.sleep(0.3 if slow else 0)
        with self.lock:
            beside, number = self.reading, next(self.count)
        read = dict(text=text, pid=os.getpid(), set=torch.get_num_threads(), beside=beside, wait_policy=os.environ.get("OMP_WAIT_POLICY"))
        (Path(os.environ["STAND_IN_READS"]) / f"{os.getpid()}-{number}.json").write_text(json.dumps(read))
        time.sleep(0.1 if slow else 0)
        with self.lock:
            self.reading -= 1
        return {"logits": text.startswith("Wren")}

    def postprocess(self, outputs, aggregation_strategy):
        return [
            {"start": output["start"], "end": output["start"] + output["input_ids"].shape[1],
             "entity_group": "PATIENT", "score": 0.9}
            for output in outputs if output["logits"]]


class _Pretrained:
    @classmethod
    def from_pretrained(cls, model, local_files_only):
        return cls()

    def eval(self):
        return self


class AutoTokenizer(_Pretrained):
    pass


class AutoModelForTokenClassification(_Pretrained):
    pass


def pipeline(task, model, tokenizer, aggregation_strategy, stride, device):
    return Pipeline()
