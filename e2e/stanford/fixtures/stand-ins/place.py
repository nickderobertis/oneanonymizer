# llmlint: ignore-file[e2e_not_mocked] The adapter under test is the real one. Its tests start it dozens of times, and the real libraries and model take nine seconds of processor time to load each time; stanford.rs drives the same adapter with them.
"""Post-install: the stand-in modules where Python imports from, and the revision the adapter checks."""
import shutil
import sys
import sysconfig
from pathlib import Path

from adapter import REVISION

shutil.copytree("modules", sysconfig.get_path("purelib"), dirs_exist_ok=True)
model = Path(sys.prefix) / "model"
model.mkdir()
(model / "revision").write_text(REVISION + "\n")
