"""Synthetic source lines: the clean background of a code diff.

Every line is assembled from the word lists below by a seeded RNG, in the shapes of
Python, Rust, TypeScript, YAML and Markdown. Nothing is read from any repository, so an
export is the same on every machine and holds nothing a detector should flag.
"""

from __future__ import annotations

import random

LANG_SHARE = [("py", 0.35), ("rs", 0.20), ("ts", 0.20), ("yaml", 0.10), ("md", 0.15)]
EXT = {"py": "py", "rs": "rs", "ts": "ts", "yaml": "yaml", "md": "md"}

VERBS = ["load", "parse", "render", "merge", "flush", "retry", "resolve", "collect", "encode", "decode",
         "split", "join", "filter", "sort", "fetch", "store", "validate", "schedule", "cancel", "expand"]
NOUNS = ["buffer", "token", "queue", "batch", "config", "worker", "cache", "index", "frame", "cursor",
         "header", "payload", "channel", "layout", "digest", "window", "segment", "handle", "report", "option"]
ADJECTIVES = ["pending", "stale", "ready", "empty", "partial", "sorted", "cached", "nested", "shared", "local"]
MODULES = ["core", "engine", "runtime", "storage", "render", "transport", "planner", "codec", "metrics", "layout"]
PROSE = ["the", "each", "every", "when", "before", "after", "while", "until", "because", "then",
         "result", "caller", "value", "state", "order", "step", "input", "output", "error", "limit",
         "is", "stays", "returns", "keeps", "reads", "writes", "skips", "holds", "needs", "drops",
         "once", "twice", "again", "first", "last", "next", "same", "whole", "single", "new"]
# Words a line is lengthened with, one per length, so any character count can be reached.
FILLER = ["a", "of", "and", "also", "still", "always", "exactly", "whenever", "otherwise", "regardless"]


def _name(rng: random.Random) -> str:
    return f"{rng.choice(VERBS)}_{rng.choice(NOUNS)}"


def _camel(rng: random.Random) -> str:
    return rng.choice(VERBS) + rng.choice(NOUNS).capitalize()


def _type(rng: random.Random) -> str:
    return rng.choice(ADJECTIVES).capitalize() + rng.choice(NOUNS).capitalize()


def _sentence(rng: random.Random) -> str:
    return " ".join(rng.choice(PROSE) for _ in range(rng.randint(5, 11)))


def _py(rng: random.Random) -> list[str]:
    name, arg, other = _name(rng), rng.choice(NOUNS), rng.choice(NOUNS)
    return rng.choice([
        [f"def {name}({arg}, {other}=None):", f'    """{_sentence(rng).capitalize()}."""',
         f"    {rng.choice(ADJECTIVES)} = [item for item in {arg} if item is not {other}]",
         f"    if not {rng.choice(ADJECTIVES)}_{arg}({arg}):", f'        raise ValueError("{_sentence(rng)}")',
         f"    return {_name(rng)}({arg})", ""],
        [f"class {_type(rng)}:", f"    # {_sentence(rng)}", f"    def __init__(self, {arg}):",
         f"        self.{arg} = {arg}", f"        self.{other} = {{}}", ""],
        [f"    for {arg} in {other}s:", f"        {_name(rng)}({arg}, limit={rng.randint(2, 64)})",
         f'        logger.debug("{rng.choice(VERBS)} %s", {arg})'],
        [f"from {rng.choice(MODULES)}.{rng.choice(MODULES)} import {_name(rng)}", f"import {rng.choice(MODULES)}"],
        [f"# {_sentence(rng)}", f"{arg.upper()}_LIMIT = {rng.randint(2, 512)}"],
        [f"def test_{name}():", f"    {arg} = {_name(rng)}([])", f"    assert {arg} == []", ""],
    ])


def _rs(rng: random.Random) -> list[str]:
    name, arg, kind = _name(rng), rng.choice(NOUNS), _type(rng)
    return rng.choice([
        [f"pub fn {name}({arg}: &{kind}) -> Result<{_type(rng)}> {{", f"    // {_sentence(rng)}",
         f"    let {rng.choice(ADJECTIVES)} = {arg}.{rng.choice(NOUNS)}s.iter().filter(|item| item.is_{rng.choice(ADJECTIVES)}());",
         f'    ensure!(!{arg}.is_empty(), "{_sentence(rng)}");', f"    Ok({_name(rng)}({arg})?)", "}", ""],
        ["#[derive(Debug, Clone)]", f"pub struct {kind} {{", f"    pub {arg}: Vec<{_type(rng)}>,",
         f"    pub {rng.choice(NOUNS)}_limit: usize,", "}", ""],
        [f"impl {kind} {{", f"    pub fn {rng.choice(VERBS)}(&self) -> usize {{", f"        self.{arg}.len()", "    }", "}", ""],
        [f"use crate::{rng.choice(MODULES)}::{{{_type(rng)}, {_type(rng)}}};"],
        ["#[test]", f"fn {name}_{rng.choice(ADJECTIVES)}() {{", f"    let {arg} = {kind}::default();",
         f"    assert_eq!({arg}.{rng.choice(VERBS)}(), {rng.randint(0, 9)});", "}", ""],
    ])


