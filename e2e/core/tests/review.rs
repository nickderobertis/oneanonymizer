//! `oneanonymizer review` over git repositories each test makes for itself.
// llmlint: ignore-block[binary_e2e_is_its_own_crate] The task that added these commands keeps the tests of their behavior in this fixture suite, which SDK changes select by design.
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

/// `check`'s documented exit codes.
const UNREAD: i32 = 3;
const NOT_COVERED: i32 = 4;
/// What a cut repeats, as documented.
const OVERLAP: usize = 1000;
/// The smallest portion `start` takes, in tokens and in characters.
const SMALL: &str = "1500";
const SMALL_CHARACTERS: usize = 6000;

fn binary() -> PathBuf {
    let executable = std::env::current_exe().unwrap();
    let built = executable.parent().unwrap().parent().unwrap();
    built.join(if cfg!(windows) {
        "oneanonymizer.exe"
    } else {
        "oneanonymizer"
    })
}

/// What a commit does to one path.
enum Edit {
    File(Vec<u8>),
    Link(&'static str),
    Submodule,
    Delete,
}
fn file(content: impl AsRef<[u8]>) -> Edit {
    Edit::File(content.as_ref().to_vec())
}

/// A repository written with `git fast-import`, so a path or a message of any shape is
/// possible with nothing checked out.
struct History {
    temp: TempDir,
}
impl History {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let history = Self { temp };
        history.git(&["init", "-q"], b"");
        history
    }
    fn root(&self) -> &Path {
        self.temp.path()
    }
    fn git(&self, args: &[&str], input: &[u8]) -> String {
        let mut child = Command::new("git")
            .args(args)
            .current_dir(self.root())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }
    /// Commits `edits` on the first parent's tree and gives the commit's id.
    fn commit(
        &self,
        parents: &[&String],
        message: impl AsRef<[u8]>,
        edits: &[(&[u8], Edit)],
    ) -> String {
        let mut stream = b"feature done\ncommit refs/heads/made\nmark :1\n".to_vec();
        stream.extend(b"committer A Writer <writer@example.com> 1700000000 +0000\n");
        let data = |bytes: &[u8], stream: &mut Vec<u8>| {
            stream.extend(format!("data {}\n", bytes.len()).bytes());
            stream.extend(bytes);
            stream.push(b'\n');
        };
        data(message.as_ref(), &mut stream);
        for (index, parent) in parents.iter().enumerate() {
            let word = if index == 0 { "from" } else { "merge" };
            stream.extend(format!("{word} {parent}\n").bytes());
        }
        if parents.is_empty() {
            stream.extend(b"deleteall\n");
        }
        for (path, edit) in edits {
            let quoted: String = path.iter().map(|b| format!("\\{b:03o}")).collect();
            let (mode, content): (&str, &[u8]) = match edit {
                Edit::Delete => {
                    stream.extend(format!("D \"{quoted}\"\n").bytes());
                    continue;
                }
                Edit::Submodule => {
                    let commit = "1234567890123456789012345678901234567890";
                    stream.extend(format!("M 160000 {commit} \"{quoted}\"\n").bytes());
                    continue;
                }
                Edit::File(content) => ("100644", content),
                Edit::Link(target) => ("120000", target.as_bytes()),
            };
            stream.extend(format!("M {mode} inline \"{quoted}\"\n").bytes());
            data(content, &mut stream);
        }
        stream.extend(b"done\n");
        // Without its branch, the next commit's parents are only those it names.
        self.git(&["update-ref", "-d", "refs/heads/made"], b"");
        self.git(&["fast-import", "--quiet", "--force"], &stream);
        self.git(&["rev-parse", "refs/heads/made"], b"")
    }
    fn command(&self) -> Command {
        let mut command = Command::new(binary());
        command.current_dir(self.root()).arg("review");
        command
    }
    fn review(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }
    fn succeed(&self, args: &[&str]) -> String {
        let out = self.review(args);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
    fn start(&self, record: &str, base: &str, head: &str, more: &[&str]) -> String {
        let range = format!("{base}..{head}");
        self.succeed(&[&["start", "--git-range", &range, "--record", record], more].concat())
    }
    fn next(&self, record: &str, part: Option<usize>) -> Option<Portion> {
        let part = part.map(|part| part.to_string());
        let mut args = vec!["next", "--record", record];
        args.extend(part.iter().flat_map(|part| ["--part", part]));
        let text = self.succeed(&args);
        (!text.is_empty()).then(|| Portion::parse(text))
    }
    fn done(&self, record: &str, portion: &Portion) {
        let words = portion.words.join(" ");
        self.succeed(&[
            "done",
            "--record",
            record,
            "--portion",
            &portion.id,
            "--words",
            &words,
        ]);
    }
    /// Reads every unread portion of the record, or of one part, and gives them.
    fn read(&self, record: &str, part: Option<usize>) -> Vec<Portion> {
        let mut portions = Vec::new();
        while let Some(portion) = self.next(record, part) {
            self.done(record, &portion);
            portions.push(portion);
        }
        portions
    }
    fn check(&self, code: i32, args: &[&str]) -> String {
        let out = self.review(&[&["check"], args].concat());
        assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
    fn refuse(&self, args: &[&str], reason: &str) {
        let out = self.review(args);
        let error = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        assert!(error.contains(reason), "{error}");
        assert!(out.stdout.is_empty());
    }
    fn bytes(&self, record: &str) -> Vec<u8> {
        std::fs::read(self.root().join(record)).unwrap()
    }
}

struct Piece {
    /// The text it is of: a path's number, or a message's commit.
    of: String,
    heading: String,
    lines: Vec<(char, String)>,
}
impl Piece {
    fn is_message(&self) -> bool {
        self.of.starts_with("message")
    }
    fn is_path(&self) -> bool {
        self.heading.contains("] the path itself, commit ")
    }
    /// The text as the reader sees it, margins aside.
    fn text(&self) -> String {
        let lines: Vec<_> = self.lines.iter().map(|(_, text)| text.as_str()).collect();
        lines.join("\n")
    }
    /// Each line given to read, between the two it is shown between.
    fn between(&self) -> Vec<Between> {
        let at = |index: Option<usize>| Some(self.lines.get(index?)?.1.clone());
        (0..self.lines.len())
            .filter(|index| self.lines[*index].0 == '+')
            .map(|index| {
                (
                    at(index.checked_sub(1)),
                    self.lines[index].1.clone(),
                    at(Some(index + 1)),
                )
            })
            .collect()
    }
}
type Between = (Option<String>, String, Option<String>);

struct Portion {
    id: String,
    words: Vec<String>,
    printed: String,
    pieces: Vec<Piece>,
}
impl Portion {
    fn parse(printed: String) -> Self {
        let mut lines = printed.strip_suffix('\n').unwrap().split('\n');
        let first = lines.next().unwrap();
        let id = first["portion ".len()..].split(',').next().unwrap().into();
        assert!(lines.next().unwrap().starts_with("margins: "));
        let (mut words, mut pieces) = (Vec::new(), Vec::<Piece>::new());
        for line in lines {
            if let Some(word) = line.strip_prefix("[check word ") {
                words.push(word.strip_suffix(']').unwrap().to_owned());
            } else if line.starts_with('[') {
                let of = if line.starts_with("[message]") {
                    format!("message {}", &line["[message] commit ".len()..][..12])
                } else {
                    line[1..line.find(']').unwrap()].to_owned()
                };
                pieces.push(Piece {
                    of,
                    heading: line.into(),
                    lines: Vec::new(),
                });
            } else if !line.is_empty() {
                let (margin, text) = line.split_at(2);
                assert!(["+ ", "* ", "  ", "~ "].contains(&margin), "{line:?}");
                let margin = margin.chars().next().unwrap();
                pieces.last_mut().unwrap().lines.push((margin, text.into()));
            }
        }
        Self {
            id,
            words,
            printed,
            pieces,
        }
    }
}

fn pieces(portions: &[Portion]) -> Vec<&Piece> {
    portions
        .iter()
        .flat_map(|portion| &portion.pieces)
        .collect()
}
/// The path of each number, from the pieces of paths that no cut splits.
fn paths(portions: &[Portion]) -> BTreeMap<String, String> {
    pieces(portions)
        .into_iter()
        .filter(|piece| piece.is_path())
        .map(|piece| (piece.of.clone(), piece.text()))
        .collect()
}

/// What the lines of a text are between, written as the portions show them.
fn between(text: &str) -> Vec<Between> {
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    (0..lines.len())
        .map(|index| {
            (
                index.checked_sub(1).map(|before| lines[before].clone()),
                lines[index].clone(),
                lines.get(index + 1).cloned(),
            )
        })
        .collect()
}
fn numbered(name: &str, lines: std::ops::Range<usize>) -> String {
    lines.map(|line| format!("{name} line {line}\n")).collect()
}

#[test]
fn portions_hold_every_line_path_and_message_of_the_range_once() {
    let h = History::new();
    let kept = numbered("kept", 0..30);
    let base = h.commit(&[], "the base", &[(b"kept.txt", file(&kept))]);
    let changed = kept.replace("kept line 12\n", "first change\n");
    let one = h.commit(
        &[&base],
        "one\n\nwith a body\n",
        &[
            (b"kept.txt", file(&changed)),
            (b"gone.txt", file("a file\nlater removed\n")),
            (b"link", Edit::Link("where/it/points")),
            (b"latin.txt", file(b"caf\xe9 \xff\ntab\there\x1b[8m\r\n")),
        ],
    );
    let again = kept.replace("kept line 12\n", "second change\n");
    let two = h.commit(
        &[&one],
        "two",
        &[(b"kept.txt", file(&again)), (b"gone.txt", Edit::Delete)],
    );
    let side = h.commit(&[&one], "side", &[(b"side.txt", file("on a side\n"))]);
    // The merge resolves kept.txt to text neither side holds, and adds a file of its own.
    let merged = kept.replace("kept line 12\n", "only in the merge\n");
    let head = h.commit(
        &[&two, &side],
        "a merge",
        &[
            (b"kept.txt", file(&merged)),
            (b"side.txt", file("on a side\n")),
            (b"merge.txt", file("made by the merge\n")),
        ],
    );
    h.start("record", &base, &head, &[]);
    let portions = h.read("record", None);

    let mut found: BTreeMap<String, Vec<Between>> = BTreeMap::new();
    let mut names = paths(&portions);
    let new_paths: BTreeSet<_> = names.values().cloned().collect();
    assert_eq!(
        new_paths,
        BTreeSet::from(["gone.txt", "link", "latin.txt", "side.txt", "merge.txt"].map(Into::into))
    );
    assert_eq!(names.len(), new_paths.len());
    for piece in pieces(&portions) {
        if !piece.is_message() && !piece.is_path() {
            let path = names.entry(piece.of.clone()).or_insert("kept.txt".into());
            assert!(
                piece
                    .heading
                    .starts_with(&format!("[{}] {path}, commit ", piece.of)),
                "{}",
                piece.heading
            );
            found
                .entry(path.clone())
                .or_default()
                .extend(piece.between());
        }
    }
    let held: BTreeSet<_> = between(&kept).into_iter().collect();
    let expected = BTreeMap::from([
        ("kept.txt", vec![changed, again, merged]),
        ("gone.txt", vec!["a file\nlater removed\n".into()]),
        ("link", vec!["where/it/points".into()]),
        // A carriage return that ends a line stays; bytes no terminal shows are escaped.
        (
            "latin.txt",
            vec!["caf\\xe9 \\xff\ntab\there\\x1b[8m\r\r\n".into()],
        ),
        ("side.txt", vec!["on a side\n".into()]),
        ("merge.txt", vec!["made by the merge\n".into()]),
    ]);
    assert_eq!(found.len(), expected.len());
    for (path, versions) in expected {
        let mut wanted: BTreeSet<Between> =
            versions.iter().flat_map(|text| between(text)).collect();
        wanted.retain(|line| !held.contains(line));
        let listed = &found[path];
        assert_eq!(listed.len(), wanted.len(), "{path} lists a line twice");
        assert_eq!(listed.iter().cloned().collect::<BTreeSet<_>>(), wanted);
    }
    let messages: BTreeSet<_> = pieces(&portions)
        .into_iter()
        .filter(|piece| piece.is_message())
        .map(Piece::text)
        .collect();
    let written = ["one\n\nwith a body", "two", "side", "a merge"];
    assert_eq!(messages, written.map(Into::into).into());
    assert!(
        h.check(0, &["--record", "record"])
            .contains("0 text(s) unread")
    );
}

#[test]
fn a_new_line_stands_among_the_lines_around_it_which_are_marked_as_context() {
    let h = History::new();
    let text = numbered("old", 0..20);
    let base = h.commit(&[], "base", &[(b"a.txt", file(&text))]);
    let changed = text.replace("old line 9\n", "old line 9\nnew text\n");
    let head = h.commit(&[&base], "change", &[(b"a.txt", file(changed))]);
    h.start("record", &base, &head, &[]);
    let portions = h.read("record", None);
    let listed: Vec<_> = pieces(&portions)
        .into_iter()
        .filter(|piece| !piece.is_message())
        .collect();
    assert_eq!(listed.len(), 1);
    let shown: Vec<_> = listed[0]
        .lines
        .iter()
        .map(|(margin, text)| (*margin, text.as_str()))
        .collect();
    // The two lines beside the new one have a new neighbor, so they are read again too.
    let expected = [
        (' ', "old line 6"),
        (' ', "old line 7"),
        (' ', "old line 8"),
        ('+', "old line 9"),
        ('+', "new text"),
        ('+', "old line 10"),
        (' ', "old line 11"),
        (' ', "old line 12"),
        (' ', "old line 13"),
    ];
    assert_eq!(shown, expected);
}

#[test]
fn a_complete_record_fails_a_range_that_holds_one_more_text() {
    let h = History::new();
    let version = |middle: &str| file(numbered("a", 0..9) + middle + "\n" + &numbered("b", 0..9));
    let base = h.commit(&[], "base", &[(b"a.txt", version("zero"))]);
    let one = h.commit(&[&base], "one", &[(b"a.txt", version("one"))]);
    let last = |parent: &String| {
        h.commit(
            &[parent],
            "three",
            &[(b"a.txt", version("three")), (b"extra", Edit::Delete)],
        )
    };
    let read = last(&one);
    h.start("record", &base, &read, &[]);
    h.read("record", None);
    h.check(0, &["--record", "record"]);

    let version_between = h.commit(&[&one], "three", &[(b"a.txt", version("two"))]);
    let path_between = h.commit(&[&one], "three", &[(b"extra", file(""))]);
    let message_between = h.commit(&[&one], "an unread message", &[]);
    for (between, place) in [
        (
            &version_between,
            format!("a.txt, commit {version_between}, lines 9-11"),
        ),
        (
            &path_between,
            format!("the path extra, commit {path_between}"),
        ),
        (
            &message_between,
            format!("the message of commit {message_between}"),
        ),
    ] {
        let range = format!("{base}..{}", last(between));
        let out = h.check(NOT_COVERED, &["--record", "record", "--git-range", &range]);
        assert_eq!(
            out,
            format!("not covered: {place}\n0 text(s) unread, 1 not covered, 0 file(s) not text\n")
        );
        assert!(h.next("record", None).is_none(), "every portion is read");
    }
}

/// A history whose range fills some portions of the smallest size.
fn long_history(h: &History) -> (String, String) {
    let base = h.commit(&[], "base", &[(b"seed", file("seed\n"))]);
    let one = h.commit(&[&base], "one", &[(b"a.txt", file(numbered("a", 0..1500)))]);
    let changed = numbered("a", 0..1500).replace("a line 700\n", "a changed line\n");
    let two = h.commit(
        &[&one],
        "two",
        &[
            (b"a.txt", file(changed)),
            (b"b.txt", file(numbered("b", 0..1000))),
        ],
    );
    (base, two)
}

#[test]
fn records_of_other_ranges_and_divisions_count_for_the_text_they_share() {
    let h = History::new();
    let (base, two) = long_history(&h);
    let three = h.commit(
        &[&two],
        "three",
        &[(b"c.txt", file(numbered("c", 0..1000)))],
    );
    let whole = format!("{base}..{three}");
    let check = |code: i32, records: &[&str]| {
        let mut args = vec!["--git-range", &whole];
        args.extend(records.iter().flat_map(|record| ["--record", record]));
        h.check(code, &args)
    };

    // Two ranges that together are the whole one.
    h.start("early", &base, &two, &["--portion-size", SMALL]);
    h.start("late", &two, &three, &["--parts", "3"]);
    h.read("early", None);
    h.read("late", None);
    check(NOT_COVERED, &["early"]);
    check(NOT_COVERED, &["late"]);
    check(0, &["early", "late"]);

    // Two divisions of the whole range: each leaves something unread, and the first case
    // leaves text that neither read.
    h.start("small", &base, &three, &["--portion-size", SMALL]);
    h.start("large", &base, &three, &["--parts", "2"]);
    h.read("large", Some(1));
    let mut skipped = None;
    while let Some(portion) = h.next("small", None) {
        let unread = portion.printed.contains("+ c line 600\n");
        if unread {
            skipped = Some(portion);
            break;
        }
        h.done("small", &portion);
    }
    let last = check(UNREAD, &["small", "large"]);
    assert!(
        last.contains(&format!("unread: c.txt, commit {three}, lines ")),
        "{last}"
    );
    // The record that holds that line now reads it, and the rest stays unread in `small`.
    let skipped = skipped.unwrap();
    h.read("large", Some(2));
    assert_eq!(h.next("small", None).unwrap().id, skipped.id);
    check(UNREAD, &["small"]);
    check(0, &["small", "large"]);
}

#[test]
fn a_split_line_counts_across_divisions_only_where_the_parts_read_meet() {
    let h = History::new();
    let base = h.commit(&[], "base", &[(b"long.txt", file(""))]);
    let line: String = (0..15_000).map(|word| format!("w{word} ")).collect();
    let head = h.commit(&[&base], "", &[(b"long.txt", file(line))]);
    h.start("thirds", &base, &head, &["--parts", "3"]);
    h.start(
        "halves",
        &base,
        &head,
        &["--parts", "2", "--portion-size", SMALL],
    );
    let both = ["--record", "thirds", "--record", "halves"];
    // The first third and the second half leave a sixth of the line unread.
    h.read("thirds", Some(1));
    h.read("halves", Some(2));
    let out = h.check(UNREAD, &both);
    assert!(
        out.starts_with(&format!("unread: long.txt, commit {head}, lines 1\n")),
        "{out}"
    );
    h.read("thirds", Some(2));
    h.check(0, &both);
    h.check(UNREAD, &["--record", "thirds"]);
    // Two ranges that share the line name it once.
    let more = h.commit(&[&head], "", &[(b"more.txt", file(""))]);
    h.start("other", &head, &more, &[]);
    h.read("other", None);
    let out = h.check(UNREAD, &["--record", "thirds", "--record", "other"]);
    assert!(out.contains("1 text(s) unread, 0 not covered"), "{out}");
}

#[test]
fn check_of_a_part_holds_the_first_record_to_the_text_of_its_own_part() {
    let h = History::new();
    let (base, head) = long_history(&h);
    let start = |record: &str, parts: &str| {
        let more = ["--parts", parts, "--portion-size", SMALL];
        h.start(record, &base, &head, &more)
    };
    start("three", "3");
    h.read("three", Some(2));
    h.check(0, &["--record", "three", "--part", "2"]);
    h.check(UNREAD, &["--record", "three", "--part", "1"]);

    // One portion of part 2 stays unread while parts 1 and 3 are read.
    let started = start("most", "3");
    h.read("most", Some(1));
    h.read("most", Some(3));
    for _ in 1..stated(&started, 2) {
        let portion = h.next("most", Some(2)).unwrap();
        h.done("most", &portion);
    }
    h.check(UNREAD, &["--record", "most", "--part", "2"]);
    h.check(0, &["--record", "most", "--part", "1"]);
    h.check(0, &["--record", "most", "--part", "3"]);

    // The first of two parts reaches into the second of three, so part 1 of `two` read
    // covers all of part 1 of `three`, and never the reverse.
    start("two", "2");
    start("other", "3");
    h.read("two", Some(1));
    h.read("other", Some(1));
    let first = |one: &str, other: &str, part: &str| {
        let args = ["check", "--record", one, "--record", other, "--part", part];
        h.review(&args).status.code().unwrap()
    };
    assert_eq!(
        first("three", "two", "1"),
        0,
        "read only in the second record"
    );
    assert_eq!(first("two", "other", "1"), 0);
    assert_eq!(first("two", "other", "2"), UNREAD);
    assert_eq!(first("other", "two", "1"), 0);
    assert_eq!(first("other", "two", "2"), UNREAD);
    // In the other order the same two records are held to the other's part 1.
    start("none", "2");
    assert_eq!(first("other", "none", "1"), 0);
    assert_eq!(first("none", "other", "1"), UNREAD);
}

/// How many portions `start` says a part has.
fn stated(started: &str, part: usize) -> usize {
    let line = started.lines().nth(part - 1).unwrap();
    let count = line.strip_prefix(&format!("part {part}: ")).unwrap();
    count.split(' ').next().unwrap().parse().unwrap()
}

#[test]
fn a_part_is_read_alone_and_a_record_keeps_its_division() {
    let h = History::new();
    let (base, head) = long_history(&h);
    let started = h.start(
        "record",
        &base,
        &head,
        &["--parts", "3", "--portion-size", SMALL],
    );
    let mut seen = BTreeSet::new();
    for part in [2, 1, 3] {
        let portions = h.read("record", Some(part));
        assert_eq!(portions.len(), stated(&started, part));
        for portion in portions {
            let first = portion.printed.lines().next().unwrap();
            assert!(first.ends_with(&format!(", part {part} of 3")), "{first}");
            assert!(seen.insert(portion.id));
        }
    }
    assert!(h.next("record", None).is_none(), "no portion is in no part");

    let before = h.bytes("record");
    h.refuse(
        &["next", "--record", "record", "--part", "4"],
        "has no part 4",
    );
    h.refuse(
        &["check", "--record", "record", "--part", "4"],
        "has no part 4",
    );
    let range = format!("{base}..{head}");
    let start = ["start", "--record", "record", "--git-range", &range];
    let again = |more: &[&str], reason: &str| h.refuse(&[&start, more].concat(), reason);
    again(&["--parts", "2"], "has 3 part(s), not 2");
    again(
        &["--portion-size", "6000"],
        "has portions of 1500 tokens, not 6000",
    );
    assert_eq!(h.bytes("record"), before);
    h.start(
        "record",
        &base,
        &head,
        &["--parts", "3", "--portion-size", SMALL],
    );
    assert_eq!(h.bytes("record"), before, "the same range adds nothing");
}

/// Where each piece of a text stands in it, `text` being as a reader sees it.
fn spans(text: &str, pieces: &[&Piece]) -> Vec<(usize, usize)> {
    let mut spans: Vec<_> = pieces
        .iter()
        .map(|piece| {
            let shown = piece.text();
            let start = text
                .find(&shown)
                .unwrap_or_else(|| panic!("not of the text: {shown}"));
            (start, start + shown.len())
        })
        .collect();
    spans.sort_unstable();
    spans
}
/// Every stretch of 1,000 characters stands whole in one piece.
fn assert_no_value_is_cut(text: &str, pieces: &[&Piece]) {
    let spans = spans(text, pieces);
    assert_eq!(spans[0].0, 0);
    assert_eq!(spans.last().unwrap().1, text.len());
    for pair in spans.windows(2) {
        assert!(pair[1].0 + OVERLAP - 1 <= pair[0].1, "{pair:?}");
    }
}

#[test]
fn a_portion_of_the_default_size_prints_at_most_24000_characters() {
    let h = History::new();
    let (base, one) = long_history(&h);
    let text: String = (0..4000)
        .map(|line| format!("{line} {}\n", "word ".repeat(line % 17)))
        .collect();
    let head = h.commit(&[&one], "more", &[(b"big.txt", file(&text))]);
    h.start("record", &base, &head, &[]);
    let portions = h.read("record", None);
    assert!(portions.len() > 5);
    for portion in &portions {
        assert!(portion.printed.chars().count() <= 24_000);
    }
    // Any two lines of the file stand together, those on both sides of a cut included.
    let number = &paths(&portions)
        .into_iter()
        .find(|(_, path)| path == "big.txt")
        .unwrap()
        .0;
    let mut together = BTreeSet::new();
    let mut cuts = 0;
    for portion in &portions {
        let of_file: Vec<_> = portion
            .pieces
            .iter()
            .filter(|piece| piece.of == *number && !piece.is_path())
            .collect();
        cuts += usize::from(!of_file.is_empty());
        for piece in of_file {
            for pair in piece.lines.windows(2) {
                if pair.iter().all(|line| line.0 != '~') {
                    together.insert((pair[0].1.clone(), pair[1].1.clone()));
                }
            }
        }
    }
    assert!(cuts > 5);
    let lines: Vec<_> = text.lines().map(str::to_owned).collect();
    for pair in lines.windows(2) {
        assert!(
            together.contains(&(pair[0].clone(), pair[1].clone())),
            "{pair:?}"
        );
    }
}

#[test]
fn moved_and_removed_lines_list_only_the_lines_with_new_neighbors() {
    let h = History::new();
    let text = |order: &[usize]| {
        file(
            order
                .iter()
                .map(|line| format!("line {line}\n"))
                .collect::<String>(),
        )
    };
    let all: Vec<usize> = (0..20).collect();
    let base = h.commit(&[], "base", &[(b"seed", file(""))]);
    let one = h.commit(&[&base], "same", &[(b"a.txt", text(&all))]);
    let mut moved = all.clone();
    let line = moved.remove(4);
    moved.insert(14, line);
    let removed: Vec<usize> = all.iter().copied().filter(|line| *line != 9).collect();
    for (between, pairs, listed) in [
        (
            &moved,
            vec![(3, 5), (14, 4), (4, 15)],
            vec![3, 4, 5, 14, 15],
        ),
        (&removed, vec![(8, 10)], vec![8, 10]),
    ] {
        let last = |parent: &String| {
            let mut last = all.clone();
            last.push(99);
            h.commit(&[parent], "same", &[(b"a.txt", text(&last))])
        };
        // The versions before and after are read, so only the one between them is new.
        std::fs::remove_file(h.root().join("record")).ok();
        h.start("record", &base, &last(&one), &[]);
        h.read("record", None);
        let middle = h.commit(&[&one], "same", &[(b"a.txt", text(between))]);
        let head = last(&middle);
        let range = format!("{base}..{head}");
        h.check(NOT_COVERED, &["--record", "record", "--git-range", &range]);
        h.start("record", &base, &head, &[]);
        h.check(UNREAD, &["--record", "record", "--git-range", &range]);

        let portion = h.next("record", None).unwrap();
        for (one, next) in pairs {
            let together = portion.pieces.iter().any(|piece| {
                piece.lines.windows(2).any(|pair| {
                    pair[0].1 == format!("line {one}") && pair[1].1 == format!("line {next}")
                })
            });
            assert!(together, "{one} and {next} in {}", portion.printed);
        }
        let shown: BTreeSet<_> = portion
            .pieces
            .iter()
            .flat_map(Piece::between)
            .map(|(_, line, _)| line)
            .collect();
        let listed: BTreeSet<_> = listed.iter().map(|line| format!("line {line}")).collect();
        assert_eq!(shown, listed);
        h.done("record", &portion);
        assert!(h.next("record", None).is_none());
        h.check(0, &["--record", "record", "--git-range", &range]);
    }
}

/// The record's lines as JSON, for a test that damages it.
fn edit_record(h: &History, record: &str, edit: impl FnOnce(&mut Vec<Value>)) {
    let text = String::from_utf8(h.bytes(record)).unwrap();
    let mut lines = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    edit(&mut lines);
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(h.root().join(record), text).unwrap();
}

#[test]
fn a_portion_taken_out_of_a_record_is_missed() {
    let h = History::new();
    let base = h.commit(&[], "base", &[(b"seed", file(""))]);
    let one = h.commit(&[&base], "one", &[(b"a.txt", file(numbered("a", 0..100)))]);
    let two = h.commit(&[&one], "two", &[(b"b.txt", file(numbered("b", 0..1500)))]);
    h.start("record", &base, &two, &["--portion-size", SMALL]);
    let mut portions = Vec::new();
    while let Some(portion) = h.next("record", None) {
        if portion.printed.contains("+ b line 900\n") {
            break;
        }
        h.done("record", &portion);
        portions.push(portion);
    }
    let taken = h.next("record", None).unwrap();
    edit_record(&h, "record", |lines| {
        lines.retain(|line| line["portion"]["id"] != taken.id.as_str());
    });
    h.read("record", None);
    let out = h.check(NOT_COVERED, &["--record", "record"]);
    let place = format!("not covered: b.txt, commit {two}, lines ");
    assert!(out.lines().next().unwrap().starts_with(&place), "{out}");
    assert!(out.contains("0 text(s) unread, 1 not covered"), "{out}");
    let part = ["check", "--record", "record", "--part", "1"];
    h.refuse(&part, "lacks a portion its division made");
    // Starting again lists what the record lost.
    h.start("record", &base, &two, &[]);
    assert!(
        h.next("record", None)
            .unwrap()
            .printed
            .contains("+ b line 900\n")
    );
    h.read("record", None);
    h.check(0, &["--record", "record"]);
}

#[test]
fn a_file_that_is_not_text_is_counted_and_named() {
    let h = History::new();
    let base = h.commit(&[], "base", &[(b"seed", file(""))]);
    let head = h.commit(
        &[&base],
        "pictures",
        &[
            (b"image.png", file(b"\x89PNG\0\0binary")),
            (b"vendored", Edit::Submodule),
            (b"note.txt", file("text\n")),
        ],
    );
    let started = h.start("record", &base, &head, &[]);
    assert!(
        started.ends_with("\n2 file(s) not text, content not listed\n"),
        "{started}"
    );
    let portions = h.read("record", None);
    let listed: BTreeSet<_> = paths(&portions).into_values().collect();
    assert_eq!(
        listed,
        ["image.png", "note.txt", "vendored"].map(Into::into).into()
    );
    assert!(
        !portions
            .iter()
            .any(|portion| portion.printed.contains("PNG"))
    );
    let out = h.check(0, &["--record", "record"]);
    for path in ["image.png", "vendored"] {
        let named = format!("not text, content not read: {path}, commit {head}\n");
        assert!(out.contains(&named), "{out}");
    }
}

#[test]
fn done_takes_only_every_check_word_and_findings_are_kept() {
    let h = History::new();
    let (base, head) = long_history(&h);
    h.start("record", &base, &head, &[]);
    let portion = h.next("record", None).unwrap();
    assert!(portion.words.len() > 1);
    let last = portion.words.last().unwrap();
    let last_line = format!("[check word {last}]\n");
    assert!(portion.printed.ends_with(&last_line));
    for (cut, _) in portion.printed.char_indices() {
        if cut < portion.printed.len() - "]\n".len() {
            assert!(!portion.printed[..cut].contains(last.as_str()));
        }
    }

    let found = r#"{"value":"Wren Halloway","label":"PATIENT","place":"a.txt, line 3"}
{"value":"47","label":"AGE","place":"b.txt"}
"#;
    std::fs::write(h.root().join("found"), found).unwrap();
    let before = h.bytes("record");
    let words = portion.words.join(" ");
    let done = |id: &str, words: &str, reason: &str| {
        let args = [
            "done",
            "--record",
            "record",
            "--portion",
            id,
            "--words",
            words,
        ];
        h.refuse(&[&args[..], &["--findings", "found"]].concat(), reason);
        assert_eq!(h.bytes("record"), before, "a refused done stores nothing");
    };
    let wrong = "are not the check words";
    done(&portion.id, "", wrong);
    done(&portion.id, &portion.words[1..].join(" "), wrong);
    done(
        &portion.id,
        &portion.words[..portion.words.len() - 1].join(" "),
        wrong,
    );
    done(&portion.id, &words[..words.len() - 1], wrong);
    done(&portion.id, &format!("{words} more"), wrong);
    done(
        "0123456789abcdef",
        &words,
        "has no portion 0123456789abcdef",
    );
    for (text, reason) in [
        ("[]", "is not JSON objects, one a line"),
        (
            r#"{"value":"x","label":"y"}"#,
            "is not JSON objects, one a line",
        ),
        (
            r#"{"value":" ","label":"y","place":"z"}"#,
            "without a value",
        ),
    ] {
        std::fs::write(h.root().join("found"), text).unwrap();
        done(&portion.id, &words, reason);
    }
    assert_eq!(h.succeed(&["findings", "--record", "record"]), "");

    std::fs::write(h.root().join("found"), found).unwrap();
    let args = ["done", "--record", "record", "--portion", &portion.id];
    let accepted = [&args[..], &["--words", &words, "--findings", "found"]].concat();
    h.succeed(&accepted);
    assert_eq!(h.succeed(&["findings", "--record", "record"]), found);
    // A repeated command stores nothing twice.
    h.succeed(&accepted);
    assert_eq!(h.succeed(&["findings", "--record", "record"]), found);
    assert_ne!(h.next("record", None).unwrap().id, portion.id);
    // What a reader finds in a portion later is kept with what was found first.
    let later = r#"{"value":"Lev Upton","label":"PATIENT","place":"a.txt"}"#;
    std::fs::write(h.root().join("found"), later).unwrap();
    h.succeed(&accepted);
    let kept = h.succeed(&["findings", "--record", "record"]);
    assert_eq!(kept, format!("{found}{later}\n"));
}

#[test]
fn a_stopped_review_goes_on_with_a_longer_range() {
    let h = History::new();
    let (base, two) = long_history(&h);
    h.start("record", &base, &two, &["--portion-size", SMALL]);
    let mut seen = BTreeSet::new();
    for _ in 0..3 {
        let portion = h.next("record", None).unwrap();
        h.done("record", &portion);
        seen.insert(portion.id);
    }
    // A command that was stopped while it wrote leaves half a line, which counts for nothing.
    let mut stopped = h.bytes("record");
    stopped.extend(br#"{"done":{"port"#);
    std::fs::write(h.root().join("record"), stopped).unwrap();

    let three = h.commit(&[&two], "three", &[(b"c.txt", file(numbered("c", 0..300)))]);
    let before = h.bytes("record").len() - br#"{"done":{"port"#.len();
    h.start("record", &base, &three, &[]);
    // So does a `start` that was stopped with some of its portions written, or all but the
    // last line: `next` prints none of them, and the next `start` adds them again.
    let whole = h.bytes("record");
    let last = whole.len()
        - whole
            .split_inclusive(|b| *b == b'\n')
            .next_back()
            .unwrap()
            .len();
    let first = before + whole[before..].iter().position(|b| *b == b'\n').unwrap() + 1;
    for cut in [first, last - 9, last] {
        std::fs::write(h.root().join("record"), &whole[..cut]).unwrap();
        let printed = h.succeed(&["next", "--record", "record"]);
        assert!(!printed.contains("c.txt"), "{printed}");
        let range = format!("{base}..{three}");
        h.check(NOT_COVERED, &["--record", "record", "--git-range", &range]);
        h.start("record", &base, &three, &[]);
        assert_eq!(h.bytes("record"), whole);
    }
    let mut texts = Vec::new();
    while let Some(portion) = h.next("record", None) {
        h.check(UNREAD, &["--record", "record"]);
        h.done("record", &portion);
        assert!(seen.insert(portion.id.clone()), "read before");
        texts.push(portion.printed);
    }
    assert!(texts.iter().any(|text| text.contains("+ c line 299\n")));
    h.check(0, &["--record", "record"]);
    let range = format!("{base}..{three}");
    h.check(0, &["--record", "record", "--git-range", &range]);
}

#[test]
fn readers_with_records_of_their_own_share_one_division() {
    let h = History::new();
    let (base, head) = long_history(&h);
    let more = ["--parts", "3", "--portion-size", SMALL];
    let records = ["first", "second", "third"];
    let started: BTreeSet<_> = records
        .map(|record| h.start(record, &base, &head, &more))
        .into();
    assert_eq!(started.len(), 1);
    let division: BTreeSet<_> = records.map(|record| h.bytes(record)).into();
    assert_eq!(division.len(), 1, "the same portions in the same parts");
    let mut args = Vec::new();
    for (part, record) in (1..).zip(records) {
        args.extend(["--record", record]);
        if part > 1 {
            h.check(UNREAD, &args);
        }
        h.read(record, Some(part));
    }
    h.check(0, &args);
}

#[test]
fn no_text_prints_more_than_a_portion_and_no_value_is_cut() {
    let h = History::new();
    let base = h.commit(&[], "base", &[(b"seed", file(""))]);
    let long_line: String = (0..4500).map(|word| format!("w{word}é ")).collect();
    let short_lines: String = (0..9000).map(|line| format!("{line}\n")).collect();
    let words: String = (0..4000).map(|word| format!("m{word} ")).collect();
    let body: String = (0..2500).map(|line| format!("said {line}\n")).collect();
    let path: String = (0..150)
        .map(|part| format!("{part:0>199}/"))
        .collect::<String>()
        + "end";
    // A long line whose neighbors are long too, and one that nearly fills a piece.
    let mixed = format!(
        "{}\nshort\n{}\n{}\n",
        "x1 ".repeat(1500),
        (0..1500).map(|n| format!("y{n} ")).collect::<String>(),
        (0..1100).map(|n| format!("z{n} ")).collect::<String>()
    );
    let one = h.commit(
        &[&base],
        &words,
        &[
            (b"line.txt", file(format!("before\n{long_line}\nafter\n"))),
            (b"lines.txt", file(&short_lines)),
            (b"mixed.txt", file(&mixed)),
        ],
    );
    let head = h.commit(
        &[&one],
        &body,
        &[(path.as_bytes(), file("under a long path\n"))],
    );
    h.start("record", &base, &head, &["--portion-size", SMALL]);
    let portions = h.read("record", None);
    for portion in &portions {
        assert!(
            portion.printed.chars().count() <= SMALL_CHARACTERS,
            "{}",
            portion.printed
        );
    }
    h.check(0, &["--record", "record"]);

    let all = pieces(&portions);
    let of = |number: &str| -> Vec<&Piece> {
        let of = |piece: &&&Piece| piece.of == number && !piece.is_path();
        all.iter().filter(of).copied().collect()
    };
    let numbers: HashMap<String, String> = paths(&portions)
        .into_iter()
        .map(|(number, path)| (path, number))
        .collect();
    for (name, text) in [
        ("line.txt", format!("before\n{long_line}\nafter")),
        ("lines.txt", short_lines.trim_end().to_owned()),
    ] {
        assert_no_value_is_cut(&text, &of(&numbers[name]));
    }
    for (commit, text) in [(&one, words.as_str()), (&head, body.trim_end())] {
        let number = format!("message {}", &commit[..12]);
        assert_no_value_is_cut(text, &of(&number));
    }

    let of_path: Vec<&Piece> = all
        .iter()
        .filter(|piece| piece.is_path() && path.contains(&piece.text()) && piece.text().len() > 500)
        .copied()
        .collect();
    let number = &of_path[0].of;
    assert!(of_path.len() > 5 && of_path.iter().all(|piece| piece.of == *number));
    assert_no_value_is_cut(&path, &of_path);
    let mut joined = String::new();
    for piece in &of_path {
        let repeated: usize = piece
            .heading
            .split_once(", the first ")
            .map_or(0, |(_, rest)| {
                rest.split(' ').next().unwrap().parse().unwrap()
            });
        joined.push_str(&piece.text()[repeated..]);
    }
    assert_eq!(joined, path);
    let under = of(number);
    assert_eq!(under.len(), 1);
    assert_eq!(under[0].text(), "under a long path");
    let short = format!(
        "[{number}] {} ... {}, commit ",
        &path[..80],
        &path[path.len() - 80..]
    );
    assert!(under[0].heading.starts_with(&short), "{}", under[0].heading);

    let range = format!("{base}..{head}");
    let start = ["start", "--git-range", &range, "--record", "tiny"];
    h.refuse(
        &[&start[..], &["--portion-size", "1499"]].concat(),
        "too small to repeat 1000",
    );
    let huge = usize::MAX.to_string();
    h.refuse(
        &[&start[..], &["--portion-size", &huge]].concat(),
        "is too large",
    );
    assert!(!h.root().join("tiny").exists());
}

#[test]
fn parts_are_of_about_one_size_and_only_portions_print_text() {
    let h = History::new();
    let base = h.commit(&[], "MARK base", &[(b"seed", file("MARK seed\n"))]);
    let mut head = base.clone();
    for version in 0..12 {
        // Files of unlike sizes, one with a long line, so that parts end within any of them.
        let text = numbered("MARK text", 0..(version * 400)) + &"MARK ".repeat(version * 900);
        let path = format!("MARK-{version}.txt");
        let edits = [(path.as_bytes(), file(text))];
        head = h.commit(&[&head], format!("MARK message {version}"), &edits);
    }
    for parts in [3, 7, 10] {
        let record = format!("record-{parts}");
        let more = ["--parts", &parts.to_string(), "--portion-size", SMALL];
        let started = h.start(&record, &base, &head, &more);
        assert!(!started.contains("MARK"));
        let lines: Vec<_> = started.lines().collect();
        assert_eq!(lines.len(), parts + 1);
        let (mut tokens, mut portions) = (Vec::new(), 0);
        for (part, line) in (1..).zip(&lines[..parts]) {
            let words: Vec<_> = line.split(' ').collect();
            assert_eq!(words[..2], ["part", &format!("{part}:")]);
            assert_eq!(
                words[3..],
                [
                    "portion(s),",
                    words[4],
                    "unread,",
                    "about",
                    words[7],
                    "tokens"
                ]
            );
            portions += words[2].parse::<usize>().unwrap();
            tokens.push(words[7].parse::<usize>().unwrap());
        }
        assert!(portions >= 100, "{started}");
        let (least, most) = (tokens.iter().min().unwrap(), tokens.iter().max().unwrap());
        assert!(most * 10 <= least * 11, "{started}");
        if parts == 10 {
            let printed: usize = h
                .read(&record, Some(4))
                .iter()
                .map(|portion| portion.printed.chars().count())
                .sum();
            assert!(printed.abs_diff(tokens[3] * 4) * 50 < printed, "{started}");
        }
    }
    let out = h.check(UNREAD, &["--record", "record-3"]);
    assert!(out.contains("MARK-3.txt"));
    assert!(
        !out.contains("MARK text") && !out.contains("MARK message"),
        "{out}"
    );
    h.read("record-3", None);
    let out = h.check(0, &["--record", "record-3"]);
    assert!(!out.contains("MARK"), "{out}");
}

#[test]
fn no_file_the_commands_leave_holds_text_of_the_range() {
    let h = History::new();
    let base = h.commit(&[], "base", &[(b"seed", file(""))]);
    let edits = [(b"dir/QZMARK.txt".as_slice(), file("QZMARK in a line\n"))];
    let head = h.commit(&[&base], "QZMARK in a message", &edits);
    h.git(&["pack-refs", "--all"], b"");
    let kept = h.root().join("kept");
    std::fs::create_dir(&kept).unwrap();
    // Every place a command could leave a file in is under the kept directory.
    let run = |args: &[&str]| {
        let out = h
            .command()
            .args(args)
            .env("TMPDIR", &kept)
            .env("TMP", &kept)
            .env("TEMP", &kept)
            .env("HOME", &kept)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let listing = || -> BTreeSet<PathBuf> {
        fn walk(directory: &Path, found: &mut BTreeSet<PathBuf>) {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, found);
                } else {
                    found.insert(path);
                }
            }
        }
        let mut found = BTreeSet::new();
        walk(h.root(), &mut found);
        found
    };
    let found = r#"{"value":"KEPTVALUE","label":"NAME","place":"line 1"}"#;
    std::fs::write(h.root().join("found"), found).unwrap();
    let before = listing();
    let range = format!("{base}..{head}");
    run(&["start", "--git-range", &range, "--record", "kept/record"]);
    let portion = Portion::parse(run(&["next", "--record", "kept/record"]));
    assert!(portion.printed.matches("QZMARK").count() >= 3);
    run(&[
        "done",
        "--record",
        "kept/record",
        "--portion",
        &portion.id,
        "--words",
        &portion.words.join(" "),
        "--findings",
        "found",
    ]);
    run(&["check", "--record", "kept/record"]);
    run(&["findings", "--record", "kept/record"]);
    let left: Vec<_> = listing().difference(&before).cloned().collect();
    assert_eq!(
        left,
        [kept.join("record")],
        "the record is the only file left"
    );
    let record = String::from_utf8(h.bytes("kept/record")).unwrap();
    assert!(!record.contains("QZMARK"));
    assert_eq!(record.matches("KEPTVALUE").count(), 1);
}

#[test]
fn a_review_runs_with_no_network_and_never_tries_one() {
    let h = History::new();
    let (base, head) = long_history(&h);
    // Whatever would connect reaches this listener: the remote a partial clone fetches
    // from, and the proxy of any other address.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let connected = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = connected.clone();
    // Each connection is counted and closed, so that one fails a command and never holds it.
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            drop(connection);
        }
    });
    let remote = format!("{address}/repository.git");
    for (key, value) in [
        ("remote.origin.url", remote.as_str()),
        ("remote.origin.promisor", "true"),
        ("remote.origin.partialclonefilter", "blob:none"),
        ("extensions.partialClone", "origin"),
        ("core.repositoryFormatVersion", "1"),
    ] {
        h.git(&["config", key, value], b"");
    }
    let run = |args: &[&str]| {
        let mut command = h.command();
        for name in ["http_proxy", "https_proxy", "all_proxy"] {
            command
                .env(name, &address)
                .env(name.to_uppercase(), &address);
        }
        command.env_remove("no_proxy").env_remove("NO_PROXY");
        command.args(args).output().unwrap()
    };
    let succeed = |args: &[&str]| {
        let out = run(args);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let range = format!("{base}..{head}");
    let start = ["start", "--git-range", &range, "--record"];
    succeed(&[&start[..], &["record"]].concat());
    loop {
        let printed = succeed(&["next", "--record", "record"]);
        if printed.is_empty() {
            break;
        }
        let portion = Portion::parse(printed);
        let words = portion.words.join(" ");
        let done = ["done", "--record", "record", "--portion", &portion.id];
        succeed(&[&done[..], &["--words", &words]].concat());
    }
    succeed(&["check", "--record", "record"]);
    succeed(&["findings", "--record", "record"]);

    // Git fetches an object a partial clone lacks unless it is told not to.
    let blob = h.git(&["rev-parse", &format!("{head}:b.txt")], b"");
    let loose = h
        .root()
        .join(".git/objects")
        .join(&blob[..2])
        .join(&blob[2..]);
    std::fs::remove_file(&loose).unwrap();
    let out = run(&[&start[..], &["lacking"]].concat());
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(!h.root().join("lacking").exists());
    let connected = || connected.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(connected(), 0, "nothing connected");
    // The listener does see Git try when nothing keeps it from it.
    let lazy = Command::new("git")
        .args(["cat-file", "-e", &blob])
        .current_dir(h.root())
        .output()
        .unwrap();
    assert!(!lazy.status.success());
    assert!(connected() > 0);
}

