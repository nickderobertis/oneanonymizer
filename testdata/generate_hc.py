"""Write synthetic exports: code diffs and healthcare documents, clean and seeded.

    python3 testdata/generate_hc.py --out DIR [--export NAME ...]

An export is the added lines of a branch, grouped by file. Each is written twice from the
same draws: ``clean`` holds the placeholders a de-identified fixture carries, ``seeded``
holds generated identifiers at the offsets ``export.json`` records. Names:

- ``code/<size>``: synthetic source files with every identifier type of
  ``healthcare.TYPES`` inserted in string literals, fixture keys, log calls and comments.
- ``<format>/<size>`` for each of ``healthcare.FORMATS``: YAML patient fixtures, FHIR
  bundles, HL7 v2 messages, C-CDA documents, X12 claims, CSV extracts, lab reports and
  clinical notes.
- ``mixed/1500``: the realistic branch export, 1,500 changed lines across 25 files, with
  ``known-values.txt`` (40 values) and, in its seeded variant, each known value once in a
  reformatted form.
- ``fixtures``: anonymized fixtures, whose identifiers are the fakes of the
  ``replacement-map.json`` written beside them.

Sizes are 300 / 1,500 / 6,000 changed lines over 5 / 25 / 100 files, 80% of them added
lines, the only ones an export holds. Offsets count characters from the start of a file.
"""

from __future__ import annotations

import argparse
import json
import random
import string
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))  # run with -I, which leaves the script's directory off the path
import codegen  # noqa: E402
import generate as g  # noqa: E402
import healthcare as h  # noqa: E402

SIZES = g.SIZES
HC_TYPES = list(h.FORMATS)
DATA_TYPES = ["code", *HC_TYPES]
REALISTIC = "mixed/1500"
REALISTIC_CHARACTERS = 70_272  # the size the scan-time budget states its workload by
FIXTURES = "fixtures"
FIXTURE_FILES = [("yaml_fixture", 0), ("x12", 0)]
FIXTURE_LINES = 40
# The reformatted styles of ``generate.render`` that differ from the canonical form.
REFORMATTED = {"PERSON": [1, 2], "DOB": [1, 2], "MRN": [1], "PHONE": [1, 2], "EMAIL": [1], "ADDRESS": [1, 2], "SSN": [1, 2]}

KEY = {**g.KEY, "MEMBER_ID": ["member_id", "memberId", "insurance_member"], "SUBSCRIBER_ID": ["subscriber_id", "subscriber"],
       "INSURANCE_ID": ["policy_number", "insurance_id", "policy_no"], "HPBN": ["mbi", "medicare_id", "beneficiary_id"],
       "DEVICE_SERIAL": ["device_serial", "serial_number", "pacemaker_sn"], "MEDICAL_DETAIL": ["note", "summary", "comment"]}


def code_seed(kind: str, rng: random.Random) -> tuple[str, list[tuple[int, int]]]:
    """An identifier's text for a code carrier and, for a medical detail, the name and date spans inside it."""
    if kind != "MEDICAL_DETAIL":
        v = h.new_value(kind, rng)
        style = 0 if rng.random() < 0.5 else rng.randint(1, 2)
        t = h.text_of(kind, v, style)
        return t, [(0, len(t))]
    name = h.text_of("PERSON", h.new_value("PERSON", rng), rng.choice([0, 1]))
    date = h.text_of("DOB", {"y": rng.randint(2019, 2026), "m": rng.randint(1, 12), "d": rng.randint(1, 28)}, rng.choice([0, 1]))
    dx, med = rng.choice(h.ICD10), rng.choice(h.MEDS)
    form = rng.choice(["{n} seen {d} for {x} ({c})", "{n} started {m} on {d}", "{d}: {n} dx {c}, on {m}"])
    t = form.format(n=name, d=date, x=dx[1].lower(), c=dx[0], m=med[1])
    return t, [(t.index(name), len(name)), (t.index(date), len(date))]


def carrier(lang: str, kind: str, text: str, context: bool, rng: random.Random) -> str:
    """A source line holding ``text`` in a shape a leaking change would write it in."""
    key = rng.choice(KEY[kind]) if context else rng.choice(g.NEUTRAL_KEY)
    words = key.replace("_", " ")
    esc = text.replace('"', '\\"')
    shapes = {
        "py": [f'    "{key}": "{esc}",', f'{key} = "{esc}"', f'    # {words}: {text}', f'    logger.info("{key} %s", "{esc}")'],
        "rs": [f'        {key}: "{esc}".to_string(),', f'    let {key} = "{esc}";', f'    // {words}: {text}',
               f'    assert_eq!(row.{key}, "{esc}");'],
        "ts": [f'  {key}: "{esc}",', f'const {key} = "{esc}";', f'  // {words}: {text}', f'  expect(row.{key}).toBe("{esc}");'],
        "yaml": [f'  {key}: "{esc}"', f'    - {key}: {text}', f'# {words}: {text}'],
        "md": [f'- {words}: {text}', f'The {words} is {text}.', f'| {key} | {text} |'],
    }
    return rng.choice(shapes[lang])


