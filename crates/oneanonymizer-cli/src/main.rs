mod review;

use anyhow::Result;
use clap::{Args, Parser, Subcommand, ValueEnum};
use oneanonymizer as sdk;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{IsTerminal, Read},
    num::NonZeroUsize,
    path::PathBuf,
};

#[derive(Parser)]
#[command(
    version,
    about = "Find identifying values with declared detector workflows"
)]
struct Cli {
    #[command(flatten)]
    settings: SettingFlags,
    #[command(subcommand)]
    command: Command,
}
#[derive(Default, Args)]
struct SettingFlags {
    #[arg(long, global = true)]
    ignores_path: Option<PathBuf>,
    #[arg(long, global = true, value_delimiter = if cfg!(windows) { ';' } else { ':' })]
    plugins_paths: Option<Vec<PathBuf>>,
    #[arg(long, global = true)]
    plugins_timeout_secs: Option<u64>,
    #[arg(long, global = true)]
    plugins_data_dir: Option<PathBuf>,
    /// How many processes a detector may run at once, each reading one text at a time [default: 1]
    #[arg(long, global = true)]
    plugins_processes: Option<NonZeroUsize>,
    /// How many threads each of them computes on, or auto for the detector to choose [default: auto]
    #[arg(long, global = true)]
    plugins_threads: Option<sdk::DetectorThreads>,
    #[arg(long, global = true)]
    privateterms_fallback_dir: Option<PathBuf>,
    #[arg(long, global = true, value_delimiter = if cfg!(windows) { ';' } else { ':' })]
    privateterms_levels: Option<Vec<PathBuf>>,
}
impl SettingFlags {
    fn values(&self) -> BTreeMap<sdk::SettingKey, Value> {
        let mut result = BTreeMap::new();
        for (key, value) in [
            (
                sdk::SettingKey::IgnoresPath,
                self.ignores_path.as_ref().map(|v| json!(v)),
            ),
            (
                sdk::SettingKey::PluginsPaths,
                self.plugins_paths.as_ref().map(|v| json!(v)),
            ),
            (
                sdk::SettingKey::PluginsTimeout,
                self.plugins_timeout_secs.map(|v| json!(v)),
            ),
            (
                sdk::SettingKey::PluginsData,
                self.plugins_data_dir.as_ref().map(|v| json!(v)),
            ),
            (
                sdk::SettingKey::PluginsProcesses,
                self.plugins_processes.map(|v| json!(v)),
            ),
            (
                sdk::SettingKey::PluginsThreads,
                self.plugins_threads.map(|v| json!(v)),
            ),
            (
                sdk::SettingKey::PrivateFallback,
                self.privateterms_fallback_dir.as_ref().map(|v| json!(v)),
            ),
            (
                sdk::SettingKey::PrivateLevels,
                self.privateterms_levels.as_ref().map(|v| json!(v)),
            ),
        ] {
            if let Some(value) = value {
                result.insert(key, value);
            }
        }
        result
    }
}
#[derive(Subcommand)]
enum Command {
    Scan(Scan),
    /// Replace what a workflow finds by its rules, then scan the result with it
    Replace(Replace),
    /// Print the fakes a replacement map holds, one per line, never a real value
    Fakes {
        #[arg(long)]
        replacement_map: PathBuf,
    },
    /// Read all the text of a git range in portions, and prove that none was left unread
    Review {
        #[command(subcommand)]
        command: review::ReviewCommand,
    },
    Workflow {
        #[command(subcommand)]
        command: WorkflowCommand,
    },
    Ignores {
        #[command(subcommand)]
        command: IgnoresCommand,
    },
    Plugins {
        #[command(subcommand)]
        command: PluginsCommand,
    },
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    Schema,
}
#[derive(Subcommand)]
enum WorkflowCommand {
    Validate { path: PathBuf },
}
#[derive(Subcommand)]
enum IgnoresCommand {
    Sync {
        #[arg(long, required = true)]
        replacement_map: Vec<PathBuf>,
    },
}
#[derive(Subcommand)]
enum PluginsCommand {
    Install {
        #[arg(required = true)]
        names: Vec<sdk::PluginName>,
    },
    List,
    Check,
}
#[derive(Subcommand)]
enum ConfigCommand {
    Show,
}
#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}
#[derive(Clone, Copy, ValueEnum)]
enum Emit {
    Values,
}
#[derive(Debug, Clone)]
enum JsonInput {
    Stdin,
    File(PathBuf),
}
impl std::str::FromStr for JsonInput {
    type Err = String;
    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value {
            "-" => Ok(Self::Stdin),
            "" => Err("JSON input requires a path or - for stdin".into()),
            path => Ok(Self::File(path.into())),
        }
    }
}