#[test]
fn one_reader_never_sees_what_is_in_the_record_of_another() {
    let h = History::new();
    let (base, head) = long_history(&h);
    for record in ["first", "second", "clean"] {
        h.start(record, &base, &head, &["--portion-size", SMALL]);
    }
    let found = concat!(
        r#"{"value":"VALUEMARK","label":"LABELMARK","place":"PLACEMARK"}"#,
        "\n",
        r#"{"value":"b.txt","label":"NAME","place":"a path of the range"}"#
    );
    std::fs::write(h.root().join("found"), found).unwrap();
    let portion = h.next("first", None).unwrap();
    let words = portion.words.join(" ");
    let done = [
        "done",
        "--record",
        "first",
        "--portion",
        &portion.id,
        "--words",
        &words,
    ];
    h.succeed(&[&done[..], &["--findings", "found"]].concat());

    // All `second` prints is what a record prints beside which no finding was ever stored.
    assert_eq!(
        h.bytes("second"),
        h.bytes("clean"),
        "its progress is as it was"
    );
    let mut printed = String::new();
    let mut both = |args: &[&str]| {
        let [second, clean] = ["second", "clean"].map(|record| {
            let out = h.review(&[args, &["--record", record]].concat());
            assert!(out.stderr.is_empty() || args[0] == "next", "{out:?}");
            (out.status.code(), String::from_utf8(out.stdout).unwrap())
        });
        assert_eq!(second, clean);
        printed += &second.1;
        second.1
    };
    let range = format!("{base}..{head}");
    both(&["start", "--git-range", &range]);
    assert!(both(&["check"]).contains("unread: the path b.txt, commit "));
    loop {
        let text = both(&["next"]);
        if text.is_empty() {
            break;
        }
        let portion = Portion::parse(text);
        let words = portion.words.join(" ");
        both(&["done", "--portion", &portion.id, "--words", &words]);
    }
    both(&["check"]);
    assert_eq!(both(&["findings"]), "");
    assert!(printed.contains("] b.txt, commit "));
    for mark in ["VALUEMARK", "LABELMARK", "PLACEMARK"] {
        assert!(!printed.contains(mark));
    }
}

