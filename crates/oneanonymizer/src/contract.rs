//! Versioned formats shared by plugin authors and workflow consumers.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
// llmlint: ignore[invalid_states_unrepresentable] Finding.source, label and plugin are the protocol-1 wire strings; detection validates span and identity before emitting this transport record.
pub struct Finding {
    pub source: String,
    pub start: usize,
    pub end: usize,
    pub label: String,
    pub plugin: String,
    pub score: f64,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
// llmlint: ignore[invalid_states_unrepresentable] Workflow.steps keys are schema-1 wire step IDs; workflow validation rejects invalid IDs before constructing the execution graph.
pub struct Workflow {
    pub schema_version: u32,
    pub steps: BTreeMap<String, Step>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
// llmlint: ignore[invalid_states_unrepresentable] Step.uses and needs are schema-1 wire references; validation resolves and checks the whole graph before execution.
pub struct Step {
    pub uses: String,
    #[serde(default, rename = "with", skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    #[serde(default)]
    pub policy: Policy,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
// llmlint: ignore[invalid_states_unrepresentable] Policy.labels and drop_labels are schema-1 wire label selectors, evaluated against validated findings.
pub struct Policy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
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
// llmlint: ignore[invalid_states_unrepresentable] IgnoreMatcher.value and pattern are schema-1 wire alternatives; read_ignores validates their normalized literals and regexes before application.
pub enum IgnoreMatcher {
    Value { value: String },
    Pattern { pattern: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
// llmlint: ignore[invalid_states_unrepresentable] Ignore labels, plugins, paths and reason are schema-1 wire selectors; read_ignores validates reasons and patterns before application.
pub struct Ignore {
    #[serde(flatten)]
    pub matcher: IgnoreMatcher,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    pub reason: String,
}

// llmlint: ignore[invalid_states_unrepresentable] ReplacementMap keys and values are schema-1 wire strings; read_map rejects empty values and fake/real collisions before use.
pub type ReplacementMap = BTreeMap<String, String>;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
// llmlint: ignore[invalid_states_unrepresentable] PluginManifest name, version, labels and command are protocol-1 manifest wire fields; discovery validates identities and commands before execution.
pub struct PluginManifest {
    pub name: String,
    pub version: String,
    pub protocols: Vec<u32>,
    pub labels: Vec<String>,
    pub command: Vec<String>,
    pub install: Install,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
// llmlint: ignore[invalid_states_unrepresentable] Install python, requirements, index_urls and post_install are protocol-1 manifest wire fields passed to uv only after manifest validation.
pub struct Install {
    pub python: String,
    pub requirements: Vec<String>,
    #[serde(default)]
    pub index_urls: Vec<String>,
    #[serde(default)]
    pub post_install: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
// llmlint: ignore[invalid_states_unrepresentable] PluginRequest.Detect.id is the protocol-1 wire request identifier; sessions generate it and compare the returned ID.
pub enum PluginRequest {
    Hello {
        protocols: Vec<u32>,
    },
    Detect {
        protocol: u32,
        id: String,
        text: String,
        settings: BTreeMap<String, Value>,
    },
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
// llmlint: ignore[invalid_states_unrepresentable] HelloResponse name, version and labels are protocol-1 wire fields; the session compares all to its validated manifest before accepting the handshake.
pub struct HelloResponse {
    pub protocol: u32,
    pub name: String,
    pub version: String,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
// llmlint: ignore[invalid_states_unrepresentable] SpanFinding.label is a protocol-1 wire field; the session checks declared labels and span bounds before accepting it.
pub struct SpanFinding {
    pub start: usize,
    pub end: usize,
    pub label: String,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
// llmlint: ignore[invalid_states_unrepresentable] DetectResponse.id is the protocol-1 wire response identifier; the session rejects a mismatched request ID.
pub struct DetectResponse {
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
