//! Replace what a workflow finds by its rules, then scan the rewritten text with it again.
use crate::{
    DiffBase, Finding, Input, InputOptions, ReplacementMap, ReplacementRecord, Settings, Source,
    detectors::{Detectors, Lifetime},
    domain::Label,
    exemptions::Exemptions,
    forms::{self, DateStyle, Form, Identity, Kind, REMOVED, Timestamp},
    generate::{Generator, Rng},
    matching::normalized,
    names::NamePart,
    real_texts::{FAKE_EMAIL_DOMAIN, RealTexts},
    spoken::{self, Said},
    structured::{self, Format},
    words::{self, Placement},
    workflow::{
        self, Detected, Extent, KnownValue, Mode, Origin, Rule, ValidatedWorkflow, WholeWordValues,
    },
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::io::Write as _;
use std::{
    collections::{BTreeMap, BTreeSet},
    convert::Infallible,
    ops::Range,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone)]
pub struct ReplaceOptions {
    pub workflow: PathBuf,
    /// Read when it exists, and written back with every replacement this run made.
    pub replacement_map: Option<PathBuf>,
    pub input: ReplaceInput,
    /// Files of real values, one per line, each replaced by a fake of its kind wherever it
    /// is found, in every form.
    pub known_values: Vec<PathBuf>,
}

/// What `replace` rewrites.
#[derive(Debug, Clone)]
pub enum ReplaceInput {
    /// Files, and the files under directories that [`InputOptions::paths`] reads.
    Paths(Vec<PathBuf>),
    /// One JSON document, replaced in place.
    Json(PathBuf),
    /// Only the lines added since `base`, reading whole files for context, and untracked
    /// files too when asked.
    GitDiff {
        base: DiffBase,
        untracked: Untracked,
    },
}
/// Whether a Git diff's replacement reaches files Git does not track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untracked {
    Skipped,
    Included,
}

/// A finding left after replacing, and why it was not replaced; serialized as the finding
/// with its `reason` message.
#[derive(Debug, Clone)]
pub struct Remaining {
    pub finding: Finding,
    pub reason: Reason,
}
impl Remaining {
    /// Why the finding was left, in words naming its label where the reason concerns it.
    pub fn message(&self) -> String {
        self.reason.message(&self.finding.label)
    }
}
impl Serialize for Remaining {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Row<'a> {
            #[serde(flatten)]
            finding: &'a Finding,
            reason: String,
        }
        Row {
            finding: &self.finding,
            reason: self.message(),
        }
        .serialize(serializer)
    }
}

/// Why a value was left as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// The workflow's `replace:` names no rule for the finding's label.
    NoRule,
    /// The label's rule is `keep`, but the value is a known real value.
    KeptKnown,
    /// Under a `name` rule, but no person's name.
    NotAName,
    /// Under a `date` rule, but no date.
    NotADate,
    /// Under a `phone` rule, but no phone number.
    NotAPhone,
    /// Under a `digits` rule, but no run of digits.
    NotDigits,
    /// No draw gave a fake that is unused and no real value: every candidate is taken, or
    /// none of a bounded number of random draws found a free one.
    NoFreeFake(RuleKind),
    /// A fake name could not be written the way the name is.
    NotWritableAsName,
    /// The map's fake for the value cannot be written the way this occurrence is.
    NotWritableInForm,
    /// The step's own replacement is a real value or another value's fake.
    ReplacementTaken,
    /// A `pattern` rule's `match` does not fit the value.
    OutsideMatch,
    /// A `token` rule's token is a real value.
    TokenIsReal,
    /// With a Git diff, the occurrence reaches into a line the branch did not add.
    OutsideAddedLines,
    /// In JSON or YAML, the occurrence spans more than one scalar.
    CrossesStructure,
    /// In JSON or YAML, the fake cannot be written inside the value's scalar.
    NotWritableInScalar,
    /// No rule left this value alone: it appears only in the rewritten text.
    FoundAfterReplacing,
}

/// What a rule draws fakes of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleKind {
    Name,
    Date,
    Phone,
    Digits,
    Email,
    Pattern,
}