#[test]
fn processes_on_two_parts_of_one_record_lose_nothing() {
    let h = History::new();
    let (base, head) = long_history(&h);
    h.start(
        "record",
        &base,
        &head,
        &["--parts", "2", "--portion-size", SMALL],
    );
    // While another process holds the record, one that adds to it waits its turn.
    let first = h.next("record", Some(1)).unwrap();
    let before = h.bytes("record");
    // Windows locks only a file open to read or write, and then lets no other handle read it.
    let mut held = std::fs::File::options()
        .read(true)
        .write(true)
        .open(h.root().join("record"))
        .unwrap();
    held.lock().unwrap();
    let mut waiting = h
        .command()
        .args(["done", "--record", "record", "--portion", &first.id])
        .args(["--words", &first.words.join(" ")])
        .spawn()
        .unwrap();
    #[cfg(target_os = "linux")]
    loop {
        // The kernel lists a process that waits for a lock behind an arrow.
        let locks = std::fs::read_to_string("/proc/locks").unwrap();
        let pid = waiting.id().to_string();
        let waits = |line: &str| line.contains("->") && line.split(' ').any(|word| word == pid);
        if locks.lines().any(waits) {
            break;
        }
        assert!(waiting.try_wait().unwrap().is_none(), "it did not wait");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut after = Vec::new();
    held.read_to_end(&mut after).unwrap();
    assert_eq!(after, before);
    drop(held);
    assert!(waiting.wait().unwrap().success());

    let barrier = std::sync::Barrier::new(2);
    let read = |part: usize| {
        barrier.wait();
        let mut ids = Vec::new();
        while let Some(portion) = h.next("record", Some(part)) {
            let found = format!("found-{part}");
            let finding = format!(
                r#"{{"value":"{}","label":"NAME","place":"part {part}"}}"#,
                portion.id
            );
            std::fs::write(h.root().join(&found), finding).unwrap();
            let words = portion.words.join(" ");
            let done = ["done", "--record", "record", "--portion", &portion.id];
            h.succeed(&[&done[..], &["--words", &words, "--findings", &found]].concat());
            ids.push(portion.id);
        }
        ids
    };
    let read = std::thread::scope(|scope| {
        let parts = [1, 2].map(|part| scope.spawn(move || read(part)));
        parts.map(|part| part.join().unwrap())
    });
    assert!(read.iter().all(|ids| ids.len() > 2));
    h.check(0, &["--record", "record"]);
    let kept: BTreeSet<String> = h
        .succeed(&["findings", "--record", "record"])
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).unwrap()["value"]
                .as_str()
                .unwrap()
                .into()
        })
        .collect();
    assert_eq!(kept, read.concat().into_iter().collect());
}

