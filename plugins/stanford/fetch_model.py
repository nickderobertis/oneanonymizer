"""Post-install: place the pinned model revision inside the environment.

`snapshot_download` fetches the revision once per machine into the Hugging Face cache;
its files are then linked (or copied, across file systems) into `<environment>/model`,
which is the only place the adapter loads from, offline.
"""
import os
import shutil
import sys
from pathlib import Path

from huggingface_hub import snapshot_download

REPOSITORY = "StanfordAIMI/stanford-deidentifier-base"
REVISION = "661b9c1c717d3165512d440abc3700c386aefab6"
FILES = ["config.json", "pytorch_model.bin", "special_tokens_map.json", "tokenizer_config.json", "vocab.txt"]

snapshot = Path(snapshot_download(REPOSITORY, revision=REVISION, allow_patterns=FILES))
model = Path(sys.prefix) / "model"
model.mkdir(exist_ok=True)
for name in FILES:
    source, target = (snapshot / name).resolve(), model / name
    if not source.is_file():
        sys.exit(f"{REPOSITORY}@{REVISION} holds no {name}")
    target.unlink(missing_ok=True)
    try:
        os.link(source, target)
    except OSError:
        # Reached only with the cache on another file system, which a committed test would
        # need on every host; proved once by installing with HF_HOME on a tmpfs.
        shutil.copyfile(source, target)
(model / "revision").write_text(REVISION + "\n")