#[derive(Args)]
struct Scan {
    /// Files and directories to scan. In a directory, what Git or an `.ignore` file ignores,
    /// `.git`, and what is no regular file are passed over: a link, or a device, even one mounted
    /// over a file
    paths: Vec<PathBuf>,
    #[arg(long)]
    workflow: Option<PathBuf>,
    #[arg(long)]
    git_diff: Option<sdk::DiffBase>,
    #[arg(long)]
    json: Option<JsonInput>,
    #[arg(long)]
    known_values: Vec<PathBuf>,
    #[arg(long)]
    replacement_map: Vec<PathBuf>,
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
    #[arg(long, value_enum)]
    emit: Option<Emit>,
}
#[derive(Args)]
#[command(group(clap::ArgGroup::new("input").required(true).args(["paths", "json", "git_diff"])))]
struct Replace {
    /// Files and directories to replace in. In a directory, what Git or an `.ignore` file ignores,
    /// `.git`, and what is no regular file are passed over: a link, or a device, even one mounted
    /// over a file
    paths: Vec<PathBuf>,
    #[arg(long, required = true)]
    workflow: PathBuf,
    #[arg(long)]
    replacement_map: Option<PathBuf>,
    #[arg(long)]
    json: Option<PathBuf>,
    #[arg(long)]
    git_diff: Option<sdk::DiffBase>,
    /// Also replace in files Git does not track, passing over what is no regular file: a device,
    /// a directory, or a link to a directory or to nothing
    // llmlint: ignore[invalid_states_unrepresentable] A clap switch is a bool by nature; run_replace turns it into sdk::Untracked at this boundary.
    #[arg(long, requires = "git_diff")]
    include_untracked: bool,
    #[arg(long)]
    known_values: Vec<PathBuf>,
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
    /// With `--format json`, also print each replacement, the real value it replaced included
    // llmlint: ignore[invalid_states_unrepresentable] A clap switch is a bool by nature; run_replace refuses it beside text output before anything runs.
    #[arg(long)]
    list_replacements: bool,
}

/// Line and column of `start` in the text a finding was read from, both from 1.
fn position(text: &str, start: usize, first_line: Option<usize>) -> (usize, usize) {
    let prefix: String = text.chars().take(start).collect();
    let line = first_line.unwrap_or(1) + prefix.chars().filter(|c| *c == '\n').count();
    let column = prefix
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count()
        + 1;
    (line, column)
}

fn run_replace(
    root: &std::path::Path,
    cwd: &std::path::Path,
    settings: &sdk::Settings,
    replace: Replace,
) -> Result<i32> {
    anyhow::ensure!(
        !replace.list_replacements || matches!(replace.format, Format::Json),
        "--list-replacements needs --format json"
    );
    let result = sdk::replace(
        root,
        settings,
        &sdk::ReplaceOptions {
            workflow: cwd.join(replace.workflow),
            replacement_map: replace.replacement_map.map(|p| cwd.join(p)),
            known_values: replace.known_values.iter().map(|p| cwd.join(p)).collect(),
            input: match (replace.json, replace.git_diff) {
                (Some(json), _) if json.as_os_str() == "-" => sdk::ReplaceInput::Json(json),
                (Some(json), _) => sdk::ReplaceInput::Json(cwd.join(json)),
                (None, Some(base)) => sdk::ReplaceInput::GitDiff {
                    base,
                    untracked: if replace.include_untracked {
                        sdk::Untracked::Included
                    } else {
                        sdk::Untracked::Skipped
                    },
                },
                (None, None) => {
                    sdk::ReplaceInput::Paths(replace.paths.iter().map(|p| cwd.join(p)).collect())
                }
            },
        },
    )?;
    if replace.list_replacements {
        for replacement in &result.replacements {
            println!("{}", json!({"replacement": replacement}));
        }
    }
    for remaining in &result.findings {
        let finding = &remaining.finding;
        match replace.format {
            Format::Json => println!("{}", serde_json::to_string(remaining)?),
            Format::Text => {
                let text = std::fs::read_to_string(root.join(&finding.source)).unwrap_or_default();
                let (line, column) = position(&text, finding.start, None);
                println!(
                    "{}:{line}:{column} {} {} {} ({})",
                    finding.source,
                    finding.label,
                    finding.plugin,
                    serde_json::to_string(&finding.value)?,
                    remaining.message()
                );
            }
        }
    }
    match replace.format {
        Format::Json => println!(
            "{}",
            json!({"summary": {"findings": result.findings.len(), "sources": result.sources, "replaced": result.replaced, "changed": result.changed}})
        ),
        Format::Text => println!(
            "{} replacement(s) in {} file(s); {} finding(s) left in {} source(s)",
            result.replaced,
            result.changed.len(),
            result.findings.len(),
            result.sources
        ),
    }
    Ok(result.exit_code())
}

