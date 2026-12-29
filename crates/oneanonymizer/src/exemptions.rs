//! Values a reviewer exempted with `known: true`, silenced even where they are known as real.
use crate::{
    Ignore, IgnoreFile, IgnoreMatcher, Input,
    forms::{self, Identity},
    matching::normalized,
    replace,
    workflow::{self, Detected},
};
use anyhow::Result;
use std::collections::BTreeSet;

/// One `known: true` entry and the value it names.
struct Exemption<'a> {
    entry: &'a Ignore,
    text: String,
    identity: Identity,
    /// The words of the value, normalized, when it is a name.
    words: Vec<String>,
}
impl Exemption<'_> {
    fn is(&self, value: &str) -> bool {
        normalized(value) == self.text || forms::primary_identity(value) == self.identity
    }
    /// Whether `words`, a name's, hold this value's as part of a longer name.
    fn within(&self, words: &[String]) -> bool {
        !self.words.is_empty()
            && self.words.len() < words.len()
            && words
                .windows(self.words.len())
                .any(|part| *part == self.words)
    }
}

/// The `known: true` entries of an ignore file.
pub(crate) struct Exemptions<'a>(Vec<Exemption<'a>>);
impl<'a> Exemptions<'a> {
    pub(crate) fn new(ignores: &'a IgnoreFile) -> Self {
        let exemptions = ignores.ignores.iter().filter_map(|entry| {
            let IgnoreMatcher::Value { value, known: true } = &entry.matcher else {
                return None;
            };
            Some(Exemption {
                entry,
                text: normalized(value),
                identity: forms::primary_identity(value),
                words: replace::name_words(value)
                    .iter()
                    .map(|word| normalized(word))
                    .collect(),
            })
        });
        Self(exemptions.collect())
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Whether an entry whose selectors cover `d` exempts it: `d` is the entry's value in any
    /// form, or was found as that value. Another value that stands inside it is not.
    pub(crate) fn silence(&self, d: &Detected) -> Result<bool> {
        for exemption in &self.0 {
            let exempted = d.known.as_ref().is_some_and(|real| exemption.is(real))
                || exemption.is(&d.finding.value);
            if exempted && workflow::covers(exemption.entry, &d.finding)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// The values an entry exempts as known ones in every one of `inputs`.
    pub(crate) fn everywhere(&self, inputs: &[Input]) -> Result<BTreeSet<Identity>> {
        let mut exempt = BTreeSet::new();
        for exemption in &self.0 {
            let mut covered = true;
            for input in inputs {
                let known = workflow::known_detected(input, 0..0, "")?;
                covered &= workflow::covers(exemption.entry, &known.finding)?;
            }
            if covered {
                exempt.insert(exemption.identity.clone());
            }
        }
        Ok(exempt)
    }
    /// Whether an entry exempts `word`, one of the `name` that `d` is, or a shorter name in
    /// `name` that holds it, wherever `d` was found, as a finding like `d` or as a known value.
    fn exempt_beside(&self, word: &str, name: &[String], d: &Detected) -> Result<bool> {
        for exemption in self.0.iter().filter(|exemption| {
            exemption.is(word)
                || (exemption.within(name) && exemption.words.contains(&normalized(word)))
        }) {
            let known = workflow::as_known(d.finding.clone());
            if workflow::covers(exemption.entry, &d.finding)?
                || workflow::covers(exemption.entry, &known)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// The words of the names `found` that an entry exempts beside every one that holds them.
    /// The map records each word of a name it replaces as a real value; these it must not, or
    /// their pairs would rewrite the exempted value.
    pub(crate) fn exempt_words<'d>(
        &self,
        found: impl Iterator<Item = &'d Detected>,
        words: impl Fn(&Detected) -> Vec<String>,
    ) -> Result<BTreeSet<Identity>> {
        let mut exempt = BTreeSet::new();
        if self.is_empty() {
            return Ok(exempt);
        }
        let mut recorded = BTreeSet::new();
        for d in found {
            let name = words(d);
            let folded: Vec<String> = name.iter().map(|word| normalized(word)).collect();
            for word in &name {
                let identity = forms::primary_identity(word);
                if self.exempt_beside(word, &folded, d)? {
                    exempt.insert(identity);
                } else {
                    recorded.insert(identity);
                }
            }
        }
        Ok(&exempt - &recorded)
    }
}
