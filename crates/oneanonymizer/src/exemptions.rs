//! Values a reviewer exempted with `known: true`, silenced even where they are known as real.
use crate::{
    Finding, Ignore, IgnoreFile, IgnoreMatcher, Input,
    forms::{self, Form, Identity},
    matching::normalized,
    workflow::{self, Detected},
};
use anyhow::Result;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

/// One `known: true` entry, and where each input it was read for writes its value.
struct Exemption<'a> {
    entry: &'a Ignore,
    text: String,
    identity: Identity,
    /// The characters each place covers, by source and line.
    places: BTreeMap<(String, Option<usize>), Vec<Range<usize>>>,
}
impl Exemption<'_> {
    fn is(&self, value: &str) -> bool {
        normalized(value) == self.text || forms::primary_identity(value) == self.identity
    }
    /// Whether `finding` lies within a place that writes the value: a word of an exempted name
    /// may be a known value itself, and rewriting it there would change the name.
    fn holds(&self, finding: &Finding) -> bool {
        self.places
            .get(&(finding.source.clone(), finding.line))
            .is_some_and(|places| {
                places
                    .iter()
                    .any(|place| place.start <= finding.start && finding.end <= place.end)
            })
    }
}

/// The `known: true` entries of an ignore file, read for the inputs of one scan.
pub(crate) struct Exemptions<'a>(Vec<Exemption<'a>>);
impl<'a> Exemptions<'a> {
    pub(crate) fn new(ignores: &'a IgnoreFile, inputs: &[Input]) -> Result<Self> {
        let mut exemptions = Vec::new();
        for entry in &ignores.ignores {
            let IgnoreMatcher::Value { value, known: true } = &entry.matcher else {
                continue;
            };
            let matcher = forms::Matcher::new(value, None)?;
            let mut places = BTreeMap::new();
            for input in inputs {
                let count = |end: usize| input.text[..end].chars().count();
                let hits = matcher.hits(&input.text, &forms::fold(&input.text))?;
                // One word of a name spelled out is not the name.
                let whole = hits
                    .iter()
                    .filter(|hit| !matches!(hit.form, Form::SpelledWord(_)));
                places.insert(
                    (input.source.as_str().into_owned(), input.line),
                    whole.map(|hit| count(hit.start)..count(hit.end)).collect(),
                );
            }
            exemptions.push(Exemption {
                entry,
                text: normalized(value),
                identity: forms::primary_identity(value),
                places,
            });
        }
        Ok(Self(exemptions))
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Whether an entry whose selectors cover `d` exempts it: `d` is the entry's value in any
    /// form, was found as that value, or lies within it.
    pub(crate) fn silence(&self, d: &Detected) -> Result<bool> {
        for exemption in &self.0 {
            let exempted = d.known.as_ref().is_some_and(|real| exemption.is(real))
                || exemption.is(&d.finding.value)
                || exemption.holds(&d.finding);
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
    /// Whether an entry exempts `value` itself wherever `d` was found, as a finding like `d` or
    /// as a known value.
    fn exempt_beside(&self, value: &str, d: &Detected) -> Result<bool> {
        for exemption in self.0.iter().filter(|exemption| exemption.is(value)) {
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
    /// The map records each word of a name it replaces as a real value; these it must not.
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
            for word in words(d) {
                let identity = forms::primary_identity(&word);
                if self.exempt_beside(&word, d)? {
                    exempt.insert(identity);
                } else {
                    recorded.insert(identity);
                }
            }
        }
        Ok(&exempt - &recorded)
    }
}
