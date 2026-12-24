//! Where each scalar of a JSON or YAML document sits, so values are found by path and
//! rewritten without touching a byte around them.
use anyhow::{Context, Result, bail};
use std::{collections::HashSet, ops::Range};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Json,
    Yaml,
}
impl Format {
    pub(crate) fn of(path: &std::path::Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "json" => Some(Self::Json),
            "yaml" | "yml" => Some(Self::Yaml),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    /// Unquoted: a YAML plain scalar, or a JSON number, boolean or null.
    Plain {
        context: Nesting,
    },
    SingleQuoted,
    DoubleQuoted,
    Block,
}
/// Where a scalar sits: inside `{}` or `[]`, where `,` and brackets end it, or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Nesting {
    Flow,
    Block,
}

/// One scalar: its path, the characters of its written content (inside any quotes) and of
/// its whole token, and how it is written.
#[derive(Debug, Clone)]
pub(crate) struct Scalar {
    pub(crate) path: Vec<String>,
    pub(crate) content: Range<usize>,
    pub(crate) token: Range<usize>,
    pub(crate) style: Style,
    pub(crate) role: Role,
}
/// Whether a scalar names a mapping entry or is a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Key,
    Value,
}
impl Role {
    fn of(key: bool) -> Self {
        if key { Self::Key } else { Self::Value }
    }
}

pub(crate) fn scalars(format: Format, text: &str) -> Result<Vec<Scalar>> {
    match format {
        Format::Json => {
            crate::strict_json::parse(text).context("invalid JSON document")?;
            json(text)
        }
        Format::Yaml => yaml(text),
    }
}

/// Where `text` writes each mapping key that is a lowercase identifier, such as `vars`: a
/// lowercase ASCII letter, then only those, digits and underscores.
pub(crate) fn identifier_keys(format: Format, text: &str) -> Result<HashSet<Range<usize>>> {
    let chars: Vec<char> = text.chars().collect();
    let identifier = |span: &Range<usize>| {
        let key = &chars[span.clone()];
        key.first().is_some_and(char::is_ascii_lowercase)
            && key.iter().all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_'))
    };
    Ok(scalars(format, text)?
        .into_iter()
        .filter(|s| s.role == Role::Key && identifier(&s.content))
        .map(|s| s.content)
        .collect())
}

/// The document still parses: a rewrite that broke it is an error, never a written file.
pub(crate) fn check(format: Format, text: &str) -> Result<()> {
    match format {
        Format::Json => {
            crate::strict_json::parse(text)?;
        }
        Format::Yaml => {
            for event in granit_parser::Parser::new_from_str(text) {
                event?;
            }
        }
    }
    Ok(())
}

enum Container {
    Object { key: Option<String> },
    Array { index: usize },
}
impl Container {
    fn segment(&self) -> String {
        match self {
            Self::Object { key } => key.clone().unwrap_or_default(),
            Self::Array { index } => index.to_string(),
        }
    }
}
fn path_of(stack: &[Container]) -> Vec<String> {
    stack.iter().map(Container::segment).collect()
}
fn advance(stack: &mut [Container]) {
    match stack.last_mut() {
        Some(Container::Object { key }) => *key = None,
        Some(Container::Array { index }) => *index += 1,
        None => {}
    }
}

