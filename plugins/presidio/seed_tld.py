"""Post-install: store tldextract's public suffix list inside the environment.

Presidio's e-mail recognizer validates domains with tldextract, which fetches the list
on first use. Fetching it here, into the directory the adapter names with
TLDEXTRACT_CACHE, leaves a scan with no request to make.
"""
import os
import sys
from pathlib import Path

cache = Path(sys.prefix) / "tldextract"
os.environ["TLDEXTRACT_CACHE"] = str(cache)

import tldextract  # noqa: E402  (reads TLDEXTRACT_CACHE at import)

tldextract.TLDExtract(cache_dir=str(cache)).update(fetch_now=True)
if not any(cache.rglob("*.json")):
    sys.exit(f"tldextract stored no suffix list under {cache}")
