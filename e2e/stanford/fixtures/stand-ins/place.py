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