impl Reason {
    /// The reason in words, for a finding under `label`.
    pub fn message(&self, label: &str) -> String {
        match self {
            Self::NoRule => format!("no replace rule for label {label}"),
            Self::KeptKnown => format!("{label} is kept, and keep never leaves a known real value"),
            Self::NotAName => "under name, but no person's name".into(),
            Self::NotADate => "under date, but no date".into(),
            Self::NotAPhone => "under phone, but no phone number".into(),
            Self::NotDigits => "under digits, but no run of digits".into(),
            Self::NoFreeFake(RuleKind::Name) => "no unused fake name was found".into(),
            Self::NoFreeFake(RuleKind::Date) => "no unused fake date was found near it".into(),
            Self::NoFreeFake(RuleKind::Phone) => "no unused fictional number was found".into(),
            Self::NoFreeFake(RuleKind::Digits) => "no unused fake digits were found".into(),
            Self::NoFreeFake(RuleKind::Email) => "no unused fake address was found".into(),
            Self::NoFreeFake(RuleKind::Pattern) => "its rule's generate gave no unused text".into(),
            Self::NotWritableAsName => "cannot be written as a name".into(),
            Self::NotWritableInForm => "its fake cannot be written in this form".into(),
            Self::ReplacementTaken => {
                "its step's replacement is a real value or another value's fake".into()
            }
            Self::OutsideMatch => "does not fit its rule's match".into(),
            Self::TokenIsReal => "its token is a real value".into(),
            Self::OutsideAddedLines => "it reaches into a line the branch did not add".into(),
            Self::CrossesStructure => "it crosses the document's structure".into(),
            Self::NotWritableInScalar => "its fake cannot be written in this scalar".into(),
            Self::FoundAfterReplacing => "found after replacing".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplaceResult {
    /// What the scan of the rewritten text still finds.
    pub findings: Vec<Remaining>,
    /// How many places were rewritten.
    pub replaced: usize,
    /// The sources rewritten, each once.
    pub changed: Vec<String>,
    pub sources: usize,
    /// Each value rewritten, by source and place. It holds the real values, so it is left out
    /// of the serialized result. `replaced` counts a YAML scalar quoted anew for several
    /// values once.
    #[serde(skip)]
    pub replacements: Vec<ReplacementRecord>,
}
impl ReplaceResult {
    pub fn exit_code(&self) -> i32 {
        if self.findings.is_empty() { 0 } else { 1 }
    }
}

/// Shown in place of a remaining finding's value when the same value was replaced elsewhere.
const REDACTED: &str = "[replaced]";

/// Area codes in service, so a fake reads as a real number while its `555-01xx` line is
/// one the North American Numbering Plan reserves for fiction and never connects.
const AREA_CODES: [&str; 263] = [
    "201", "202", "203", "205", "206", "207", "208", "209", "210", "212", "213", "214", "215",
    "216", "217", "218", "219", "224", "225", "228", "229", "231", "234", "239", "240", "248",
    "251", "252", "253", "254", "256", "260", "262", "267", "269", "270", "276", "281", "301",
    "302", "303", "304", "305", "307", "308", "309", "310", "312", "313", "314", "315", "316",
    "317", "318", "319", "320", "321", "323", "325", "330", "334", "336", "337", "339", "347",
    "351", "352", "360", "361", "386", "401", "402", "404", "405", "406", "407", "408", "409",
    "410", "412", "413", "414", "415", "417", "419", "423", "425", "432", "434", "435", "440",
    "443", "469", "478", "479", "480", "484", "501", "502", "503", "504", "505", "507", "508",
    "509", "510", "512", "513", "515", "516", "517", "518", "520", "530", "540", "541", "559",
    "561", "562", "563", "570", "571", "573", "574", "580", "585", "586", "601", "602", "603",
    "605", "606", "607", "608", "609", "610", "612", "614", "615", "616", "617", "618", "619",
    "620", "623", "626", "630", "631", "636", "641", "646", "650", "651", "660", "661", "662",
    "678", "682", "701", "702", "703", "704", "706", "707", "708", "712", "713", "714", "715",
    "716", "717", "718", "719", "720", "724", "727", "731", "732", "734", "740", "754", "757",
    "760", "763", "765", "770", "772", "773", "774", "775", "781", "785", "786", "801", "802",
    "803", "804", "805", "806", "808", "810", "812", "813", "814", "815", "816", "817", "818",
    "828", "830", "831", "832", "843", "845", "847", "850", "856", "857", "858", "859", "860",
    "863", "864", "865", "870", "901", "903", "904", "906", "907", "908", "909", "910", "912",
    "913", "914", "915", "916", "917", "918", "919", "920", "925", "928", "931", "936", "937",
    "940", "941", "949", "951", "952", "954", "956", "970", "971", "972", "973", "978", "979",
    "980", "985", "989",
];

/// A file to replace in, with the characters this run may change.
struct Document {
    source: Source,
    file: PathBuf,
    text: String,
    format: Option<Format>,
    /// `None`: all of it.
    editable: Option<Vec<Range<usize>>>,
}
impl Document {
    fn input(&self, text: &str) -> Input {
        Input {
            source: self.source.clone(),
            text: text.into(),
            line: None,
        }
    }
    fn editable(&self, range: &Range<usize>) -> bool {
        self.editable.as_ref().is_none_or(|ranges| {
            ranges
                .iter()
                .any(|r| r.start <= range.start && range.end <= r.end)
        })
    }
    fn touches_editable(&self, range: &Range<usize>) -> bool {
        self.editable.as_ref().is_none_or(|ranges| {
            ranges
                .iter()
                .any(|r| r.start < range.end.max(range.start + 1) && range.start < r.end)
        })
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("--literal-pathspecs")
        .args(args)
        .current_dir(root)
        .output()?;
    ensure!(
        output.status.success(),
        "git {} failed: {}",
        args.first().copied().unwrap_or_default(),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

/// Character ranges of the lines `diff --unified=0` reports added.
fn added_ranges(text: &str, diff: &str) -> Result<Vec<Range<usize>>> {
    let header = regex::Regex::new(r"^@@ [^+]*\+(\d+)(?:,(\d+))? @@")?;
    let mut starts = vec![0];
    for (index, c) in text.chars().enumerate() {
        if c == '\n' {
            starts.push(index + 1);
        }
    }
    let length = text.chars().count();
    let mut ranges = Vec::new();
    for line in diff.lines() {
        if let Some(c) = header.captures(line) {
            let first: usize = c[1].parse()?;
            let count: usize = c.get(2).map_or(Ok(1), |n| n.as_str().parse())?;
            if count > 0 && first > 0 {
                let start = starts.get(first - 1).copied().unwrap_or(length);
                let end = starts.get(first - 1 + count).copied().unwrap_or(length);
                ranges.push(start..end);
            }
        }
    }
    Ok(ranges)
}

/// The ranges of `text`, read through the untracked `link`, that Git's diff would report
/// added were the link tracked: Git holds a link as the path it names, usually one line.
fn link_ranges(link: &Path, text: &str) -> Result<Vec<Range<usize>>> {
    let target = std::fs::read_link(link)?;
    let lines = target.to_string_lossy().lines().count();
    added_ranges(text, &format!("@@ -0,0 +1,{lines} @@"))
}

fn read_documents(root: &Path, options: &ReplaceOptions) -> Result<Vec<Document>> {
    let mut documents = Vec::new();
    if let ReplaceInput::Json(path) = &options.input {
        ensure!(
            path.as_os_str() != "-",
            "replace rewrites files in place; it cannot read JSON from stdin"
        );
        let file = root.join(path);
        documents.push(Document {
            source: Source::Path(path.clone()),
            text: std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?,
            file,
            format: Some(Format::Json),
            editable: None,
        });
    }
    if let ReplaceInput::GitDiff { base, untracked } = &options.input {
        let changed = git(
            root,
            &[
                "diff",
                "--no-ext-diff",
                "--name-only",
                "-z",
                base.as_ref(),
                "--",
            ],
        )?;
        for path in changed.split('\0').filter(|p| !p.is_empty()) {
            let file = root.join(path);
            if !file.is_file() {
                continue;
            }
            let text = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            let diff = git(
                root,
                &[
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--unified=0",
                    base.as_ref(),
                    "--",
                    path,
                ],
            )?;
            documents.push(Document {
                editable: Some(added_ranges(&text, &diff)?),
                source: Source::Path(path.into()),
                format: Format::of(Path::new(path)),
                text,
                file,
            });
        }
        if *untracked == Untracked::Included {
            let untracked = git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
            for path in untracked.split('\0').filter(|p| !p.is_empty()) {
                let file = root.join(path);
                let link = file.is_symlink();
                // Git lists by the directory entry, which can name a regular file where a device is
                // mounted over it. One that cannot be asked what it is may hold text, so it is read
                // and that error ends the run.
                let passed_over = match std::fs::metadata(&file) {
                    Ok(metadata) => !metadata.is_file(),
                    Err(_) => link,
                };
                if passed_over {
                    continue;
                }
                let text = std::fs::read_to_string(&file)
                    .with_context(|| format!("reading {}", file.display()))?;
                documents.push(Document {
                    editable: link.then(|| link_ranges(&file, &text)).transpose()?,
                    source: Source::Path(path.into()),
                    format: Format::of(Path::new(path)),
                    text,
                    file,
                });
            }
        }
        // A link writes to its target, so beside the target itself, whose changeable lines
        // differ, it would put back what the target's own replacement took out.
        let targets: BTreeSet<PathBuf> = documents
            .iter()
            .filter(|d| !d.file.is_symlink())
            .filter_map(|d| std::fs::canonicalize(&d.file).ok())
            .collect();
        documents.retain(|d| {
            !d.file.is_symlink()
                || std::fs::canonicalize(&d.file).map_or(true, |target| !targets.contains(&target))
        });
    }
    if let ReplaceInput::Paths(paths) = &options.input {
        ensure!(!paths.is_empty(), "replace needs at least one path");
        let inputs = crate::read_inputs(
            root,
            &InputOptions {
                paths: paths.clone(),
                ..Default::default()
            },
        )?;
        for input in inputs {
            let Source::Path(path) = &input.source else {
                continue;
            };
            documents.push(Document {
                file: root.join(path),
                format: Format::of(path),
                source: input.source.clone(),
                text: input.text,
                editable: None,
            });
        }
    }
    let mut seen = BTreeSet::new();
    documents.retain(|d| seen.insert(d.file.clone()));
    for document in &documents {
        if let Some(format) = document.format {
            structured::check(format, &document.text).with_context(|| {
                format!("reading {}; nothing was written", document.source.as_str())
            })?;
        }
    }
    Ok(documents)
}

/// What kind of fake a value gets, enough to draw it another one.
#[derive(Clone, Copy)]
enum FakeKind<'a> {
    /// A name, a lone word of it drawn from this part's list.
    Name(NamePart),
    Date,
    /// Any date at all, when none near the real one is free of every real value.
    DistantDate,
    Phone,
    Digits,
    Email,
    Pattern(&'a Generator),
    /// Each letter and digit replaced by another.
    Characters,
}

/// How this run drew a fake: its kind, and where the fake is said aloud.
struct Drawn<'a> {
    kind: FakeKind<'a>,
    aloud: Vec<Aloud<'a>>,
}

/// How far from the real date a fake one may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Near,
    Any,
}

/// Which real values a fake being drawn must avoid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Avoid {
    /// Every one, anywhere in the fake in any form.
    Held,
    /// Only one the fake equals: for a value whose every fake holds a real one.
    Equal,
}

/// The replacement map as this run grows it, and what it knows about real and fake values.
struct Book<'a> {
    entries: ReplacementMap,
    /// Every identity of every real value: the map's and those this run found.
    reals: BTreeSet<Identity>,
    /// The map's real values by their identity, so a lookup reads no other entry.
    by_identity: BTreeMap<Identity, BTreeSet<String>>,
    /// How many real values hold each fake, by its normalized text.
    fakes: BTreeMap<String, usize>,
    /// The real values whose fakes this run drew, rather than read from the map or was given.
    drawn: BTreeMap<String, Drawn<'a>>,
    /// Fakes, normalized, that the scan after replacing labelled: never drawn again.
    rejected: BTreeSet<String>,
    /// The map's real values as written, to find inside its fakes.
    real_texts: RealTexts,
    /// How many `real_texts` the fakes were last searched for.
    settled: usize,
    avoid: Avoid,
    /// The fakes the map held when read, normalized: earlier texts may be written with them.
    loaded: BTreeSet<String>,
    /// The workflow's tokens and what this run's steps gave, written as given and never drawn.
    given: BTreeSet<String>,
    /// Each key that shares its fake with a real value this run drew one for, mostly that
    /// value's earlier fake, and that value.
    sharing: BTreeMap<String, String>,
    whole_words: WholeWordValues,
    /// Each way a multi-word name in the map may be written with initials, as [`abbreviated`]
    /// gives it, and the names it may stand for.
    people: BTreeMap<String, BTreeSet<String>>,
    /// The names in the map that hold an initial, by [`abbreviated`].
    initialled: BTreeMap<String, String>,
    /// The fake of each two-word name with one word as its initial, and the name so written.
    initialled_fakes: BTreeMap<String, String>,
    /// Values the ignore file exempts, which get no pair as a word of a name, or as an earlier
    /// fake, recorded beside another value.
    exempt: BTreeSet<Identity>,
    rng: Rng,
}
impl<'a> Book<'a> {
    fn new(
        entries: ReplacementMap,
        workflow: &ValidatedWorkflow,
        whole_words: WholeWordValues,
    ) -> Self {
        let tokens = workflow.rules.values().filter_map(|rule| match rule {
            Rule::Token(token) => Some(token.as_str().to_owned()),
            _ => None,
        });
        let mut book = Self {
            real_texts: RealTexts::default(),
            settled: 0,
            avoid: Avoid::Equal,
            loaded: entries.values().map(|fake| normalized(fake)).collect(),
            given: tokens.collect(),
            sharing: BTreeMap::new(),
            reals: BTreeSet::new(),
            by_identity: BTreeMap::new(),
            fakes: BTreeMap::new(),
            drawn: BTreeMap::new(),
            rejected: BTreeSet::new(),
            entries: ReplacementMap::new(),
            whole_words,
            people: BTreeMap::new(),
            initialled: BTreeMap::new(),
            initialled_fakes: BTreeMap::new(),
            exempt: BTreeSet::new(),
            rng: Rng::new(),
        };
        for (real, fake) in entries {
            book.insert(real, fake);
        }
        book
    }
    fn known(&self) -> Vec<KnownValue> {
        self.entries
            .keys()
            .filter_map(|real| self.whole_words.known(real))
            .collect()
    }
    fn real_identities(&self) -> BTreeSet<Identity> {
        self.entries
            .keys()
            .map(|real| forms::primary_identity(real))
            .collect()
    }
    /// The map's real value written the way `value` is, by identity.
    fn lookup(&self, value: &str) -> Option<(&String, &String)> {
        let real = self
            .by_identity
            .get(&forms::primary_identity(value))?
            .first()?;
        self.entries.get_key_value(real)
    }
    /// Whether `candidate` is no real value in any form, holds none a draw must avoid, and is
    /// no fake another value holds.
    fn free(&self, candidate: &str) -> bool {
        let key = normalized(candidate);
        !self.fakes.contains_key(&key) && self.usable(candidate)
    }
    /// Whether `candidate` is [`free`](Self::free) but for another value that may hold it.
    fn usable(&self, candidate: &str) -> bool {
        let key = normalized(candidate);
        !key.is_empty()
            && !self.rejected.contains(&key)
            && forms::identities(candidate)
                .iter()
                .all(|identity| !self.reals.contains(identity))
            && !self.holds_avoided(candidate)
    }
    fn holds_avoided(&self, candidate: &str) -> bool {
        self.avoid == Avoid::Held && self.real_texts.holds(candidate)
    }
    fn record_drawn(&mut self, real: &str, fake: String, drawn: Drawn<'a>) {
        self.record(real, fake);
        self.drawn.insert(real.trim().to_owned(), drawn);
    }
    fn record(&mut self, real: &str, fake: String) {
        self.insert(real.trim().to_owned(), fake);
    }
    fn insert(&mut self, real: String, fake: String) {
        self.forget(&real);
        self.reals.extend(forms::identities(&real));
        self.real_texts
            .insert(&real, self.whole_words.placement(&real));
        self.by_identity
            .entry(forms::primary_identity(&real))
            .or_default()
            .insert(real.clone());
        *self.fakes.entry(normalized(&fake)).or_default() += 1;
        self.index_initials(&real, &fake);
        self.entries.insert(real, fake);
    }
    /// Remember how `real`, if it is a name of several words, and `fake` are written with
    /// initials. What a pair since dropped left behind is passed over where it is read.
    fn index_initials(&mut self, real: &str, fake: &str) {
        let words = own_words(real);
        if words.len() < 2 {
            return;
        }
        for written in written_with_initials(&words) {
            self.people.entry(written).or_default().insert(real.into());
        }
        if words.iter().any(|word| forms::initial(word).is_some()) {
            self.initialled.insert(abbreviated(&words, 0), real.into());
        }
        let fakes = own_words(fake);
        if words.len() == 2 && fakes.len() == 2 {
            for initials in [1, 2] {
                self.initialled_fakes
                    .insert(abbreviated(&fakes, initials), abbreviated(&words, initials));
            }
        }
    }
    /// Drop `real`'s pair from the map, its identities staying known as real.
    fn forget(&mut self, real: &str) {
        let Some(fake) = self.entries.remove(real) else {
            return;
        };
        self.drawn.remove(real);
        self.sharing.remove(real);
        let identity = forms::primary_identity(real);
        if let Some(reals) = self.by_identity.get_mut(&identity) {
            reals.remove(real);
            if reals.is_empty() {
                self.by_identity.remove(&identity);
            }
        }
        let key = normalized(&fake);
        if let Some(count) = self.fakes.get_mut(&key) {
            *count -= 1;
            if *count == 0 {
                self.fakes.remove(&key);
            }
        }
    }

    /// A fake word for one name word, reused wherever the same word was seen before, and one that
    /// `fits` where one is free.
    fn name_word(
        &mut self,
        word: &str,
        part: NamePart,
        fits: impl Fn(&Self, &str) -> bool,
    ) -> Option<String> {
        if let Some((_, fake)) = self.lookup(word) {
            return Some(fake.clone());
        }
        let mut rng = self.rng.clone();
        let fake = rng
            .find_name(part.names(), |name| fits(self, name) && self.free(name))
            .or_else(|| rng.find_name(part.names(), |name| self.free(name)));
        self.rng = rng;
        let fake = fake?.to_owned();
        if self.exempt.contains(&forms::primary_identity(word)) {
            return Some(fake);
        }
        let drawn = Drawn {
            kind: FakeKind::Name(part),
            aloud: Vec::new(),
        };
        self.record_drawn(word, fake.clone(), drawn);
        Some(fake)
    }
    /// Whether `name` suits as the fake of `words[index]`: it starts with the initial an earlier
    /// fake gave that word, as `B.` did `Tovey` in `Marla T.`, and the whole fake, with that
    /// word as an initial, is neither a real value nor another name's so written.
    fn fits_initials(&self, words: &[String], index: usize, name: &str) -> bool {
        let first = name.chars().next();
        let written = abbreviated(words, 1 << index);
        if let Some(fake) = self
            .initialled
            .get(&written)
            .and_then(|real| self.entries.get(real))
        {
            let given = own_words(fake);
            return given.len() != words.len()
                || given.get(index).and_then(|word| word.chars().next()) == first;
        }
        let [_, _] = words else {
            return true;
        };
        let Some((_, other)) = self.lookup(&words[1 - index]) else {
            return true;
        };
        let mut fakes = [name.to_owned(), name.to_owned()];
        fakes[1 - index] = other.clone();
        let fake = abbreviated(&fakes, 1 << index);
        let mut shown = fakes;
        shown[index] = first.into_iter().chain(['.']).collect();
        !self.reals.contains(&Identity::Name(fake.clone()))
            && !self
                .reals
                .contains(&Identity::Name(normalized(&shown.join(" "))))
            && self
                .initialled_fakes
                .get(&fake)
                .is_none_or(|real| *real == written)
    }
    /// The fake for `words`, a name with an initial, that the fake of the same person's fuller
    /// name gives, or of the same name with or without its periods; `None` when the map knows
    /// neither.
    fn person_fake(&self, value: &str, words: &[String]) -> Option<Vec<String>> {
        let written = abbreviated(words, 0);
        let initials = |name: &&String| {
            let words = own_words(name);
            words.iter().filter(|w| forms::initial(w).is_some()).count()
        };
        let fuller = self.people.get(&written).and_then(|names| {
            let held = names.iter().filter(|name| self.entries.contains_key(*name));
            held.min_by_key(initials)
        });
        let same = || self.initialled.get(&written).filter(|name| *name != value);
        let name = fuller.or_else(same)?;
        let mut fake = own_words(self.entries.get(name)?);
        if fake.len() != own_words(name).len() {
            return None;
        }
        if fake.len() > words.len() {
            fake = first_and_last(&fake);
        }
        let as_written = |(fake, word): (String, &String)| {
            if forms::initial(word).is_none() {
                return fake;
            }
            let period = word.ends_with('.').then_some('.');
            fake.chars().next().into_iter().chain(period).collect()
        };
        (fake.len() == words.len()).then(|| fake.into_iter().zip(words).map(as_written).collect())
    }
    /// A fake for `words`, a name with an initial: the person's own where the map knows them,
    /// else its whole words' fakes beside an initial that a name can have.
    fn initialled_name(&mut self, value: &str, words: &[String]) -> Option<Vec<String>> {
        if let Some(fake) = self.person_fake(value, words)
            && self.usable(&fake.join(" "))
        {
            return Some(fake);
        }
        let mut fake = Vec::new();
        for (index, word) in words.iter().enumerate() {
            let part = part_of(index, words.len(), NamePart::Given);
            fake.push(if forms::initial(word).is_some() {
                word.clone()
            } else {
                self.name_word(word, part, |_, _| true)?
            });
        }
        for _ in 0..256 {
            for (index, word) in words.iter().enumerate() {
                if forms::initial(word).is_some() {
                    let part = part_of(index, words.len(), NamePart::Given);
                    let letter = self.rng.pick(part.names())?.chars().next();
                    let period = word.ends_with('.').then_some('.');
                    fake[index] = letter.into_iter().chain(period).collect();
                }
            }
            if self.free(&fake.join(" ")) {
                return Some(fake);
            }
        }
        None
    }
    /// A fake for `value`, a lone word of it drawn from `lone`'s list.
    fn fake_name(&mut self, value: &str, lone: NamePart) -> Result<String, Reason> {
        const NONE_FREE: Reason = Reason::NoFreeFake(RuleKind::Name);
        // A word spelled out gets a fake word, written: each occurrence spells it again.
        if let Some(word) = spelled_word(value) {
            return self
                .name_word(&word, NamePart::Given, |_, _| true)
                .ok_or(NONE_FREE);
        }
        let (name, form) = words::found_name(value).ok_or(Reason::NotAName)?;
        let words = name.words();
        let titles = words.iter().take_while(|w| words::is_title(w)).count();
        let own = &words[titles..];
        if own.is_empty() {
            return Err(Reason::NotAName);
        }
        let mut fake = words[..titles].to_vec();
        if words.len() > 1 && own.iter().any(|word| forms::initial(word).is_some()) {
            fake.extend(self.initialled_name(value, own).ok_or(NONE_FREE)?);
        } else {
            for (index, word) in own.iter().enumerate() {
                let part = part_of(titles + index, words.len(), lone);
                fake.push(
                    self.name_word(word, part, |book, name| {
                        own.len() < 2 || book.fits_initials(own, index, name)
                    })
                    .ok_or(NONE_FREE)?,
                );
            }
        }
        // The map holds the fake capitalized, so that every occurrence is written in its own
        // case, however the first one was.
        if words.iter().any(|w| w.starts_with(char::is_lowercase)) {
            return Ok(fake.join(" "));
        }
        let (fake, form) = if words.len() == 1 {
            (fake.remove(0), Form::Exact)
        } else {
            (fake.join(" "), form)
        };
        forms::render(&fake, form, value).ok_or(Reason::NotWritableAsName)
    }
    /// Another date written as `value` is, up to four years from it, or with `Reach::Any` of
    /// any year, the two centuries around the present tried first.
    fn fake_date(&mut self, value: &str, reach: Reach) -> Result<String, Reason> {
        let timestamp = Timestamp::parse(value);
        let (date, style) = match &timestamp {
            Some(timestamp) => (timestamp.date(), DateStyle::Iso),
            None => forms::parse_date(value).ok_or(Reason::NotADate)?,
        };
        for attempt in 0..256 {
            let days = 30 + self.rng.below(1471) as i64;
            let days = if self.rng.below(2) == 0 { days } else { -days };
            let Ok(mut candidate) = date.checked_add(jiff::Span::new().days(days)) else {
                continue;
            };
            if reach == Reach::Any {
                let year = if attempt < 128 {
                    1900 + self.rng.below(200)
                } else {
                    1000 + self.rng.below(9000)
                };
                let Ok(distant) = candidate.with().year(year as i16).build() else {
                    continue;
                };
                candidate = distant;
            }
            let fake = match &timestamp {
                Some(timestamp) => {
                    timestamp.redrawn(candidate, |limit| self.rng.below(limit.into()) as u8)
                }
                None => forms::render(&candidate.to_string(), Form::Date(style), value),
            };
            let Some(fake) = fake else {
                continue;
            };
            if self.free(&fake) && self.free(&candidate.to_string()) {
                return Ok(fake);
            }
        }
        Err(Reason::NoFreeFake(RuleKind::Date))
    }
    fn fake_phone(&mut self, value: &str) -> Result<String, Reason> {
        let (number, form) = forms::parse_phone(value).ok_or(Reason::NotAPhone)?;
        for _ in 0..256 {
            let line = format!("55501{:02}", self.rng.below(100));
            let candidate = if number.digits().len() == 7 {
                line
            } else {
                format!(
                    "{}{line}",
                    self.rng.pick(&AREA_CODES).copied().unwrap_or("202")
                )
            };
            let Some(fake) = forms::render(&candidate, form, value) else {
                continue;
            };
            if reads_as(&fake, form, Some(Said::Phone)) && self.free(&fake) {
                return Ok(fake);
            }
        }
        Err(Reason::NoFreeFake(RuleKind::Phone))
    }
    fn fake_digits(&mut self, value: &str) -> Result<String, Reason> {
        let (Kind::Digits(digits), form) = forms::analyze(value) else {
            return Err(Reason::NotDigits);
        };
        let digits = digits.as_str();
        for _ in 0..256 {
            let Some(candidate) = self.redrawn_characters(digits) else {
                continue;
            };
            let Some(fake) = forms::render(&candidate, form, value) else {
                continue;
            };
            if candidate != digits
                && matches!(forms::analyze(&fake).0, Kind::Digits(_))
                && reads_as(&fake, form, spoken::digits_said(&candidate))
                && self.free(&fake)
                && self.free(&candidate)
            {
                return Ok(fake);
            }
        }
        // llmlint: ignore[changed_behavior_has_e2e] Six digits alone allow a million fakes, so exhausting them takes a map too large for a test; its reporting is shared with the name and number pools driven end to end.
        Err(Reason::NoFreeFake(RuleKind::Digits))
    }
    /// Whether `text` alone is a real value, or a word of a real name.
    fn is_real(&self, text: &str) -> bool {
        self.reals.contains(&Identity::text(text))
    }
    /// Whether the name before the `@` of `fake`, an address at [`FAKE_EMAIL_DOMAIN`] written
    /// or said aloud, is or holds a real value. The domain is no draw's to change.
    fn email_holds_real(&self, fake: &str) -> bool {
        let (Kind::Email(address), form) = forms::analyze(fake) else {
            return false;
        };
        let Some((local, FAKE_EMAIL_DOMAIN)) = address.as_str().split_once('@') else {
            return false;
        };
        let mut parts = vec![local];
        for run in local.split(|c: char| !c.is_alphanumeric()) {
            let letters = run.trim_end_matches(|c: char| c.is_ascii_digit());
            parts.extend([letters, &run[letters.len()..]]);
        }
        // `d fenwick` and `d f e n w i c k` both read as the address `dfenwick`.
        if form == Form::EmailSpoken
            && let Some(initial) = local.chars().next()
        {
            parts.extend([&local[..initial.len_utf8()], &local[initial.len_utf8()..]]);
        }
        parts
            .iter()
            .any(|part| !part.is_empty() && self.is_real(part))
    }
    fn fake_email(&mut self, value: &str) -> Result<String, Reason> {
        let (kind, form) = forms::analyze(value);
        let dotted = matches!(&kind, Kind::Email(address)
            if address.as_str().split('@').next().is_some_and(|local| local.contains('.')));
        for _ in 0..256 {
            // Said aloud, an address reads as an initial and a family name, which say well
            // whether spelled out or said as words.
            let mut rng = self.rng.clone();
            let mut unreal = |part: NamePart| {
                rng.find_name(part.names(), |n| !self.is_real(n) && !self.holds_avoided(n))
            };
            let local = if form == Form::EmailSpoken {
                unreal(NamePart::Family).map(|family| {
                    let given = rng.pick(NamePart::Given.names());
                    let initial = given.and_then(|n| n.chars().next()).unwrap_or('a');
                    let dot = if dotted { "." } else { "" };
                    format!("{initial}{dot}{family}")
                })
            } else {
                unreal(NamePart::Given).map(|name| format!("{name}{}", rng.below(1000)))
            };
            self.rng = rng;
            let Some(local) = local else {
                break;
            };
            let candidate = format!("{}@{FAKE_EMAIL_DOMAIN}", local.to_lowercase());
            let fake = forms::render(&candidate, form, value).unwrap_or(candidate);
            if self.free(&fake) && !self.email_holds_real(&fake) {
                return Ok(fake);
            }
        }
        Err(Reason::NoFreeFake(RuleKind::Email))
    }
    /// A text `generate` matches for `value`, already narrowed to its `match` group.
    fn fake_pattern(
        &mut self,
        value: &str,
        generate: &crate::generate::Generator,
    ) -> Result<String, Reason> {
        let mut rng = Rng::new();
        generate
            .fresh(&mut rng, |text| text == value || !self.free(text))
            .ok_or(Reason::NoFreeFake(RuleKind::Pattern))
    }
    /// A fake of `kind` for `value`, holding no real value the map knows where one can be drawn.
    fn fake(&mut self, value: &str, kind: FakeKind<'a>) -> Result<String, Reason> {
        let mut drawn = self.draw(value, kind, Avoid::Held);
        // Dates said in the year 2000 are drawn after those of later years, which say one word
        // more, and find the days near them taken.
        if matches!((&drawn, kind), (Err(Reason::NoFreeFake(_)), FakeKind::Date))
            && let Some((_, DateStyle::Spoken { .. })) = forms::parse_date(value)
        {
            drawn = self.draw(value, FakeKind::DistantDate, Avoid::Held);
        }
        match drawn {
            Err(Reason::NoFreeFake(_)) => self.draw(value, kind, Avoid::Equal),
            drawn => drawn,
        }
    }
    fn draw(&mut self, value: &str, kind: FakeKind<'a>, avoid: Avoid) -> Result<String, Reason> {
        let before = std::mem::replace(&mut self.avoid, avoid);
        let drawn = match kind {
            FakeKind::Name(lone) => self.fake_name(value, lone),
            FakeKind::Date => self.fake_date(value, Reach::Near),
            FakeKind::DistantDate => self.fake_date(value, Reach::Any),
            FakeKind::Phone => self.fake_phone(value),
            FakeKind::Digits => self.fake_digits(value),
            FakeKind::Email => self.fake_email(value),
            FakeKind::Pattern(generate) => self.fake_pattern(value, generate),
            FakeKind::Characters => self.fake_characters(value),
        };
        self.avoid = before;
        drawn
    }
    /// What kind of fake `real` gets by how it is written, `old` being the fake it had: only
    /// that tells that a value written in lowercase is a name.
    fn kind_of(real: &str, old: Option<&str>) -> FakeKind<'a> {
        match forms::analyze(real).0 {
            Kind::Name(_) | Kind::Spelled(_) => FakeKind::Name(NamePart::Given),
            Kind::Date(_) | Kind::Timestamp(_) => FakeKind::Date,
            Kind::Phone(_) => FakeKind::Phone,
            Kind::Digits(_) => FakeKind::Digits,
            Kind::Email(_) => FakeKind::Email,
            Kind::Text
                if forms::parse_name(real).is_some()
                    || old.is_some_and(|old| forms::parse_name(old).is_some()) =>
            {
                FakeKind::Name(old.map_or(NamePart::Given, NamePart::of_fake))
            }
            Kind::Text => FakeKind::Characters,
        }
    }
    /// A stand-in for `old`, a fake no longer usable, or a first fake, drawn by the kind of
    /// value it replaces, and that kind; the removal marker, which has none, when nothing can
    /// be drawn.
    fn refresh(&mut self, real: &str, old: Option<&str>) -> (String, Option<FakeKind<'a>>) {
        for kind in [Self::kind_of(real, old), FakeKind::Characters] {
            if let Ok(fake) = self.fake(real, kind) {
                return (fake, Some(kind));
            }
        }
        (REMOVED.into(), None)
    }
    /// `text` with each ASCII letter and digit drawn anew, one at a time, so that it holds no
    /// value to avoid; `None` when a draw leaves no character to go on with.
    fn redrawn_characters(&mut self, text: &str) -> Option<String> {
        let mut fake = String::new();
        for c in text.chars() {
            let pool = match c {
                'a'..='z' => 'a'..='z',
                'A'..='Z' => 'A'..='Z',
                '0'..='9' => '0'..='9',
                c => c..=c,
            };
            let mut usable: Vec<char> = pool.collect();
            if self.avoid == Avoid::Held && usable.len() > 1 {
                usable.retain(|next| !self.real_texts.end(&format!("{fake}{next}")));
            }
            fake.push(*self.rng.pick(&usable)?);
        }
        Some(fake)
    }
    fn fake_characters(&mut self, real: &str) -> Result<String, Reason> {
        for _ in 0..256 {
            if let Some(fake) = self.redrawn_characters(real)
                && fake != real
                && self.free(&fake)
            {
                return Ok(fake);
            }
        }
        Err(Reason::NoFreeFake(RuleKind::Pattern))
    }
    /// `stale` pairs by the fake they share, one word before several: a full name is written
    /// from its words' fakes, so those are drawn first. A name with an initial, which may share
    /// its fake with another person's, stands alone and comes after the names it may stand for.
    fn by_fake(stale: Vec<(String, String)>) -> Vec<(String, Vec<String>)> {
        let mut groups: BTreeMap<(String, Option<String>), (String, Vec<String>)> = BTreeMap::new();
        for (real, fake) in stale {
            let alone = has_initial(&real).then(|| real.clone());
            let group = groups.entry((normalized(&fake), alone));
            group.or_insert((fake, Vec::new())).1.push(real);
        }
        let mut groups: Vec<_> = groups
            .into_iter()
            .map(|((_, alone), group)| (alone.is_some(), group))
            .collect();
        groups.sort_by_key(|(alone, (fake, _))| (*alone, fake.split_whitespace().count()));
        groups.into_iter().map(|(_, group)| group).collect()
    }
    /// Give each name with an initial whose fake this run drew the one its person's fuller name
    /// now gives it, where that can be used. Gives the real values whose fakes changed.
    fn follow_people(&mut self) -> BTreeSet<String> {
        let mut changed = BTreeSet::new();
        let names: Vec<String> = self.initialled.values().cloned().collect();
        for real in names {
            if !self.drawn.contains_key(&real) {
                continue;
            }
            let (Some(fake), Some((name, form))) =
                (self.entries.get(&real), words::found_name(&real))
            else {
                continue;
            };
            let words = name.words();
            let own = own_words(&real);
            let Some(person) = self.person_fake(&real, &own) else {
                continue;
            };
            let titles = &words[..words.len() - own.len()];
            let next = [titles, &person].concat().join(" ");
            let next = if words.iter().any(|w| w.starts_with(char::is_lowercase)) {
                next
            } else {
                forms::render(&next, form, &real).unwrap_or(next)
            };
            if next == *fake || !self.usable(&next) || self.real_texts.holds(&next) {
                continue;
            }
            let shared = self.sharing.iter().filter(|(_, held)| **held == real);
            let shared: Vec<String> = shared.map(|(key, _)| key.clone()).collect();
            if let Some(drawn) = self.drawn.remove(&real) {
                self.record_drawn(&real, next.clone(), drawn);
            }
            for key in shared {
                self.insert(key.clone(), next.clone());
                self.sharing.insert(key.clone(), real.clone());
                changed.insert(key);
            }
            changed.insert(real);
        }
        changed
    }
    /// Which of the values sharing a fake to draw another for: not one that is itself an
    /// earlier fake, whose words the map may hold as fakes still in use.
    fn original<'b>(&self, reals: &'b [String]) -> Option<&'b String> {
        reals.iter().min_by_key(|real| {
            let unknown = name_words(real)
                .iter()
                .filter(|word| self.lookup(word).is_none())
                .count();
            (self.sharing.contains_key(*real), unknown)
        })
    }
    /// Give the values that shared `old` the fake `original` now has, and `old` itself, when
    /// earlier texts may be written with it, unless it is one of `reals`. A name that shares
    /// a word with a fake still in use is replaced by its other words' own pairs: recorded
    /// whole, it would make that word, spelled out, a real value.
    fn supersede(
        &mut self,
        old: &str,
        sharing: &[String],
        original: &str,
        reals: &BTreeSet<Identity>,
    ) {
        let Some(fake) = self.entries.get(original).cloned() else {
            return;
        };
        let words = name_words(old);
        let shares_word = words.iter().any(|w| self.lookup(w).is_some())
            && words
                .iter()
                .any(|w| self.fakes.contains_key(&normalized(w)));
        let recorded = !shares_word
            && old != forms::REMOVED
            && self.loaded.contains(&normalized(old))
            && normalized(old) != normalized(&fake)
            && self.lookup(old).is_none()
            && !self.exempt.contains(&forms::primary_identity(old))
            && !reals.contains(&forms::primary_identity(old));
        let old = recorded.then(|| old.trim().to_owned());
        for key in sharing.iter().filter(|key| *key != original).chain(&old) {
            self.insert(key.clone(), fake.clone());
            self.sharing.insert(key.clone(), original.to_owned());
        }
    }
    /// Draw again each fake that holds a real value the map knows, in any form, and record
    /// each one earlier texts may be written with as a value to replace. Those are real values
    /// too, so this repeats until no fake holds one. A fake stays as it was when every other
    /// drawn for its value holds a real one, for a scan to report.
    fn settle(&mut self) -> Result<()> {
        let mut unavoidable: BTreeSet<String> = BTreeSet::new();
        while self.settled != self.real_texts.len() {
            self.settled = self.real_texts.len();
            let stale = self
                .entries
                .iter()
                .filter(|(_, fake)| {
                    !self.given.contains(*fake)
                        && !unavoidable.contains(&normalized(fake))
                        && self.real_texts.holds(fake)
                })
                .map(|(real, fake)| (real.clone(), fake.clone()))
                .collect();
            // Costly with many values, so made once, for the first fake said aloud.
            let mut known = None;
            for (old, reals) in Self::by_fake(stale) {
                if !self.redraw_clean(&old, &reals, &mut known)? {
                    unavoidable.insert(normalized(&old));
                }
            }
        }
        self.follow_people();
        Ok(())
    }
    /// Draw `reals`, which share the fake `old`, another that holds no real value, the map
    /// staying as it was when none can be drawn. Gives whether one was. `known` keeps what finds
    /// the map's real values, once a fake said aloud needs it.
    fn redraw_clean(
        &mut self,
        old: &str,
        reals: &[String],
        known: &mut Option<forms::Matchers>,
    ) -> Result<bool> {
        let Some(original) = self.original(reals).cloned() else {
            return Ok(false);
        };
        let said = |drawn: &Drawn| !drawn.aloud.is_empty();
        let said = self.drawn.get(&original).is_some_and(said);
        let matchers = match known {
            Some(matchers) => matchers,
            None if said => known.insert(self.real_matchers(true)?),
            None => &mut self.real_matchers(false)?,
        };
        let mut before = Vec::new();
        for real in reals {
            before.push((real, self.drawn.remove(real), self.sharing.remove(real)));
            self.forget(real);
        }
        let drawn = before
            .iter()
            .find(|(real, ..)| **real == original)
            .and_then(|(_, drawn, _)| drawn.as_ref());
        let first = drawn.map_or_else(|| Self::kind_of(&original, Some(old)), |d| d.kind);
        let aloud = drawn.map_or_else(Vec::new, |d| d.aloud.clone());
        let mut kinds = vec![first];
        if matches!(first, FakeKind::Date) {
            kinds.push(FakeKind::DistantDate);
        }
        kinds.push(FakeKind::Characters);
        for kind in kinds {
            if let Ok(fake) =
                draw_fake(&aloud, matchers, || self.draw(&original, kind, Avoid::Held))?
                && !self.real_texts.holds(&fake)
            {
                self.record_drawn(&original, fake, Drawn { kind, aloud });
                self.supersede(old, reals, &original, &BTreeSet::new());
                return Ok(true);
            }
        }
        for (real, drawn, sharing) in before {
            self.insert(real.clone(), old.to_owned());
            self.drawn.extend(drawn.map(|drawn| (real.clone(), drawn)));
            self.sharing
                .extend(sharing.map(|other| (real.clone(), other)));
        }
        Ok(false)
    }
    /// What finds every real value of the map, or nothing where no fake is `said` aloud.
    fn real_matchers(&self, said: bool) -> Result<forms::Matchers> {
        let known = if said { self.known() } else { Vec::new() };
        let matchers = known.iter().map(KnownValue::matcher);
        forms::Matchers::new(matchers.collect::<Result<_>>()?)
    }
    /// Draw `real` another fake, never one rejected before, with every fake that shares a drawn
    /// word with it. Gives the real values redrawn: none when this run did not draw the fake or
    /// no other can be drawn, the map then staying as it was.
    fn redraw(&mut self, real: &str) -> Result<BTreeSet<String>> {
        let original = self.sharing.get(real).cloned();
        let real = original.as_deref().unwrap_or(real);
        let Some(flagged) = self.drawn.get(real) else {
            return Ok(BTreeSet::new());
        };
        let mut abandoned = BTreeSet::from([forms::primary_identity(real)]);
        if let FakeKind::Name(_) = flagged.kind {
            abandoned.extend(
                name_words(real)
                    .iter()
                    .filter(|word| {
                        self.lookup(word)
                            .is_some_and(|(held, _)| self.drawn.contains_key(held))
                    })
                    .map(|word| forms::primary_identity(word)),
            );
        }
        let mut affected: Vec<String> = self
            .drawn
            .iter()
            .filter(|(held, drawn)| {
                abandoned.contains(&forms::primary_identity(held))
                    || (matches!(drawn.kind, FakeKind::Name(_))
                        && name_words(held)
                            .iter()
                            .any(|word| abandoned.contains(&forms::primary_identity(word))))
            })
            .map(|(held, _)| held.clone())
            .collect();
        // A full name is written from its words' fakes, so those are drawn first.
        affected.sort_by_key(|held| held.split_whitespace().count());
        let said = affected.iter().any(|k| !self.drawn[k].aloud.is_empty());
        let reals = self.real_matchers(said)?;
        let mut before = Vec::new();
        for held in &affected {
            if let (Some(fake), Some(drawn)) =
                (self.entries.get(held).cloned(), self.drawn.remove(held))
            {
                self.forget(held);
                self.rejected.insert(normalized(&fake));
                before.push((held, fake, drawn));
            }
        }
        let mut fresh = Vec::new();
        for (held, _, drawn) in &before {
            match draw_fake(&drawn.aloud, &reals, || self.fake(held, drawn.kind))? {
                Ok(fake) => {
                    self.record(held, fake.clone());
                    fresh.push(fake);
                }
                Err(_) => break,
            }
        }
        let redrawn = fresh.len() == before.len()
            && before
                .iter()
                .zip(&fresh)
                .any(|((held, old, _), new)| *held == real && old != new);
        for (held, fake, drawn) in before {
            if redrawn {
                self.drawn.insert(held.clone(), drawn);
            } else {
                self.record_drawn(held, fake, drawn);
            }
        }
        if !redrawn {
            return Ok(BTreeSet::new());
        }
        let sharing: Vec<(String, String)> = self
            .sharing
            .iter()
            .filter(|(_, original)| affected.contains(original))
            .map(|(key, original)| (key.clone(), original.clone()))
            .collect();
        for (key, original) in sharing {
            if let Some(fake) = self.entries.get(&original).cloned() {
                self.insert(key.clone(), fake);
                self.sharing.insert(key.clone(), original);
                affected.push(key);
            }
        }
        affected.extend(self.follow_people());
        Ok(affected.into_iter().collect())
    }
}

