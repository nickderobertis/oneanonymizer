"""Post-install: store the public suffix list inside the environment.

Presidio's e-mail recognizer validates domains with tldextract, which fetches the list
on first use. Fetching it here, into the file the adapter hands tldextract, leaves a scan
with no request to make and nothing to write.
"""
import sys

import tldextract
from adapter import SUFFIX_LIST

fetched = tldextract.TLDExtract(cache_dir=None).tlds
SUFFIX_LIST.write_text("".join(f"{suffix}\n" for suffix in sorted(fetched)), encoding="utf-8")
stored = tldextract.TLDExtract(
    cache_dir=None, suffix_list_urls=[SUFFIX_LIST.as_uri()], fallback_to_snapshot=False).tlds
if set(stored) != set(fetched):
    sys.exit(f"tldextract does not read back the suffix list stored at {SUFFIX_LIST}")
