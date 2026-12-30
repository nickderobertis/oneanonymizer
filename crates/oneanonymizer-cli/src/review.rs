//! The `review` commands: what they take, print and exit with.
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use oneanonymizer as sdk;
use std::{
    io::Write,
    num::NonZeroUsize,
    path::{Path, PathBuf},
};

#[derive(Subcommand)]
pub enum ReviewCommand {
    /// Divide the text a range holds into portions, or add what is new to a record
    Start(Start),
    /// Print the first unread portion, or nothing when every one is read
    Next {
        #[arg(long)]
        record: PathBuf,
        #[arg(long)]
        part: Option<NonZeroUsize>,
    },
    /// Mark a portion read, given all of its check words
    Done {
        #[arg(long)]
        record: PathBuf,
        #[arg(long)]
        portion: sdk::PortionId,
        /// Every check word the portion shows, in order, separated by spaces
        #[arg(long)]
        words: String,
        /// JSON objects, one a line, each with a value, its label and its place
        #[arg(long)]
        findings: Option<PathBuf>,
    },
    /// Compare what a range holds with what was read: exits 0, 3 when some is unread, or 4 when a record lacks some
    Check(Check),
    /// Print the findings of a record, one JSON object a line
    Findings {
        #[arg(long)]
        record: PathBuf,
    },
}

#[derive(Args)]
pub struct Start {
    #[arg(long, value_name = "BASE..HEAD")]
    git_range: sdk::GitRange,
    #[arg(long)]
    record: PathBuf,
    /// How many parts of about the same size to divide the portions into [default: 1]
    #[arg(long)]
    parts: Option<NonZeroUsize>,
    /// The most a portion prints, in tokens of four characters [default: 6000]
    #[arg(long, value_name = "TOKENS")]
    portion_size: Option<sdk::PortionSize>,
    /// Also print what the time went to, on standard error
    // llmlint: ignore[invalid_states_unrepresentable] A clap switch is a bool by nature, read once where the times are printed.
    #[arg(long)]
    timings: bool,
}

#[derive(Args)]
pub struct Check {
    /// Repeat it for several records; with --part, the first decides what the part is
    #[arg(long, required = true)]
    record: Vec<PathBuf>,
    #[arg(long)]
    part: Option<NonZeroUsize>,
    /// The range to check, in place of the records' own
    #[arg(long, value_name = "BASE..HEAD")]
    git_range: Option<sdk::GitRange>,
}

fn findings(path: &Path) -> Result<Vec<sdk::ReviewFinding>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let findings = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(serde_json::from_str)
        .collect::<std::result::Result<Vec<sdk::ReviewFinding>, _>>()
        .with_context(|| {
            format!(
                "{} is not JSON objects, one a line, each with a value, label and place",
                path.display()
            )
        })?;
    ensure!(
        findings
            .iter()
            .all(|found| ![&found.value, &found.label, &found.place]
                .iter()
                .any(|field| field.trim().is_empty())),
        "{} has a finding without a value, a label or a place",
        path.display()
    );
    Ok(findings)
}

fn describe(place: &sdk::ReviewPlace) -> String {
    let commit = &place.commit;
    match &place.text {
        sdk::ReviewText::Message => format!("the message of commit {commit}"),
        sdk::ReviewText::Path(path) => format!("the path {path}, commit {commit}"),
        sdk::ReviewText::Lines(path, runs) => {
            let lines: Vec<String> = runs
                .iter()
                .map(|(first, last)| {
                    if first == last {
                        first.to_string()
                    } else {
                        format!("{first}-{last}")
                    }
                })
                .collect();
            format!("{path}, commit {commit}, lines {}", lines.join(" "))
        }
    }
}

pub fn run(root: &Path, cwd: &Path, command: ReviewCommand) -> Result<i32> {
    let mut out = std::io::stdout().lock();
    match command {
        ReviewCommand::Start(start) => {
            let started = sdk::review_start(
                root,
                &sdk::ReviewStart {
                    git_range: start.git_range,
                    record: cwd.join(start.record),
                    parts: start.parts,
                    portion_size: start.portion_size,
                },
            )?;
            for (number, part) in (1..).zip(&started.parts) {
                writeln!(
                    out,
                    "part {number}: {} portion(s), {} unread, about {} tokens",
                    part.portions, part.unread, part.tokens
                )?;
            }
            writeln!(
                out,
                "{} file(s) not text, content not listed",
                started.not_text
            )?;
            if start.timings {
                for (phase, took) in &started.phases {
                    eprintln!("{phase}: {:.2} s", took.as_secs_f64());
                }
            }
        }
        ReviewCommand::Next { record, part } => {
            match sdk::review_next(root, &cwd.join(record), part)? {
                Some(portion) => out.write_all(portion.as_bytes())?,
                None => eprintln!("every portion is read"),
            }
        }
        ReviewCommand::Done {
            record,
            portion,
            words,
            findings: found,
        } => {
            let found = match found {
                Some(path) => findings(&cwd.join(path))?,
                None => Vec::new(),
            };
            sdk::review_done(&cwd.join(record), &portion, &words, found)?;
        }
        ReviewCommand::Check(check) => {
            let verdict = sdk::review_check(
                root,
                &sdk::ReviewCheck {
                    records: check.record.iter().map(|path| cwd.join(path)).collect(),
                    part: check.part,
                    git_range: check.git_range,
                },
            )?;
            for place in &verdict.unread {
                writeln!(out, "unread: {}", describe(place))?;
            }
            for place in &verdict.not_covered {
                writeln!(out, "not covered: {}", describe(place))?;
            }
            for (path, commit) in &verdict.not_text {
                writeln!(out, "not text, content not read: {path}, commit {commit}")?;
            }
            writeln!(
                out,
                "{} text(s) unread, {} not covered, {} file(s) not text",
                verdict.unread.len(),
                verdict.not_covered.len(),
                verdict.not_text.len()
            )?;
            return Ok(verdict.exit_code());
        }
        ReviewCommand::Findings { record } => {
            for finding in sdk::review_findings(&cwd.join(record))? {
                writeln!(out, "{}", serde_json::to_string(&finding)?)?;
            }
        }
    }
    Ok(0)
}