fn json(text: &str) -> Result<Vec<Scalar>> {
    let chars: Vec<char> = text.chars().collect();
    let mut result = Vec::new();
    let mut stack: Vec<Container> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '{' => {
                stack.push(Container::Object { key: None });
                i += 1;
            }
            '[' => {
                stack.push(Container::Array { index: 0 });
                i += 1;
            }
            '}' | ']' => {
                stack.pop();
                advance(&mut stack);
                i += 1;
            }
            '"' => {
                let start = i;
                i += 1;
                while chars.get(i).context("unterminated JSON string")? != &'"' {
                    i += if chars[i] == '\\' { 2 } else { 1 };
                }
                i += 1;
                let raw: String = chars[start..i].iter().collect();
                let key = matches!(stack.last(), Some(Container::Object { key: None }));
                if key {
                    let decoded: String = serde_json::from_str(&raw)?;
                    if let Some(Container::Object { key }) = stack.last_mut() {
                        *key = Some(decoded);
                    }
                }
                result.push(Scalar {
                    path: path_of(&stack),
                    content: start + 1..i - 1,
                    token: start..i,
                    style: Style::DoubleQuoted,
                    role: Role::of(key),
                });
                if !key {
                    advance(&mut stack);
                }
            }
            c if c == '-' || c.is_ascii_alphanumeric() => {
                let start = i;
                while chars
                    .get(i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || "+-.".contains(*c))
                {
                    i += 1;
                }
                result.push(Scalar {
                    path: path_of(&stack),
                    content: start..i,
                    token: start..i,
                    style: Style::Plain {
                        context: Nesting::Flow,
                    },
                    role: Role::Value,
                });
                advance(&mut stack);
            }
            _ => i += 1,
        }
    }
    Ok(result)
}

fn yaml(text: &str) -> Result<Vec<Scalar>> {
    use granit_parser::{Event, ScalarStyle, StructureStyle};
    let mut result = Vec::new();
    let mut stack: Vec<(Container, Nesting)> = Vec::new();
    let path = |stack: &[(Container, Nesting)]| -> Vec<String> {
        stack.iter().map(|(c, _)| c.segment()).collect()
    };
    let step = |stack: &mut Vec<(Container, Nesting)>| match stack.last_mut() {
        Some((Container::Object { key }, _)) => *key = None,
        Some((Container::Array { index }, _)) => *index += 1,
        None => {}
    };
    for event in granit_parser::Parser::new_from_str(text) {
        let (event, span) = event.context("invalid YAML document")?;
        let context = stack.last().map_or(Nesting::Block, |(_, context)| *context);
        match event {
            Event::Scalar { value, style, .. } => {
                let token = span.start.index()..span.end.index();
                let (style, content) = match style {
                    ScalarStyle::Plain { implicit: true, .. } => {
                        step(&mut stack);
                        continue;
                    }
                    ScalarStyle::Plain { .. } => (Style::Plain { context }, token.clone()),
                    ScalarStyle::SingleQuoted { .. } => {
                        (Style::SingleQuoted, token.start + 1..token.end - 1)
                    }
                    ScalarStyle::DoubleQuoted { .. } => {
                        (Style::DoubleQuoted, token.start + 1..token.end - 1)
                    }
                    _ => (Style::Block, token.clone()),
                };
                let key = matches!(stack.last(), Some((Container::Object { key: None }, _)));
                if key && let Some((Container::Object { key }, _)) = stack.last_mut() {
                    *key = Some(value.into_owned());
                }
                result.push(Scalar {
                    path: path(&stack),
                    content,
                    token,
                    style,
                    role: Role::of(key),
                });
                if !key {
                    step(&mut stack);
                }
            }
            Event::MappingStart { style, .. } | Event::SequenceStart { style, .. } => {
                let container = if matches!(event, Event::MappingStart { .. }) {
                    Container::Object { key: None }
                } else {
                    Container::Array { index: 0 }
                };
                if matches!(stack.last(), Some((Container::Object { key: None }, _))) {
                    bail!("YAML mappings and sequences as keys are not supported");
                }
                let inner = if matches!(style, StructureStyle::Flow) {
                    Nesting::Flow
                } else {
                    context
                };
                stack.push((container, inner));
            }
            Event::MappingEnd { .. } | Event::SequenceEnd { .. } => {
                stack.pop();
                step(&mut stack);
            }
            Event::Alias { .. } => {
                if let Some((Container::Object { key: None }, _)) = stack.last() {
                    if let Some((Container::Object { key }, _)) = stack.last_mut() {
                        *key = Some(String::from("*"));
                    }
                } else {
                    step(&mut stack);
                }
            }
            _ => {}
        }
    }
    Ok(result)
}

