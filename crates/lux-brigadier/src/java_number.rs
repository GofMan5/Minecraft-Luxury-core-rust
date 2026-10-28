//! `Double.toString` / `Float.toString` and `Integer.parseInt`-family parsing, as the JDK 25 does them.
//!
//! Brigadier's built-in messages concatenate boxed numbers (`"... " + min`), so their text depends
//! on Java's number formatting. JDK 19+ prints the shortest digit string that round-trips, which is
//! what Rust's `{:e}` produces too; only the layout differs. Pinned by `tests/fixtures/numbers.txt`.

// port: java.lang.Double#toString(double)
pub(crate) fn double_to_string(d: f64) -> String {
    if d.is_nan() {
        return "NaN".into();
    }
    if d.is_infinite() {
        return if d > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if d == 0.0 {
        return if d.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    layout(
        &java_digits(&format!("{d:e}"), |p| format!("{d:.p$e}")),
        d.abs() >= 1e-3 && d.abs() < 1e7,
    )
}

// port: java.lang.Float#toString(float)
pub(crate) fn float_to_string(f: f32) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    layout(
        &java_digits(&format!("{f:e}"), |p| format!("{f:.p$e}")),
        f.abs() >= 1e-3 && f.abs() < 1e7,
    )
}

/// Java keeps the shortest digit count (at least two) but, among strings of that length, takes the
/// one closest to the exact value, ties to even (`4.9E-324`, `...812E14`); Rust's shortest `{:e}`
/// rounds ties up, while its fixed-precision `{:.Ne}` rounds the exact value half-even like Java.
fn java_digits(shortest: &str, exact: impl Fn(usize) -> String) -> String {
    let digits = shortest.split_once('e').map_or(shortest, |(m, _)| m);
    let n = digits.bytes().filter(u8::is_ascii_digit).count().max(2);
    let s = exact(n - 1);
    let (m, e) = s.split_once('e').expect("{:e} always has an exponent");
    format!("{}e{e}", m.trim_end_matches('0').trim_end_matches('.'))
}

/// Re-lays Rust's shortest `d.ddde±x` as Java's plain (`123.45`) or computerized (`1.2345E-5`) form.
fn layout(sci: &str, plain: bool) -> String {
    let (mantissa, exp) = sci.split_once('e').expect("{:e} always has an exponent");
    let exp: i32 = exp.parse().expect("integer exponent");
    let (neg, mantissa) = mantissa
        .strip_prefix('-')
        .map_or((false, mantissa), |m| (true, m));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let mut out = String::with_capacity(digits.len() + 8);
    if neg {
        out.push('-');
    }
    if plain {
        if exp < 0 {
            out.push_str("0.");
            for _ in 0..(-exp - 1) {
                out.push('0');
            }
            out.push_str(&digits);
        } else {
            let int_len = usize::try_from(exp).expect("non-negative") + 1;
            if digits.len() > int_len {
                out.push_str(&digits[..int_len]);
                out.push('.');
                out.push_str(&digits[int_len..]);
            } else {
                out.push_str(&digits);
                for _ in digits.len()..int_len {
                    out.push('0');
                }
                out.push_str(".0");
            }
        }
    } else {
        out.push_str(&digits[..1]);
        out.push('.');
        out.push_str(if digits.len() > 1 { &digits[1..] } else { "0" });
        out.push('E');
        out.push_str(&exp.to_string());
    }
    out
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_layout() {
        for (d, s) in [
            (1.0, "1.0"),
            (-1.5, "-1.5"),
            (100.0, "100.0"),
            (0.001, "0.001"),
            (0.0001, "1.0E-4"),
            (1e7, "1.0E7"),
            (9_999_999.0, "9999999.0"),
            (1.234_567_8e-5, "1.2345678E-5"),
            (f64::MAX, "1.7976931348623157E308"),
            (f64::MIN_POSITIVE, "2.2250738585072014E-308"),
            (0.1 + 0.2, "0.30000000000000004"),
            (-0.0, "-0.0"),
            (f64::NEG_INFINITY, "-Infinity"),
        ] {
            assert_eq!(double_to_string(d), s, "{d:e}");
        }
        assert_eq!(float_to_string(0.1), "0.1");
        assert_eq!(float_to_string(f32::MAX), "3.4028235E38");
        assert_eq!(float_to_string(-f32::MAX), "-3.4028235E38");
        assert_eq!(float_to_string(1.0e10), "1.0E10");
    }

    /// `tests/fixtures/numbers.txt`: JDK 25 `Double/Float.toString` keyed by raw bits.
    #[test]
    fn jvm_vectors() {
        let mut n = 0;
        for line in include_str!("../tests/fixtures/numbers.txt").lines() {
            let mut it = line.split(' ');
            let (kind, bits, want) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
            let got = if kind == "d" {
                double_to_string(f64::from_bits(u64::from_str_radix(bits, 16).unwrap()))
            } else {
                float_to_string(f32::from_bits(u32::from_str_radix(bits, 16).unwrap()))
            };
            assert_eq!(got, want, "{kind} {bits}");
            n += 1;
        }
        assert!(n > 1000);
    }
}
