# oneanonymizer contract

The SDK types are the source of these schemas. `oneanonymizer schema` emits them;
the core e2e suite compares that output, the SDK and the generated block below.

Workflow schema 1 is a flat graph. Steps without `needs` run in parallel on the
original input. Dependencies, including transitive dependencies, mask their findings
with one `*` per Unicode code point before the dependent reads the text, findings that the
ignore file or a replacement map accepts among them; a dependent's finding that holds only
text accepted before it is dropped. Every other finding survives in the union after its
step's policy.
Known real values always run on the original input, immune to policy, and to every ignore
but one that says `known: true` ([below](#exempting-a-known-value)).

Offsets count Unicode code points, per source. Each JSON string leaf is its own
JSON pointer source. Diff inputs use the changed path and added line number.
Text output reports path, line, column, label, plugin and quoted value, followed
by a summary; JSON output is findings as JSON lines followed by a summary object.
`--emit values` emits each distinct value once. Exits: 0 clean, 1 findings, 2 error.
`review check` has [two more](#reviewing).

Plugins use `oneanonymizer-plugin.toml`, with one uv environment per name and
version under `<data dir>/plugins/<name>/<version>/`. They are discovered under
`plugins.paths`, then under `share/oneanonymizer/plugins` of the installed prefix,
where a configured plugin of the same name replaces a shipped one. Each workflow step starts
one process, or [as many as you allow](#speed-and-memory), handshakes protocol 1, sends detect
requests, then shuts down; `replace` keeps its processes for the scans it repeats. When a plugin
crashes, closes stdout or answers too late, the error ends with the last lines it wrote to
stderr, at most 20 lines and 4096 bytes. The shipped `presidio` plugin also scans from an
environment that is read-only.
Proxy variables point at a closed port during scans, proven on Linux, macOS and
Windows. The subprocess boundary is not an operating system network sandbox. The
manifest, workflow and protocol are
versioned contracts: incompatible changes require a new accepted version.

A plugin that may report parts of words, as a model labelling word pieces does, declares
its word-level labels in its manifest: `spans = { PATIENT = "name", ID = "word", DATE = "date" }`. After the
step's policy, and before ignores and `replace` read them, findings under those labels are
aligned:

- one that starts or ends inside a word is widened to the whole word, and one that starts or
  ends on a `_` or `-` inside an identifier to the whole identifier;
- the pieces of one word become one finding, under the label that covers most of it;
- a `word` stops at a line break: one that runs across lines becomes one finding a line,
  without the punctuation and spaces at its outer ends, so `Ovw Ggiq` above a line that opens
  with `- ` is `Ovw Ggiq` alone. The `+` of a phone number's country code stays;
- a `word` that starts or ends inside digits joined by single dots covers the whole of them:
  the pieces `.4.` and `0` of `0.4.0` are one finding, `0.4.0`. The full stop after `0.5.`
  is no part of the number;
- one with no letter or digit, such as the `_` of `get_location`, is dropped;
- a `name` that runs across punctuation is trimmed to the name: `Lev Upton, born` is
  `Lev Upton`. `Upton, Lev` is one name;
- a `name` stops at a line break, and leaves out the key the next line opens with: `Elian` and
  `Fairbank` are the names in `first: Elian` above `last: Fairbank`;
- a `name` leaves out ordinary lowercase words, such as `its for` before `joe`, and is dropped
  when it holds no other word;
- a `name` that is only the extension of a file name, whatever the extension, is dropped: the
  `yaml` of `refill-notes.yaml`. A word after `Dr.`, an initial or a pronoun, as in
  `call me.joe`, or a capitalized one after a plain word, as in `left.Elian`, is none;
- a `name` leaves out the title it opens with, such as `Dr.`, `Mr.`, `Mrs.`, `Ms.`, `Mx.` or
  `Prof.`, and one made only of titles, greetings, filler words and words that address
  people in general, such as `Hi`, `Uh`, `guys` or `everyone`, is dropped. A capitalized filler
  word right after a title is a surname: `Dr. Oh`;
- a `date` that starts or ends inside an ISO 8601 calendar date or timestamp covers the whole
  of it, and one made only of weekday names, such as `Tuesdays`, is dropped.

In a whole `.json`, `.yaml` or `.yml` file that parses, a finding under one of those labels
that covers exactly a mapping key is dropped when the key starts with a lowercase ASCII
letter and holds only those, digits and underscores, such as `vars`: it is the document's
structure. The same text as a value is still reported, and so is a key that is a known
value, one a `patterns` step matches, or one written any other way, such as `Odalys:` or the
record number `48213377:`. `--json` leaves, standard input and `--git-diff` lines of a scan
hold no whole document, so nothing is dropped there. When `replace` finds the same text as a
value too, that text becomes a known value, and it is rewritten everywhere, the key
included.

Every other finding keeps its exact span: a `patterns` regex's `value` group, a label
without a declared span, and a finding carrying its own `replacement`. Only the title is left
out of any finding whose label has a `name` rule.

See the annotated [workflow](workflow.yaml), [ignore file](.oneanonymizer-ignore.yaml),
[replacement map](replacement-map.json), [plugin manifest](oneanonymizer-plugin.toml)
and [layered settings](oneanonymizer.yaml). All examples use synthetic values.

## Speed and memory

`plugins.processes` (`--plugins-processes`, `ONEANONYMIZER_PLUGINS_PROCESSES`) is how many
processes each detector, a plugin or a `script`, may run at once. It is 1 unless you set it,
which starts one process a step. With more, each process reads one text at a time and none starts
without a text to read, so texts are read side by side. The findings and their order, the
replacements and the exit code do not depend on it. When one process fails, the others are ended and the
command fails as it does with one: exit 2, the detector named, nothing written.

`plugins.threads` (`--plugins-threads`, `ONEANONYMIZER_PLUGINS_THREADS`) is how many threads each
of those processes computes on, or `auto`, the default, for the detector to choose. A detector
reads both in its environment: `ONEANONYMIZER_DETECTOR_PROCESSES` is the number of processes it
runs as, never more than there are texts, and `ONEANONYMIZER_DETECTOR_THREADS` is your number,
absent for `auto`. A detector that ignores them still works.

The shipped plugins use them so:

| Plugin | Threads of each process | Memory of each process |
| --- | --- | --- |
| `stanford` | with `auto`, the processors it may run on divided by its processes, rounded down and at least one, and never more than `OMP_NUM_THREADS` where you set that | 0.8 to 1.1 GB |
| `presidio` | one, whatever is set | about 120 MB |

- The processors are those the process may run on, so fewer under `taskset`. A container's limit on
  processor time is not seen: set `plugins.threads` there. Your own number is used as given,
  even where all processes together then have more threads than there are processors.
- One `stanford` process already uses every processor for a long text, whose parts it reads side
  by side. More processes pay off with many short texts, and each takes about ten seconds of
  processor time to load the model.
- `replace` scans again after replacing. `stanford` remembers what it found in up to 4,096 parts of
  512 tokens, about four million characters, and reads an unchanged part only once.

## Exempting a known value

An ignore entry with an exact `value` may add `known: true`, for test data and the like that a
detector or a list took for real:

```yaml
schema_version: 1
ignores:
  - value: "Faye"
    known: true
    paths: ["fixtures/**"]
    reason: "a name the tests invented"
```

It silences that value, known or not, wherever its `labels`, `plugins` and `paths` allow; a
known value's finding has the label `KNOWN_VALUE` and the plugin `known-values`. Without
`known: true`, no entry silences a value from `--known-values`, a `known-values` step or a
replacement map. Beside a `pattern` it is refused, with an error that names the entry.

- Exactly that value is silenced, in every form it is found in, such as `f a y e`. Another
  known value that stands inside it is not: with only `Faye Cresswell` exempted, a known `Faye`
  is still found and replaced there. An earlier run that replaced the name left a pair for each
  of its words in the map, so exempt those words too to leave the whole name as written.
- A longer value that contains it is still found and replaced whole.
- `replace` leaves the value as written and records no pair for it. Replacing a longer name
  that holds it records none for the words the two share. A pair the map already holds for the
  value stays in the map and rewrites nothing.
- Where a `pattern` rule replaces only its `match` group, a detector's finding is also silenced
  when that group is the value.

## Replacing

`oneanonymizer replace --workflow W [--replacement-map PATH] [--known-values FILE]...
(PATH... | --json FILE | --git-diff BASE [--include-untracked])
[--format json [--list-replacements]]` rewrites each finding in place by its label's rule in
the workflow's top-level `replace:` map, then scans the rewritten text with the same workflow. A workflow without `replace:` scans as before. Rules, by `with`:

- `name`: a fake person. The full name, `Last, First` and each part alone share the
  fake's matching parts. A word spelled out letter by letter gets one fake word spelled out.
  A title before the name stays as written: `Dr. Vance` becomes `Dr. Fenwick`. A name written
  in lowercase gets a lowercase fake, which the map holds capitalized.
  Fakes are drawn from 8,000 given names and 8,000 family names, each used for one real name,
  so one map can replace that many different first and last names. Names the map holds as real
  leave fewer, as no fake holds one, and a name with no fake left is reported.
  An initial stays one: beside `Marla Tovey`, whose fake is `Blair Stanmore`, `Marla T.` becomes
  `Blair S.` and `M. Tovey` becomes `B. Stanmore`. Where the map knows no fuller name, the
  initial is drawn, and a whole name learned later is given a fake that starts with it where one
  is free. Two people whose fakes are the same once shortened share the short one. An initial
  alone gets no pair in the map, and one an earlier release recorded, such as `T.`, is not found
  inside a fake.
- `date`, `phone`, `email`: another date, a `555-01xx` number, or an address at
  `example.com`. An ISO 8601 timestamp becomes another of the same format: its date and time
  change, and its precision and zone designator stay.
  No name in a fake email is a known value, a value the run finds or one the replacement map
  holds as an original. A mapped fake email whose name has since become one is drawn again.
- `digits`: as many other digits, written or said aloud as the original is.
- `pattern`: a fresh text of the `generate` regex. Every repetition in `generate` must be
  bounded. A class with printable ASCII members draws only those, so `\d` writes `0-9`.
  With `match`, the finding must match `match`, and only `match`'s group named `value` is
  rewritten. When `generate` runs out, no text is used twice, and the remaining values are
  reported.
- `token`: the `token` text.
- `remove`: the value is deleted.
- `keep`: the value is left as written and not reported.

The workflow fails to load, and nothing changes, on any of these: an unknown field, a
`generate` without a length limit, an invalid regex, or a `match` without a `value` group.

A replaced value is rewritten in every form it is written in:

- dates: ISO, numeric, named, ordinal or spoken, and said month first digit by digit:
  `oh three oh five nineteen eighty`, `oh three oh five one nine eight oh`, `three five
  eighty`;
- phones, and other runs of four or more digits such as member numbers and zip codes:
  digits, or said one by one, grouped or repeated: `four one five, five fifty-five,
  double one, two three`;
- names: reversed or alone, and each word spelled letter by letter: `d e s m o n d`;
- emails: written, or said aloud with the name spelled, as an initial and a word, or as
  words: `j smith at example dot com`;
- in every case: upper, lower or title case.

Built-in steps:

- `fields` labels JSON or YAML scalars by path, as in `with: {fields: [{path:
  patients.*.name, label: PATIENT}]}`. `*` is one key or index, and `**` is any number of
  them. A path also covers everything beneath it. It reads whole `.json`, `.yaml` and
  `.yml` files, so a scan of `--json` leaves, standard input or `--git-diff` lines gives it
  nothing to label; `replace` always reads whole files.
- `script` runs `with: {command: [...], settings: {...}}` from the repository root as a
  protocol 1 plugin. A relative program with a directory in it, like `tools/rule`, is a
  file under the root, and a bare name is found on `PATH`. Its hello declares its labels,
  and `settings` is sent with each detect request.
- `spoken` takes no settings and finds values said aloud with no known value:
  `SPOKEN_DATE`, `SPOKEN_PHONE` (seven or ten digits, or eleven starting with one),
  `SPOKEN_IDENTIFIER` (any other run of six to fifteen digits, and a run said one digit at a
  time that goes on past a date), `SPELLED_OUT` (three or more single letters in a row) and `SPOKEN_EMAIL` (words, `at`, and a domain said with
  `dot` ending in a domain ending such as `com`). A single number word, a single letter
  and `at` outside an address are no finding, and no finding crosses a line break.
- In `patterns` regexes, a group named `value` is the finding.
- `known-values` with `with: {forms: true}` finds every form of each real value in scans
  too. `replace` always does. `replace --known-values FILE` gives each real value it
  finds a fake of its kind, by how the value is written, and records it in the map. Two more
  settings choose what one step checks and where a value counts:
  - `file: PATH`, from the repository root, is the step's own list, one value a line. The step
    checks that list instead of the values the run is given, a scan finds its values anywhere,
    as it does those of `--known-values`, and `replace` gives them fakes the same way. A list
    that cannot be read fails the run before any step starts.
  - `whole_words: true` finds the step's values, in every form it looks for, only where they
    neither start nor end inside a word. A word is a run of letters, digits and accents: `id`
    is found in `user_id` and after the `\n` of a JSON string, and not in `valid`. The values
    the run is given stay found anywhere, by every scan, so list the ones to find only as
    words in a `file`.

  Findings of every such step are `KNOWN_VALUE`, and no policy silences one, nor any ignore without
  `known: true`. A value
  is found across a line break where its list has a space.

Any plugin's finding may carry an optional `replacement`. Without a map entry, that text
replaces the finding ahead of the label's rule.

The replacement map is flat JSON from real to fake. It is read when it exists and written
with each new pair. A deleted value is recorded as `[removed]`, which is never written into
text, so a `token` rule or a plugin replacement of `[removed]` is refused.
A value the map holds as real is found anywhere, like one of `--known-values`, with one
exception: one that the workflow lists only in `whole_words` steps, or a word of a name listed
there, is found and rewritten only as whole words, so that a scan given the map agrees with the
step. `--known-values`, or a `file` without `whole_words`, that also holds it takes precedence.
Fakes in the map are no finding, nor is text made only of fakes, in `replace` and in
`scan --replacement-map`. A `name` there may also hold titles, the greetings, filler words
and words addressing people in general that are never a name alone, and an `and` between two
fakes: with the fakes `Elian` and `Zane`, `Sure, Elian`, `Elian, guys` and `Elian and Zane`
are no finding. One that holds any other word still is. A value the map
holds as real is still a finding wherever it appears, even in a fake. `oneanonymizer fakes
--replacement-map PATH` prints each fake once, and `scan --replacement-map` and `ignores
sync` read the same file.

No fake `replace` draws holds a real value the map knows, not even inside a number: with
`47` real, `(213) 555-0147` is no fake, however its digits are grouped or said. A lone
letter, or a value found only as whole words, counts only as a word by itself, and the
domain of a fake email never counts. When a value joins the map, in a run or between runs,
the next `replace` draws each fake that holds it again and leaves every other fake as it
was. The earlier fake then becomes a real value of the map, with the new fake as its own, so
replacing text written with it rewrites it in every form. Of a name only one word of which
is drawn again, that word alone is recorded. Where every fake of a value's kind holds a real
one, its letters and digits are drawn at random in its shape, a date first from any year.
Where those do too, the fake stays, and a scan reports the value in it. A workflow's token
and a step's own replacement are written as given.

When the scan after replacing labels text that overlaps or directly adjoins a fake this run
drew, that fake is drawn again, every occurrence is rewritten with the new one, and the files
that change are scanned again, up to eight times. The map then holds only the new fake. A
finding still there after that, one elsewhere, and one at a fake the map already held or a
workflow or step named are reported.

A directory given to `scan` or `replace` covers the regular files in it and in the folders below
it, hidden ones included. Passed over, without a finding, are what Git or an `.ignore`
file ignores, `.git`, symbolic links, and every other entry that is no regular file when opened,
such as a device a sandbox mounted over a file. A regular file there that cannot be read ends
the run with an error that names it, and nothing is written. A path given by itself is never
passed over.

`--git-diff BASE` rewrites only lines added since `BASE`, and untracked files only with
`--include-untracked`. That flag passes over, without a finding, an untracked path that is no
regular file when opened, such as a device a sandbox mounted over a file or another repository's
directory: a branch can add no text from it. An untracked regular file that cannot be read ends
the run with an error that names it, and nothing is written. A value outside those lines stays unchanged. A symbolic link is handled
alike tracked or untracked: one to a directory or to nothing is skipped, and one to a file
changes that file only in the lines Git counts as added for the link, normally the first,
unless the run covers the file itself. `--json FILE` rewrites one JSON document. JSON and YAML stay valid: escapes and quotes are kept, and an unquoted
YAML scalar that cannot hold its replacement is quoted.

Each finding left is reported with its reason:

- no replace rule for the label;
- a value that is not of its rule's kind;
- no unused fake found, as when `generate` runs out;
- a fake that cannot be written in that form or scalar;
- an occurrence that crosses a JSON or YAML structure, or a line the diff did not add;
- a value found only after replacing, and not cleared by drawing its fake again.

A value that was replaced elsewhere is shown as `[replaced]`. Exits: 0 when nothing is left,
1 when something is, and 2 on an error, with no file or map changed: every file is
staged before any is replaced, and a map that is also a document is refused. The SDK's `replace`
and `fakes` do the same.

`--list-replacements`, with `--format json`, also prints one line for each value rewritten,
ahead of the findings and in the order of the sources and of the places in them:

```json
{"replacement":{"source":"visit.md","line":1,"original":"Wren Halloway","fake":"Blair Stanmore","label":"PATIENT","plugin":"patterns"}}
```

`line` is where the original stood before the run, `fake` is what was written there, empty for a
deleted value, and `label` and `plugin` name what found it: the finding of the whole name for one
of its words, and `KNOWN_VALUE` and `known-values` where only a list or the map knows it. The
schema is `replacement_record`. These lines hold the real values, so keep them where the
originals may be kept. Without the option, no output changes. The SDK gives the same list as
`ReplaceResult::replacements`. The summary's `replaced` may be lower: it counts a YAML scalar
that had to be quoted as one place, however many values in it were rewritten.

A worked example, with a workflow `workflow.yaml`:

```yaml
schema_version: 1
steps:
  people:
    uses: patterns
    with:
      values: [{value: "Wren Halloway", label: PATIENT}]
      regexes:
        - {regex: 'born (?P<value>\d{4}-\d{2}-\d{2})', label: BIRTH_DATE}
        - {regex: 'member (?P<value>QX-\d{6})', label: MEMBER_ID}
        - {regex: 'clinic \w+', label: FACILITY}
  record:
    uses: fields
    with:
      fields: [{path: patient.phone, label: PHONE}]
replace:
  PATIENT: {with: name}
  BIRTH_DATE: {with: date}
  PHONE: {with: phone}
  MEMBER_ID: {with: pattern, match: 'QX-(?P<value>\d{6})', generate: '9\d{5}'}
```

`visit.md` holds:

```text
Wren Halloway, born 1984-07-09, member QX-123456, seen at clinic Northfold.
Halloway, Wren called back on July 9th, 1984 to confirm; WREN HALLOWAY again.
```

`record.json` holds `{"patient": {"name": "Wren Halloway", "phone": "(555) 010-4477"}}`.
Then `oneanonymizer replace --workflow workflow.yaml --replacement-map map.json visit.md
record.json` prints this and exits 1:

```text
visit.md:1:60 FACILITY patterns "clinic Northfold" (no replace rule for label FACILITY)
8 replacement(s) in 2 file(s); 1 finding(s) left in 2 source(s)
```

The fakes are random on each first run. One run left:

```text
Blair Stanmore, born 1984-01-11, member QX-975949, seen at clinic Northfold.
Stanmore, Blair called back on January 11th, 1984 to confirm; BLAIR STANMORE again.
{"patient": {"name": "Blair Stanmore", "phone": "(213) 555-0116"}}
```

`map.json` then holds:

```json
{
  "(555) 010-4477": "(213) 555-0116",
  "123456": "975949",
  "1984-07-09": "1984-01-11",
  "Halloway": "Stanmore",
  "Wren": "Blair",
  "Wren Halloway": "Blair Stanmore"
}
```

Running again on `visit.md` with `--format json` reuses the map and replaces nothing more.
It prints the remaining finding as a JSON line with its `reason`, then
`{"summary":{"findings":1,"sources":1,"replaced":0,"changed":[]}}`.

## Reviewing

`oneanonymizer review` gives a reader all the text of a git range in portions, and proves
afterwards that none was left out. It reads the repository with Git, sends nothing anywhere,
fetches nothing, and keeps its state in one record file.

`review start --git-range <base>..<head> --record FILE [--parts N] [--portion-size TOKENS]
[--timings]` lists the distinct text of the commits the range holds: the lines of each file
version they add or change, each path the base does not have, and the commit messages. A
version only a merge commit holds and the target of a symbolic link are listed like any other.

- A line is read together with the line before and the line after it, because a value can run
  over a line's end. It is listed once for a path and its two neighbors, and not at all where
  the base holds it there between the same two. So a version that only moves or removes lines
  lists the lines that now stand beside others.
- It prints the number of portions, the unread ones and the estimated tokens of each part, and
  how many files are not text. `--timings` adds what the time went to, on standard error.
- A portion prints at most `--portion-size` tokens of four characters, 6,000 unless given and at
  least 1,500. `--parts` divides the text into parts of about one size. The same range, parts
  and portion size always give the same portions.
- On a record that exists, it keeps what was read and adds portions for what is new. It refuses
  another number of parts or another portion size.

`review next --record FILE [--part K]` prints the next unread portion, and nothing when every
one is read:

```text
portion 582641ad4e407996, part 2 of 2
margins: "+" to read, "*" to read, a part of a line, " " context, "~" context, a part of a line

[path 1] a.txt, commit 1a24c04a4c16, lines 19-21
  line 18
+ line 19
+ line twenty
+ line 21
  line 22
[check word mepate]
```

- Each piece has a heading, up to three lines of context on either side, and a margin that says
  what is to be read. Each path is a text of its own, `[path 3] the path itself`, and keeps its
  number above every piece of its file. Above those, a path over 200 characters is shown by its
  number and its first and last 80 characters.
- After a cut, the next piece repeats at least the last 1,000 characters, so a value of up to
  1,000 characters stands whole in one of the two. A line too long for one piece, of at most
  8,000 characters, is split the same way, and so are a long path and a long commit message.
- A byte that is not valid UTF-8, and a control character that could hide text on a terminal,
  is shown as `\xNN`.
- Check words stand through the portion, the last one at its end.

`review done --record FILE --portion ID --words "..." [--findings FILE]` marks a portion read. It
refuses, and stores nothing, unless the words are all of that portion's, in order. The findings
are JSON objects, one a line, each with a `value`, a `label` and a `place`, all in the reader's own
words; the schema is `review_finding`. `review findings --record FILE` prints them the same way.

`review check --record FILE [--record FILE ...] [--part K] [--git-range <base>..<head>]` reads what
the range holds, the one named or else the records' own, and compares that text with what the
portions marked read held. It never takes a record's word for what the range is. A record of
another range or another division counts for exactly the text it shares with this one, as long as
the repository still has the versions it names. A split line counts where the parts read overlap
by those 1,000 characters. With `--part K`, the first record decides what part K holds, and the
others count for what they hold of it. Its output names paths, commits and line numbers, and no
line of a file or a message. Exits:

| Code | Meaning |
| --- | --- |
| 0 | all of it is read |
| 2 | an error |
| 3 | some of it is in a portion not marked read: read on with `next` |
| 4 | some of it is in no portion of the records: run `start` with this range |

What is not read, and so not proven:

- the content of a file that is not text, which has a NUL byte in its first 8,000 bytes as Git
  decides it, and of a submodule. `start` counts them and `check` names each by its path, and
  neither makes `check` fail. Their paths are read;
- authors, committers, dates and signatures of commits, and the names of branches and tags;
- text the base or the history before it already holds.

A record holds Git object ids, digests, line numbers, and the findings with **their real
values: keep it only where those values may be.** Two readers use two records, and no command
shows one what is in the other's. Several processes may work on one record at once.

The SDK does the same with `review_start`, `review_next`, `review_done`, `review_check` and
`review_findings`.

<!-- generated schemas -->
```json
{
  "workflow": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Workflow",
    "type": "object",
    "properties": {
      "schema_version": {
        "type": "integer",
        "format": "uint32",
        "minimum": 0
      },
      "steps": {
        "type": "object",
        "additionalProperties": {
          "$ref": "#/$defs/Step"
        }
      },
      "replace": {
        "description": "How `replace` rewrites each label's findings; a label with no rule is reported.",
        "type": "object",
        "additionalProperties": {
          "$ref": "#/$defs/ReplaceRule"
        }
      }
    },
    "additionalProperties": false,
    "required": [
      "schema_version",
      "steps"
    ],
    "$defs": {
      "Step": {
        "type": "object",
        "properties": {
          "uses": {
            "type": "string"
          },
          "with": {
            "type": "object",
            "additionalProperties": true
          },
          "needs": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "policy": {
            "$ref": "#/$defs/Policy",
            "default": {}
          }
        },
        "additionalProperties": false,
        "required": [
          "uses"
        ],
        "if": {
          "properties": {
            "uses": {
              "const": "known-values"
            }
          }
        },
        "then": {
          "properties": {
            "with": {
              "description": "A `known-values` step's settings.",
              "type": "object",
              "properties": {
                "forms": {
                  "description": "Also find each value in every other form it can be written in.",
                  "type": "boolean"
                },
                "whole_words": {
                  "description": "Find this step's values only where they neither start nor end inside a word.",
                  "type": "boolean"
                },
                "file": {
                  "description": "This step's own list, one value a line, from the repository root; without it, the step\nchecks the values the run is given.",
                  "type": [
                    "string",
                    "null"
                  ],
                  "default": null
                }
              },
              "additionalProperties": false
            }
          }
        }
      },
      "Policy": {
        "type": "object",
        "properties": {
          "min_score": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "labels": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "drop_labels": {
            "type": "array",
            "items": {
              "type": "string"
            }
          }
        },
        "additionalProperties": false
      },
      "ReplaceRule": {
        "description": "One label's replacement, chosen by `with`.",
        "oneOf": [
          {
            "description": "A fake full name; a first or last name alone gets the matching part.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "name"
              }
            },
            "additionalProperties": false,
            "required": [
              "with"
            ]
          },
          {
            "description": "Another real date, written as the original is.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "date"
              }
            },
            "additionalProperties": false,
            "required": [
              "with"
            ]
          },
          {
            "description": "A number that cannot be dialled, in the original's punctuation or spoken digits.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "phone"
              }
            },
            "additionalProperties": false,
            "required": [
              "with"
            ]
          },
          {
            "description": "Other digits, as many, written or said aloud as the original is.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "digits"
              }
            },
            "additionalProperties": false,
            "required": [
              "with"
            ]
          },
          {
            "description": "An address at a reserved domain.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "email"
              }
            },
            "additionalProperties": false,
            "required": [
              "with"
            ]
          },
          {
            "description": "Random text matching `generate`; with `match`, only its `value` group is replaced.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "pattern"
              },
              "match": {
                "type": [
                  "string",
                  "null"
                ]
              },
              "generate": {
                "type": "string"
              }
            },
            "additionalProperties": false,
            "required": [
              "with",
              "generate"
            ]
          },
          {
            "description": "This fixed text.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "token"
              },
              "token": {
                "type": "string"
              }
            },
            "additionalProperties": false,
            "required": [
              "with",
              "token"
            ]
          },
          {
            "description": "The field emptied, or the text deleted.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "remove"
              }
            },
            "additionalProperties": false,
            "required": [
              "with"
            ]
          },
          {
            "description": "Left as it is and no finding, unless it is a known real value.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "keep"
              }
            },
            "additionalProperties": false,
            "required": [
              "with"
            ]
          }
        ]
      }
    }
  },
  "ignore_file": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "IgnoreFile",
    "type": "object",
    "properties": {
      "schema_version": {
        "type": "integer",
        "format": "uint32",
        "minimum": 0
      },
      "ignores": {
        "type": "array",
        "items": {
          "$ref": "#/$defs/Ignore"
        }
      }
    },
    "additionalProperties": false,
    "required": [
      "schema_version",
      "ignores"
    ],
    "$defs": {
      "Ignore": {
        "type": "object",
        "properties": {
          "labels": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "plugins": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "paths": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "reason": {
            "type": "string"
          },
          "value": {
            "type": "string"
          },
          "known": {
            "description": "Also silence the value where it is a known real one, and leave it as written.",
            "type": "boolean"
          },
          "pattern": {
            "type": "string"
          }
        },
        "required": [
          "reason"
        ],
        "oneOf": [
          {
            "type": "object",
            "properties": {
              "value": {
                "type": "string"
              },
              "known": {
                "description": "Also silence the value where it is a known real one, and leave it as written.",
                "type": "boolean"
              }
            },
            "required": [
              "value"
            ]
          },
          {
            "type": "object",
            "properties": {
              "pattern": {
                "type": "string"
              },
              "known": {
                "const": false
              }
            },
            "required": [
              "pattern"
            ]
          }
        ],
        "additionalProperties": false
      }
    }
  },
  "replacement_map": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Map_of_string",
    "type": "object",
    "additionalProperties": {
      "type": "string"
    }
  },
  "plugin_manifest": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "PluginManifest",
    "type": "object",
    "properties": {
      "name": {
        "type": "string"
      },
      "version": {
        "type": "string"
      },
      "protocols": {
        "type": "array",
        "items": {
          "type": "integer",
          "format": "uint32",
          "minimum": 0
        }
      },
      "labels": {
        "type": "array",
        "items": {
          "type": "string"
        }
      },
      "spans": {
        "description": "Labels whose findings are made whole words; any other label's findings stay exact.",
        "type": "object",
        "additionalProperties": {
          "$ref": "#/$defs/LabelSpan"
        }
      },
      "command": {
        "type": "array",
        "items": {
          "type": "string"
        }
      },
      "install": {
        "$ref": "#/$defs/Install"
      }
    },
    "additionalProperties": false,
    "required": [
      "name",
      "version",
      "protocols",
      "labels",
      "command",
      "install"
    ],
    "$defs": {
      "LabelSpan": {
        "description": "What a word-level label's findings cover, for a detector that may report parts of words.",
        "oneOf": [
          {
            "description": "Whole words and whole dotted numbers such as `0.4.0`, on one line, without the\npunctuation and spaces around them.",
            "type": "string",
            "const": "word"
          },
          {
            "description": "A person's name on one line: whole words, without a title or ordinary words beside it\nor what follows it across punctuation, and never a file extension or titles, greetings\nor filler words alone.",
            "type": "string",
            "const": "name"
          },
          {
            "description": "A date: whole words and whole ISO 8601 dates and timestamps, never weekday names alone.",
            "type": "string",
            "const": "date"
          }
        ]
      },
      "Install": {
        "type": "object",
        "properties": {
          "python": {
            "type": "string"
          },
          "requirements": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "index_urls": {
            "type": "array",
            "items": {
              "type": "string"
            },
            "default": []
          },
          "post_install": {
            "type": "array",
            "items": {
              "type": "array",
              "items": {
                "type": "string"
              }
            },
            "default": []
          }
        },
        "additionalProperties": false,
        "required": [
          "python",
          "requirements"
        ]
      }
    }
  },
  "plugin_protocol": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "PluginProtocol",
    "type": "object",
    "properties": {
      "request": {
        "$ref": "#/$defs/PluginRequest"
      },
      "response": {
        "$ref": "#/$defs/PluginResponse"
      }
    },
    "required": [
      "request",
      "response"
    ],
    "$defs": {
      "PluginRequest": {
        "oneOf": [
          {
            "type": "object",
            "properties": {
              "op": {
                "type": "string",
                "const": "hello"
              },
              "protocols": {
                "type": "array",
                "items": {
                  "type": "integer",
                  "format": "uint32",
                  "minimum": 0
                }
              }
            },
            "additionalProperties": false,
            "required": [
              "op",
              "protocols"
            ]
          },
          {
            "type": "object",
            "properties": {
              "op": {
                "type": "string",
                "const": "detect"
              },
              "protocol": {
                "type": "integer",
                "format": "uint32",
                "minimum": 0
              },
              "id": {
                "type": "string"
              },
              "text": {
                "type": "string"
              },
              "settings": {
                "type": "object",
                "additionalProperties": true
              }
            },
            "additionalProperties": false,
            "required": [
              "op",
              "protocol",
              "id",
              "text",
              "settings"
            ]
          },
          {
            "type": "object",
            "properties": {
              "op": {
                "type": "string",
                "const": "shutdown"
              }
            },
            "required": [
              "op"
            ],
            "additionalProperties": false
          }
        ]
      },
      "PluginResponse": {
        "anyOf": [
          {
            "$ref": "#/$defs/HelloResponse"
          },
          {
            "$ref": "#/$defs/DetectResponse"
          }
        ]
      },
      "HelloResponse": {
        "type": "object",
        "properties": {
          "protocol": {
            "type": "integer",
            "format": "uint32",
            "minimum": 0
          },
          "name": {
            "type": "string"
          },
          "version": {
            "type": "string"
          },
          "labels": {
            "type": "array",
            "items": {
              "type": "string"
            }
          }
        },
        "additionalProperties": false,
        "required": [
          "protocol",
          "name",
          "version",
          "labels"
        ]
      },
      "DetectResponse": {
        "type": "object",
        "properties": {
          "id": {
            "type": "string"
          },
          "findings": {
            "type": "array",
            "items": {
              "$ref": "#/$defs/SpanFinding"
            }
          }
        },
        "additionalProperties": false,
        "required": [
          "id",
          "findings"
        ]
      },
      "SpanFinding": {
        "type": "object",
        "properties": {
          "start": {
            "type": "integer",
            "format": "uint",
            "minimum": 0
          },
          "end": {
            "type": "integer",
            "format": "uint",
            "minimum": 0
          },
          "label": {
            "type": "string"
          },
          "score": {
            "type": "number",
            "format": "double"
          },
          "replacement": {
            "description": "The text to write in place of this finding, used before its label's rule.",
            "type": [
              "string",
              "null"
            ]
          }
        },
        "additionalProperties": false,
        "required": [
          "start",
          "end",
          "label",
          "score"
        ]
      }
    }
  },
  "finding": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Finding",
    "type": "object",
    "properties": {
      "source": {
        "type": "string"
      },
      "start": {
        "type": "integer",
        "format": "uint",
        "minimum": 0
      },
      "end": {
        "type": "integer",
        "format": "uint",
        "minimum": 0
      },
      "label": {
        "type": "string"
      },
      "plugin": {
        "type": "string"
      },
      "score": {
        "type": "number",
        "format": "double"
      },
      "value": {
        "type": "string"
      },
      "line": {
        "type": [
          "integer",
          "null"
        ],
        "format": "uint",
        "minimum": 0
      }
    },
    "additionalProperties": false,
    "required": [
      "source",
      "start",
      "end",
      "label",
      "plugin",
      "score",
      "value"
    ]
  },
  "replacement_record": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "ReplacementRecord",
    "description": "One place `replace` rewrote, which holds the real value it replaced.",
    "type": "object",
    "properties": {
      "source": {
        "type": "string"
      },
      "line": {
        "description": "The line it starts on before the run, from 1.",
        "type": "integer",
        "format": "uint",
        "minimum": 0
      },
      "original": {
        "description": "The text that was replaced, as it was written there.",
        "type": "string"
      },
      "fake": {
        "description": "The text written in its place; empty when the value was deleted.",
        "type": "string"
      },
      "label": {
        "description": "The label a step found the value under, for a word of a name the name's; `KNOWN_VALUE`\nwhere only a list or the replacement map knows it.",
        "type": "string"
      },
      "plugin": {
        "description": "The plugin or built-in step that found it.",
        "type": "string"
      }
    },
    "additionalProperties": false,
    "required": [
      "source",
      "line",
      "original",
      "fake",
      "label",
      "plugin"
    ]
  },
  "review_finding": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "ReviewFinding",
    "description": "What a reader found: a value, its label and its place, in the reader's own words.",
    "type": "object",
    "properties": {
      "value": {
        "type": "string"
      },
      "label": {
        "type": "string"
      },
      "place": {
        "type": "string"
      }
    },
    "additionalProperties": false,
    "required": [
      "value",
      "label",
      "place"
    ]
  }
}
```
<!-- end schemas -->
