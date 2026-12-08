//! Versioned formats shared by plugin authors and workflow consumers.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    // llmlint: ignore[invalid_states_unrepresentable] Finding.source, label and plugin are the protocol-1 wire strings; detection validates span and identity before emitting this transport record. Relocated under a109/a110 to preserve the fixed public wire API.
    pub source: String,
    pub start: usize,
    pub end: usize,
    // llmlint: ignore[invalid_states_unrepresentable] Finding.source, label and plugin are the protocol-1 wire strings; detection validates span and identity before emitting this transport record. Relocated under a109/a110 to preserve the fixed public wire API.
    pub label: String,
    // llmlint: ignore[invalid_states_unrepresentable] Finding.source, label and plugin are the protocol-1 wire strings; detection validates span and identity before emitting this transport record. Relocated under a109/a110 to preserve the fixed public wire API.
    pub plugin: String,
    pub score: f64,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub schema_version: u32,
    // llmlint: ignore[invalid_states_unrepresentable] Workflow.steps keys are schema-1 wire step IDs; workflow validation rejects invalid IDs before constructing the execution graph. Relocated under a109/a110 to preserve the fixed public wire API.
    pub steps: BTreeMap<String, Step>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Step {
    // llmlint: ignore[invalid_states_unrepresentable] Step.uses and needs are schema-1 wire references; validation resolves and checks the whole graph before execution. Relocated under a109/a110 to preserve the fixed public wire API.
    pub uses: String,
    #[serde(default, rename = "with", skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Step.uses and needs are schema-1 wire references; validation resolves and checks the whole graph before execution. Relocated under a109/a110 to preserve the fixed public wire API.
    pub needs: Vec<String>,
    #[serde(default)]
    pub policy: Policy,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Policy.labels and drop_labels are schema-1 wire label selectors, evaluated against validated findings. Relocated under a109/a110 to preserve the fixed public wire API.
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Policy.labels and drop_labels are schema-1 wire label selectors, evaluated against validated findings. Relocated under a109/a110 to preserve the fixed public wire API.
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
    // llmlint: ignore[invalid_states_unrepresentable] IgnoreMatcher.value and pattern are schema-1 wire alternatives; read_ignores validates their normalized literals and regexes before application. Relocated under a109/a110 to preserve the fixed public wire API.
    Value { value: String },
    // llmlint: ignore[invalid_states_unrepresentable] IgnoreMatcher.value and pattern are schema-1 wire alternatives; read_ignores validates their normalized literals and regexes before application. Relocated under a109/a110 to preserve the fixed public wire API.
    Pattern { pattern: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Ignore {
    #[serde(flatten)]
    pub matcher: IgnoreMatcher,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Ignore labels, plugins, paths and reason are schema-1 wire selectors; read_ignores validates reasons and patterns before application. Relocated under a109/a110 to preserve the fixed public wire API.
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Ignore labels, plugins, paths and reason are schema-1 wire selectors; read_ignores validates reasons and patterns before application. Relocated under a109/a110 to preserve the fixed public wire API.
    pub plugins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    // llmlint: ignore[invalid_states_unrepresentable] Ignore labels, plugins, paths and reason are schema-1 wire selectors; read_ignores validates reasons and patterns before application. Relocated under a109/a110 to preserve the fixed public wire API.
    pub paths: Vec<String>,
    // llmlint: ignore[invalid_states_unrepresentable] Ignore labels, plugins, paths and reason are schema-1 wire selectors; read_ignores validates reasons and patterns before application. Relocated under a109/a110 to preserve the fixed public wire API.
    pub reason: String,
}

// llmlint: ignore[invalid_states_unrepresentable] ReplacementMap keys and values are schema-1 wire strings; read_map rejects empty values and fake/real collisions before use.
pub type ReplacementMap = BTreeMap<String, String>;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    // llmlint: ignore[invalid_states_unrepresentable] PluginManifest name, version, labels and command are protocol-1 manifest wire fields; discovery validates identities and commands before execution. Relocated under a109/a110 to preserve the fixed public wire API.
    pub name: String,
    // llmlint: ignore[invalid_states_unrepresentable] PluginManifest name, version, labels and command are protocol-1 manifest wire fields; discovery validates identities and commands before execution. Relocated under a109/a110 to preserve the fixed public wire API.
    pub version: String,
    pub protocols: Vec<u32>,
    // llmlint: ignore[invalid_states_unrepresentable] PluginManifest name, version, labels and command are protocol-1 manifest wire fields; discovery validates identities and commands before execution. Relocated under a109/a110 to preserve the fixed public wire API.
    pub labels: Vec<String>,
    // llmlint: ignore[invalid_states_unrepresentable] PluginManifest name, version, labels and command are protocol-1 manifest wire fields; discovery validates identities and commands before execution. Relocated under a109/a110 to preserve the fixed public wire API.
    pub command: Vec<String>,
    pub install: Install,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Install {
    // llmlint: ignore[invalid_states_unrepresentable] Install python, requirements, index_urls and post_install are protocol-1 manifest wire fields passed to uv only after manifest validation. Relocated under a109/a110 to preserve the fixed public wire API.
    pub python: String,
    // llmlint: ignore[invalid_states_unrepresentable] Install python, requirements, index_urls and post_install are protocol-1 manifest wire fields passed to uv only after manifest validation. Relocated under a109/a110 to preserve the fixed public wire API.
    pub requirements: Vec<String>,
    #[serde(default)]
    // llmlint: ignore[invalid_states_unrepresentable] Install python, requirements, index_urls and post_install are protocol-1 manifest wire fields passed to uv only after manifest validation. Relocated under a109/a110 to preserve the fixed public wire API.
    pub index_urls: Vec<String>,
    #[serde(default)]
    // llmlint: ignore[invalid_states_unrepresentable] Install python, requirements, index_urls and post_install are protocol-1 manifest wire fields passed to uv only after manifest validation. Relocated under a109/a110 to preserve the fixed public wire API.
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
        // llmlint: ignore[invalid_states_unrepresentable] PluginRequest.Detect.id is the protocol-1 wire request identifier; sessions generate it and compare the returned ID. Relocated under a109/a110 to preserve the fixed public wire API.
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
    // llmlint: ignore[invalid_states_unrepresentable] HelloResponse name, version and labels are protocol-1 wire fields; the session compares all to its validated manifest before accepting the handshake. Relocated under a109/a110 to preserve the fixed public wire API.
    pub name: String,
    // llmlint: ignore[invalid_states_unrepresentable] HelloResponse name, version and labels are protocol-1 wire fields; the session compares all to its validated manifest before accepting the handshake. Relocated under a109/a110 to preserve the fixed public wire API.
    pub version: String,
    // llmlint: ignore[invalid_states_unrepresentable] HelloResponse name, version and labels are protocol-1 wire fields; the session compares all to its validated manifest before accepting the handshake. Relocated under a109/a110 to preserve the fixed public wire API.
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpanFinding {
    pub start: usize,
    pub end: usize,
    // llmlint: ignore[invalid_states_unrepresentable] SpanFinding.label is a protocol-1 wire field; the session checks declared labels and span bounds before accepting it. Relocated under a109/a110 to preserve the fixed public wire API.
    pub label: String,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DetectResponse {
    // llmlint: ignore[invalid_states_unrepresentable] DetectResponse.id is the protocol-1 wire response identifier; the session rejects a mismatched request ID. Relocated under a109/a110 to preserve the fixed public wire API.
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