/// A `fields` path: dot-separated segments, where `*` is any one segment, an array index
/// included, and `**` any number of them.
#[derive(Debug, Clone)]
pub(crate) struct FieldPath(Vec<Segment>);
#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    Named(String),
    /// `*`
    Any,
    /// `**`
    AnyDepth,
}
impl std::str::FromStr for FieldPath {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        let segments = value
            .split('.')
            .map(|segment| match segment {
                "" => Err(anyhow::anyhow!("field path {value:?} has an empty segment")),
                "*" => Ok(Segment::Any),
                "**" => Ok(Segment::AnyDepth),
                named => Ok(Segment::Named(named.to_owned())),
            })
            .collect::<Result<_>>()?;
        Ok(Self(segments))
    }
}
impl FieldPath {
    fn matches_at(pattern: &[Segment], path: &[String]) -> bool {
        match pattern.split_first() {
            None => path.is_empty(),
            Some((Segment::AnyDepth, rest)) => {
                (0..=path.len()).any(|skip| Self::matches_at(rest, &path[skip..]))
            }
            Some((first, rest)) => path.split_first().is_some_and(|(segment, tail)| {
                (match first {
                    Segment::Named(named) => named == segment,
                    _ => true,
                }) && Self::matches_at(rest, tail)
            }),
        }
    }
    /// The path names this scalar or a mapping or sequence containing it.
    pub(crate) fn covers(&self, path: &[String]) -> bool {
        (1..=path.len()).any(|end| Self::matches_at(&self.0, &path[..end]))
    }
}

/// `replacement` as it must be written over `start..end` of a scalar, or the whole scalar
/// rewritten when an unquoted scalar cannot hold it.
pub(crate) fn encode(
    format: Format,
    scalar: &Scalar,
    text: &[char],
    edits: &[(Range<usize>, String)],
) -> Option<Vec<(Range<usize>, String)>> {
    let escape = |replacement: &str| -> Option<String> {
        match scalar.style {
            Style::DoubleQuoted => {
                let quoted = serde_json::to_string(replacement).ok()?;
                Some(quoted[1..quoted.len() - 1].to_owned())
            }
            Style::SingleQuoted => {
                (!replacement.contains('\n')).then(|| replacement.replace('\'', "''"))
            }
            Style::Block => (!replacement.contains('\n')).then(|| replacement.to_owned()),
            Style::Plain { .. } => Some(replacement.to_owned()),
        }
    };
    let Style::Plain { context } = scalar.style else {
        return edits
            .iter()
            .map(|(range, replacement)| Some((range.clone(), escape(replacement)?)))
            .collect();
    };
    let mut content = String::new();
    let mut last = scalar.content.start;
    for (range, replacement) in edits {
        content.extend(&text[last..range.start]);
        content.push_str(replacement);
        last = range.end;
    }
    content.extend(&text[last..scalar.content.end]);
    let original: String = text[scalar.content.clone()].iter().collect();
    let plain = match format {
        Format::Json => {
            let kind = |s: &str| {
                serde_json::from_str::<serde_json::Value>(s)
                    .ok()
                    .map(|v| std::mem::discriminant(&v))
            };
            kind(&content).is_some() && kind(&content) == kind(&original)
        }
        Format::Yaml => {
            let first = content.chars().next();
            !content.is_empty()
                && first.is_some_and(|c| !"-?:,[]{}#&*!|>'\"%@`".contains(c) && !c.is_whitespace())
                && !content.ends_with(char::is_whitespace)
                && !content.ends_with(':')
                && !content.contains(": ")
                && !content.contains(" #")
                && !content.contains('\n')
                && !(context == Nesting::Flow && content.contains([',', '[', ']', '{', '}']))
        }
    };
    if plain {
        edits
            .iter()
            .map(|(range, replacement)| Some((range.clone(), replacement.clone())))
            .collect()
    } else {
        Some(vec![(
            scalar.token.clone(),
            serde_json::to_string(&content).ok()?,
        )])
    }
}
