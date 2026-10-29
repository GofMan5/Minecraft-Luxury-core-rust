//! `Double.toString` / `Float.toString`, as the JDK 25 does them: JDK 19+ prints the shortest
//! decimal that round-trips, closest to the exact value (see [`java_digits`]). Pinned by
//! `tests/fixtures/numbers.txt`.

use std::cmp::Ordering;

// port: java.lang.Double#toString(double) h=????????
pub fn double_to_string(d: f64) -> String {
    if d.is_nan() {
        return "NaN".into();
    }
    if d.is_infinite() {
        return if d > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if d == 0.0 {
        return if d.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let a = d.abs();
    let digits = java_digits(
        &format!("{a:e}"),
        |p| format!("{a:.p$e}"),
        |s| s.parse::<f64>().expect("decimal").total_cmp(&a),
    );
    layout(d < 0.0, &digits, (1e-3..1e7).contains(&a))
}

// port: java.lang.Float#toString(float) h=????????
pub fn float_to_string(f: f32) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let a = f.abs();
    let digits = java_digits(
        &format!("{a:e}"),
        |p| format!("{a:.p$e}"),
        |s| s.parse::<f32>().expect("decimal").total_cmp(&a),
    );
    layout(f < 0.0, &digits, (1e-3..1e7).contains(&a))
}

/// Java (JDK 19+ spec): among the decimals that round back to `v` and have the shortest length
/// `n` (lengths 1 and 2 count together), the one closest to `v`, ties to even. Rust's shortest
/// `{:e}` gives `n`, and `{:.Ne}` rounds the exact value half-even to the closest `n`-digit
/// decimal. That decimal is the answer if it rounds back to `v`; otherwise (next to a power of
/// two, where the rounding interval is lopsided) the answer is its neighbour on the other side of
/// `v`, which must round back since some `n`-digit decimal does. `cmp` compares a decimal's
/// rounded value with `v`. Returns `d.ddde±x` without trailing zeros, for a positive `v`.
fn java_digits(
    shortest: &str,
    exact: impl Fn(usize) -> String,
    cmp: impl Fn(&str) -> Ordering,
) -> String {
    let digits = shortest.split_once('e').map_or(shortest, |(m, _)| m);
    let n = digits.bytes().filter(u8::is_ascii_digit).count().max(2);
    let s = exact(n - 1);
    let (m, e) = s.split_once('e').expect("{:e} always has an exponent");
    let mut e: i32 = e.parse().expect("integer exponent");
    let mut sig: u64 = m.replace('.', "").parse().expect("at most 17 digits");
    let one = 10u64.pow(u32::try_from(n - 1).expect("at most 17 digits"));
    match cmp(&s) {
        Ordering::Equal => {}
        Ordering::Greater => {
            sig -= 1;
            if sig < one {
                (sig, e) = (10 * one - 1, e - 1);
            }
        }
        Ordering::Less => {
            sig += 1;
            if sig == 10 * one {
                (sig, e) = (one, e + 1);
            }
        }
    }
    let sig = sig.to_string();
    let sig = sig.trim_end_matches('0');
    format!("{}.{}e{e}", &sig[..1], &sig[1..])
}

/// Re-lays `d.ddde±x` as Java's plain (`123.45`) or computerized (`1.2345E-5`) form.
fn layout(neg: bool, sci: &str, plain: bool) -> String {
    let (mantissa, exp) = sci.split_once('e').expect("{:e} always has an exponent");
    let exp: i32 = exp.parse().expect("integer exponent");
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
}
