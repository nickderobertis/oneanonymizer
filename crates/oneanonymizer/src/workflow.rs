//! Validate the complete graph before opening subprocesses, then execute ready steps.
use crate::{
    Finding, Ignore, IgnoreFile, IgnoreMatcher, Input, LabelSpan, ReplaceRule, ReplacementMap,
    Settings, Source, Step, Workflow,
    contract::KnownValuesSettings,
    detectors::{Detectors, Lifetime},
    domain::{DetectorReference, Label, RequestId, StepId},
    exemptions::Exemptions,
    forms::{self, Identity},
    generate::Generator,
    matching::{NormalizedText, Patterns, ValueMatcher, normalized},
    plugins::{self, Launch, Session},
    replace, spoken,
    structured::{self, FieldPath},
    words::{self, Placement},
};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    ops::Range,
    path::{Path, PathBuf},
};

#[derive(Debug, Default, Clone)]
pub struct ScanOptions {
    pub workflow: Option<PathBuf>,
    pub known_values: Vec<PathBuf>,
    pub replacement_maps: Vec<PathBuf>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct ScanResult {
    pub findings: Vec<Finding>,
    pub sources: usize,
}
impl ScanResult {
    pub fn exit_code(&self) -> i32 {
        if self.findings.is_empty() { 0 } else { 1 }
    }
}

/// A finding as its step reported it, with what replacing it needs beside it.
#[derive(Debug, Clone)]
pub(crate) struct Detected {
    pub(crate) finding: Finding,
    /// The text the reporting step asks to be written in its place.
    pub(crate) replacement: Option<Replacement>,
    pub(crate) origin: Origin,
    pub(crate) extent: Extent,
    /// What its plugin's manifest declares its label's findings cover, if anything.
    pub(crate) span: Option<LabelSpan>,
    /// The known value it was found as, whole, in another form or in part.
    pub(crate) known: Option<String>,
}
impl From<Finding> for Detected {
    fn from(finding: Finding) -> Self {
        Self {
            finding,
            replacement: None,
            origin: Origin::Detected,
            extent: Extent::AsFound,
            span: None,
            known: None,
        }
    }
}
impl Detected {
    /// Whether it is a person's name, by its plugin's manifest or by its label's rule.
    pub(crate) fn is_name(&self, rules: &BTreeMap<Label, Rule>) -> bool {
        self.span == Some(LabelSpan::Name)
            || matches!(rules.get(self.finding.label.as_str()), Some(Rule::Name))
    }
}
/// Where a finding's value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    /// A detector judged it identifying.
    Detected,
    /// The workflow itself names it as real, a `patterns` literal, which no fake covers.
    Declared,
}
/// How much of what its step found a finding covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Extent {
    AsFound,
    /// Narrowed to the `value` group of its rule's `match`.
    Narrowed,
    /// A name without the title its step found before it.
    AfterTitle,
}