/// Which list the word at `index` of a name of `count` words is drawn from, a lone one `lone`'s.
fn part_of(index: usize, count: usize, lone: NamePart) -> NamePart {
    match index + 1 {
        _ if count == 1 => lone,
        last if last == count => NamePart::Family,
        _ => NamePart::Given,
    }
}
/// The words of the name `value` after its titles, initials among them; none when it is no name.
fn own_words(value: &str) -> Vec<String> {
    words::found_name(value).map_or_else(Vec::new, |(name, _)| {
        let words = name.words().iter();
        words
            .skip_while(|word| words::is_title(word))
            .cloned()
            .collect()
    })
}
/// Whether `value` is a name of several words that writes one as an initial.
fn has_initial(value: &str) -> bool {
    let words = own_words(value);
    words.len() > 1 && words.iter().any(|word| forms::initial(word).is_some())
}
fn first_and_last(words: &[String]) -> Vec<String> {
    let ends = [words.first(), words.last()];
    ends.into_iter().flatten().cloned().collect()
}
/// `words`, a name's, lowercase and without periods, those whose bit `initials` sets as their
/// first letters: `Marla Tovey` is `marla t` with its second bit.
fn abbreviated(words: &[String], initials: usize) -> String {
    let word = |(index, word): (usize, &String)| {
        let word = normalized(word.trim_end_matches('.'));
        if initials & (1 << index) == 0 {
            word
        } else {
            word.chars().take(1).collect()
        }
    };
    let words: Vec<String> = words.iter().enumerate().map(word).collect();
    words.join(" ")
}
/// Each way the name of `words` is [`abbreviated`] with more initials than it has, all of its
/// words or the first and last alone.
fn written_with_initials(words: &[String]) -> Vec<String> {
    let mut written = Vec::new();
    let mut add = |words: &[String]| {
        for initials in 1..1 << words.len() {
            let whole = |(index, word): (usize, &String)| {
                initials & (1 << index) == 0 || forms::initial(word).is_none()
            };
            if words.iter().enumerate().all(whole) {
                written.push(abbreviated(words, initials));
            }
        }
    };
    add(words);
    if words.len() > 2 {
        add(&first_and_last(words));
    }
    written
}

