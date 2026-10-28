//! `java.lang.String` semantics over Rust strings (which are UTF-8, Java's are UTF-16).

use std::cmp::Ordering;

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
}
