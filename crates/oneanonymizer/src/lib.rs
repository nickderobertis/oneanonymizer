//! Identifying-value detection with versioned, isolated workflow plugins.
mod config;
mod contract;
mod detectors;
mod domain;
mod exemptions;
mod forms;
mod generate;
mod inputs;
mod matching;
mod names;
mod plugins;
mod real_texts;
mod replace;
mod review;
mod spoken;
mod strict_json;
mod structured;
mod words;
mod workflow;

pub use config::{
    DetectorThreads, ResolvedSetting, SETTING_KEYS, SettingKey, SettingSource, SettingValue,
    Settings, config_show,
};
pub use contract::*;
pub use domain::{DiffBase, PluginName};
pub use inputs::{Input, InputOptions, Source, read_inputs, repository_root};
pub use plugins::{InstallationState, PluginStatus, plugins_check, plugins_install, plugins_list};
pub use replace::{
    Reason, Remaining, ReplaceInput, ReplaceOptions, ReplaceResult, RuleKind, Untracked, fakes,
    replace,
};
pub use review::{
    GitRange, Oid, PortionId, PortionSize, ReviewCheck, ReviewFinding, ReviewPart, ReviewPlace,
    ReviewStart, ReviewStarted, ReviewText, ReviewVerdict, review_check, review_done,
    review_findings, review_next, review_start,
};
pub use workflow::{ScanOptions, ScanResult, ignores_sync, scan, workflow_validate};

/// Public SDK verbs, held in parity with the CLI's command tree by the e2e suite.
pub const OPERATIONS: &[&str] = &[
    "scan",
    "replace",
    "fakes",
    "review start",
    "review next",
    "review done",
    "review check",
    "review findings",
    "workflow validate",
    "ignores sync",
    "plugins install",
    "plugins list",
    "plugins check",
    "config show",
    "schema",
];

/// JSON Schemas generated directly from the SDK's serialized contract types.
pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "workflow": schemars::schema_for!(Workflow),
        "ignore_file": schemars::schema_for!(IgnoreFile),
        "replacement_map": schemars::schema_for!(ReplacementMap),
        "plugin_manifest": schemars::schema_for!(PluginManifest),
        "plugin_protocol": schemars::schema_for!(PluginProtocol),
        "finding": schemars::schema_for!(Finding),
        "replacement_record": schemars::schema_for!(ReplacementRecord),
        "review_finding": schemars::schema_for!(ReviewFinding),
    })
}