/// The word `value` spells out letter by letter, capitalized.
fn spelled_word(value: &str) -> Option<String> {
    let Kind::Spelled(letters) = forms::analyze(value).0 else {
        return None;
    };
    let mut word = letters.as_str().chars();
    let first = word.next()?;
    Some(first.to_uppercase().chain(word).collect())
}

/// The words of the name `value` whose fakes make up its own; an initial has none.
pub(crate) fn name_words(value: &str) -> Vec<String> {
    if let Some(word) = spelled_word(value) {
        return vec![word];
    }
    let mut words = own_words(value);
    if words.len() > 1 {
        words.retain(|word| forms::initial(word).is_none());
    }
    words
}

/// Whether `fake`, said aloud in `form`, reads as one value of kind `said`, or as none, so
/// a fake said aloud is found again as what it replaced rather than read in part as a date.
fn reads_as(fake: &str, form: Form, said: Option<Said>) -> bool {
    !matches!(form, Form::PhoneSpoken | Form::DigitsSpoken) || spoken::reads_whole(fake, said)
}

/// Give each of the `known` real values that the documents hold, in any form, a fake of its kind
/// unless the map already has one, every one of them counted real first.
fn record_known<'a>(
    book: &mut Book<'a>,
    documents: &'a [Document],
    exemptions: &Exemptions,
    known: &[&KnownValue],
) -> Result<()> {
    for value in known {
        book.reals.extend(forms::identities(value.real().trim()));
    }
    let sought: Vec<&KnownValue> = known
        .iter()
        .copied()
        .filter(|value| book.lookup(value.real().trim()).is_none())
        .collect();
    let matchers = sought.iter().map(|value| value.matcher());
    let matchers = forms::Matchers::new(matchers.collect::<Result<_>>()?)?;
    let mut hits: Vec<Vec<(&Document, forms::Hit)>> = sought.iter().map(|_| Vec::new()).collect();
    for document in documents {
        for (value, hit) in matchers.hits(&forms::Searched::new(&document.text))? {
            hits[value].push((document, hit));
        }
    }
    let mut found: Vec<(&str, Vec<Aloud>)> = Vec::new();
    let mut written_as: Vec<Detected> = Vec::new();
    for (value, hits) in sought.iter().zip(hits) {
        let real = value.real().trim();
        let mut written = false;
        let mut aloud = Vec::new();
        for (document, hit) in hits {
            if !exemptions.is_empty() {
                let input = document.input(&document.text);
                let d = workflow::known_detected(&input, hit.start..hit.end, real)?;
                if exemptions.silence(&d)? {
                    continue;
                }
                written_as.push(d);
            }
            written = true;
            if hit.form.spoken() {
                aloud.push(Aloud {
                    original: &document.text[hit.start..hit.end],
                    form: hit.form,
                });
            }
        }
        if written {
            found.push((real, aloud));
        }
    }
    let words = |d: &Detected| d.known.as_deref().map_or_else(Vec::new, name_words);
    let exempt = exemptions.exempt_words(written_as.iter(), words)?;
    book.exempt.extend(exempt);
    let reals = if found.iter().all(|(_, aloud)| aloud.is_empty()) {
        Vec::new()
    } else {
        known
            .iter()
            .copied()
            .chain(&book.known())
            .map(KnownValue::matcher)
            .collect::<Result<Vec<_>>>()?
    };
    let reals = forms::Matchers::new(reals)?;
    for (real, aloud) in found {
        // An earlier value's fake may have given this one its own, as a full name's words do.
        if book.lookup(real).is_some() {
            continue;
        }
        let mut drawn = None;
        let Ok(fake) = draw_fake::<Infallible>(&aloud, &reals, || {
            let (fake, kind) = book.refresh(real, None);
            drawn = kind;
            Ok(fake)
        })?;
        match drawn {
            Some(kind) => book.record_drawn(real, fake, Drawn { kind, aloud }),
            None => book.record(real, fake),
        }
    }
    Ok(())
}

