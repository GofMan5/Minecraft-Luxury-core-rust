//! `java.lang.String` case-insensitive operations brigadier relies on (UTF-16 semantics).

/// `Character.toUpperCase(int)`.
// deviation: Rust's full case mapping; where it expands to several chars (Java keeps the simple,
// single-char mapping) the code point is left unchanged.
fn to_upper(cp: u32) -> u32 {
    single_mapping(cp, |c| c.to_uppercase().collect())
}

/// `Character.toLowerCase(int)`; same caveat as [`to_upper`].
fn to_lower(cp: u32) -> u32 {
    single_mapping(cp, |c| c.to_lowercase().collect())
}

fn single_mapping(cp: u32, map: impl Fn(char) -> Vec<char>) -> u32 {
    let Some(c) = char::from_u32(cp) else {
        return cp;
    };
    match map(c).as_slice() {
        [m] => u32::from(*m),
        _ => cp,
    }
}

/// `String.compareCodePointCI`.
fn compare_code_point_ci(cp1: u32, cp2: u32) -> i32 {
    let (u1, u2) = (to_upper(cp1), to_upper(cp2));
    if u1 != u2 {
        let (l1, l2) = (to_lower(u1), to_lower(u2));
        if l1 != l2 {
            return l1 as i32 - l2 as i32;
        }
    }
    0
}

fn code_point_at(units: &[u16], i: usize) -> u32 {
    let u = units[i];
    if (0xD800..0xDC00).contains(&u)
        && units
            .get(i + 1)
            .is_some_and(|n| (0xDC00..0xE000).contains(n))
    {
        return 0x10000 + ((u32::from(u) - 0xD800) << 10) + (u32::from(units[i + 1]) - 0xDC00);
    }
    if (0xDC00..0xE000).contains(&u) && i > 0 && (0xD800..0xDC00).contains(&units[i - 1]) {
        return 0x10000 + ((u32::from(units[i - 1]) - 0xD800) << 10) + (u32::from(u) - 0xDC00);
    }
    u32::from(u)
}

/// `String.compareToIgnoreCase` (Java's `int` result).
// port: java.lang.String#compareToIgnoreCase
pub fn compare_to_ignore_case(a: &str, b: &str) -> i32 {
    let a: Vec<u16> = a.encode_utf16().collect();
    let b: Vec<u16> = b.encode_utf16().collect();
    for i in 0..a.len().min(b.len()) {
        let (c1, c2) = (u32::from(a[i]), u32::from(b[i]));
        if c1 == c2 || compare_code_point_ci(c1, c2) == 0 {
            continue;
        }
        let diff = compare_code_point_ci(code_point_at(&a, i), code_point_at(&b, i));
        if diff != 0 {
            return diff;
        }
    }
    a.len() as i32 - b.len() as i32
}

/// `String.toLowerCase(Locale.ROOT)`.
pub fn to_lower_root(s: &str) -> String {
    s.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignore_case_basics() {
        assert_eq!(compare_to_ignore_case("abc", "ABC"), 0);
        assert_eq!(compare_to_ignore_case("a", "B"), -1);
        assert_eq!(compare_to_ignore_case("ab", "A"), 1);
        assert_eq!(compare_to_ignore_case("_", "a"), 95 - 97);
        assert_eq!(compare_to_ignore_case("Z", "_"), 122 - 95);
    }
}
