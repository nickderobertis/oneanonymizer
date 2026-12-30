//! Normalized matching keeps original character coordinates through transformations.
use crate::{
    Finding, Input, PluginName,
    domain::Label,
    words::{self, Placement},
    workflow::Origin,
};
use anyhow::{Context, Result, ensure};
use jiff::civil::Date;
use regex::Regex;
use serde::Deserialize;
use unicode_normalization::{
    UnicodeNormalization,
    char::{canonical_combining_class, compose, decompose_compatible},
};

pub(crate) fn normalized(text: &str) -> String {
    text.nfkc()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

struct NormalizedCharacter {
    value: char,
    source: std::ops::Range<usize>,
}

fn normalized_characters(text: &str) -> Vec<NormalizedCharacter> {
    let mut decomposed = Vec::new();
    for (index, value) in text.chars().enumerate() {
        decompose_compatible(value, |value| {
            decomposed.push(NormalizedCharacter {
                value,
                source: index..index + 1,
            })
        });
    }
    // Preserve provenance through NFKC ordering and composition, including combining sequences.
    let mut marks_start = 0;
    for index in 0..decomposed.len() {
        if canonical_combining_class(decomposed[index].value) == 0 {
            decomposed[marks_start..index].sort_by_key(|ch| canonical_combining_class(ch.value));
            marks_start = index + 1;
        }
    }
    decomposed[marks_start..].sort_by_key(|ch| canonical_combining_class(ch.value));
    let mut result: Vec<NormalizedCharacter> = Vec::new();
    let mut starter: Option<usize> = None;
    let mut last_class = 0;
    for ch in decomposed {
        let class = canonical_combining_class(ch.value);
        if let Some(index) = starter
            && (last_class == 0 || last_class < class)
            && let Some(value) = compose(result[index].value, ch.value)
        {
            result[index].value = value;
            result[index].source.start = result[index].source.start.min(ch.source.start);
            result[index].source.end = result[index].source.end.max(ch.source.end);
            continue;
        }
        if class == 0 {
            starter = Some(result.len());
        }
        last_class = class;
        result.push(ch);
    }
    result
}

fn mapped(text: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let mut result = String::new();
    let mut positions = Vec::new();
    let mut whitespace = false;
    for ch in normalized_characters(text) {
        for value in ch.value.to_lowercase() {
            if value.is_whitespace() {
                if !whitespace {
                    result.push(' ');
                    positions.push(ch.source.clone());
                }
                whitespace = true;
            } else {
                result.push(value);
                positions.extend(std::iter::repeat_n(ch.source.clone(), value.len_utf8()));
                whitespace = false;
            }
        }
    }
    (result, positions)
}

pub(crate) fn finding(
    input: &Input,
    start: usize,
    end: usize,
    label: &Label,
    plugin: &PluginName,
    score: f64,
) -> Finding {
    Finding {
        source: input.source.as_str().into_owned(),
        start,
        end,
        label: label.as_ref().into(),
        plugin: plugin.as_ref().into(),
        score,
        value: input.text.chars().skip(start).take(end - start).collect(),
        line: input.line,
    }
}

/// The finding of the bytes `range` of `input`, certain.
pub(crate) fn finding_at(
    input: &Input,
    range: std::ops::Range<usize>,
    label: &Label,
    plugin: &PluginName,
) -> Finding {
    finding(
        input,
        input.text[..range.start].chars().count(),
        input.text[..range.end].chars().count(),
        label,
        plugin,
        1.0,
    )
}

/// Each match of `regex`, or only what its group named `value` captures when it has one.
fn regex_hits(input: &Input, regex: &Regex, label: &Label, plugin: &PluginName) -> Vec<Finding> {
    let grouped = regex.capture_names().any(|name| name == Some("value"));
    regex
        .captures_iter(&input.text)
        .filter_map(|c| if grouped { c.name("value") } else { c.get(0) })
        .filter(|m| !grouped || !m.is_empty())
        .map(|m| finding_at(input, m.range(), label, plugin))
        .collect()
}

/// A text normalized once, with each normalized byte's place in the original.
pub(crate) struct NormalizedText {
    text: String,
    positions: Vec<std::ops::Range<usize>>,
    /// The byte each character of the original starts at, and its length, read on first use.
    bytes: std::cell::OnceCell<Vec<usize>>,
}
impl NormalizedText {
    pub(crate) fn of(text: &str) -> Self {
        let (text, positions) = mapped(text);
        Self {
            text,
            positions,
            bytes: std::cell::OnceCell::new(),
        }
    }
    /// Whether the characters `range` of `original`, the text this normalizes, stand alone.
    fn stands_alone(&self, original: &str, range: &std::ops::Range<usize>) -> bool {
        let bytes = self.bytes.get_or_init(|| {
            let starts = original.char_indices().map(|(at, _)| at);
            starts.chain([original.len()]).collect()
        });
        words::stands_alone(original, &(bytes[range.start]..bytes[range.end]))
    }
}

/// One blocked value compiled once: its normalized form and every written variant.
pub(crate) struct ValueMatcher {
    placement: Placement,
    key: String,
    variants: Vec<Regex>,
    parts: Vec<ValueMatcher>,
}
impl ValueMatcher {
    pub(crate) fn new(value: &str, placement: Placement) -> Result<Self> {
        let key = normalized(value);
        ensure!(!key.is_empty(), "blocked values must not be empty");
        let mut variants = Vec::new();
        let mut parts = Vec::new();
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
            variants.push(Regex::new(&pattern)?);
        }
        let words = value.split_whitespace().collect::<Vec<_>>();
        if words.len() == 2 && words.iter().all(|w| w.chars().all(char::is_alphabetic)) {
            variants.push(Regex::new(&format!(
                r"(?i){}\s*,?\s+{}",
                regex::escape(words[1]),
                regex::escape(words[0])
            ))?);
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
            variants.push(Regex::new(&pattern)?);
            for variant in [
                format!("{:02}/{:02}/{}", date.day(), date.month(), date.year()),
                date.strftime("%Y%m%d").to_string(),
            ] {
                variants.push(Regex::new(&regex::escape(&variant))?);
            }
        }
        if value.chars().next().is_some_and(|c| c.is_ascii_digit())
            && let Some((street, _)) = value.split_once(',')
        {
            parts.push(Self::new(street, placement)?);
        }
        if value.lines().count() > 1 {
            parts.push(Self::new(value.lines().next().unwrap_or(value), placement)?);
        }
        Ok(Self {
            placement,
            key,
            variants,
            parts,
        })
    }

    fn collect(
        &self,
        input: &Input,
        text: &NormalizedText,
        label: &Label,
        plugin: &PluginName,
        findings: &mut Vec<Finding>,
    ) -> Result<()> {
        let first = self.key.chars().next().map_or(1, char::len_utf8);
        let mut from = 0;
        while let Some(at) = text.text[from..].find(&self.key) {
            let start = from + at;
            let spans = &text.positions[start..start + self.key.len()];
            let source = spans
                .iter()
                .map(|span| span.start)
                .min()
                .context("normalized match has no source")?
                ..spans
                    .iter()
                    .map(|span| span.end)
                    .max()
                    .context("normalized match has no source")?;
            if self.placement == Placement::WholeWords && !text.stands_alone(&input.text, &source) {
                // The next occurrence may start within this one.
                from = start + first;
                continue;
            }
            from = start + self.key.len();
            findings.push(finding(input, source.start, source.end, label, plugin, 1.0));
        }
        for variant in &self.variants {
            match self.placement {
                Placement::Anywhere => findings.extend(regex_hits(input, variant, label, plugin)),
                Placement::WholeWords => {
                    let alone = words::standing_alone(&input.text, |from| {
                        variant
                            .find_at(&input.text, from)
                            .map(|found| found.range())
                    });
                    findings.extend(
                        alone
                            .into_iter()
                            .map(|found| finding_at(input, found, label, plugin)),
                    );
                }
            }
        }
        for part in &self.parts {
            part.collect(input, text, label, plugin, findings)?;
        }
        Ok(())
    }

    /// Every place `input` holds this value, `text` being `input`'s normalization.
    pub(crate) fn hits(
        &self,
        input: &Input,
        text: &NormalizedText,
        label: &Label,
        plugin: &PluginName,
    ) -> Result<Vec<Finding>> {
        let mut findings = Vec::new();
        self.collect(input, text, label, plugin, &mut findings)?;
        findings.sort_by_key(|f| (f.start, f.end));
        findings.dedup_by_key(|f| (f.start, f.end));
        Ok(findings)
    }
}

