//! Validate the complete graph before opening subprocesses, then execute ready steps.
use crate::{
    Finding, Ignore, IgnoreFile, IgnoreMatcher, Input, ReplacementMap, Settings, Step, Workflow,
    domain::{DetectorReference, Label, RequestId, StepId},
    matching::{NormalizedText, Patterns, ValueMatcher, normalized},
    plugins::{self, Session},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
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

struct ValidatedWorkflow {
    steps: BTreeMap<StepId, GraphStep>,
}
struct GraphStep {
    step: Step,
    detector: DetectorReference,
    needs: Vec<StepId>,
}
impl std::ops::Deref for GraphStep {
    type Target = Step;
    fn deref(&self) -> &Step {
        &self.step
    }
}
impl ValidatedWorkflow {
    fn from_wire(workflow: &Workflow) -> Result<Self> {
        ensure!(
            workflow.schema_version == 1,
            "unsupported workflow schema version {}",
            workflow.schema_version
        );
        let mut steps = BTreeMap::new();
        for (id, step) in &workflow.steps {
            let id: StepId = id.parse()?;
            let needs = step
                .needs
                .iter()
                .map(|id| id.parse())
                .collect::<Result<Vec<_>>>()?;
            let detector = step.uses.parse()?;
            steps.insert(
                id,
                GraphStep {
                    step: step.clone(),
                    detector,
                    needs,
                },
            );
        }
        Ok(Self { steps })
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

fn validate(root: &Path, settings: &Settings, wire: &Workflow) -> Result<ValidatedWorkflow> {
    let workflow = ValidatedWorkflow::from_wire(wire)?;
    layers(&workflow)?;
    let available = plugins::discover(root, settings)?;
    for step in workflow.steps.values() {
        let name = &step.detector.name;
        let range = step.detector.range.as_ref();
        match name.as_ref() {
            "patterns" => {
                Patterns::parse(&step.settings)?;
                ensure!(range.is_none(), "built-ins are not versioned plugins");
            }
            "known-values" | "privateterms" => {
                ensure!(
                    step.settings.is_empty(),
                    "{name} does not accept with settings"
                );
                ensure!(range.is_none(), "built-ins are not versioned plugins");
            }
            _ => {
                let plugin = available
                    .get(name)
                    .with_context(|| format!("unknown uses {name}"))?;
                plugins::check_range(plugin, range)?;
                ensure!(
                    plugins::environment(root, settings, &plugin.manifest)
                        .join("installed.json")
                        .is_file(),
                    "plugin {name} environment missing; run oneanonymizer plugins install {name}"
                );
            }
        }
    }
    Ok(workflow)
}

fn read_map(path: &Path) -> Result<ReplacementMap> {
    let map: ReplacementMap =
        serde_json::from_value(crate::strict_json::parse(&std::fs::read_to_string(path)?)?)?;
    for (real, fake) in &map {
        ensure!(
            !normalized(real).is_empty() && !normalized(fake).is_empty(),
            "replacement map values must not be empty"
        );
        ensure!(
            !map.keys().any(|key| normalized(key) == normalized(fake)),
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

fn read_ignores(path: &Path) -> Result<IgnoreFile> {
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
            IgnoreMatcher::Value { value } => {
                ensure!(!normalized(value).is_empty(), "empty ignored value");
            }
        }
        for path in &ignore.paths {
            globset::Glob::new(path)?;
        }
    }
    Ok(file)
}
fn ignored(f: &Finding, ignores: &IgnoreFile) -> Result<bool> {
    if f.plugin == "known-values" {
        return Ok(false);
    }
    for ignore in &ignores.ignores {
        if !ignore.labels.is_empty() && !ignore.labels.contains(&f.label) {
            continue;
        }
        if !ignore.plugins.is_empty() && !ignore.plugins.contains(&f.plugin) {
            continue;
        }
        if !ignore.paths.is_empty()
            && !ignore
                .paths
                .iter()
                .map(|p| globset::Glob::new(p).map(|g| g.compile_matcher().is_match(&f.source)))
                .collect::<std::result::Result<Vec<_>, _>>()?
                .iter()
                .any(|v| *v)
        {
            continue;
        }
        let matches = match &ignore.matcher {
            IgnoreMatcher::Value { value } => normalized(value) == normalized(&f.value),
            IgnoreMatcher::Pattern { pattern } => regex::Regex::new(pattern)?.is_match(&f.value),
        };
        if matches {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn ignores_sync(root: &Path, settings: &Settings, maps: &[PathBuf]) -> Result<IgnoreFile> {
    let mut fakes = BTreeSet::new();
    let mut reals = BTreeSet::new();
    for map in read_maps(root, maps)? {
        for (real, fake) in map {
            reals.insert(normalized(&real));
            fakes.insert(fake);
        }
    }
    ensure!(
        fakes.iter().all(|fake| !reals.contains(&normalized(fake))),
        "replacement map fake equals a real value"
    );
    let path = settings.path(crate::config::SettingKey::IgnoresPath, root);
    let mut file = read_ignores(&path)?;
    for fake in fakes {
        if !file.ignores.iter().any(|ignore| ignore.labels.is_empty() && ignore.plugins.is_empty() && ignore.paths.is_empty() && matches!(&ignore.matcher, IgnoreMatcher::Value { value } if normalized(value) == normalized(&fake))) {
            file.ignores.push(Ignore { matcher: IgnoreMatcher::Value { value: fake }, labels: vec![], plugins: vec![], paths: vec![], reason: "synthetic: replacement map".into() });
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

/// Every known value in every input, each value compiled and each input normalized once.
fn known_value_hits(
    inputs: &[Input],
    values: &[String],
    plugin: &crate::PluginName,
) -> Result<Vec<Finding>> {
    let mut findings = Vec::new();
    if inputs.is_empty() {
        return Ok(findings);
    }
    let label = Label::try_from("KNOWN_VALUE".to_owned())?;
    let matchers = values
        .iter()
        .map(|value| ValueMatcher::new(value))
        .collect::<Result<Vec<_>>>()?;
    for input in inputs {
        let text = NormalizedText::of(&input.text);
        for matcher in &matchers {
            findings.extend(matcher.hits(input, &text, &label, plugin)?);
        }
    }
    Ok(findings)
}

fn run_step(
    root: &Path,
    settings: &Settings,
    step: &GraphStep,
    inputs: &[Input],
    values: &[String],
) -> Result<Vec<Finding>> {
    let name = &step.detector.name;
    let mut findings = Vec::new();
    match name.as_ref() {
        "known-values" => findings.extend(known_value_hits(inputs, values, name)?),
        "patterns" => {
            let patterns = Patterns::parse(&step.settings)?;
            for input in inputs {
                findings.extend(patterns.detect(input)?);
            }
        }
        "privateterms" => {
            let matcher = private_matcher(root, settings)?;
            for input in inputs {
                for hit in matcher.hits(&input.text) {
                    findings.push(crate::matching::finding(
                        input,
                        input.text[..hit.span.start].chars().count(),
                        input.text[..hit.span.end].chars().count(),
                        &Label::try_from("PRIVATE_TERM".to_owned())?,
                        name,
                        1.0,
                    ));
                }
            }
        }
        _ => {
            let available = plugins::discover(root, settings)?;
            let plugin = available
                .get(name)
                .context("plugin disappeared after validation")?;
            let mut session = Session::start(root, settings, plugin)?;
            for (index, input) in inputs.iter().enumerate() {
                findings.extend(session.detect(
                    input,
                    &RequestId::for_input(index),
                    &step.settings,
                    &plugin.labels,
                )?);
            }
            session.shutdown()?;
        }
    }
    if name.as_ref() != "known-values" {
        findings.retain(|f| {
            step.policy.min_score.is_none_or(|min| f.score >= min)
                && (step.policy.labels.is_empty() || step.policy.labels.contains(&f.label))
                && !step.policy.drop_labels.contains(&f.label)
        });
    }
    Ok(findings)
}

/// Run ready steps concurrently; known real values always scan the original inputs.
pub fn scan(
    root: &Path,
    settings: &Settings,
    inputs: &[Input],
    options: &ScanOptions,
) -> Result<ScanResult> {
    let workflow = load_workflow(root, options.workflow.as_deref())?;
    let workflow = validate(root, settings, &workflow)?;
    let ignores = read_ignores(&settings.path(crate::config::SettingKey::IgnoresPath, root))?;
    let mut values = Vec::new();
    for path in &options.known_values {
        values.extend(
            std::fs::read_to_string(root.join(path))?
                .lines()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned),
        );
    }
    for map in read_maps(root, &options.replacement_maps)? {
        values.extend(map.into_keys());
    }
    let mut completed: BTreeMap<StepId, Vec<Finding>> = BTreeMap::new();
    let mut ancestors: BTreeMap<StepId, BTreeSet<StepId>> = BTreeMap::new();
    for layer in layers(&workflow)? {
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
                        if step.detector.name.as_ref() != "known-values" {
                            for dep in &ancestors[&id] {
                                for finding in &completed[dep] {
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
                let values = &values;
                let ignores = &ignores;
                let sender = sender.clone();
                scope.spawn(move || {
                    let result = (|| -> Result<Vec<Finding>> {
                        run_step(root, settings, step, &masked, values)?
                            .into_iter()
                            .filter_map(|f| match ignored(&f, ignores) {
                                Ok(true) => None,
                                Ok(false) => Some(Ok(f)),
                                Err(error) => Some(Err(error)),
                            })
                            .collect()
                    })();
                    let _ = sender.send((id, result));
                });
            }
            let (id, findings) = receiver.recv().context("workflow executor closed")?;
            completed.insert(id, findings?);
        }
        Ok(())
    })?;
    let mut findings: Vec<_> = completed.into_values().flatten().collect();
    findings.extend(known_value_hits(inputs, &values, &"known-values".parse()?)?);
    findings.sort_by(|a, b| {
        (&a.source, a.line, a.start, a.end, &a.plugin, &a.label)
            .cmp(&(&b.source, b.line, b.start, b.end, &b.plugin, &b.label))
    });
    findings.dedup_by(|a, b| {
        a.source == b.source
            && a.line == b.line
            && a.start == b.start
            && a.end == b.end
            && a.plugin == b.plugin
            && a.label == b.label
    });
    Ok(ScanResult {
        findings,
        sources: inputs.len(),
    })
}