/// How often a fake that says a real value aloud is drawn again. The last draw is kept, and
/// the scan after replacing reports what it says.
const REDRAWS: usize = 64;

/// How many times the scan after replacing may have fakes it labels drawn again, the files
/// that change each scanned again. What it still finds after the last is reported.
const RESCANS: usize = 8;

/// One place a value is said aloud, whose grouping its fake is said in.
#[derive(Clone, Copy)]
struct Aloud<'a> {
    original: &'a str,
    form: Form,
}

/// What `draw` gives, drawn again up to [`REDRAWS`] times while it says a real value as any of
/// `aloud`.
fn draw_fake<E>(
    aloud: &[Aloud],
    reals: &forms::Matchers,
    mut draw: impl FnMut() -> Result<String, E>,
) -> Result<Result<String, E>> {
    let mut drawn = draw();
    for _ in 0..REDRAWS {
        match &drawn {
            Ok(fake) if says_real(fake, aloud, reals)? => drawn = draw(),
            _ => break,
        }
    }
    Ok(drawn)
}

/// Whether `fake`, said as any of `aloud` says its value, says a real value in part: 43585
/// grouped as `four three five eighty-five` says the date `three five eighty`.
fn says_real(fake: &str, aloud: &[Aloud], reals: &forms::Matchers) -> Result<bool> {
    for place in aloud {
        let Some(said) = forms::render(fake, place.form, place.original) else {
            continue;
        };
        if !reals.hits(&forms::Searched::new(&said))?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `d` narrowed to the `value` group of its rule's `match`, if it has one.
pub(crate) fn narrowed(rules: &BTreeMap<Label, Rule>, mut d: Detected) -> Detected {
    if let Some(Rule::Pattern {
        matches: Some(regex),
        ..
    }) = rules.get(d.finding.label.as_str())
        && let Some(group) = regex
            .captures(&d.finding.value)
            .and_then(|c| c.name("value"))
        && !group.is_empty()
    {
        let value = &d.finding.value;
        d.finding.start += value[..group.start()].chars().count();
        d.finding.end = d.finding.start + group.as_str().chars().count();
        d.finding.value = group.as_str().to_owned();
        d.extent = Extent::Narrowed;
    }
    d
}

/// The fakes replacement maps hold, which are no finding wherever they are written.
pub(crate) struct Fakes {
    /// Normalized: a fake is one wherever a step finds exactly it, even inside a word.
    whole: BTreeSet<String>,
    matchers: forms::Matchers,
}
/// One input's characters, and whether a fake, in any form, holds each.
struct FakeText {
    chars: Vec<char>,
    covered: Vec<bool>,
}
impl Fakes {
    pub(crate) fn new<'a>(fakes: impl Iterator<Item = &'a String>) -> Result<Self> {
        let texts: BTreeSet<&String> = fakes.filter(|fake| fake.as_str() != REMOVED).collect();
        Ok(Self {
            whole: texts.iter().map(|fake| normalized(fake)).collect(),
            matchers: forms::Matchers::new(
                texts
                    .into_iter()
                    .map(|fake| forms::Matcher::new(fake, None))
                    .collect::<Result<_>>()?,
            )?,
        })
    }
    fn read(&self, text: &str) -> Result<FakeText> {
        let chars: Vec<char> = text.chars().collect();
        let mut covered = vec![false; chars.len()];
        for (_, hit) in self.matchers.hits(&forms::Searched::new(text))? {
            let start = text[..hit.start].chars().count();
            let length = text[hit.start..hit.end].chars().count();
            covered[start..start + length].fill(true);
        }
        Ok(FakeText { chars, covered })
    }
    /// `d` with its value read from the unmasked `text` and narrowed to its rule's `match`
    /// group, or nothing when it is a fake or made only of fakes, in a name beside titles and
    /// fillers too. A real value is neither.
    fn answerable(
        &self,
        workflow: &ValidatedWorkflow,
        text: &FakeText,
        mut d: Detected,
    ) -> Option<Detected> {
        d.finding.value = text.chars[d.finding.start..d.finding.end].iter().collect();
        // Judged as its step found it: a `match` group that is a fake beside real text
        // left as written still exposes that text.
        let whole_fake = self.whole.contains(&normalized(&d.finding.value));
        d = narrowed(&workflow.rules, d);
        let only_fakes = d.finding.value.chars().any(char::is_alphanumeric)
            && (whole_fake
                || (d.finding.start..d.finding.end)
                    .all(|i| !text.chars[i].is_alphanumeric() || text.covered[i])
                || (d.is_name(&workflow.rules)
                    && words::only_fakes_and_fillers(
                        &text.chars,
                        d.finding.start..d.finding.end,
                        &text.covered,
                    )));
        // An initial the map holds, as earlier releases recorded for `Marla T.`, is none in a fake.
        let initial = d.known.as_deref().is_some_and(forms::is_abbreviation);
        let real = (d.origin == Origin::Declared || d.finding.plugin == workflow::KNOWN_VALUES)
            && !initial;
        (real || !only_fakes).then_some(d)
    }
    /// The findings of a scan of `inputs` that these fakes do not account for, as found.
    pub(crate) fn unaccepted(
        &self,
        workflow: &ValidatedWorkflow,
        inputs: &[Input],
        detected: Vec<Detected>,
    ) -> Result<Vec<Detected>> {
        if self.whole.is_empty() {
            return Ok(detected);
        }
        let mut texts: BTreeMap<(String, Option<usize>), FakeText> = BTreeMap::new();
        let found: BTreeSet<_> = detected
            .iter()
            .map(|d| (d.finding.source.as_str(), d.finding.line))
            .collect();
        for input in inputs {
            let source = input.source.as_str();
            if found.contains(&(source.as_ref(), input.line)) {
                texts.insert((source.into_owned(), input.line), self.read(&input.text)?);
            }
        }
        Ok(detected
            .into_iter()
            .filter(|d| {
                texts
                    .get(&(d.finding.source.clone(), d.finding.line))
                    .is_none_or(|text| self.answerable(workflow, text, d.clone()).is_some())
            })
            .collect())
    }
}

/// What a scan finds that a replacement must answer: no fake from the map, nothing made
/// only of fakes, and nothing a `keep` rule leaves alone, each with its value read from the
/// unmasked text.
fn answerable(
    workflow: &ValidatedWorkflow,
    book: &Book,
    inputs: &[Input],
    detected: Vec<Detected>,
) -> Result<Vec<Detected>> {
    let fakes = Fakes::new(book.entries.values())?;
    let texts = inputs
        .iter()
        .map(|input| Ok((input.source.as_str().into_owned(), fakes.read(&input.text)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let result = detected
        .into_iter()
        .filter_map(|d| fakes.answerable(workflow, &texts[&d.finding.source], d))
        .filter(|d| !d.finding.value.trim().is_empty())
        .collect();
    Ok(workflow::without_kept(
        workflow,
        result,
        &book.real_identities(),
    ))
}

/// One rewrite of one document's characters.
struct Edit<'a> {
    document: usize,
    range: Range<usize>,
    text: String,
    /// The map's real value the text stands for.
    real: &'a str,
    finder: Finder<'a>,
}

/// What a replaced value is listed as found by.
#[derive(Clone, Copy)]
enum Finder<'a> {
    /// Only a list or the replacement map knows the value.
    Known,
    Step(&'a Finding),
}
impl Finder<'_> {
    fn label(&self) -> &str {
        match self {
            Self::Known => workflow::KNOWN_VALUE,
            Self::Step(finding) => &finding.label,
        }
    }
    fn plugin(&self) -> &str {
        match self {
            Self::Known => workflow::KNOWN_VALUES,
            Self::Step(finding) => &finding.plugin,
        }
    }
}

/// Where a rewritten document holds a fake.
struct Place {
    range: Range<usize>,
    /// The map's real value the fake stands for.
    real: String,
    record: ReplacementRecord,
}

/// The value written in `occurrence`'s form, `real`'s fake being `fake`.
fn written_like(real: &str, fake: &str, occurrence: &str) -> Option<String> {
    let form = forms::analyze(occurrence).1;
    let form = if normalized(real) == normalized(occurrence) && !form.spoken() {
        Form::Exact
    } else {
        form
    };
    forms::render(fake, form, occurrence)
}

/// Where `d` says its value aloud, if it does.
fn said_aloud(d: &Detected) -> Option<Aloud<'_>> {
    let original = d.finding.value.as_str();
    let form = forms::analyze(original).1;
    form.spoken().then_some(Aloud { original, form })
}

/// Where a value's fake comes from.
enum Answer<'a> {
    /// Text the workflow or a step names.
    Given(String),
    Drawn(FakeKind<'a>),
}

/// What answers `d`'s value by its step's own replacement or its label's rule, `group` being
/// every finding of that value.
fn answer<'a>(
    workflow: &'a ValidatedWorkflow,
    book: &Book,
    d: &Detected,
    group: &[&Detected],
) -> Result<Answer<'a>, Reason> {
    if let Some(replacement) = group
        .iter()
        .find_map(|d| d.replacement.as_ref().map(|r| r.as_str().to_owned()))
    {
        return if book.free(&replacement) {
            Ok(Answer::Given(replacement))
        } else {
            Err(Reason::ReplacementTaken)
        };
    }
    let rule = group
        .iter()
        .find_map(|d| workflow.rules.get(d.finding.label.as_str()))
        .ok_or(Reason::NoRule)?;
    let kind = match rule {
        Rule::Name => {
            let titled = group.iter().any(|d| d.extent == Extent::AfterTitle);
            FakeKind::Name(if titled {
                NamePart::Family
            } else {
                NamePart::Given
            })
        }
        Rule::Date => FakeKind::Date,
        Rule::Phone => FakeKind::Phone,
        Rule::Digits => FakeKind::Digits,
        Rule::Email => FakeKind::Email,
        Rule::Pattern { matches, generate } => {
            if matches.is_some() && d.extent != Extent::Narrowed {
                return Err(Reason::OutsideMatch);
            }
            FakeKind::Pattern(generate)
        }
        Rule::Token(token) => {
            let token = token.as_str();
            return if book.free(token) || book.entries.values().any(|f| f == token) {
                Ok(Answer::Given(token.to_owned()))
            } else {
                Err(Reason::TokenIsReal)
            };
        }
        Rule::Remove => return Ok(Answer::Given(REMOVED.into())),
        Rule::Keep => return Err(Reason::KeptKnown),
    };
    Ok(Answer::Drawn(kind))
}