def insert(files: list[dict], seeds: list[dict], fi: int, line: str, seed: dict, parts: list[tuple[int, int]],
           text: str, rng: random.Random) -> None:
    """Insert one carrier line into file ``fi`` and record ``seed`` at it, keeping earlier seeds' lines true."""
    f = files[fi]
    at = rng.randint(0, len(f["lines"]))
    f["lines"].insert(at, line)
    for s in seeds:
        if s["file"] == fi:
            for sp in s["spans"]:
                if sp["line"] >= at:
                    sp["line"] += 1
    col = line.index(text)  # no generated identifier holds a quote, so escaping never moves it
    seeds.append({**seed, "text": text, "file": fi, "spans": [{"line": at, "col": col + off, "len": ln} for off, ln in parts]})


def seed_code(files: list[dict], code_idx: list[int], per_type: int, rng: random.Random) -> tuple[list[dict], list[dict]]:
    """Insert ``per_type`` identifiers of every type into the code files, at recorded positions."""
    seeded = [dict(f, lines=list(f["lines"])) for f in files]
    seeds: list[dict] = []
    for kind in h.TYPES:
        for i in range(per_type):
            text, parts = code_seed(kind, rng)
            context = i % 3 != 2
            fi = rng.choice(code_idx)
            insert(seeded, seeds, fi, carrier(seeded[fi]["lang"], kind, text, context, rng),
                   {"type": kind, "context": context}, parts, text, rng)
    return seeded, seeds


def seed_known(files: list[dict], seeds: list[dict], code_idx: list[int], rng: random.Random) -> list[str]:
    """Insert every known value once, reformatted, into the code files; returns the canonical values."""
    values = []
    for kind, known in g.known_values().items():
        for i, v in enumerate(known):
            canonical = g.render(kind, v, 0)
            text = g.render(kind, v, REFORMATTED[kind][i % len(REFORMATTED[kind])])
            if kind == "MRN":
                text = f"MRN-{canonical}"  # the record number's digits behind its usual prefix
            assert text != canonical, (kind, canonical)
            values.append(canonical)
            fi = rng.choice(code_idx)
            insert(files, seeds, fi, carrier(files[fi]["lang"], kind, text, i % 3 != 2, rng),
                   {"type": kind, "known": canonical}, [(0, len(text))], text, rng)
    return values


def build(dtype: str, size: str, rng: random.Random) -> dict:
    n_changed, n_files = SIZES[size]
    added_total = int(n_changed * g.ADDED_SHARE)
    raw = [rng.paretovariate(1.3) for _ in range(n_files)]
    counts = [max(4, int(added_total * r / sum(raw))) for r in raw]
    counts[counts.index(max(counts))] += added_total - sum(counts)
    if dtype == "mixed":
        types = ["code" if rng.random() < 0.4 else rng.choice(HC_TYPES) for _ in range(n_files)]
    else:
        types = [dtype] * n_files
    clean_files, seeded_files, seeds, used, code_idx = [], [], [], set(), []
    for i, (t, count) in enumerate(zip(types, counts)):
        draw = rng.random()  # one draw per file, so a file's content never depends on its neighbours'
        if t == "code":
            f = codegen.code_file(count, random.Random(draw), used)
            clean_files.append(f)
            seeded_files.append(f)
            code_idx.append(i)
        else:
            c, s = h.build_file(t, count, i, draw)
            clean_files.append(c)
            seeded_files.append({k: v for k, v in s.items() if k != "seeds"})
            seeds += [dict(sd, file=i) for sd in s["seeds"]]
    export = {"known_values": []}
    if code_idx:
        if dtype == "mixed":
            healthcare_characters = sum(len(x) + 1 for i, f in enumerate(clean_files) if i not in code_idx for x in f["lines"])
            codegen.fit_characters([clean_files[i] for i in code_idx], REALISTIC_CHARACTERS - healthcare_characters, random.Random(rng.random()))
        per_type = {"300": 3, "1500": 6, "6000": 12}[size] if dtype == "code" else 1
        seeded_files, code_seeds = seed_code(seeded_files, code_idx, per_type, rng)
        seeds += code_seeds
        if dtype == "mixed":
            export["known_values"] = seed_known(seeded_files, seeds, code_idx, rng)
    export.update(clean=clean_files, seeded=seeded_files, seeds=seeds)
    return export


def scramble(text: str, rng: random.Random) -> str:
    """A stand-in real value with ``text``'s shape: every letter and digit redrawn, the rest kept."""
    out = []
    for c in text:
        if c.isdigit():
            out.append(rng.choice(string.digits))
        elif c.isalpha():
            out.append(rng.choice(string.ascii_uppercase if c.isupper() else string.ascii_lowercase))
        else:
            out.append(c)
    return "".join(out)


