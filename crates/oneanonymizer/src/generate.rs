//! Random texts drawn from a length-limited regex, and the randomness fakes are drawn with.
use anyhow::{Context, Result, ensure};
use regex::Regex;
use regex_syntax::hir::{
    Capture, Class, ClassUnicode, ClassUnicodeRange, Hir, HirKind, Repetition,
};
use std::hash::{BuildHasher, Hasher};

/// A generator seeded by the operating system, so no fake can be derived from its value.
#[derive(Clone)]
pub(crate) struct Rng(u64);
impl Rng {
    pub(crate) fn new() -> Self {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default(),
        );
        Self(hasher.finish())
    }
    /// SplitMix64.
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub(crate) fn below(&mut self, bound: u128) -> u128 {
        if bound == 0 {
            return 0;
        }
        ((u128::from(self.next()) << 64) | u128::from(self.next())) % bound
    }
    pub(crate) fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        items.get(self.below(items.len() as u128) as usize)
    }
    /// One of `names` that `accept` takes, tried in random order. A debug build tries the
    /// comma-separated names in `ONEANONYMIZER_TEST_DRAW` that are among them first, so a test
    /// can force a collision; a release build never reads it.
    pub(crate) fn find_name<'a>(
        &mut self,
        names: &[&'a str],
        mut accept: impl FnMut(&str) -> bool,
    ) -> Option<&'a str> {
        #[cfg(debug_assertions)]
        if let Ok(forced) = std::env::var("ONEANONYMIZER_TEST_DRAW")
            && let Some(name) = forced
                .split(',')
                .filter_map(|forced| names.iter().find(|name| **name == forced))
                .find(|name| accept(name))
        {
            return Some(name);
        }
        let mut untried = names.to_vec();
        while !untried.is_empty() {
            let at = self.below(untried.len() as u128) as usize;
            let name = untried.swap_remove(at);
            if accept(name) {
                return Some(name);
            }
        }
        None
    }
}

/// Above this many texts a generator samples rather than lists them.
const LISTED: u128 = 4096;

/// A `generate` regex, refused at load unless every text it matches has a bounded length.
pub(crate) struct Generator {
    hir: Hir,
    whole: Regex,
    count: u128,
}
impl Generator {
    pub(crate) fn new(pattern: &str) -> Result<Self> {
        let hir = printable(
            &regex_syntax::parse(pattern)
                .with_context(|| format!("invalid generate regex {pattern:?}"))?,
        );
        let count = count(&hir);
        ensure!(count > 0, "generate regex {pattern:?} matches no text");
        ensure!(
            hir.properties().maximum_len().is_some(),
            "generate regex {pattern:?} has no length limit; bound every repetition, as in [a-z0-9]{{12}}"
        );
        Ok(Self {
            whole: Regex::new(&format!("^(?:{pattern})$"))?,
            hir,
            count,
        })
    }
    /// A text not in `used`, `None` once every text the regex matches is used.
    pub(crate) fn fresh(&self, rng: &mut Rng, used: impl Fn(&str) -> bool) -> Option<String> {
        if self.count <= LISTED {
            let mut all = vec![String::new()];
            expand(&self.hir, &mut all);
            all.sort();
            all.dedup();
            all.retain(|text| self.whole.is_match(text) && !used(text));
            return rng.pick(&all).cloned();
        }
        (0..256).find_map(|_| {
            let mut text = String::new();
            sample(&self.hir, rng, &mut text);
            (self.whole.is_match(&text) && !used(&text)).then_some(text)
        })
    }
}

/// `hir` with every class that holds printable ASCII narrowed to it, so `\d` writes `0-9`
/// and `\w` no letter outside ASCII; a class with none, as `[é]`, is kept whole.
fn printable(hir: &Hir) -> Hir {
    match hir.kind() {
        HirKind::Class(Class::Unicode(class)) => {
            let mut ascii = ClassUnicode::new([ClassUnicodeRange::new(' ', '~')]);
            ascii.intersect(class);
            Hir::class(Class::Unicode(if ascii.ranges().is_empty() {
                class.clone()
            } else {
                ascii
            }))
        }
        HirKind::Capture(capture) => Hir::capture(Capture {
            index: capture.index,
            name: capture.name.clone(),
            sub: Box::new(printable(&capture.sub)),
        }),
        HirKind::Concat(parts) => Hir::concat(parts.iter().map(printable).collect()),
        HirKind::Alternation(parts) => Hir::alternation(parts.iter().map(printable).collect()),
        HirKind::Repetition(repetition) => Hir::repetition(Repetition {
            sub: Box::new(printable(&repetition.sub)),
            ..*repetition
        }),
        _ => hir.clone(),
    }
}

