//! Versioned formats shared by plugin authors and workflow consumers.
use std::{collections::BTreeMap, path::PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{words::Placement, workflow::Forms};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    // llmlint: ignore[invalid_states_unrepresentable] Finding.source, label and plugin are the protocol-1 wire strings; detection validates span and identity before emitting this transport record. (a109/a110)
    pub source: String,
    pub start: usize,
    pub end: usize,
    // llmlint: ignore[invalid_states_unrepresentable] Finding.source, label and plugin are the protocol-1 wire strings; detection validates span and identity before emitting this transport record. (a109/a110)
    pub label: String,
    // llmlint: ignore[invalid_states_unrepresentable] Finding.source, label and plugin are the protocol-1 wire strings; detection validates span and identity before emitting this transport record. (a109/a110)
    pub plugin: String,
    pub score: f64,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

/// One place `replace` rewrote, which holds the real value it replaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplacementRecord {
    // llmlint: ignore[invalid_states_unrepresentable] The source, label and plugin are the same wire strings Finding holds, copied from validated findings.
    pub source: String,
    /// The line it starts on before the run, from 1.
    pub line: usize,
    /// The text that was replaced, as it was written there.
    pub original: String,
    /// The text written in its place; empty when the value was deleted.
    pub fake: String,
    /// The label a step found the value under, for a word of a name the name's; `KNOWN_VALUE`
    /// where only a list or the replacement map knows it.
    // llmlint: ignore[invalid_states_unrepresentable] The source, label and plugin are the same wire strings Finding holds, copied from validated findings.
    pub label: String,
    /// The plugin or built-in step that found it.
    // llmlint: ignore[invalid_states_unrepresentable] The source, label and plugin are the same wire strings Finding holds, copied from validated findings.
    pub plugin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub schema_version: u32,
    // llmlint: ignore[invalid_states_unrepresentable] Workflow.steps keys are schema-1 wire step IDs; workflow validation rejects invalid IDs before constructing the execution graph. (a109/a110)
    pub steps: BTreeMap<String, Step>,
    /// How `replace` rewrites each label's findings; a label with no rule is reported.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Workflow.replace keys are schema-1 wire labels, matched against validated finding labels. (a109/a110)
    pub replace: BTreeMap<String, ReplaceRule>,
}

/// One label's replacement, chosen by `with`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "with", rename_all = "lowercase", deny_unknown_fields)]
pub enum ReplaceRule {
    /// A fake full name; a first or last name alone gets the matching part.
    Name {},
    /// Another real date, written as the original is.
    Date {},
    /// A number that cannot be dialled, in the original's punctuation or spoken digits.
    Phone {},
    /// Other digits, as many, written or said aloud as the original is.
    Digits {},
    /// An address at a reserved domain.
    Email {},
    /// Random text matching `generate`; with `match`, only its `value` group is replaced.
    Pattern {
        #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
        // llmlint: ignore[invalid_states_unrepresentable] Schema-1 wire regex; the workflow loader compiles it and requires its value group before any step runs.
        matches: Option<String>,
        // llmlint: ignore[invalid_states_unrepresentable] Schema-1 wire regex; the workflow loader compiles it and refuses one without a length limit before any step runs.
        generate: String,
    },
    /// This fixed text.
    Token {
        // llmlint: ignore[invalid_states_unrepresentable] Schema-1 wire text; the workflow loader refuses an empty token.
        token: String,
    },
    /// The field emptied, or the text deleted.
    Remove {},
    /// Left as it is and no finding, unless it is a known real value.
    Keep {},
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = known_values_step_schema)]
pub struct Step {
    // llmlint: ignore[invalid_states_unrepresentable] Step.uses and needs are schema-1 wire references; validation resolves and checks the whole graph before execution. (a109/a110)
    pub uses: String,
    #[serde(default, rename = "with", skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Step.uses and needs are schema-1 wire references; validation resolves and checks the whole graph before execution. (a109/a110)
    pub needs: Vec<String>,
    #[serde(default)]
    pub policy: Policy,
}

/// A `known-values` step's settings.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct KnownValuesSettings {
    /// Also find each value in every other form it can be written in.
    #[serde(default)]
    #[schemars(with = "bool")]
    pub(crate) forms: Forms,
    /// Find this step's values only where they neither start nor end inside a word.
    #[serde(default)]
    #[schemars(with = "bool")]
    pub(crate) whole_words: Placement,
    /// This step's own list, one value a line, from the repository root; without it, the step
    /// checks the values the run is given.
    #[serde(default)]
    pub(crate) file: Option<PathBuf>,
}

