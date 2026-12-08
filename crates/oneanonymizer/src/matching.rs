//! Normalized matching keeps original character coordinates through transformations.
use crate::{Finding, Input};
use anyhow::{Result, ensure};
use jiff::civil::Date;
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
        source: input.source.as_str().into_owned(),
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
    if let Some(date) = formats.iter().find_map(|f| Date::strptime(f, value).ok()) {
        let month = date.strftime("%B").to_string();
        let short = date.strftime("%b").to_string();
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
            date.strftime("%Y%m%d").to_string(),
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
struct RawPatterns {
    #[serde(default)]
    values: Vec<RawLiteral>,
    #[serde(default)]
    regexes: Vec<RawPattern>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLiteral {
    value: String,
    label: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPattern {
    regex: String,
    label: String,
}

struct LiteralValue(String);
impl LiteralValue {
    fn parse(value: String) -> Result<Self> {
        ensure!(!normalized(&value).is_empty(), "empty literal");
        Ok(Self(value))
    }
}
struct Label(String);
impl Label {
    fn parse(label: String) -> Result<Self> {
        ensure!(!label.is_empty(), "empty pattern label");
        Ok(Self(label))
    }
}
struct Literal {
    value: LiteralValue,
    label: Label,
}
struct Pattern {
    regex: Regex,
    label: Label,
}
pub(crate) struct Patterns {
    values: Vec<Literal>,
    regexes: Vec<Pattern>,
}
impl Patterns {
    pub(crate) fn parse(
        settings: &std::collections::BTreeMap<String, serde_json::Value>,
    ) -> Result<Self> {
        let raw: RawPatterns = serde_json::from_value(serde_json::to_value(settings)?)?;
        Ok(Self {
            values: raw
                .values
                .into_iter()
                .map(|v| {
                    Ok(Literal {
                        value: LiteralValue::parse(v.value)?,
                        label: Label::parse(v.label)?,
                    })
                })
                .collect::<Result<_>>()?,
            regexes: raw
                .regexes
                .into_iter()
                .map(|v| {
                    Ok(Pattern {
                        regex: Regex::new(&v.regex)?,
                        label: Label::parse(v.label)?,
                    })
                })
                .collect::<Result<_>>()?,
        })
    }
    pub(crate) fn detect(&self, input: &Input) -> Result<Vec<Finding>> {
        let mut findings = Vec::new();
        for literal in &self.values {
            findings.extend(literal_hits(
                input,
                &literal.value.0,
                &literal.label.0,
                "patterns",
            )?);
        }
        for pattern in &self.regexes {
            findings.extend(regex_hits(
                input,
                &pattern.regex,
                &pattern.label.0,
                "patterns",
            ));
        }
        Ok(findings)
    }
}
