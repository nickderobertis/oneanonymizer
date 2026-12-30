//! The names a fake person is given: invented ones, none of them a common English word.
use std::sync::LazyLock;

/// Given names, sorted, none of which is also a family name.
static GIVEN: LazyLock<Vec<&str>> =
    LazyLock::new(|| include_str!("../names/given.txt").lines().collect());
/// Family names, sorted.
static FAMILY: LazyLock<Vec<&str>> =
    LazyLock::new(|| include_str!("../names/family.txt").lines().collect());
/// Family names that earlier releases drew, so a map may hold them, but are English words.
const EARLIER_FAMILY: [&str; 4] = ["Gallant", "Juniper", "Kestrel", "Larkspur"];

/// Which list a name word's fake is drawn from: a last word of several is a family name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NamePart {
    Given,
    Family,
}
impl NamePart {
    /// The names drawn for this part.
    pub(crate) fn names(self) -> &'static [&'static str] {
        match self {
            Self::Given => &GIVEN,
            Self::Family => &FAMILY,
        }
    }
    /// Which part the fake `name` was drawn for.
    pub(crate) fn of_fake(name: &str) -> Self {
        if FAMILY.binary_search(&name).is_ok() || EARLIER_FAMILY.contains(&name) {
            Self::Family
        } else {
            Self::Given
        }
    }
}

#[cfg(test)]
mod tests {
    use super::NamePart;
    use crate::{
        forms::{self, Kind},
        words,
    };
    use std::collections::BTreeSet;

    /// The words of SCOWL's two smallest size levels, 10 and 20.
    const COMMON_WORDS: &str = include_str!("../testdata/common-english-words.txt");

    fn every_name() -> impl Iterator<Item = &'static str> {
        let given = NamePart::Given.names().iter();
        given.chain(NamePart::Family.names()).copied()
    }
    /// The words of the name `text` is read as where a step says it is one.
    fn read(text: &str) -> Vec<String> {
        let (name, _) = words::found_name(text).unwrap_or_else(|| panic!("{text} is no name"));
        name.words().to_vec()
    }

    #[test]
    fn every_name_drawn_reads_back_as_a_name_in_each_form() {
        for (given, family) in NamePart::Given.names().iter().zip(NamePart::Family.names()) {
            let whole = format!("{given} {family}");
            for form in [whole.clone(), format!("{family}, {given}")] {
                let Kind::Name(name) = forms::analyze(&form).0 else {
                    panic!("{form} is no name");
                };
                assert_eq!(name.words(), [*given, *family]);
            }
            let lowercase = whole.to_lowercase();
            assert_eq!(read(&lowercase).join(" "), lowercase);
            for initialled in [
                format!("{given} {}.", &family[..1]),
                format!("{}. {family}", &given[..1]),
            ] {
                assert_eq!(read(&initialled).join(" "), initialled);
            }
        }
        for name in every_name() {
            assert!(forms::parse_name(name).is_some(), "{name}");
            assert_eq!(read(name), [name]);
            let lowercase = name.to_lowercase();
            assert_eq!(read(&lowercase), [lowercase.as_str()]);
            let letters: Vec<String> = lowercase.chars().map(String::from).collect();
            let Kind::Spelled(spelled) = forms::analyze(&letters.join(" ")).0 else {
                panic!("{name} spelled aloud is no word");
            };
            assert_eq!(spelled.as_str(), lowercase);
        }
    }

    #[test]
    fn no_name_drawn_is_a_common_english_word_or_drawn_twice() {
        let common: BTreeSet<&str> = COMMON_WORDS.lines().collect();
        assert!(common.contains("wren") && common.len() > 10_000);
        let mut seen = BTreeSet::new();
        for name in every_name() {
            let lowercase = name.to_lowercase();
            assert!(!common.contains(lowercase.as_str()), "{name} is a word");
            assert!(seen.insert(lowercase), "{name} is listed twice");
        }
        for part in [NamePart::Given, NamePart::Family] {
            assert!(part.names().is_sorted());
            let known = |name: &&str| NamePart::of_fake(name) == part;
            assert!(part.names().iter().all(known));
        }
    }
}
