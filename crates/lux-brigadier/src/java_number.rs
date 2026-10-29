//! `Integer.parseInt`-family parsing on Brigadier's restricted alphabet, as the JDK 25 does it.

/// `Integer.parseInt` / `Long.parseLong` on text already restricted to `[0-9.-]`: optional
/// leading `-` (Java also takes `+`, which cannot reach here), then at least one digit.
pub(crate) fn parse_java_int<T: std::str::FromStr>(s: &str) -> Option<T> {
    // Rust's FromStr also takes a leading '+', Java's too; '.' and inner '-' fail in both.
    s.parse().ok()
}

/// `Double.parseDouble` / `Float.parseFloat` on text restricted to `[0-9.-]`.
///
/// Java accepts `1.`, `.5`, `-.5`, rejects `.`, `-`, `` and anything with two dots or an inner
/// `-`. Rust's `f64::from_str` agrees on all of these for that alphabet.
pub(crate) fn parse_java_float<T: std::str::FromStr>(s: &str) -> Option<T> {
    s.parse().ok()
}