def _ts(rng: random.Random) -> list[str]:
    name, arg, kind = _camel(rng), rng.choice(NOUNS), _type(rng)
    return rng.choice([
        [f"export function {name}({arg}: {kind}): {_type(rng)} {{", f"  // {_sentence(rng)}",
         f"  const {rng.choice(ADJECTIVES)} = {arg}.{rng.choice(NOUNS)}s.filter((item) => item.{rng.choice(ADJECTIVES)});",
         f"  return {_camel(rng)}({arg});", "}", ""],
        [f"export interface {kind} {{", f"  {arg}: {_type(rng)}[];", f"  {rng.choice(NOUNS)}Limit: number;", "}", ""],
        [f'import {{ {_camel(rng)} }} from "./{rng.choice(MODULES)}";'],
        [f'it("{_sentence(rng)}", () => {{', f"  const {arg} = {name}([]);", f"  expect({arg}).toEqual([]);", "});", ""],
        [f"const {arg}Limit = {rng.randint(2, 512)};"],
    ])


def _yaml(rng: random.Random) -> list[str]:
    return rng.choice([
        [f"{rng.choice(NOUNS)}:", f"  {rng.choice(NOUNS)}_limit: {rng.randint(2, 512)}", f"  {rng.choice(ADJECTIVES)}: true"],
        [f"# {_sentence(rng)}", f"- name: {_name(rng)}", f"  run: just {rng.choice(VERBS)}"],
        [f"{rng.choice(MODULES)}:", f"  - {_name(rng)}", f"  - {_name(rng)}"],
    ])


def _md(rng: random.Random) -> list[str]:
    return rng.choice([
        [f"## {rng.choice(VERBS).capitalize()} the {rng.choice(NOUNS)}", "", f"{_sentence(rng).capitalize()}.", ""],
        [f"- `{_name(rng)}`: {_sentence(rng)}"],
        [f"{_sentence(rng).capitalize()}, {_sentence(rng)}.", ""],
        [f"| `{rng.choice(NOUNS)}` | {_sentence(rng)} |"],
    ])


BLOCKS = {"py": _py, "rs": _rs, "ts": _ts, "yaml": _yaml, "md": _md}
COMMENT = {"py": "# ", "rs": "// ", "ts": "// ", "yaml": "# ", "md": ""}


def code_file(count: int, rng: random.Random, used: set[str]) -> dict:
    """One synthetic source file of ``count`` lines, in a language drawn by ``LANG_SHARE``."""
    lang = rng.choices([lang for lang, _ in LANG_SHARE], [weight for _, weight in LANG_SHARE])[0]
    lines: list[str] = []
    while len(lines) < count:
        lines.extend(BLOCKS[lang](rng))
    stem = f"src/{rng.choice(MODULES)}/{_name(rng)}"
    path, n = f"{stem}.{EXT[lang]}", 2
    while path in used:
        path, n = f"{stem}_{n}.{EXT[lang]}", n + 1
    used.add(path)
    return {"path": path, "lang": lang, "lines": lines[:count]}


def fit_characters(files: list[dict], target: int, rng: random.Random) -> None:
    """Lengthen the files with trailing comment prose until their lines hold ``target`` characters.

    A realistic export is stated by its size in characters; this brings the synthetic code
    to the size that statement gives it, a word at a time over lines drawn by ``rng``.
    """
    missing = target - sum(len(line) + 1 for f in files for line in f["lines"])
    if missing < 0:
        raise ValueError(f"synthetic code already exceeds its character target by {-missing}")
    slots = [(f, i) for f in files for i, line in enumerate(f["lines"]) if line.strip()]
    if missing and not slots:
        raise ValueError("no line to lengthen")
    rng.shuffle(slots)
    opened: list[tuple[dict, int]] = []  # lines already ending in prose, which take a bare word
    width, turn, skipped = 100, 0, 0
    while missing:
        if missing <= len(FILLER) + 1 and opened:  # close the gap exactly: one word of the length left, or a full stop
            f, i = opened[0]
            f["lines"][i] += "." if missing == 1 else " " + FILLER[missing - 2]
            break
        f, i = slots[turn % len(slots)]
        turn += 1
        line = f["lines"][i]
        if len(line) >= width:
            skipped += 1
            if skipped == len(slots):  # every line is full at this width
                width, skipped = width + 20, 0
            continue
        skipped = 0
        prose = f["lang"] == "md" or (f, i) in opened or line.lstrip().startswith(COMMENT[f["lang"]].strip())
        added = (" " if prose else "  " + COMMENT[f["lang"]]) + rng.choice(PROSE)
        if (f, i) not in opened:
            opened.append((f, i))
        f["lines"][i] = line + added
        missing -= len(added)