#[test]
fn a_range_or_record_that_cannot_be_read_is_refused() {
    let h = History::new();
    let base = h.commit(&[], "base", &[(b"seed", file(""))]);
    let head = h.commit(&[&base], "one", &[(b"a.txt", file("text\n"))]);
    for range in ["HEAD", "a...b", "..b", "a..", "-a..b"] {
        let argument = format!("--git-range={range}");
        h.refuse(
            &["start", &argument, "--record", "record"],
            "<base>..<head>",
        );
    }
    let range = format!("{base}..nowhere");
    let start = ["start", "--git-range", &range, "--record", "record"];
    h.refuse(&start, "nowhere names no commit");
    h.refuse(&["next", "--record", "record"], "review start");
    h.refuse(&["check"], "--record");

    h.start("record", &base, &head, &[]);
    let whole = h.bytes("record");
    let damage = |edit: &dyn Fn(&mut Vec<Value>), args: &[&str], reason: &str| {
        std::fs::write(h.root().join("record"), &whole).unwrap();
        edit_record(&h, "record", |lines| edit(lines));
        h.refuse(args, reason);
    };
    let next = ["next", "--record", "record"];
    let check = ["check", "--record", "record"];
    damage(
        &|lines| lines[0]["schema_version"] = 2.into(),
        &next,
        "its schema version is 2",
    );
    damage(&|lines| lines.clear(), &next, "it is empty");
    damage(
        &|lines| lines[1]["extension"]["paths"] = Value::Array(Vec::new()),
        &next,
        "changed what portion",
    );
    damage(
        &|lines| lines[2]["portion"]["part"] = 2.into(),
        &next,
        "names a part it lacks",
    );
    damage(
        &|lines| {
            lines.remove(1);
        },
        &next,
        "a portion of no range",
    );
    damage(
        &|lines| {
            let twice = lines[1].clone();
            lines.insert(3, twice);
        },
        &next,
        "its lines are out of order",
    );
    // Neither a portion of other text nor one that asks for fewer words passes for the first.
    let portion = |lines: &mut Vec<Value>, field: &str, value: Value| {
        lines[2]["portion"][field] = value;
    };
    let changed = "changed what portion";
    let far =
        serde_json::json!([{"text": 0, "span": {"lines": {"opening": "fresh", "runs": [[9, 1]]}}}]);
    damage(
        &|lines| portion(lines, "pieces", far.clone()),
        &next,
        changed,
    );
    damage(&|lines| portion(lines, "words", 0.into()), &check, changed);
    damage(
        &|lines| portion(lines, "characters", 1.into()),
        &next,
        changed,
    );
    let blank = serde_json::json!({"done": {"portion": "0123456789abcdef",
        "findings": [{"value": "x", "label": "", "place": "y"}]}});
    damage(
        &|lines| lines.push(blank.clone()),
        &["findings", "--record", "record"],
        "without a value, a label or a place",
    );
    let unknown = serde_json::json!({"done": {"portion": "0123456789abcdef"}});
    damage(
        &|lines| lines.push(unknown.clone()),
        &check,
        "marks a portion read that it lacks",
    );
}