/// Add the settings a step that uses `known-values` accepts.
fn known_values_step_schema(schema: &mut schemars::Schema) {
    let mut settings = schemars::schema_for!(KnownValuesSettings);
    settings.remove("$schema");
    settings.remove("title");
    schema.insert(
        "if".into(),
        serde_json::json!({"properties": {"uses": {"const": "known-values"}}}),
    );
    schema.insert(
        "then".into(),
        serde_json::json!({"properties": {"with": settings}}),
    );
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Policy.labels and drop_labels are schema-1 wire label selectors, evaluated against validated findings. (a109/a110)
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Policy.labels and drop_labels are schema-1 wire label selectors, evaluated against validated findings. (a109/a110)
    pub drop_labels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IgnoreFile {
    pub schema_version: u32,
    pub ignores: Vec<Ignore>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum IgnoreMatcher {
    // llmlint: ignore[invalid_states_unrepresentable] IgnoreMatcher.value and pattern are schema-1 wire alternatives; read_ignores validates their normalized literals and regexes before application. (a109/a110)
    Value {
        value: String,
        /// Also silence the value where it is a known real one, and leave it as written.
        // llmlint: ignore[invalid_states_unrepresentable] An optional schema-1 wire switch, absent meaning off; it lives in this variant so that no pattern can carry it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        known: bool,
    },
    // llmlint: ignore[invalid_states_unrepresentable] IgnoreMatcher.value and pattern are schema-1 wire alternatives; read_ignores validates their normalized literals and regexes before application. (a109/a110)
    Pattern {
        pattern: String,
    },
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[schemars(transform = exclusive_ignore_schema)]
pub struct Ignore {
    #[serde(flatten)]
    pub matcher: IgnoreMatcher,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Ignore labels, plugins, paths and reason are schema-1 wire selectors; read_ignores validates reasons and patterns before application. (a109/a110)
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Ignore labels, plugins, paths and reason are schema-1 wire selectors; read_ignores validates reasons and patterns before application. (a109/a110)
    pub plugins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Ignore labels, plugins, paths and reason are schema-1 wire selectors; read_ignores validates reasons and patterns before application. (a109/a110)
    pub paths: Vec<String>,
    // llmlint: ignore[invalid_states_unrepresentable] Ignore labels, plugins, paths and reason are schema-1 wire selectors; read_ignores validates reasons and patterns before application. (a109/a110)
    pub reason: String,
}

fn exclusive_ignore_schema(schema: &mut schemars::Schema) {
    let object = schema
        .as_object_mut()
        .expect("Ignore derives an object schema");
    let variants = object
        .remove("anyOf")
        .expect("flattened IgnoreMatcher derives anyOf");
    for variant in variants.as_array().expect("anyOf is an array") {
        let properties = variant["properties"]
            .as_object()
            .expect("matcher variants have properties");
        object
            .get_mut("properties")
            .and_then(Value::as_object_mut)
            .expect("Ignore has properties")
            .extend(properties.clone());
    }
    let mut variants = variants;
    for variant in variants.as_array_mut().into_iter().flatten() {
        if let Some(properties) = variant["properties"].as_object_mut()
            && properties.contains_key("pattern")
        {
            properties.insert("known".into(), serde_json::json!({"const": false}));
        }
    }
    object.insert("oneOf".into(), variants);
    object.insert("additionalProperties".into(), Value::Bool(false));
}

impl<'de> Deserialize<'de> for Ignore {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut fields = crate::strict_json::unique_object::<D, Value>(deserializer)?;
        let value = fields.remove("value");
        let pattern = fields.remove("pattern");
        let known: bool = fields
            .remove("known")
            .map(serde_json::from_value)
            .transpose()
            .map_err(D::Error::custom)?
            .unwrap_or_default();
        let matcher = match (value, pattern) {
            (Some(value), None) => IgnoreMatcher::Value {
                value: serde_json::from_value(value).map_err(D::Error::custom)?,
                known,
            },
            (None, Some(pattern)) if known => {
                return Err(D::Error::custom(format!(
                    "ignore entry with pattern {pattern}: known: true needs an exact value, not a pattern"
                )));
            }
            (None, Some(pattern)) => IgnoreMatcher::Pattern {
                pattern: serde_json::from_value(pattern).map_err(D::Error::custom)?,
            },
            _ => {
                return Err(D::Error::custom(
                    "ignore requires exactly one of value or pattern",
                ));
            }
        };
        let reason = fields
            .remove("reason")
            .ok_or_else(|| D::Error::missing_field("reason"))?;
        let result = Self {
            matcher,
            labels: fields
                .remove("labels")
                .map(serde_json::from_value)
                .transpose()
                .map_err(D::Error::custom)?
                .unwrap_or_default(),
            plugins: fields
                .remove("plugins")
                .map(serde_json::from_value)
                .transpose()
                .map_err(D::Error::custom)?
                .unwrap_or_default(),
            paths: fields
                .remove("paths")
                .map(serde_json::from_value)
                .transpose()
                .map_err(D::Error::custom)?
                .unwrap_or_default(),
            reason: serde_json::from_value(reason).map_err(D::Error::custom)?,
        };
        if let Some(key) = fields.keys().next() {
            return Err(D::Error::custom(format!("unknown ignore field {key}")));
        }
        Ok(result)
    }
}

// llmlint: ignore[invalid_states_unrepresentable] ReplacementMap keys and values are schema-1 wire strings; read_map rejects empty values and fake/real collisions before use.
pub type ReplacementMap = BTreeMap<String, String>;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    // llmlint: ignore[invalid_states_unrepresentable] PluginManifest name, version, labels and command are protocol-1 manifest wire fields; discovery validates identities and commands before execution. (a109/a110)
    pub name: String,
    // llmlint: ignore[invalid_states_unrepresentable] PluginManifest name, version, labels and command are protocol-1 manifest wire fields; discovery validates identities and commands before execution. (a109/a110)
    pub version: String,
    pub protocols: Vec<u32>,
    // llmlint: ignore[invalid_states_unrepresentable] PluginManifest name, version, labels and command are protocol-1 manifest wire fields; discovery validates identities and commands before execution. (a109/a110)
    pub labels: Vec<String>,
    /// Labels whose findings are made whole words; any other label's findings stay exact.
    // llmlint: ignore[invalid_states_unrepresentable] PluginManifest.spans keys are protocol-1 manifest wire labels; discovery refuses one the manifest's labels do not declare.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub spans: BTreeMap<String, LabelSpan>,
    // llmlint: ignore[invalid_states_unrepresentable] PluginManifest name, version, labels and command are protocol-1 manifest wire fields; discovery validates identities and commands before execution. (a109/a110)
    pub command: Vec<String>,
    pub install: Install,
}

/// What a word-level label's findings cover, for a detector that may report parts of words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LabelSpan {
    /// Whole words and whole dotted numbers such as `0.4.0`, on one line, without the
    /// punctuation and spaces around them.
    Word,
    /// A person's name on one line: whole words, without a title or ordinary words beside it
    /// or what follows it across punctuation, and never a file extension or titles, greetings
    /// or filler words alone.
    Name,
    /// A date: whole words and whole ISO 8601 dates and timestamps, never weekday names alone.
    Date,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Install {
    // llmlint: ignore[invalid_states_unrepresentable] Install python, requirements, index_urls and post_install are protocol-1 manifest wire fields passed to uv only after manifest validation. (a109/a110)
    pub python: String,
    // llmlint: ignore[invalid_states_unrepresentable] Install python, requirements, index_urls and post_install are protocol-1 manifest wire fields passed to uv only after manifest validation. (a109/a110)
    pub requirements: Vec<String>,
    #[serde(default)]
    // llmlint: ignore[invalid_states_unrepresentable] Install python, requirements, index_urls and post_install are protocol-1 manifest wire fields passed to uv only after manifest validation. (a109/a110)
    pub index_urls: Vec<String>,
    #[serde(default)]
    // llmlint: ignore[invalid_states_unrepresentable] Install python, requirements, index_urls and post_install are protocol-1 manifest wire fields passed to uv only after manifest validation. (a109/a110)
    pub post_install: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum PluginRequest {
    Hello {
        protocols: Vec<u32>,
    },
    Detect {
        protocol: u32,
        // llmlint: ignore[invalid_states_unrepresentable] PluginRequest.Detect.id is the protocol-1 wire request identifier; sessions generate it and compare the returned ID. (a109/a110)
        id: String,
        text: String,
        settings: BTreeMap<String, Value>,
    },
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HelloResponse {
    pub protocol: u32,
    // llmlint: ignore[invalid_states_unrepresentable] HelloResponse name, version and labels are protocol-1 wire fields; the session compares all to its validated manifest before accepting the handshake. (a109/a110)
    pub name: String,
    // llmlint: ignore[invalid_states_unrepresentable] HelloResponse name, version and labels are protocol-1 wire fields; the session compares all to its validated manifest before accepting the handshake. (a109/a110)
    pub version: String,
    // llmlint: ignore[invalid_states_unrepresentable] HelloResponse name, version and labels are protocol-1 wire fields; the session compares all to its validated manifest before accepting the handshake. (a109/a110)
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpanFinding {
    pub start: usize,
    pub end: usize,
    // llmlint: ignore[invalid_states_unrepresentable] SpanFinding.label is a protocol-1 wire field; the session checks declared labels and span bounds before accepting it. (a109/a110)
    pub label: String,
    pub score: f64,
    /// The text to write in place of this finding, used before its label's rule.
    // llmlint: ignore[invalid_states_unrepresentable] SpanFinding.replacement is an optional protocol-1 wire field generated into the schema; the session refuses a blank one before accepting the finding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DetectResponse {
    // llmlint: ignore[invalid_states_unrepresentable] DetectResponse.id is the protocol-1 wire response identifier; the session rejects a mismatched request ID. (a109/a110)
    pub id: String,
    pub findings: Vec<SpanFinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PluginResponse {
    Hello(HelloResponse),
    Detect(DetectResponse),
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PluginProtocol {
    pub request: PluginRequest,
    pub response: PluginResponse,
}