/// Which findings to rewrite, by which of the map's entries.
struct Plan<'a> {
    subjects: Vec<&'a Detected>,
    /// Each document's position by its source.
    index: BTreeMap<String, usize>,
    /// By identity: the real value as the map holds it.
    held: BTreeMap<Identity, String>,
    /// Why each value left alone, by identity, is not replaced.
    reasons: BTreeMap<Identity, Reason>,
}

/// What rewriting the documents did.
struct Rewrite {
    texts: Vec<String>,
    /// Per document, each rewritten range of the original and its new length.
    edits: Vec<Vec<(Range<usize>, usize)>>,
    /// Per document, where its new text holds a fake.
    places: Vec<Vec<Place>>,
    /// Why each value left alone, by identity, was not replaced.
    reasons: BTreeMap<Identity, Reason>,
}

/// Decide how `workflow` answers each of `detected`, recording each value's fake in `book`.
fn decide<'a>(
    workflow: &'a ValidatedWorkflow,
    book: &mut Book<'a>,
    documents: &[Document],
    exemptions: &Exemptions,
    detected: &'a [Detected],
) -> Result<Plan<'a>> {
    let mut reasons: BTreeMap<Identity, Reason> = BTreeMap::new();
    let index: BTreeMap<String, usize> = documents
        .iter()
        .enumerate()
        .map(|(i, d)| (d.source.as_str().into_owned(), i))
        .collect();
    let subjects: Vec<&Detected> = detected
        .iter()
        .filter(|d| {
            let document = &documents[index[&d.finding.source]];
            document.touches_editable(&(d.finding.start..d.finding.end))
        })
        .collect();
    let words = |d: &Detected| {
        if d.is_name(&workflow.rules) {
            name_words(&d.finding.value)
        } else {
            Vec::new()
        }
    };
    let exempt = exemptions.exempt_words(subjects.iter().copied(), words)?;
    book.exempt.extend(exempt);
    // A value this run replaces is real, so a fake from an earlier run that is also this
    // value, in any form, is a fake no longer; a name rule makes each word of its name real.
    // Nor is an address holding a real value, whether an earlier run drew it or this one did
    // for a known value before its steps found the rest.
    let unknown: Vec<&&Detected> = subjects
        .iter()
        .filter(|d| book.lookup(&d.finding.value).is_none())
        .collect();
    let mut new_reals: BTreeSet<Identity> = BTreeSet::new();
    for d in &unknown {
        let value = &d.finding.value;
        book.reals.extend(forms::identities(value));
        new_reals.insert(forms::primary_identity(value));
        new_reals.insert(Identity::text(value));
        if matches!(
            workflow.rules.get(d.finding.label.as_str()),
            Some(Rule::Name)
        ) && !matches!(forms::analyze(value).0, Kind::Spelled(_))
            && let Some((name, _)) = words::found_name(value)
        {
            let words = name.words().iter().filter(|w| {
                !words::is_title(w) && (name.words().len() == 1 || forms::initial(w).is_none())
            });
            let words: Vec<Identity> = words.map(|w| Identity::text(w)).collect();
            book.reals.extend(words.iter().cloned());
            new_reals.extend(words);
        }
    }
    let stale: Vec<(String, String)> = book
        .entries
        .iter()
        .filter(|(_, fake)| {
            forms::identities(fake)
                .iter()
                .any(|identity| new_reals.contains(identity))
                || book.email_holds_real(fake)
        })
        .map(|(real, fake)| (real.clone(), fake.clone()))
        .collect();
    for (real, _) in &stale {
        book.forget(real);
    }
    let mut order: Vec<&Detected> = subjects.clone();
    order.sort_by_key(|d| std::cmp::Reverse(d.finding.value.split_whitespace().count()));
    let mut held: BTreeMap<Identity, String> = BTreeMap::new();
    let mut by_identity: BTreeMap<Identity, Vec<&Detected>> = BTreeMap::new();
    for d in &order {
        by_identity
            .entry(forms::primary_identity(&d.finding.value))
            .or_default()
            .push(d);
    }
    // The scan after replacing looks for every value the map then holds: its own and these.
    let reals = if order.iter().any(|d| said_aloud(d).is_some()) {
        let values: BTreeSet<&str> = book
            .entries
            .keys()
            .map(String::as_str)
            .chain(order.iter().map(|d| d.finding.value.trim()))
            .collect();
        values
            .into_iter()
            .filter_map(|real| book.whole_words.known(real))
            .map(|value| value.matcher())
            .collect::<Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let reals = forms::Matchers::new(reals)?;
    for d in &order {
        let identity = forms::primary_identity(&d.finding.value);
        if held.contains_key(&identity) || reasons.contains_key(&identity) {
            continue;
        }
        let value = d.finding.value.trim();
        if let Some((real, fake)) = book.lookup(value) {
            if written_like(real, fake, value).is_some() {
                held.insert(identity, real.clone());
            } else {
                reasons.insert(identity, Reason::NotWritableInForm);
            }
            continue;
        }
        let group = &by_identity[&identity];
        let aloud: Vec<Aloud> = group.iter().filter_map(|d| said_aloud(d)).collect();
        let answered = match answer(workflow, book, d, group) {
            Ok(Answer::Given(text)) => {
                book.given.insert(text.clone());
                book.record(value, text);
                Ok(())
            }
            Ok(Answer::Drawn(kind)) => draw_fake(&aloud, &reals, || book.fake(value, kind))?
                .map(|fake| book.record_drawn(value, fake, Drawn { kind, aloud })),
            Err(reason) => Err(reason),
        };
        match answered {
            Ok(()) => {
                held.insert(identity, value.to_owned());
            }
            Err(reason) => {
                reasons.insert(identity, reason);
            }
        }
    }
    for (old, reals) in Book::by_fake(stale) {
        let drawn = reals.iter().find(|real| book.entries.contains_key(*real));
        let Some(original) = drawn.or_else(|| book.original(&reals)).cloned() else {
            continue;
        };
        if !book.entries.contains_key(&original) {
            let (fake, kind) = book.refresh(&original, Some(&old));
            match kind {
                Some(kind) => {
                    let aloud = Vec::new();
                    book.record_drawn(&original, fake, Drawn { kind, aloud });
                }
                None => book.record(&original, fake),
            }
        }
        let unanswered: Vec<String> = reals
            .into_iter()
            .filter(|real| !book.entries.contains_key(real))
            .collect();
        book.supersede(&old, &unanswered, &original, &new_reals);
    }
    book.settle()?;
    Ok(Plan {
        subjects,
        index,
        held,
        reasons,
    })
}

