//! Text as a reader gets it: its lines, what identifies each one, and how its bytes are shown.
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    hash::{BuildHasherDefault, Hasher},
};

/// The longest value a cut can never break: what stands on both sides of every cut.
pub(super) const OVERLAP: usize = 1000;

/// The lines of one text. A final line break ends the last line and starts no other.
pub(super) struct Lines<'a> {
    text: &'a [u8],
    ends: Vec<usize>,
}
impl<'a> Lines<'a> {
    pub(super) fn of(text: &'a [u8]) -> Self {
        let mut ends: Vec<usize> = memchr::memchr_iter(b'\n', text).collect();
        if !text.is_empty() && !text.ends_with(b"\n") {
            ends.push(text.len());
        }
        Self { text, ends }
    }
    /// A path, which may itself hold a line break.
    pub(super) fn single(text: &'a [u8]) -> Self {
        Self {
            text,
            ends: vec![text.len()],
        }
    }
    pub(super) fn len(&self) -> usize {
        self.ends.len()
    }
    pub(super) fn get(&self, line: usize) -> &'a [u8] {
        let start = if line == 0 {
            0
        } else {
            self.ends[line - 1] + 1
        };
        &self.text[start..self.ends[line]]
    }
}

/// Git's own rule for a file that is not text.
pub(super) fn is_text(content: &[u8]) -> bool {
    memchr::memchr(0, &content[..content.len().min(8000)]).is_none()
}

/// 128 bits of SHA-256, so that no two lines of a history pass for one another.
pub(super) type Key = u128;

pub(super) fn digest(parts: &[&[u8]]) -> Key {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    let mut key = [0; 16];
    key.copy_from_slice(&hasher.finalize()[..16]);
    Key::from_be_bytes(key)
}

/// Keys are digests already, so their own bits spread them.
#[derive(Default)]
pub(super) struct KeyHasher(u64);
impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(*byte);
        }
    }
    fn write_u128(&mut self, key: u128) {
        self.0 = key as u64;
    }
}
pub(super) type KeyHash = BuildHasherDefault<KeyHasher>;
pub(super) type KeySet = HashSet<Key, KeyHash>;

/// What each line of a file version is known by: itself between its two neighbors.
pub(super) fn neighbor_keys(lines: &Lines) -> Vec<Key> {
    const START: Key = 0;
    const END: Key = Key::MAX;
    let mut keys = Vec::with_capacity(lines.len());
    let mut before = START;
    let mut line = if lines.len() == 0 {
        END
    } else {
        digest(&[lines.get(0)])
    };
    for index in 0..lines.len() {
        let after = if index + 1 < lines.len() {
            digest(&[lines.get(index + 1)])
        } else {
            END
        };
        let mut joined = [0; 48];
        joined[..16].copy_from_slice(&before.to_be_bytes());
        joined[16..32].copy_from_slice(&line.to_be_bytes());
        joined[32..].copy_from_slice(&after.to_be_bytes());
        keys.push(digest(&[&joined]));
        before = line;
        line = after;
    }
    keys
}

/// The bytes and the shown characters of what stands first in `rest`. A byte that is not
/// UTF-8 is shown escaped, and so is a control character, which could hide text on a
/// terminal; a tab and the carriage return that ends a line are left.
fn unit(rest: &[u8]) -> (usize, usize) {
    let first = rest[0];
    if first < 0x80 {
        let plain = (first >= 0x20 && first != 0x7f)
            || first == b'\t'
            || (first == b'\r' && rest.len() == 1);
        return (1, if plain { 1 } else { 4 });
    }
    let width = match first {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return (1, 4),
    };
    match rest.get(..width).map(std::str::from_utf8) {
        Some(Ok(_)) => (width, 1),
        _ => (1, 4),
    }
}

/// Whether every byte is a character shown as it is, which most lines are read by.
fn is_plain(bytes: &[u8]) -> bool {
    bytes.iter().all(|byte| (0x20..0x7f).contains(byte))
}

/// How many characters `bytes` takes when shown.
pub(super) fn shown_len(bytes: &[u8]) -> usize {
    shown_within(bytes, usize::MAX).unwrap_or(usize::MAX)
}

/// The same, or nothing as soon as it passes `most`.
pub(super) fn shown_within(bytes: &[u8], most: usize) -> Option<usize> {
    let end = head(bytes, most);
    (end.0 == bytes.len()).then_some(end.1)
}

/// The longest start of `bytes` shown in at most `most` characters: its bytes and characters.
pub(super) fn head(bytes: &[u8], most: usize) -> (usize, usize) {
    if bytes.len() <= most && is_plain(bytes) {
        return (bytes.len(), bytes.len());
    }
    let (mut end, mut shown) = (0, 0);
    while end < bytes.len() {
        let (width, characters) = unit(&bytes[end..]);
        if characters > most - shown {
            break;
        }
        end += width;
        shown += characters;
    }
    (end, shown)
}

/// Where the shortest end of `bytes` that is shown in at least `least` characters starts.
pub(super) fn tail(bytes: &[u8], least: usize) -> usize {
    let plain = bytes.len().saturating_sub(least);
    if is_plain(&bytes[plain..]) {
        return plain;
    }
    let mut from = bytes.len().saturating_sub(4 * least + 4);
    // No character is longer than four bytes, so one of these starts what `unit` reads.
    for _ in 0..3 {
        if from > 0 && from < bytes.len() && bytes[from] & 0xc0 == 0x80 {
            from += 1;
        }
    }
    let mut starts = Vec::new();
    let mut at = from;
    while at < bytes.len() {
        let (width, characters) = unit(&bytes[at..]);
        starts.push((at, characters));
        at += width;
    }
    let mut shown = 0;
    for (start, characters) in starts.into_iter().rev() {
        if shown >= least {
            return start + unit(&bytes[start..]).0;
        }
        shown += characters;
    }
    from
}

pub(super) fn push_shown(bytes: &[u8], out: &mut String) {
    if is_plain(bytes) {
        out.extend(std::str::from_utf8(bytes));
        return;
    }
    let mut at = 0;
    while at < bytes.len() {
        let (width, characters) = unit(&bytes[at..]);
        match std::str::from_utf8(&bytes[at..at + width]) {
            Ok(text) if characters == 1 => out.push_str(text),
            _ => out.push_str(&format!("\\x{:02x}", bytes[at])),
        }
        at += width;
    }
}

pub(super) fn shown(bytes: &[u8]) -> String {
    let mut out = String::new();
    push_shown(bytes, &mut out);
    out
}