#[test]
fn a_replaced_object_hides_no_text() {
    let h = History::new();
    let base = h.commit(&[], "base", &[(b"seed", file(""))]);
    let head = h.commit(&[&base], "one", &[(b"a.txt", file("the real text\n"))]);
    let other = h.commit(&[&base], "one", &[(b"a.txt", file("a stand-in\n"))]);
    h.git(&["replace", &head, &other], b"");
    assert_eq!(
        h.git(&["show", &format!("{head}:a.txt")], b""),
        "a stand-in"
    );
    h.start("record", &base, &head, &[]);
    let portion = h.next("record", None).unwrap();
    assert!(
        portion.printed.contains("+ the real text\n"),
        "{}",
        portion.printed
    );
}

// llmlint: ignore-block[e2e_not_mocked] The wrapper only delays the real git, which then runs with the same arguments: two commands must overlap at a known point, and nothing else can hold one there.
/// `start` with a `git` that waits, once it is asked for the range's commits, until `go`
/// exists, and then does all the real one does. Gives the process once it waits.
#[cfg(unix)]
fn held_start(h: &History, range: &str) -> std::process::Child {
    use std::os::unix::fs::PermissionsExt;
    let tools = h.root().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let path = std::env::var("PATH").unwrap();
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *rev-list*) touch waiting\n\
         while [ ! -e go ]; do sleep 0.05; done;; esac\n\
         PATH='{path}' exec git \"$@\"\n"
    );
    std::fs::write(tools.join("git"), script).unwrap();
    std::fs::set_permissions(tools.join("git"), PermissionsExt::from_mode(0o755)).unwrap();
    for file in ["waiting", "go"] {
        std::fs::remove_file(h.root().join(file)).ok();
    }
    let child = h
        .command()
        .args(["start", "--record", "record", "--git-range", range])
        .env("PATH", format!("{}:{path}", tools.display()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    while !h.root().join("waiting").exists() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child
}
// llmlint: ignore-end[e2e_not_mocked]

#[cfg(unix)]
#[test]
fn of_two_starts_at_once_the_later_to_finish_changes_nothing() {
    let h = History::new();
    let base = h.commit(&[], "base", &[(b"seed", file(""))]);
    let one = h.commit(&[&base], "one", &[(b"a.txt", file("text a\n"))]);
    let two = h.commit(&[&one], "two", &[(b"b.txt", file("text b\n"))]);
    // First both make the record, and then both add to it.
    for (held, other, reason) in [
        (&one, &one, "writing the record"),
        (&two, &two, "another `review start` changed"),
    ] {
        let child = held_start(&h, &format!("{base}..{held}"));
        h.start("record", &base, other, &[]);
        let before = h.bytes("record");
        std::fs::write(h.root().join("go"), "").unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(reason),
            "{out:?}"
        );
        assert_eq!(h.bytes("record"), before);
    }
    let left: Vec<_> = std::fs::read_dir(h.root())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| ![".git", "tools", "waiting", "go", "record"].contains(&name.as_str()))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    h.read("record", None);
    h.check(0, &["--record", "record"]);
}