/// Rewrite every document as `plan` decided, with the fakes `book` now holds.
fn rewrite(
    plan: &Plan,
    book: &Book,
    documents: &[Document],
    exemptions: &Exemptions,
) -> Result<Rewrite> {
    let mut reasons = plan.reasons.clone();
    // A step's own finding tells more than that the map or a list knows the value, so it comes
    // first here and among the edits of one place.
    let (known, detected): (Vec<&Detected>, Vec<&Detected>) = plan
        .subjects
        .iter()
        .copied()
        .partition(|d| d.finding.plugin == workflow::KNOWN_VALUES);
    let mut finders: BTreeMap<Identity, Finder> = BTreeMap::new();
    for d in &detected {
        let identity = forms::primary_identity(&d.finding.value);
        finders.entry(identity).or_insert(Finder::Step(&d.finding));
    }
    // A word of a name has its fake from the name's finding.
    for d in &detected {
        for word in name_words(&d.finding.value) {
            let identity = forms::primary_identity(&word);
            finders.entry(identity).or_insert(Finder::Step(&d.finding));
        }
    }
    let finder_of = |value: &str| {
        let identity = forms::primary_identity(value);
        finders.get(&identity).copied().unwrap_or(Finder::Known)
    };
    let mut candidates: Vec<Edit> = Vec::new();
    for d in detected.iter().chain(&known) {
        if let Some((real, fake)) = plan
            .held
            .get(&forms::primary_identity(&d.finding.value))
            .and_then(|real| book.entries.get_key_value(real))
            && let Some(text) = written_like(real, fake, &d.finding.value)
        {
            candidates.push(Edit {
                document: plan.index[&d.finding.source],
                range: d.finding.start..d.finding.end,
                text,
                real,
                finder: if d.finding.plugin == workflow::KNOWN_VALUES {
                    finder_of(real)
                } else {
                    Finder::Step(&d.finding)
                },
            });
        }
    }
    let chars: Vec<Vec<char>> = documents.iter().map(|d| d.text.chars().collect()).collect();
    let entries: Vec<(&String, &String)> = book.entries.iter().collect();
    let matchers = entries.iter().map(|(real, fake)| {
        Ok(forms::Matcher::new(real, Some(fake))?.placed(book.whole_words.placement(real)))
    });
    let matchers = forms::Matchers::new(matchers.collect::<Result<_>>()?)?;
    let fakes = if entries.iter().any(|(real, _)| forms::is_abbreviation(real)) {
        Fakes::new(book.entries.values())?
    } else {
        Fakes::new(std::iter::empty())?
    };
    for (number, document) in documents.iter().enumerate() {
        let held = fakes.read(&document.text)?;
        for (entry, hit) in matchers.hits(&forms::Searched::new(&document.text))? {
            let (real, fake) = entries[entry];
            let original = &document.text[hit.start..hit.end];
            if !exemptions.is_empty() {
                let input = document.input(&document.text);
                let d = workflow::known_detected(&input, hit.start..hit.end, real)?;
                if exemptions.silence(&d)? {
                    continue;
                }
            }
            let start = document.text[..hit.start].chars().count();
            // An initial inside a fake is the fake's own.
            if forms::is_abbreviation(real) && held.covered[start] {
                continue;
            }
            if let Some(text) = forms::render(fake, hit.form, original) {
                candidates.push(Edit {
                    document: number,
                    range: start..start + original.chars().count(),
                    text,
                    real,
                    finder: finder_of(real),
                });
            }
        }
    }
    candidates.sort_by_key(|e| (std::cmp::Reverse(e.range.len()), e.document, e.range.start));
    // By document, each edit by where it starts.
    let mut chosen: Vec<BTreeMap<usize, Edit>> =
        documents.iter().map(|_| BTreeMap::new()).collect();
    for edit in candidates {
        let document = &documents[edit.document];
        if !document.editable(&edit.range) {
            let original: String = chars[edit.document][edit.range.clone()].iter().collect();
            reasons
                .entry(forms::primary_identity(&original))
                .or_insert(Reason::OutsideAddedLines);
            continue;
        }
        let taken = &mut chosen[edit.document];
        let before = taken.range(..edit.range.end).next_back();
        if before.is_none_or(|(_, taken)| taken.range.end <= edit.range.start) {
            taken.insert(edit.range.start, edit);
        }
    }
    let mut texts = Vec::new();
    let mut applied = Vec::new();
    let mut places = Vec::new();
    for ((document, chars), chosen) in documents.iter().zip(&chars).zip(chosen) {
        let chosen: Vec<Edit> = chosen.into_values().collect();
        let mut edits: Vec<(Range<usize>, String)> = chosen
            .iter()
            .map(|e| (e.range.clone(), e.text.clone()))
            .collect();
        if let Some(format) = document.format
            && !edits.is_empty()
        {
            edits = encoded(format, document, chars, edits, &mut reasons)?;
        }
        applied.push(
            edits
                .iter()
                .map(|(r, t)| (r.clone(), t.chars().count()))
                .collect(),
        );
        let mut text = String::new();
        let mut last = 0;
        for (range, replacement) in &edits {
            text.extend(&chars[last..range.start]);
            text.push_str(replacement);
            last = range.end;
        }
        text.extend(&chars[last..]);
        texts.push(text);
        places.push(placed(document, chars, &chosen, &edits));
    }
    Ok(Rewrite {
        texts,
        edits: applied,
        places,
        reasons,
    })
}

/// Where the text `written` makes of `document`, whose characters are `chars`, holds each of
/// the `chosen` edits it applied. Both are in order.
fn placed(
    document: &Document,
    chars: &[char],
    chosen: &[Edit],
    written: &[(Range<usize>, String)],
) -> Vec<Place> {
    let place = |range: Range<usize>, edit: &Edit| Place {
        range,
        real: edit.real.to_owned(),
        record: ReplacementRecord {
            source: document.source.as_str().into_owned(),
            line: 1 + chars[..edit.range.start]
                .iter()
                .filter(|c| **c == '\n')
                .count(),
            original: chars[edit.range.clone()].iter().collect(),
            fake: edit.text.clone(),
            label: edit.finder.label().to_owned(),
            plugin: edit.finder.plugin().to_owned(),
        },
    };
    let escaped = |text: &str| {
        serde_json::Value::from(text)
            .to_string()
            .chars()
            .count()
            .saturating_sub(2)
    };
    let mut places = Vec::new();
    let mut last = 0;
    let mut length = 0;
    let mut rest = chosen;
    for (range, text) in written {
        length += range.start - last;
        rest = &rest[rest.partition_point(|e| e.range.start < range.start)..];
        let within = rest.iter().take_while(|e| e.range.end <= range.end);
        // A scalar quoted whole holds its edits after its opening quote, escaped.
        let mut read = range.start;
        let mut at = length + 1;
        for edit in within {
            if edit.range == *range {
                places.push(place(length..length + text.chars().count(), edit));
                break;
            }
            let kept: String = chars[read..edit.range.start].iter().collect();
            at += escaped(&kept);
            let end = at + escaped(&edit.text);
            places.push(place(at..end, edit));
            (at, read) = (end, edit.range.end);
        }
        length += text.chars().count();
        last = range.end;
    }
    places
}

/// `edits` written so the document stays valid: escaped inside quotes, or the whole scalar
/// quoted where an unquoted one cannot hold its new text. An edit that would cross the
/// document's structure is left out, its reason recorded.
fn encoded(
    format: Format,
    document: &Document,
    chars: &[char],
    edits: Vec<(Range<usize>, String)>,
    reasons: &mut BTreeMap<Identity, Reason>,
) -> Result<Vec<(Range<usize>, String)>> {
    let scalars = structured::scalars(format, &document.text)
        .with_context(|| format!("reading {}", document.source.as_str()))?;
    let mut grouped: BTreeMap<usize, Vec<(Range<usize>, String)>> = BTreeMap::new();
    let mut result = Vec::new();
    for (range, replacement) in edits {
        let original: String = chars[range.clone()].iter().collect();
        if let Some(at) = scalars
            .iter()
            .position(|s| s.content.start <= range.start && range.end <= s.content.end)
        {
            grouped.entry(at).or_default().push((range, replacement));
        } else if format == Format::Yaml
            && !replacement.contains('\n')
            && !scalars
                .iter()
                .any(|s| s.token.start < range.end && range.start < s.token.end)
            && !original.contains(['\n', ':', '-', '[', ']', '{', '}', ','])
        {
            result.push((range, replacement));
        } else {
            reasons
                .entry(forms::primary_identity(&original))
                .or_insert(Reason::CrossesStructure);
        }
    }
    for (at, edits) in grouped {
        match structured::encode(format, &scalars[at], chars, &edits) {
            Some(encoded) => result.extend(encoded),
            None => {
                for (range, _) in edits {
                    let original: String = chars[range].iter().collect();
                    reasons
                        .entry(forms::primary_identity(&original))
                        .or_insert(Reason::NotWritableInScalar);
                }
            }
        }
    }
    result.sort_by_key(|(r, _)| r.start);
    Ok(result)
}