/// A real value a scan is given, named or from a replacement map, found in every form a
/// step looks for whether or not its fake can be written there; never blank.
#[derive(Debug, Clone)]
pub(crate) struct KnownValue {
    real: String,
    placement: Placement,
}
impl KnownValue {
    pub(crate) fn new(real: String, placement: Placement) -> Option<Self> {
        (!real.trim().is_empty()).then_some(Self { real, placement })
    }
    /// What finds this value in every form.
    pub(crate) fn matcher(&self) -> Result<forms::Matcher> {
        Ok(forms::Matcher::new(&self.real, None)?.placed(self.placement))
    }
    pub(crate) fn real(&self) -> &str {
        &self.real
    }
}
/// The values `path` lists, one a line.
pub(crate) fn read_known_values(path: &Path, placement: Placement) -> Result<Vec<KnownValue>> {
    Ok(std::fs::read_to_string(path)
        .with_context(|| format!("reading known values {}", path.display()))?
        .lines()
        .filter_map(|real| KnownValue::new(real.to_owned(), placement))
        .collect())
}
/// The values a workflow lists only in steps that match whole words, and each word of a name
/// among them, which `replace` records in the map on its own. An original of a replacement map
/// that is one counts only as whole words too, so a scan given the map agrees with the step.
#[derive(Debug, Default)]
pub(crate) struct WholeWordValues(BTreeSet<Identity>);
impl WholeWordValues {
    /// Those of `workflow`, less what `given`, the values its run is named, holds.
    pub(crate) fn new(workflow: &ValidatedWorkflow, given: &[KnownValue]) -> Self {
        let (whole, anywhere): (Vec<_>, Vec<_>) = workflow
            .listed()
            .chain(given)
            .partition(|value| value.placement == Placement::WholeWords);
        let itself = |values: &[&KnownValue]| -> BTreeSet<Identity> {
            let reals = values.iter().map(|value| value.real().trim());
            reals.map(forms::primary_identity).collect()
        };
        let words = |values: &[&KnownValue]| -> BTreeSet<Identity> {
            let words = values
                .iter()
                .flat_map(|value| replace::name_words(value.real()));
            words.map(|word| forms::primary_identity(&word)).collect()
        };
        let mut only = itself(&whole);
        only.extend(&words(&whole) - &words(&anywhere));
        Self(&only - &itself(&anywhere))
    }
    pub(crate) fn placement(&self, real: &str) -> Placement {
        if self.0.contains(&forms::primary_identity(real)) {
            Placement::WholeWords
        } else {
            Placement::Anywhere
        }
    }
    /// `real`, an original of a replacement map, as a known value.
    pub(crate) fn known(&self, real: &str) -> Option<KnownValue> {
        KnownValue::new(real.to_owned(), self.placement(real))
    }
}
/// The text a step asks to be written in place of a finding; never blank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Replacement(String);
impl Replacement {
    /// A plugin's replacement text: not blank, and not what the map records for a deletion.
    pub(crate) fn new(text: String) -> Result<Self> {
        ensure!(!text.trim().is_empty(), "empty plugin finding replacement");
        ensure!(
            text != forms::REMOVED,
            "plugin finding replacement {} is what a map records for a deletion",
            forms::REMOVED
        );
        Ok(Self(text))
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}
/// Whether known values are found only as written, or in every form `replace` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(from = "bool")]
pub(crate) enum Forms {
    #[default]
    Written,
    Every,
}
/// `forms: true` in a `known-values` step's settings.
impl From<bool> for Forms {
    fn from(every: bool) -> Self {
        if every { Self::Every } else { Self::Written }
    }
}

/// Whether the values a scan is given are found as written or in every form `replace`
/// writes their fakes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Scan,
    Replace,
}
impl Mode {
    /// The forms a step finds known values in: `replace` always looks for every form.
    fn forms(self, step: Forms) -> Forms {
        match self {
            Self::Scan => step,
            Self::Replace => Forms::Every,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldsSettings {
    fields: Vec<FieldRule>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldRule {
    #[serde(deserialize_with = "read_field_path")]
    path: FieldPath,
    label: Label,
}
fn read_field_path<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<FieldPath, D::Error> {
    String::deserialize(deserializer)?
        .parse()
        .map_err(serde::de::Error::custom)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScriptSettings {
    command: Vec<ScriptArgument>,
    #[serde(default)]
    settings: BTreeMap<String, serde_json::Value>,
}
#[derive(Deserialize)]
#[serde(try_from = "String")]
struct ScriptArgument(String);
impl ScriptArgument {
    fn as_str(&self) -> &str {
        &self.0
    }
}
/// A `script` step's program and its arguments, none of them empty.
struct ScriptCommand {
    program: ScriptArgument,
    args: Vec<ScriptArgument>,
}
impl TryFrom<String> for ScriptArgument {
    type Error = anyhow::Error;
    fn try_from(value: String) -> Result<Self> {
        ensure!(
            !value.is_empty(),
            "script command arguments must not be empty"
        );
        Ok(Self(value))
    }
}

enum Detector {
    Plugin(DetectorReference),
    Patterns(Patterns),
    KnownValues {
        forms: Forms,
        placement: Placement,
        /// The step's own list; without one, it checks the values the run is given.
        list: Option<Vec<KnownValue>>,
    },
    PrivateTerms,
    Spoken,
    Fields(Vec<FieldRule>),
    Script {
        command: ScriptCommand,
        settings: BTreeMap<String, serde_json::Value>,
    },
}
struct GraphStep {
    id: StepId,
    step: Step,
    detector: Detector,
    needs: Vec<StepId>,
}
impl std::ops::Deref for GraphStep {
    type Target = Step;
    fn deref(&self) -> &Step {
        &self.step
    }
}

/// A `token` rule's text, never blank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Token(String);
impl Token {
    fn new(text: String) -> Result<Self> {
        ensure!(!text.trim().is_empty(), "empty token");
        ensure!(
            text != forms::REMOVED,
            "token {} is what a map records for a deletion; use with: remove",
            forms::REMOVED
        );
        Ok(Self(text))
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// One label's replacement, its regexes compiled.
pub(crate) enum Rule {
    Name,
    Date,
    Phone,
    Digits,
    Email,
    Pattern {
        matches: Option<Regex>,
        generate: Generator,
    },
    Token(Token),
    Remove,
    Keep,
}
impl Rule {
    fn compile(label: &str, rule: &ReplaceRule) -> Result<Self> {
        Ok(match rule {
            ReplaceRule::Name {} => Self::Name,
            ReplaceRule::Date {} => Self::Date,
            ReplaceRule::Phone {} => Self::Phone,
            ReplaceRule::Digits {} => Self::Digits,
            ReplaceRule::Email {} => Self::Email,
            ReplaceRule::Remove {} => Self::Remove,
            ReplaceRule::Keep {} => Self::Keep,
            ReplaceRule::Token { token } => {
                Self::Token(Token::new(token.clone()).with_context(|| format!("replace {label}"))?)
            }
            ReplaceRule::Pattern { matches, generate } => {
                let matches = matches
                    .as_deref()
                    .map(|pattern| -> Result<Regex> {
                        let regex = Regex::new(&format!("^(?:{pattern})$"))
                            .with_context(|| format!("replace {label}: invalid match regex"))?;
                        ensure!(
                            regex.capture_names().any(|n| n == Some("value")),
                            "replace {label}: match needs a group named value, as in (?<value>...)"
                        );
                        Ok(regex)
                    })
                    .transpose()?;
                Self::Pattern {
                    matches,
                    generate: Generator::new(generate)
                        .with_context(|| format!("replace {label}"))?,
                }
            }
        })
    }
}

pub(crate) struct ValidatedWorkflow {
    steps: BTreeMap<StepId, GraphStep>,
    pub(crate) rules: BTreeMap<Label, Rule>,
}
impl ValidatedWorkflow {
    /// Every value its steps list for themselves.
    pub(crate) fn listed(&self) -> impl Iterator<Item = &KnownValue> {
        self.steps
            .values()
            .filter_map(|step| match &step.detector {
                Detector::KnownValues { list, .. } => list.as_ref(),
                _ => None,
            })
            .flatten()
    }
}

fn load_workflow(root: &Path, path: Option<&Path>) -> Result<Workflow> {
    if let Some(path) = path {
        Ok(serde_saphyr::from_str(&std::fs::read_to_string(
            root.join(path),
        )?)?)
    } else {
        Ok(Workflow {
            schema_version: 1,
            steps: BTreeMap::new(),
            replace: BTreeMap::new(),
        })
    }
}

fn layers(workflow: &ValidatedWorkflow) -> Result<Vec<Vec<StepId>>> {
    let mut done = BTreeSet::new();
    let mut result = Vec::new();
    for step in workflow.steps.values() {
        for need in &step.needs {
            ensure!(workflow.steps.contains_key(need), "unknown needs id {need}");
        }
        if let Some(score) = step.policy.min_score {
            ensure!(score.is_finite() && score >= 0.0, "invalid min_score");
        }
    }
    while done.len() < workflow.steps.len() {
        let ready: Vec<_> = workflow
            .steps
            .iter()
            .filter(|(id, step)| !done.contains(*id) && step.needs.iter().all(|n| done.contains(n)))
            .map(|(id, _)| id.clone())
            .collect();
        ensure!(!ready.is_empty(), "workflow contains a cycle");
        done.extend(ready.clone());
        result.push(ready);
    }
    Ok(result)
}

pub fn workflow_validate(root: &Path, settings: &Settings, path: &Path) -> Result<Workflow> {
    let workflow = load_workflow(root, Some(path))?;
    validate(root, settings, &workflow)?;
    Ok(workflow)
}

fn settings_as<T: serde::de::DeserializeOwned>(step: &Step) -> Result<T> {
    Ok(serde_json::from_value(serde_json::to_value(
        &step.settings,
    )?)?)
}

fn validate(root: &Path, settings: &Settings, wire: &Workflow) -> Result<ValidatedWorkflow> {
    ensure!(
        wire.schema_version == 1,
        "unsupported workflow schema version {}",
        wire.schema_version
    );
    let available = plugins::discover(root, settings)?;
    let mut steps = BTreeMap::new();
    for (id, step) in &wire.steps {
        let id: StepId = id.parse()?;
        let needs = step
            .needs
            .iter()
            .map(|id| id.parse())
            .collect::<Result<Vec<_>>>()?;
        let reference: DetectorReference = step.uses.parse()?;
        let builtin = |detector| -> Result<Detector> {
            ensure!(
                reference.range.is_none(),
                "built-ins are not versioned plugins"
            );
            Ok(detector)
        };
        let detector = match reference.name.as_ref() {
            "patterns" => builtin(Detector::Patterns(Patterns::parse(&step.settings)?))?,
            "known-values" => {
                let parsed: KnownValuesSettings = settings_as(step).context(
                    "known-values accepts only with: {forms: true, whole_words: true, file: PATH}",
                )?;
                let placement = parsed.whole_words;
                builtin(Detector::KnownValues {
                    forms: parsed.forms,
                    placement,
                    list: parsed
                        .file
                        .map(|file| read_known_values(&root.join(file), placement))
                        .transpose()?,
                })?
            }
            "privateterms" => {
                ensure!(
                    step.settings.is_empty(),
                    "privateterms does not accept with settings"
                );
                builtin(Detector::PrivateTerms)?
            }
            "spoken" => {
                ensure!(
                    step.settings.is_empty(),
                    "spoken does not accept with settings"
                );
                builtin(Detector::Spoken)?
            }
            "fields" => {
                let parsed: FieldsSettings =
                    settings_as(step).context("fields accepts with: {fields: [{path, label}]}")?;
                builtin(Detector::Fields(parsed.fields))?
            }
            "script" => {
                let parsed: ScriptSettings = settings_as(step)
                    .context("script accepts with: {command: [...], settings: {...}}")?;
                let mut words = parsed.command.into_iter();
                let program = words.next().context("script command must not be empty")?;
                builtin(Detector::Script {
                    command: ScriptCommand {
                        program,
                        args: words.collect(),
                    },
                    settings: parsed.settings,
                })?
            }
            _ => {
                let name = &reference.name;
                let plugin = available
                    .get(name)
                    .with_context(|| format!("unknown uses {name}"))?;
                plugins::check_range(plugin, reference.range.as_ref())?;
                ensure!(
                    plugins::environment(root, settings, &plugin.manifest)
                        .join("installed.json")
                        .is_file(),
                    "plugin {name} environment missing; run oneanonymizer plugins install {name}"
                );
                Detector::Plugin(reference)
            }
        };
        steps.insert(
            id.clone(),
            GraphStep {
                id,
                step: step.clone(),
                detector,
                needs,
            },
        );
    }
    let rules = wire
        .replace
        .iter()
        .map(|(label, rule)| Ok((Label::try_from(label.clone())?, Rule::compile(label, rule)?)))
        .collect::<Result<_>>()?;
    let workflow = ValidatedWorkflow { steps, rules };
    layers(&workflow)?;
    Ok(workflow)
}

/// The workflow at `path`, or the empty one, validated whole before any step starts.
pub(crate) fn prepare(
    root: &Path,
    settings: &Settings,
    path: Option<&Path>,
) -> Result<ValidatedWorkflow> {
    validate(root, settings, &load_workflow(root, path)?)
}

pub(crate) fn read_map(path: &Path) -> Result<ReplacementMap> {
    let map: ReplacementMap =
        serde_json::from_value(crate::strict_json::parse(&std::fs::read_to_string(path)?)?)?;
    let reals: BTreeSet<String> = map.keys().map(|key| normalized(key)).collect();
    for (real, fake) in &map {
        let fake = normalized(fake);
        ensure!(
            !normalized(real).is_empty() && !fake.is_empty(),
            "replacement map values must not be empty"
        );
        ensure!(
            !reals.contains(&fake),
            "replacement map fake equals a real value"
        );
    }
    Ok(map)
}
fn read_maps(root: &Path, paths: &[PathBuf]) -> Result<Vec<ReplacementMap>> {
    let maps = paths
        .iter()
        .map(|path| read_map(&root.join(path)))
        .collect::<Result<Vec<_>>>()?;
    let reals: BTreeSet<_> = maps
        .iter()
        .flat_map(|map| map.keys())
        .map(|real| normalized(real))
        .collect();
    ensure!(
        maps.iter()
            .flat_map(|map| map.values())
            .all(|fake| !reals.contains(&normalized(fake))),
        "replacement map fake equals a real value"
    );
    Ok(maps)
}

pub(crate) fn read_ignores(path: &Path) -> Result<IgnoreFile> {
    let file: IgnoreFile = if path.exists() {
        serde_saphyr::from_str(&std::fs::read_to_string(path)?)?
    } else {
        IgnoreFile {
            schema_version: 1,
            ignores: vec![],
        }
    };
    ensure!(
        file.schema_version == 1,
        "unsupported ignore schema version"
    );
    for ignore in &file.ignores {
        ensure!(
            !ignore.reason.trim().is_empty(),
            "ignore reason is required"
        );
        match &ignore.matcher {
            IgnoreMatcher::Pattern { pattern } => {
                regex::Regex::new(pattern)?;
            }
            IgnoreMatcher::Value { value, .. } => {
                ensure!(!normalized(value).is_empty(), "empty ignored value");
            }
        }
        for path in &ignore.paths {
            globset::Glob::new(path)?;
        }
    }
    Ok(file)
}
/// Whether the `labels`, `plugins` and `paths` of `ignore` allow it to silence `f`.
pub(crate) fn covers(ignore: &Ignore, f: &Finding) -> Result<bool> {
    Ok(
        (ignore.labels.is_empty() || ignore.labels.contains(&f.label))
            && (ignore.plugins.is_empty() || ignore.plugins.contains(&f.plugin))
            && (ignore.paths.is_empty()
                || ignore
                    .paths
                    .iter()
                    .map(|p| globset::Glob::new(p).map(|g| g.compile_matcher().is_match(&f.source)))
                    .collect::<std::result::Result<Vec<_>, _>>()?
                    .iter()
                    .any(|v| *v)),
    )
}
fn ignored(d: &Detected, ignores: &IgnoreFile, exemptions: &Exemptions) -> Result<bool> {
    let f = &d.finding;
    if exemptions.silence(d)? {
        return Ok(true);
    }
    if f.plugin == KNOWN_VALUES {
        return Ok(false);
    }
    for ignore in &ignores.ignores {
        if !covers(ignore, f)? {
            continue;
        }
        let matches = match &ignore.matcher {
            IgnoreMatcher::Value { value, .. } => normalized(value) == normalized(&f.value),
            IgnoreMatcher::Pattern { pattern } => regex::Regex::new(pattern)?.is_match(&f.value),
        };
        if matches {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What one step found, by whether the ignore file accepts it. Steps that need it read both
/// masked.
#[derive(Default)]
struct StepFindings {
    reported: Vec<Detected>,
    accepted: Vec<Finding>,
}
impl StepFindings {
    /// `detected` judged by `ignores` as found, and a name also without its title, which is no
    /// part of it. An exempted value is accepted also where its label's rule replaces only it.
    fn sort(
        detected: Vec<Detected>,
        ignores: &IgnoreFile,
        exemptions: &Exemptions,
        rules: &BTreeMap<Label, Rule>,
    ) -> Result<Self> {
        let mut sorted = Self::default();
        for mut d in detected {
            let mut accepted = ignored(&d, ignores, exemptions)?;
            if !accepted && d.is_name(rules) {
                d = words::without_title(d);
                accepted = ignored(&d, ignores, exemptions)?;
            }
            if !accepted && !exemptions.is_empty() && d.origin == Origin::Detected {
                accepted = exemptions.silence(&replace::narrowed(rules, d.clone()))?;
            }
            if accepted {
                sorted.accepted.push(d.finding);
            } else {
                sorted.reported.push(d);
            }
        }
        Ok(sorted)
    }
}
/// Whether `d` holds only text an earlier step's `accepted` findings masked from its step.
fn inside_accepted(d: &Detected, accepted: &[&Finding]) -> bool {
    let f = &d.finding;
    if f.plugin == KNOWN_VALUES {
        return false;
    }
    let covered = |index: usize| {
        accepted
            .iter()
            .any(|a| a.source == f.source && a.line == f.line && (a.start..a.end).contains(&index))
    };
    (f.start..f.end).any(covered)
        && (f.start..)
            .zip(f.value.chars())
            .all(|(index, c)| covered(index) || !(c.is_alphanumeric() || c == '*'))
}

pub fn ignores_sync(root: &Path, settings: &Settings, maps: &[PathBuf]) -> Result<IgnoreFile> {
    let mut fakes = BTreeSet::new();
    let mut reals = BTreeSet::new();
    for map in read_maps(root, maps)? {
        for (real, fake) in map {
            reals.insert(normalized(&real));
            if fake != forms::REMOVED {
                fakes.insert(fake);
            }
        }
    }
    ensure!(
        fakes.iter().all(|fake| !reals.contains(&normalized(fake))),
        "replacement map fake equals a real value"
    );
    let path = settings.path(crate::config::SettingKey::IgnoresPath, root);
    let mut file = read_ignores(&path)?;
    for fake in fakes {
        if !file.ignores.iter().any(|ignore| ignore.labels.is_empty() && ignore.plugins.is_empty() && ignore.paths.is_empty() && matches!(&ignore.matcher, IgnoreMatcher::Value { value, .. } if normalized(value) == normalized(&fake))) {
            file.ignores.push(Ignore { matcher: IgnoreMatcher::Value { value: fake, known: false }, labels: vec![], plugins: vec![], paths: vec![], reason: "synthetic: replacement map".into() });
        }
    }
    std::fs::write(path, serde_saphyr::to_string(&file)?)?;
    Ok(file)
}

fn private_matcher(root: &Path, settings: &Settings) -> Result<privateterms::Matcher> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| root.to_path_buf());
    let fallback = settings.path(crate::config::SettingKey::PrivateFallback, root);
    let mut levels = privateterms::discover_levels(root, &home, Some(&fallback))?;
    for path in settings.paths(crate::config::SettingKey::PrivateLevels, root) {
        levels.push(
            privateterms::read_file_level(&path, privateterms::LevelKind::Fallback)?
                .with_context(|| format!("missing private-terms declaration {}", path.display()))?,
        );
    }
    let phrases = levels
        .iter()
        .flat_map(|level| level.declaration.phrases.clone())
        .collect::<Vec<_>>();
    Ok(privateterms::Matcher::new(
        privateterms::resolve(vec![], &levels, &[])?,
        &phrases,
    )?)
}

/// The label and the plugin of every finding of a known value.
pub(crate) const KNOWN_VALUE: &str = "KNOWN_VALUE";
pub(crate) const KNOWN_VALUES: &str = "known-values";

/// `finding` as it would be were it a known value.
pub(crate) fn as_known(finding: Finding) -> Finding {
    Finding {
        label: KNOWN_VALUE.into(),
        plugin: KNOWN_VALUES.into(),
        ..finding
    }
}
/// The bytes `range` of `input`, found as the known value `real`.
pub(crate) fn known_detected(input: &Input, range: Range<usize>, real: &str) -> Result<Detected> {
    let label = Label::try_from(KNOWN_VALUE.to_owned())?;
    let finding = crate::matching::finding_at(input, range, &label, &KNOWN_VALUES.parse()?);
    Ok(Detected {
        known: Some(real.to_owned()),
        ..finding.into()
    })
}

/// Every known value in every input, each value compiled and each input normalized once.
fn known_value_hits(inputs: &[Input], known: &[KnownValue]) -> Result<Vec<Detected>> {
    let mut findings = Vec::new();
    if inputs.is_empty() {
        return Ok(findings);
    }
    let label = Label::try_from(KNOWN_VALUE.to_owned())?;
    let plugin = KNOWN_VALUES.parse()?;
    let matchers = known
        .iter()
        .map(|value| Ok((value, ValueMatcher::new(value.real(), value.placement)?)))
        .collect::<Result<Vec<_>>>()?;
    for input in inputs {
        let text = NormalizedText::of(&input.text);
        for (value, matcher) in &matchers {
            let hits = matcher.hits(input, &text, &label, &plugin)?;
            findings.extend(hits.into_iter().map(|finding| Detected {
                known: Some(value.real().to_owned()),
                ..finding.into()
            }));
        }
    }
    Ok(findings)
}

/// Every place each known value occurs in each input, in every form `replace` writes it.
fn known_form_hits(inputs: &[Input], known: &[KnownValue]) -> Result<Vec<Detected>> {
    let mut findings = Vec::new();
    if inputs.is_empty() {
        return Ok(findings);
    }
    let matchers = known
        .iter()
        .map(KnownValue::matcher)
        .collect::<Result<Vec<_>>>()?;
    let matchers = forms::Matchers::new(matchers)?;
    for input in inputs {
        for (value, hit) in matchers.hits(&forms::Searched::new(&input.text))? {
            findings.push(known_detected(
                input,
                hit.start..hit.end,
                known[value].real(),
            )?);
        }
    }
    Ok(findings)
}

fn known_hits(inputs: &[Input], known: &[KnownValue], forms: Forms) -> Result<Vec<Detected>> {
    if forms == Forms::Every {
        known_form_hits(inputs, known)
    } else {
        known_value_hits(inputs, known)
    }
}

/// Where `input`, a whole YAML or JSON file, writes a mapping key as a lowercase identifier.
/// Text that does not parse has no keys to tell apart.
fn identifier_keys(input: &Input) -> HashSet<Range<usize>> {
    let (Source::Path(path), None) = (&input.source, input.line) else {
        return HashSet::new();
    };
    structured::Format::of(path)
        .and_then(|format| structured::identifier_keys(format, &input.text).ok())
        .unwrap_or_default()
}

/// What `step` finds in `inputs`, the `originals` with its dependencies' findings masked.
fn run_step(
    root: &Path,
    detectors: &Detectors,
    step: &GraphStep,
    originals: &[Input],
    inputs: &[Input],
    known: &[KnownValue],
    mode: Mode,
) -> Result<Vec<Detected>> {
    let settings = detectors.settings;
    let mut findings: Vec<Detected> = Vec::new();
    let reported = |d: &Detected| {
        let f = &d.finding;
        step.policy.min_score.is_none_or(|min| f.score >= min)
            && (step.policy.labels.is_empty() || step.policy.labels.contains(&f.label))
            && !step.policy.drop_labels.contains(&f.label)
    };
    let name = || step.uses.parse::<DetectorReference>().map(|r| r.name);
    match &step.detector {
        Detector::KnownValues {
            forms,
            placement,
            list,
        } => {
            let forms = mode.forms(*forms);
            let whole_words: Vec<KnownValue>;
            let values = match (list, placement) {
                (Some(list), _) => list,
                (None, Placement::Anywhere) => known,
                (None, Placement::WholeWords) => {
                    let placed = |value: &KnownValue| KnownValue {
                        placement: Placement::WholeWords,
                        ..value.clone()
                    };
                    whole_words = known.iter().map(placed).collect();
                    &whole_words
                }
            };
            let mut found = known_hits(inputs, values, forms)?;
            // As `execute` finds the values the run is given, which every form leaves out in
            // part: a value written inside a word, or a date as `20240305`.
            if mode == Mode::Scan && forms == Forms::Every && list.is_some() {
                found.extend(known_hits(inputs, values, Forms::Written)?);
            }
            return Ok(found);
        }
        Detector::Patterns(patterns) => {
            for input in inputs {
                for (finding, origin) in patterns.detect(input)? {
                    findings.push(Detected {
                        origin,
                        ..finding.into()
                    });
                }
            }
        }
        Detector::PrivateTerms => {
            let matcher = private_matcher(root, settings)?;
            for input in inputs {
                for hit in matcher.hits(&input.text) {
                    findings.push(
                        crate::matching::finding(
                            input,
                            input.text[..hit.span.start].chars().count(),
                            input.text[..hit.span.end].chars().count(),
                            &Label::try_from("PRIVATE_TERM".to_owned())?,
                            &name()?,
                            1.0,
                        )
                        .into(),
                    );
                }
            }
        }
        Detector::Spoken => {
            for input in inputs {
                for (start, end, said) in spoken::find(&input.text) {
                    findings.push(
                        crate::matching::finding(
                            input,
                            input.text[..start].chars().count(),
                            input.text[..end].chars().count(),
                            &Label::try_from(said.label().to_owned())?,
                            &name()?,
                            1.0,
                        )
                        .into(),
                    );
                }
            }
        }
        Detector::Fields(rules) => {
            for input in inputs {
                let (Source::Path(path), None) = (&input.source, input.line) else {
                    continue;
                };
                let Some(format) = structured::Format::of(path) else {
                    continue;
                };
                let scalars = structured::scalars(format, &input.text)
                    .with_context(|| format!("reading fields of {}", path.display()))?;
                for scalar in scalars
                    .iter()
                    .filter(|s| s.role == structured::Role::Value && !s.content.is_empty())
                {
                    if let Some(rule) = rules.iter().find(|r| r.path.covers(&scalar.path)) {
                        findings.push(
                            crate::matching::finding(
                                input,
                                scalar.content.start,
                                scalar.content.end,
                                &rule.label,
                                &name()?,
                                1.0,
                            )
                            .into(),
                        );
                    }
                }
            }
        }
        Detector::Script {
            command,
            settings: with,
        } => {
            let start = |launch: &Launch| {
                let args = command.args.iter().map(ScriptArgument::as_str);
                Session::script(root, launch, command.program.as_str(), args)
            };
            let read = |session: &mut Session, index: usize| {
                session.detect(&inputs[index], &RequestId::for_input(index), with)
            };
            let answers = detectors.read(&step.id, inputs, start, read)?;
            for (finding, replacement) in answers.into_iter().flatten() {
                findings.push(Detected {
                    replacement,
                    ..finding.into()
                });
            }
        }
        Detector::Plugin(reference) => {
            let available = plugins::discover(root, settings)?;
            let plugin = available
                .get(&reference.name)
                .context("plugin disappeared after validation")?;
            let spans = &plugin.manifest.spans;
            let start = |launch: &Launch| Session::start(root, launch, plugin);
            let read = |session: &mut Session, index: usize| {
                session.detect(&inputs[index], &RequestId::for_input(index), &step.settings)
            };
            let answers = detectors.read(&step.id, inputs, start, read)?;
            for ((input, original), answer) in inputs.iter().zip(originals).zip(answers) {
                let mut detected: Vec<Detected> = answer
                    .into_iter()
                    .map(|(finding, replacement)| Detected {
                        replacement,
                        ..finding.into()
                    })
                    .collect();
                // Before joining, so a finding the policy drops lends no word its label.
                detected.retain(reported);
                if detected.is_empty() {
                    continue;
                }
                // Read from the original, since a mask can leave a document that does not parse.
                let keys = identifier_keys(original);
                // A plugin is a model for the labels it declares `spans` for, and what a model
                // finds over exactly such a key is the document's structure.
                let kept = |d: &Detected| {
                    let f = &d.finding;
                    !(spans.contains_key(&f.label) && keys.contains(&(f.start..f.end)))
                };
                // Aligning cuts `call_2` to `2`, and widens a piece of `vars` to all of it.
                detected.retain(kept);
                let aligned = words::align(&input.text, detected, spans);
                findings.extend(aligned.into_iter().filter(kept));
            }
        }
    }
    findings.retain(reported);
    Ok(findings)
}

/// Run ready steps concurrently, then find every known real value in the original inputs.
pub(crate) fn execute(
    root: &Path,
    detectors: &Detectors,
    workflow: &ValidatedWorkflow,
    ignores: &IgnoreFile,
    inputs: &[Input],
    known: &[KnownValue],
    mode: Mode,
) -> Result<Vec<Detected>> {
    let exemptions = &Exemptions::new(ignores);
    let mut completed: BTreeMap<StepId, StepFindings> = BTreeMap::new();
    let mut ancestors: BTreeMap<StepId, BTreeSet<StepId>> = BTreeMap::new();
    for layer in layers(workflow)? {
        for id in layer {
            let mut deps = BTreeSet::new();
            for need in &workflow.steps[&id].needs {
                deps.insert(need.clone());
                deps.extend(ancestors[need].clone());
            }
            ancestors.insert(id, deps);
        }
    }
    std::thread::scope(|scope| -> Result<()> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut pending: BTreeSet<_> = workflow.steps.keys().cloned().collect();
        while completed.len() < workflow.steps.len() {
            let ready: Vec<_> = pending
                .iter()
                .filter(|id| {
                    workflow.steps[*id]
                        .needs
                        .iter()
                        .all(|need| completed.contains_key(need))
                })
                .cloned()
                .collect();
            for id in ready {
                pending.remove(&id);
                let step = &workflow.steps[&id];
                let masked: Vec<_> = inputs
                    .iter()
                    .map(|input| {
                        let mut chars: Vec<_> = input.text.chars().collect();
                        if !matches!(step.detector, Detector::KnownValues { .. }) {
                            for dep in &ancestors[&id] {
                                let StepFindings { reported, accepted } = &completed[dep];
                                for finding in reported.iter().map(|d| &d.finding).chain(accepted) {
                                    if finding.source == input.source && finding.line == input.line
                                    {
                                        for c in
                                            chars.iter_mut().take(finding.end).skip(finding.start)
                                        {
                                            *c = '*';
                                        }
                                    }
                                }
                            }
                        }
                        Input {
                            text: chars.into_iter().collect(),
                            ..input.clone()
                        }
                    })
                    .collect();
                let sender = sender.clone();
                scope.spawn(move || {
                    let result = run_step(root, detectors, step, inputs, &masked, known, mode)
                        .and_then(|found| {
                            StepFindings::sort(found, ignores, exemptions, &workflow.rules)
                        });
                    let _ = sender.send((id, result));
                });
            }
            let (id, findings) = receiver.recv().context("workflow executor closed")?;
            completed.insert(id, findings?);
        }
        Ok(())
    })?;
    let mut detected = Vec::new();
    for (id, found) in &completed {
        let accepted: Vec<&Finding> = ancestors[id]
            .iter()
            .flat_map(|dep| &completed[dep].accepted)
            .collect();
        detected.extend(
            found
                .reported
                .iter()
                .filter(|d| !inside_accepted(d, &accepted))
                .cloned(),
        );
    }
    for d in known_hits(inputs, known, mode.forms(Forms::Written))? {
        if !exemptions.silence(&d)? {
            detected.push(d);
        }
    }
    detected.sort_by(|a, b| {
        let (a, b) = (&a.finding, &b.finding);
        (&a.source, a.line, a.start, a.end, &a.plugin, &a.label)
            .cmp(&(&b.source, b.line, b.start, b.end, &b.plugin, &b.label))
    });
    detected.dedup_by(|a, b| {
        let (a, b) = (&a.finding, &b.finding);
        a.source == b.source
            && a.line == b.line
            && a.start == b.start
            && a.end == b.end
            && a.plugin == b.plugin
            && a.label == b.label
    });
    Ok(detected)
}

/// Whether `detected` is a real value the run knows: one the workflow names, or one
/// among `known`, in whichever form it is written.
pub(crate) fn known_real(detected: &Detected, known: &BTreeSet<Identity>) -> bool {
    detected.origin == Origin::Declared
        || detected.finding.plugin == KNOWN_VALUES
        || known.contains(&forms::primary_identity(&detected.finding.value))
}

/// `detected` without what a `keep` rule leaves alone: never a known real value.
pub(crate) fn without_kept(
    workflow: &ValidatedWorkflow,
    detected: Vec<Detected>,
    known: &BTreeSet<Identity>,
) -> Vec<Detected> {
    detected
        .into_iter()
        .filter(|d| {
            !matches!(
                workflow.rules.get(d.finding.label.as_str()),
                Some(Rule::Keep)
            ) || known_real(d, known)
        })
        .collect()
}

/// Run ready steps concurrently; known real values always scan the original inputs.
pub fn scan(
    root: &Path,
    settings: &Settings,
    inputs: &[Input],
    options: &ScanOptions,
) -> Result<ScanResult> {
    let workflow = prepare(root, settings, options.workflow.as_deref())?;
    let ignores = read_ignores(&settings.path(crate::config::SettingKey::IgnoresPath, root))?;
    let mut known = Vec::new();
    for path in &options.known_values {
        known.extend(read_known_values(&root.join(path), Placement::Anywhere)?);
    }
    let maps = read_maps(root, &options.replacement_maps)?;
    let whole_words = WholeWordValues::new(&workflow, &known);
    known.extend(
        maps.iter()
            .flat_map(|map| map.keys())
            .filter_map(|real| whole_words.known(real)),
    );
    let detected = execute(
        root,
        &Detectors::new(settings, Lifetime::Step),
        &workflow,
        &ignores,
        inputs,
        &known,
        Mode::Scan,
    )?;
    let identities = known
        .iter()
        .chain(workflow.listed())
        .map(|k| forms::primary_identity(k.real()))
        .collect();
    let detected = without_kept(&workflow, detected, &identities);
    let fakes = replace::Fakes::new(maps.iter().flat_map(|map| map.values()))?;
    Ok(ScanResult {
        findings: fakes
            .unaccepted(&workflow, inputs, detected)?
            .into_iter()
            .map(|d| d.finding)
            .collect(),
        sources: inputs.len(),
    })
}
