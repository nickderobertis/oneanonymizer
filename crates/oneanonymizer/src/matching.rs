//! Normalized matching keeps original character coordinates through transformations.
use crate::{Finding, Input};
use anyhow::{Result, ensure};
use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

pub(crate) fn normalized(text: &str) -> String {
    text.nfkc()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn mapped(text: &str) -> (String, Vec<usize>) {
    let mut result = String::new();
    let mut positions = Vec::new();
    let mut whitespace = false;
    for (index, ch) in text.chars().enumerate() {
        if ch.is_whitespace() {
            if !whitespace {
                result.push(' ');
                positions.push(index);
            }
            whitespace = true;
        } else {
            for c in ch.to_string().nfkc().flat_map(char::to_lowercase) {
                result.push(c);
                positions.extend(std::iter::repeat_n(index, c.len_utf8()));
            }
            whitespace = false;
        }
    }
    (result, positions)
}

pub(crate) fn finding(
    input: &Input,
    start: usize,
    end: usize,
    label: &str,
    plugin: &str,
    score: f64,
) -> Finding {
    Finding {
        source: input.source.clone(),
        start,
        end,
        label: label.into(),
        plugin: plugin.into(),
        score,
        value: input.text.chars().skip(start).take(end - start).collect(),
        line: input.line,
    }
}

fn regex_hits(input: &Input, regex: &Regex, label: &str, plugin: &str) -> Vec<Finding> {
    regex
        .find_iter(&input.text)
        .map(|m| {
            finding(
                input,
                input.text[..m.start()].chars().count(),
                input.text[..m.end()].chars().count(),
                label,
                plugin,
                1.0,
            )
        })
        .collect()
}

pub(crate) fn literal_hits(
    input: &Input,
    value: &str,
    label: &str,
    plugin: &str,
) -> Result<Vec<Finding>> {
    let key = normalized(value);
    ensure!(!key.is_empty(), "blocked values must not be empty");
    let (text, positions) = mapped(&input.text);
    let mut findings = Vec::new();
    for (start, _) in text.match_indices(&key) {
        let end = start + key.len();
        findings.push(finding(
            input,
            positions[start],
            positions[end - 1] + 1,
            label,
            plugin,
            1.0,
        ));
    }
    let digits: String = value.chars().filter(char::is_ascii_digit).collect();
    if digits.len() >= 7
        && value
            .chars()
            .all(|c| c.is_ascii_digit() || !c.is_alphanumeric())
    {
        let pattern = digits
            .chars()
            .map(|c| regex::escape(&c.to_string()))
            .collect::<Vec<_>>()
            .join(r"[^\p{L}\p{N}]*");
        findings.extend(regex_hits(input, &Regex::new(&pattern)?, label, plugin));
    }
    let words = value.split_whitespace().collect::<Vec<_>>();
    if words.len() == 2 && words.iter().all(|w| w.chars().all(char::is_alphabetic)) {
        let regex = Regex::new(&format!(
            r"(?i){}\s*,?\s+{}",
            regex::escape(words[1]),
            regex::escape(words[0])
        ))?;
        findings.extend(regex_hits(input, &regex, label, plugin));
    }
    let formats = [
        "%Y-%m-%d",
        "%m/%d/%Y",
        "%m-%d-%Y",
        "%B %d, %Y",
        "%b %d, %Y",
        "%d %B %Y",
        "%B %d %Y",
    ];
    if let Some(date) = formats
        .iter()
        .find_map(|f| NaiveDate::parse_from_str(value, f).ok())
    {
        let month = date.format("%B").to_string();
        let short = date.format("%b").to_string();
        let pattern = format!(
            r"(?i)(?:0?{}[/-]0?{}[/-]{}|{}-{:02}-{:02}|(?:{}|{}\.?)\s+0?{}(?:st|nd|rd|th)?,?\s+{}|0?{}\s+(?:{}|{}\.?)\s+{})",
            date.month(),
            date.day(),
            date.year(),
            date.year(),
            date.month(),
            date.day(),
            month,
            short,
            date.day(),
            date.year(),
            date.day(),
            month,
            short,
            date.year()
        );
        findings.extend(regex_hits(input, &Regex::new(&pattern)?, label, plugin));
        for variant in [
            format!("{:02}/{:02}/{}", date.day(), date.month(), date.year()),
            date.format("%Y%m%d").to_string(),
        ] {
            findings.extend(regex_hits(
                input,
                &Regex::new(&regex::escape(&variant))?,
                label,
                plugin,
            ));
        }
    }
    if value.chars().next().is_some_and(|c| c.is_ascii_digit())
        && let Some((street, _)) = value.split_once(',')
    {
        findings.extend(literal_hits(input, street, label, plugin)?);
    }
    if value.lines().count() > 1 {
        findings.extend(literal_hits(
            input,
            value.lines().next().unwrap_or(value),
            label,
            plugin,
        )?);
    }
    findings.sort_by_key(|f| (f.start, f.end));
    findings.dedup_by_key(|f| (f.start, f.end));
    Ok(findings)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Patterns {
    #[serde(default)]
    values: Vec<Literal>,
    #[serde(default)]
    regexes: Vec<Pattern>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Literal {
    value: String,
    label: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pattern {
    regex: String,
    label: String,
}

impl Patterns {
    pub(crate) fn parse(
        settings: &std::collections::BTreeMap<String, serde_json::Value>,
    ) -> Result<Self> {
        let patterns: Self = serde_json::from_value(serde_json::to_value(settings)?)?;
        for pattern in &patterns.regexes {
            Regex::new(&pattern.regex)?;
            ensure!(!pattern.label.is_empty(), "empty pattern label");
        }
        for literal in &patterns.values {
            ensure!(
                !normalized(&literal.value).is_empty() && !literal.label.is_empty(),
                "empty literal or label"
            );
        }
        Ok(patterns)
    }
    pub(crate) fn detect(&self, input: &Input) -> Result<Vec<Finding>> {
        let mut findings = Vec::new();
        for literal in &self.values {
            findings.extend(literal_hits(
                input,
                &literal.value,
                &literal.label,
                "patterns",
            )?);
        }
        for pattern in &self.regexes {
            findings.extend(regex_hits(
                input,
                &Regex::new(&pattern.regex)?,
                &pattern.label,
                "patterns",
            ));
        }
        Ok(findings)
    }
}