/// Where `position` of the original text lands after `edits`.
fn moved(position: usize, edits: &[(Range<usize>, usize)]) -> usize {
    let mut shifted = position as isize;
    for (range, length) in edits {
        if range.end <= position {
            shifted += *length as isize - range.len() as isize;
        }
    }
    shifted.max(0) as usize
}

/// Those of `after`, found in the `rewritten` documents, that reach text this run may change,
/// each with its document's position.
fn left_in(
    documents: &[Document],
    rewritten: &Rewrite,
    after: Vec<Detected>,
) -> Result<Vec<(usize, Detected)>> {
    let mut left = Vec::new();
    for d in after {
        let number = documents
            .iter()
            .position(|doc| d.finding.source == doc.source)
            .context("finding from an unknown source")?;
        let edits = &rewritten.edits[number];
        let span = d.finding.start..d.finding.end.max(d.finding.start + 1);
        if documents[number].editable.as_ref().is_none_or(|ranges| {
            ranges
                .iter()
                .map(|r| moved(r.start, edits)..moved(r.end, edits))
                .any(|r| r.start < span.end && span.start < r.end)
        }) {
            left.push((number, d));
        }
    }
    Ok(left)
}

/// The real values whose fakes in `rewritten` a finding of `after` overlaps or directly adjoins.
fn touched<'a>(rewritten: &'a Rewrite, after: &[(usize, Detected)]) -> BTreeSet<&'a str> {
    after
        .iter()
        .flat_map(|(number, d)| {
            let (start, end) = (d.finding.start, d.finding.end);
            rewritten.places[*number]
                .iter()
                .filter(move |place| place.range.start <= end && start <= place.range.end)
                .map(|place| place.real.as_str())
        })
        .collect()
}

/// Replace every finding `options` names by its label's rule, in every form it is written,
/// then scan the rewritten text with the same workflow, a fake this run drew that the scan
/// labels being drawn again a bounded number of times. Nothing is written when a step
/// fails, before or after replacing.
pub fn replace(
    root: &Path,
    settings: &Settings,
    options: &ReplaceOptions,
) -> Result<ReplaceResult> {
    let workflow = workflow::prepare(root, settings, Some(&options.workflow))?;
    let ignores =
        workflow::read_ignores(&settings.path(crate::config::SettingKey::IgnoresPath, root))?;
    let map_path = options.replacement_map.as_ref().map(|path| root.join(path));
    let entries = match &map_path {
        Some(path) if path.exists() => workflow::read_map(path)
            .with_context(|| format!("reading replacement map {}", path.display()))?,
        _ => ReplacementMap::new(),
    };
    let before = entries.clone();
    let (detected, again);
    let mut given = Vec::new();
    for path in &options.known_values {
        given.extend(workflow::read_known_values(
            &root.join(path),
            Placement::Anywhere,
        )?);
    }
    let whole_words = WholeWordValues::new(&workflow, &given);
    let mut book = Book::new(entries, &workflow, whole_words);
    let documents = read_documents(root, options)?;
    let known: Vec<&KnownValue> = given.iter().chain(workflow.listed()).collect();
    let inputs: Vec<Input> = documents.iter().map(|d| d.input(&d.text)).collect();
    let exemptions = Exemptions::new(&ignores);
    book.exempt = exemptions.everywhere(&inputs)?;
    record_known(&mut book, &documents, &exemptions, &known)?;
    book.settle()?;
    if let Some(map) = &map_path {
        let map = std::fs::canonicalize(map).unwrap_or_else(|_| map.clone());
        ensure!(
            !documents
                .iter()
                .any(|d| std::fs::canonicalize(&d.file).is_ok_and(|file| file == map)),
            "the replacement map {} is also a document to replace; nothing was written",
            map.display()
        );
    }
    // One set of processes for every scan of this run: a model takes long to load.
    let detectors = Detectors::new(settings, Lifetime::Run);
    let found = workflow::execute(
        root,
        &detectors,
        &workflow,
        &ignores,
        &inputs,
        &book.known(),
        Mode::Replace,
    )?;
    detected = answerable(&workflow, &book, &inputs, found.clone())?;
    let keys = book.sharing.len();
    let mut answered = &detected;
    let mut plan = decide(&workflow, &mut book, &documents, &exemptions, answered)?;
    if book.sharing.len() != keys {
        // What a step found over an earlier fake was no finding until now.
        again = answerable(&workflow, &book, &inputs, found)?;
        answered = &again;
        plan = decide(&workflow, &mut book, &documents, &exemptions, answered)?;
    }
    let replaced_reals: BTreeSet<Identity> = answered
        .iter()
        .map(|d| forms::primary_identity(&d.finding.value))
        .collect();
    let mut rewritten = rewrite(&plan, &book, &documents, &exemptions)?;
    let scan = |inputs: &[Input], known: &[KnownValue]| {
        workflow::execute(
            root,
            &detectors,
            &workflow,
            &ignores,
            inputs,
            known,
            Mode::Replace,
        )
    };
    let read = |texts: &[String]| -> Vec<Input> {
        let documents = documents.iter().zip(texts);
        documents.map(|(d, text)| d.input(text)).collect()
    };
    let mut inputs = read(&rewritten.texts);
    let mut scanned = scan(&inputs, &book.known())?;
    let mut rescans = 0;
    let after = loop {
        let after = answerable(&workflow, &book, &inputs, scanned.clone())?;
        let after = left_in(&documents, &rewritten, after)?;
        if rescans == RESCANS {
            break after;
        }
        let mut redrawn = BTreeSet::new();
        for real in touched(&rewritten, &after) {
            if !redrawn.contains(real) {
                redrawn.extend(book.redraw(real)?);
            }
        }
        if redrawn.is_empty() {
            break after;
        }
        rescans += 1;
        let next = rewrite(&plan, &book, &documents, &exemptions)?;
        let changed: Vec<Input> = read(&next.texts)
            .into_iter()
            .zip(&inputs)
            .filter(|(new, old)| new.text != old.text)
            .map(|(new, _)| new)
            .collect();
        scanned.retain(|d| !changed.iter().any(|i| d.finding.source == i.source));
        scanned.extend(scan(&changed, &book.known())?);
        scanned.sort_by(|a, b| a.finding.source.cmp(&b.finding.source));
        inputs = read(&next.texts);
        rewritten = next;
    };
    // Before anything is written: one that ends with an error fails the run.
    detectors.shutdown()?;
    let Rewrite {
        texts,
        edits,
        reasons,
        places,
    } = rewritten;
    let mut findings = Vec::new();
    for (_, d) in after {
        let identity = forms::primary_identity(&d.finding.value);
        let reason = reasons
            .get(&identity)
            .cloned()
            .unwrap_or(Reason::FoundAfterReplacing);
        let mut finding = d.finding;
        if replaced_reals.contains(&identity) && !reasons.contains_key(&identity) {
            finding.value = REDACTED.into();
        }
        findings.push(Remaining { finding, reason });
    }

    for (document, text) in documents.iter().zip(&texts) {
        // llmlint: ignore[changed_behavior_has_e2e] A last guard on the encoder: every edit is escaped or requoted per scalar first, and the tests drive each style to a valid document, so no input reaches this refusal.
        if let Some(format) = document.format
            && *text != document.text
        {
            structured::check(format, text).with_context(|| {
                format!(
                    "replacing would leave {} unreadable; nothing was written",
                    document.source.as_str()
                )
            })?;
        }
    }
    let reals: BTreeSet<String> = book.entries.keys().map(|r| normalized(r)).collect();
    for (real, fake) in &book.entries {
        ensure!(
            !reals.contains(&normalized(fake)) && !normalized(real).is_empty(),
            "replacement map would hold a value both real and fake; nothing was written"
        );
    }
    let mut changed = Vec::new();
    let mut writes = Vec::new();
    for (document, text) in documents.iter().zip(&texts) {
        if *text != document.text {
            writes.push(Write {
                path: document.file.clone(),
                text: text.clone(),
                before: Some(document.text.clone()),
            });
            changed.push(document.source.as_str().into_owned());
        }
    }
    if let Some(path) = map_path
        && (book.entries != before || !path.exists())
    {
        writes.push(Write {
            before: std::fs::read_to_string(&path).ok(),
            path,
            text: serde_json::to_string_pretty(&book.entries)? + "\n",
        });
    }
    stage_and_replace(&writes)?;
    Ok(ReplaceResult {
        findings,
        replaced: edits.iter().map(Vec::len).sum(),
        changed,
        sources: documents.len(),
        replacements: places
            .into_iter()
            .flatten()
            .map(|place| place.record)
            .collect(),
    })
}

/// One file's new text, and what it held before, if it existed.
struct Write {
    path: PathBuf,
    text: String,
    before: Option<String>,
}

/// Stage every text beside its file, keeping its permissions, then replace the files: a
/// staging failure writes nothing, and should replacing one fail, those replaced before it
/// get their earlier text back, the error naming any that could not.
fn stage_and_replace(writes: &[Write]) -> Result<()> {
    let mut staged = Vec::new();
    for write in writes {
        let target = std::fs::canonicalize(&write.path).unwrap_or_else(|_| write.path.clone());
        let directory = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let stage = || -> std::io::Result<tempfile::NamedTempFile> {
            let mut file = tempfile::Builder::new()
                .prefix(".oneanonymizer-")
                .tempfile_in(directory)?;
            file.write_all(write.text.as_bytes())?;
            if let Ok(metadata) = std::fs::metadata(&target) {
                file.as_file().set_permissions(metadata.permissions())?;
            }
            Ok(file)
        };
        let file = stage()
            .with_context(|| format!("writing {}; nothing was written", write.path.display()))?;
        staged.push((file, target, write));
    }
    let mut replaced: Vec<(PathBuf, &Write)> = Vec::new();
    for (file, target, write) in staged {
        // llmlint: ignore[changed_behavior_has_e2e] Replacing a staged file fails only when its target changes kind between staging and renaming, a race no command can arrange; the staging failure before it is driven end to end.
        if let Err(error) = file.persist(&target) {
            let unrestored: Vec<String> = replaced
                .into_iter()
                .filter(|(done, write)| {
                    match &write.before {
                        Some(text) => std::fs::write(done, text),
                        None => std::fs::remove_file(done),
                    }
                    .is_err()
                })
                .map(|(done, _)| done.display().to_string())
                .collect();
            return Err(error.error).with_context(|| {
                if unrestored.is_empty() {
                    format!(
                        "writing {}; the files written before it were restored",
                        target.display()
                    )
                } else {
                    format!(
                        "writing {}; these files keep their new text: {}",
                        target.display(),
                        unrestored.join(", ")
                    )
                }
            });
        }
        replaced.push((target, write));
    }
    Ok(())
}

/// Every fake `replacement_map` holds, once each, never a real value or the removal marker.
pub fn fakes(root: &Path, replacement_map: &Path) -> Result<Vec<String>> {
    let map = workflow::read_map(&root.join(replacement_map))?;
    Ok(map
        .into_values()
        .filter(|fake| fake != REMOVED)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}