fn class_size(class: &Class) -> u128 {
    match class {
        Class::Unicode(class) => class
            .ranges()
            .iter()
            .map(|r| u128::from(r.end() as u32 - r.start() as u32 + 1))
            .sum(),
        Class::Bytes(class) => class
            .ranges()
            .iter()
            .map(|r| u128::from(r.end() - r.start()) + 1)
            .sum(),
    }
}
fn class_member(class: &Class, mut index: u128) -> Option<char> {
    match class {
        Class::Unicode(class) => class.ranges().iter().find_map(|r| {
            let size = u128::from(r.end() as u32 - r.start() as u32 + 1);
            if index < size {
                char::from_u32(r.start() as u32 + index as u32)
            } else {
                index -= size;
                None
            }
        }),
        Class::Bytes(class) => class.ranges().iter().find_map(|r| {
            let size = u128::from(r.end() - r.start()) + 1;
            if index < size {
                Some(char::from(r.start() + index as u8))
            } else {
                index -= size;
                None
            }
        }),
    }
}

/// How many texts `hir` matches, counting overlapping alternatives twice, saturating.
fn count(hir: &Hir) -> u128 {
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) => 1,
        HirKind::Literal(_) => 1,
        HirKind::Class(class) => class_size(class),
        HirKind::Capture(capture) => count(&capture.sub),
        HirKind::Concat(parts) => parts
            .iter()
            .fold(1u128, |total, part| total.saturating_mul(count(part))),
        HirKind::Alternation(parts) => parts
            .iter()
            .fold(0u128, |total, part| total.saturating_add(count(part))),
        HirKind::Repetition(repetition) => {
            let each = count(&repetition.sub);
            let max = repetition.max.unwrap_or(repetition.min);
            let mut power = (0..repetition.min).fold(1u128, |p, _| p.saturating_mul(each));
            let mut total = 0u128;
            for _ in repetition.min..=max {
                total = total.saturating_add(power);
                if total == u128::MAX {
                    break;
                }
                power = power.saturating_mul(each);
            }
            total
        }
    }
}

/// Each of `texts` followed by every text `hir` matches.
fn expand(hir: &Hir, texts: &mut Vec<String>) {
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) => {}
        HirKind::Literal(literal) => {
            let literal = String::from_utf8_lossy(&literal.0);
            for text in texts.iter_mut() {
                text.push_str(&literal);
            }
        }
        HirKind::Class(class) => {
            let members: Vec<char> = (0..class_size(class))
                .filter_map(|i| class_member(class, i))
                .collect();
            *texts = texts
                .iter()
                .flat_map(|text| members.iter().map(move |c| format!("{text}{c}")))
                .collect();
        }
        HirKind::Capture(capture) => expand(&capture.sub, texts),
        HirKind::Concat(parts) => {
            for part in parts {
                expand(part, texts);
            }
        }
        HirKind::Alternation(parts) => {
            let base = std::mem::take(texts);
            for part in parts {
                let mut branch = base.clone();
                expand(part, &mut branch);
                texts.extend(branch);
            }
        }
        HirKind::Repetition(repetition) => {
            let mut current = std::mem::take(texts);
            for _ in 0..repetition.min {
                expand(&repetition.sub, &mut current);
            }
            let mut all = current.clone();
            for _ in repetition.min..repetition.max.unwrap_or(repetition.min) {
                expand(&repetition.sub, &mut current);
                all.extend(current.iter().cloned());
            }
            *texts = all;
        }
    }
}
fn sample(hir: &Hir, rng: &mut Rng, out: &mut String) {
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) => {}
        HirKind::Literal(literal) => out.push_str(&String::from_utf8_lossy(&literal.0)),
        HirKind::Class(class) => {
            let size = class_size(class);
            if let Some(c) = (0..8).find_map(|_| class_member(class, rng.below(size))) {
                out.push(c);
            }
        }
        HirKind::Capture(capture) => sample(&capture.sub, rng, out),
        HirKind::Concat(parts) => {
            for part in parts {
                sample(part, rng, out);
            }
        }
        HirKind::Alternation(parts) => {
            if let Some(part) = rng.pick(parts) {
                sample(part, rng, out);
            }
        }
        HirKind::Repetition(repetition) => {
            let max = repetition.max.unwrap_or(repetition.min);
            let times = repetition.min + rng.below(u128::from(max - repetition.min) + 1) as u32;
            for _ in 0..times {
                sample(&repetition.sub, rng, out);
            }
        }
    }
}