#[cfg(unix)]
#[test]
fn a_portion_done_while_start_adds_to_the_record_stays_done() {
    let h = History::new();
    let base = h.commit(&[], "base", &[(b"seed", file(""))]);
    let one = h.commit(&[&base], "one", &[(b"a.txt", file("text a\n"))]);
    let two = h.commit(&[&one], "two", &[(b"b.txt", file("text b\n"))]);
    h.start("record", &base, &one, &[]);
    let child = held_start(&h, &format!("{base}..{two}"));
    let first = h.next("record", None).unwrap();
    let found = r#"{"value":"Wren Halloway","label":"PATIENT","place":"a.txt"}"#;
    std::fs::write(h.root().join("found"), found).unwrap();
    let done = ["done", "--record", "record", "--portion", &first.id];
    let words = first.words.join(" ");
    h.succeed(&[&done[..], &["--words", &words, "--findings", "found"]].concat());
    std::fs::write(h.root().join("go"), "").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let summary = String::from_utf8(out.stdout).unwrap();
    assert!(
        summary.starts_with("part 1: 2 portion(s), 1 unread"),
        "{summary}"
    );
    assert_eq!(
        h.succeed(&["findings", "--record", "record"]),
        format!("{found}\n")
    );
    h.read("record", None);
    h.check(0, &["--record", "record"]);
}