fn run(cli: Cli) -> Result<i32> {
    let cwd = std::env::current_dir()?;
    let root = sdk::repository_root(&cwd)?;
    if let Command::Review { command } = cli.command {
        return review::run(&root, &cwd, command);
    }
    let settings = sdk::config_show(
        &root,
        &serde_json::from_value(serde_json::to_value(cli.settings.values())?)?,
    )?;
    match cli.command {
        Command::Replace(replace) => return run_replace(&root, &cwd, &settings, replace),
        // Handled above: a review reads no setting.
        Command::Review { .. } => {}
        Command::Fakes { replacement_map } => {
            for fake in sdk::fakes(&root, &cwd.join(replacement_map))? {
                println!("{fake}");
            }
        }
        Command::Schema => println!("{}", serde_json::to_string_pretty(&sdk::schema())?),
        Command::Config {
            command: ConfigCommand::Show,
        } => println!("{}", serde_json::to_string_pretty(&settings)?),
        Command::Workflow {
            command: WorkflowCommand::Validate { path },
        } => {
            sdk::workflow_validate(&root, &settings, &path)?;
        }
        Command::Ignores {
            command: IgnoresCommand::Sync { replacement_map },
        } => {
            sdk::ignores_sync(&root, &settings, &replacement_map)?;
        }
        Command::Plugins { command } => {
            let statuses = match command {
                PluginsCommand::Install { names } => sdk::plugins_install(
                    &root,
                    &settings,
                    &names.into_iter().map(String::from).collect::<Vec<_>>(),
                )?,
                PluginsCommand::List => sdk::plugins_list(&root, &settings)?,
                PluginsCommand::Check => sdk::plugins_check(&root, &settings)?,
            };
            for status in statuses {
                println!("{}", serde_json::to_string(&status)?);
            }
        }
        Command::Scan(scan) => {
            let mut stdin = None;
            if matches!(scan.json, Some(JsonInput::Stdin))
                || (scan.paths.is_empty()
                    && scan.git_diff.is_none()
                    && scan.json.is_none()
                    && !std::io::stdin().is_terminal())
            {
                let mut text = String::new();
                std::io::stdin().read_to_string(&mut text)?;
                stdin = Some(text);
            }
            let paths = scan.paths.iter().map(|p| cwd.join(p)).collect();
            let inputs = sdk::read_inputs(
                &root,
                &sdk::InputOptions {
                    paths,
                    git_diff: scan.git_diff,
                    json: scan.json.map(|input| match input {
                        JsonInput::Stdin => "-".into(),
                        JsonInput::File(path) => cwd.join(path),
                    }),
                    stdin,
                },
            )?;
            let result = sdk::scan(
                &root,
                &settings,
                &inputs,
                &sdk::ScanOptions {
                    workflow: scan.workflow,
                    known_values: scan.known_values,
                    replacement_maps: scan.replacement_map,
                },
            )?;
            if scan.emit.is_some() {
                let values: BTreeSet<_> = result.findings.iter().map(|f| &f.value).collect();
                for value in values {
                    println!("{value}");
                }
            } else {
                for finding in &result.findings {
                    match scan.format {
                        Format::Json => println!("{}", serde_json::to_string(finding)?),
                        Format::Text => {
                            let input = inputs
                                .iter()
                                .find(|i| finding.source == i.source && i.line == finding.line);
                            let (line, col) = position(
                                input.map(|i| i.text.as_str()).unwrap_or_default(),
                                finding.start,
                                finding.line,
                            );
                            println!(
                                "{}:{line}:{col} {} {} {}",
                                finding.source,
                                finding.label,
                                finding.plugin,
                                serde_json::to_string(&finding.value)?
                            );
                        }
                    }
                }
                match scan.format {
                    Format::Json => println!(
                        "{}",
                        json!({"summary": {"findings": result.findings.len(), "sources": result.sources}})
                    ),
                    Format::Text => println!(
                        "{} finding(s) in {} source(s)",
                        result.findings.len(),
                        result.sources
                    ),
                }
            }
            return Ok(result.exit_code());
        }
    }
    Ok(0)
}
fn main() {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = if error.use_stderr() { 2 } else { 0 };
            let _ = error.print();
            std::process::exit(code);
        }
    };
    match run(cli) {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("{error:#}");
            std::process::exit(2);
        }
    }
}