pub(crate) fn normalized_value_hits(
    input: &Input,
    value: &str,
    label: &Label,
    plugin: &PluginName,
) -> Result<Vec<Finding>> {
    ValueMatcher::new(value, Placement::Anywhere)?.hits(
        input,
        &NormalizedText::of(&input.text),
        label,
        plugin,
    )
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
#[serde(try_from = "String")]
struct LiteralValue(String);
impl TryFrom<String> for LiteralValue {
    type Error = anyhow::Error;
    fn try_from(value: String) -> Result<Self> {
        ensure!(!normalized(&value).is_empty(), "empty literal");
        Ok(Self(value))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Literal {
    value: LiteralValue,
    label: Label,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pattern {
    #[serde(deserialize_with = "read_regex")]
    regex: Regex,
    label: Label,
}
fn read_regex<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Regex, D::Error> {
    Regex::new(&String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
}
impl Patterns {
    pub(crate) fn parse(
        settings: &std::collections::BTreeMap<String, serde_json::Value>,
    ) -> Result<Self> {
        Ok(serde_json::from_value(serde_json::to_value(settings)?)?)
    }
    /// Each finding, a literal being a value the workflow names as real.
    pub(crate) fn detect(&self, input: &Input) -> Result<Vec<(Finding, Origin)>> {
        let mut findings = Vec::new();
        for literal in &self.values {
            findings.extend(
                normalized_value_hits(
                    input,
                    &literal.value.0,
                    &literal.label,
                    &"patterns".parse()?,
                )?
                .into_iter()
                .map(|f| (f, Origin::Declared)),
            );
        }
        for pattern in &self.regexes {
            findings.extend(
                regex_hits(input, &pattern.regex, &pattern.label, &"patterns".parse()?)
                    .into_iter()
                    .map(|f| (f, Origin::Detected)),
            );
        }
        Ok(findings)
    }
}