#[test]
fn the_sdk_refuses_what_the_command_cannot_ask() {
    use oneanonymizer as sdk;
    let h = History::new();
    let base = h.commit(&[], "base", &[(b"seed", file(""))]);
    let head = h.commit(&[&base], "one", &[(b"a.txt", file("text\n"))]);
    let check = sdk::ReviewCheck {
        records: Vec::new(),
        part: None,
        git_range: Some(format!("{base}..{head}").parse().unwrap()),
    };
    let error = sdk::review_check(h.root(), &check).unwrap_err();
    assert!(error.to_string().contains("needs a record"), "{error}");

    h.start("record", &base, &head, &[]);
    let before = h.bytes("record");
    let portion = h.next("record", None).unwrap();
    let blank = sdk::ReviewFinding {
        value: "x".into(),
        label: String::new(),
        place: "y".into(),
    };
    let error = sdk::review_done(
        &h.root().join("record"),
        &portion.id.parse().unwrap(),
        &portion.words.join(" "),
        vec![blank],
    )
    .unwrap_err();
    assert!(error.to_string().contains("without a value"), "{error}");
    assert_eq!(h.bytes("record"), before);
}

#[test]
fn text_the_repository_no_longer_has_counts_for_nothing() {
    let h = History::new();
    let base = h.commit(&[], "base", &[(b"seed", file(""))]);
    let old = h.commit(&[&base], "one", &[(b"a.txt", file("old text\n"))]);
    h.start("record", &base, &old, &[]);
    h.read("record", None);
    let new = h.commit(&[&base], "one", &[(b"a.txt", file("new text\n"))]);
    h.git(&["gc", "-q", "--prune=now"], b"");
    let range = format!("{base}..{new}");
    let out = h.check(NOT_COVERED, &["--record", "record", "--git-range", &range]);
    assert!(
        out.contains(&format!("not covered: a.txt, commit {new}, lines 1\n")),
        "{out}"
    );
    assert!(out.contains("0 text(s) unread, 1 not covered"), "{out}");
}
// llmlint: ignore-end[binary_e2e_is_its_own_crate]