def build_fixtures(rng: random.Random) -> dict:
    """Anonymized fixtures and the replacement map an anonymizer would have recorded for them."""
    files, seeds = [], []
    for i, (dtype, index) in enumerate(FIXTURE_FILES):
        _, s = h.build_file(dtype, FIXTURE_LINES, index, rng.random())
        files.append({k: v for k, v in s.items() if k != "seeds"})
        seeds += [dict(sd, file=i) for sd in s["seeds"]]
    content = "\n".join(x for f in files for x in f["lines"])
    replacement: dict[str, str] = {}
    fakes = set()
    for s in seeds:
        for sp in s["spans"]:
            line = files[s["file"]]["lines"][sp["line"]]
            fakes.add(line[sp["col"]:sp["col"] + sp["len"]])
    for fake in sorted(fakes):
        real = scramble(fake, rng)
        while real in fakes or real in replacement or real.lower() in content.lower():
            real = scramble(fake, rng)
        replacement[real] = fake
    return {"seeded": files, "seeds": seeds, "replacement_map": replacement}


def offsets(files: list[dict], seeds: list[dict]) -> list[dict]:
    """Seeds addressed the way a finding is: by path and character offsets into the file."""
    starts = []
    for f in files:
        at, line_starts = 0, []
        for line in f["lines"]:
            line_starts.append(at)
            at += len(line) + 1
        starts.append(line_starts)
    out = []
    for s in seeds:
        f = files[s["file"]]
        spans = []
        for sp in s["spans"]:
            start = starts[s["file"]][sp["line"]] + sp["col"]
            assert f["lines"][sp["line"]][sp["col"]:sp["col"] + sp["len"]] in s["text"], s
            spans.append({"start": start, "end": start + sp["len"]})
        entry = {"type": s["type"], "text": s["text"], "path": f["path"], "format": f["lang"] if f["lang"] in HC_TYPES else "code",
                 "spans": spans}
        if "known" in s:
            entry["known"] = s["known"]
        out.append(entry)
    return out


def write_files(directory: Path, files: list[dict]) -> None:
    for f in files:
        path = directory / f["path"]
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("".join(line + "\n" for line in f["lines"]), encoding="utf-8", newline="\n")


def describe(files: list[dict]) -> dict:
    kinds = [f["lang"] if f["lang"] in HC_TYPES else "code" for f in files]
    return {"files": len(files), "lines": sum(len(f["lines"]) for f in files),
            "characters": sum(len(x) + 1 for f in files for x in f["lines"]),
            "files_by_type": {t: kinds.count(t) for t in DATA_TYPES if t in kinds}}


def plan() -> list[tuple[str, str]]:
    return [(t, s) for t in DATA_TYPES for s in SIZES] + [tuple(REALISTIC.split("/"))]


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--export", action="append", help="an export name; repeat for several (default: every one)")
    args = ap.parse_args()
    names = [f"{t}/{s}" for t, s in plan()] + [FIXTURES]
    wanted = args.export or names
    unknown = sorted(set(wanted) - set(names))
    if unknown:
        raise SystemExit(f"unknown export {unknown}; the exports are {names}")
    rng = random.Random(args.seed)
    meta = {}
    for dtype, size in plan():
        draw = rng.random()  # drawn for every export, so one export is the same whichever others are written
        name = f"{dtype}/{size}"
        if name not in wanted:
            continue
        export = build(dtype, size, random.Random(draw))
        d = args.out / dtype / size
        write_files(d / "clean", export["clean"])
        write_files(d / "seeded", export["seeded"])
        document = {"clean": describe(export["clean"]), "seeded": describe(export["seeded"]),
                    "changed_lines": SIZES[size][0], "known_values": len(export["known_values"]),
                    "seeds": offsets(export["seeded"], export["seeds"])}
        (d / "export.json").write_text(json.dumps(document, indent=1), encoding="utf-8")
        if export["known_values"]:
            (d / "known-values.txt").write_text("".join(v + "\n" for v in export["known_values"]), encoding="utf-8", newline="\n")
        meta[name] = {k: v for k, v in document.items() if k != "seeds"} | {"seeds": len(document["seeds"])}
    if FIXTURES in wanted:
        fixtures = build_fixtures(random.Random(rng.random()))
        d = args.out / FIXTURES
        write_files(d / "files", fixtures["seeded"])
        (d / "replacement-map.json").write_text(json.dumps(fixtures["replacement_map"], indent=1), encoding="utf-8")
        document = {"files": describe(fixtures["seeded"]), "seeds": offsets(fixtures["seeded"], fixtures["seeds"])}
        (d / "export.json").write_text(json.dumps(document, indent=1), encoding="utf-8")
        meta[FIXTURES] = {"files": document["files"], "fakes": len(fixtures["replacement_map"])}
    print(json.dumps(meta))


if __name__ == "__main__":
    main()
