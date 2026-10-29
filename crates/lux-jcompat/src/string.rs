//! `java.lang.String` semantics over Rust strings (which are UTF-8, Java's are UTF-16).

use std::cmp::Ordering;
use std::fmt;

use crate::java_hash::JavaHash;
use crate::java_util::Equivalent;

/// A `java.lang.String` value: any sequence of UTF-16 units, lone surrogates included.
///
/// Stored as a Rust `String` whenever the units are valid UTF-16, so the common case costs
/// nothing; the representation is canonical, which makes the derived `Eq`/`Hash` exact.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct JavaString(Repr);

#[derive(Clone, PartialEq, Eq, Hash)]
enum Repr {
    Utf8(String),
    /// Only when the units contain an unpaired surrogate.
    Utf16(Box<[u16]>),
}

impl JavaString {
    pub const EMPTY: JavaString = JavaString(Repr::Utf8(String::new()));

    pub fn from_utf16(units: Vec<u16>) -> Self {
        match String::from_utf16(&units) {
            Ok(s) => JavaString(Repr::Utf8(s)),
            Err(_) => JavaString(Repr::Utf16(units.into())),
        }
    }

    /// The UTF-16 code units (Java `charAt` order).
    pub fn units(&self) -> impl Iterator<Item = u16> + Clone + '_ {
        let (a, b) = match &self.0 {
            Repr::Utf8(s) => (Some(s.encode_utf16()), None),
            Repr::Utf16(u) => (None, Some(u.iter().copied())),
        };
        a.into_iter().flatten().chain(b.into_iter().flatten())
    }

    /// `None` if the string holds an unpaired surrogate.
    pub fn as_str(&self) -> Option<&str> {
        match &self.0 {
            Repr::Utf8(s) => Some(s),
            Repr::Utf16(_) => None,
        }
    }

    /// `String.length()`.
    pub fn len_utf16(&self) -> usize {
        match &self.0 {
            Repr::Utf8(s) => utf16_len(s),
            Repr::Utf16(u) => u.len(),
        }
    }
}

impl Default for JavaString {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Unpaired surrogates print as U+FFFD.
impl fmt::Display for JavaString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Repr::Utf8(s) => f.write_str(s),
            Repr::Utf16(u) => f.write_str(&String::from_utf16_lossy(u)),
        }
    }
}

impl fmt::Debug for JavaString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Repr::Utf8(s) => fmt::Debug::fmt(s, f),
            Repr::Utf16(u) => write!(f, "utf16{u:04x?}"),
        }
    }
}

impl From<String> for JavaString {
    fn from(s: String) -> Self {
        JavaString(Repr::Utf8(s))
    }
}

impl From<&str> for JavaString {
    fn from(s: &str) -> Self {
        JavaString(Repr::Utf8(s.into()))
    }
}

impl PartialEq<str> for JavaString {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == Some(other)
    }
}

impl PartialEq<&str> for JavaString {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == Some(*other)
    }
}

impl JavaHash for JavaString {
    // port: java.lang.String#hashCode
    fn java_hash(&self) -> i32 {
        self.units()
            .fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c)))
    }
    fn java_compare(&self, other: &Self) -> Option<Ordering> {
        Some(self.units().cmp(other.units()))
    }
}

/// Lets `JavaHashMap<JavaString, _>` be queried with a plain `&str`.
impl Equivalent<JavaString> for str {
    fn equivalent(&self, key: &JavaString) -> bool {
        key == self
    }
    fn compare_key(&self, key: &JavaString) -> Option<Ordering> {
        Some(self.encode_utf16().cmp(key.units()))
    }
}

/// `String.length()`: number of UTF-16 code units.
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `String.hashCode()`: `31*h + c` over UTF-16 code units, wrapping.
// port: java.lang.String#hashCode
pub fn hash_code(s: &str) -> i32 {
    s.encode_utf16()
        .fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c)))
}

/// `String.compareTo`: lexicographic over UTF-16 code units, then by length.
///
/// Differs from `str::cmp` (code point order) when a supplementary character is compared
/// with a BMP character in `U+E000..=U+FFFF`.
// port: java.lang.String#compareTo
pub fn compare_to(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_codes_match_jvm() {
        // JVM: "".hashCode(), "hello".hashCode(), "Aa", "BB", "minecraft:stone", "😀", "Ünïcödé"
        assert_eq!(hash_code(""), 0);
        assert_eq!(hash_code("hello"), 99_162_322);
        assert_eq!(hash_code("Aa"), 2112);
        assert_eq!(hash_code("BB"), 2112);
        assert_eq!(hash_code("minecraft:stone"), JVM_STONE);
        assert_eq!(hash_code("😀"), JVM_EMOJI);
        assert_eq!(hash_code("Ünïcödé"), JVM_UNICODE);
    }

    const JVM_STONE: i32 = -1_133_948_840;
    const JVM_EMOJI: i32 = 1_772_899;
    const JVM_UNICODE: i32 = 1_055_431_381;

    #[test]
    fn utf16_lengths() {
        assert_eq!(utf16_len(""), 0);
        assert_eq!(utf16_len("abc"), 3);
        assert_eq!(utf16_len("😀"), 2);
        assert_eq!(utf16_len("é"), 1);
    }

    #[test]
    fn compare_to_is_utf16_order() {
        assert_eq!(compare_to("a", "b"), Ordering::Less);
        assert_eq!(compare_to("ab", "a"), Ordering::Greater);
        // U+FFFD vs U+1F600: code point order says less, UTF-16 (0xFFFD vs 0xD83D) says greater.
        assert_eq!(compare_to("\u{FFFD}", "😀"), Ordering::Greater);
        assert_eq!("\u{FFFD}".cmp("😀"), Ordering::Less);
    }

    #[test]
    fn java_string_keeps_lone_surrogates() {
        let hi = JavaString::from_utf16(vec![0xD800]);
        let lo = JavaString::from_utf16(vec![0xDC00]);
        assert_ne!(hi, lo);
        assert_eq!(hi.as_str(), None);
        assert_eq!(hi.len_utf16(), 1);
        assert_eq!(hi.units().collect::<Vec<_>>(), [0xD800]);
        // JVM: "\uD800".hashCode() == 55296
        assert_eq!(hi.java_hash(), 55296);
        assert_eq!(hi.to_string(), "\u{FFFD}");
        // A valid pair is stored as a Rust string and equals its &str form.
        let pair = JavaString::from_utf16(vec![0xD83D, 0xDE00]);
        assert_eq!(pair, "😀");
        assert_eq!(pair.java_hash(), hash_code("😀"));
        assert!("😀".equivalent(&pair));
        assert!(!"\u{FFFD}".equivalent(&hi));
        assert_eq!("a".compare_key(&hi), Some(Ordering::Less));
    }
}
