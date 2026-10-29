//! port: java.net.URI @26.3 h=????????
//!
//! Syntax check of `new URI(String)` (RFC 2396 with the JDK's deviations), enough for
//! `Util.parseAndValidateUntrustedUri`. Nothing is decoded or normalized; the parse only
//! accepts or rejects and reports the scheme. Indices are UTF-16, like `String.charAt`.
//! deviation: lives in lux-core until lux-jcompat grows a `java.net` module.

type R<T> = Result<T, String>;

const L_DIGIT: u64 = 0x3FF000000000000;
const H_DIGIT: u64 = 0;
const L_ALPHA: u64 = 0;
const H_ALPHA: u64 = 0x7FFFFFE | 0x7FFFFFE00000000;
const L_ALPHANUM: u64 = L_DIGIT | L_ALPHA;
const H_ALPHANUM: u64 = H_DIGIT | H_ALPHA;
const L_HEX: u64 = L_DIGIT;
const H_HEX: u64 = 0x7E0000007E;
const L_MARK: u64 = 0x678200000000;
const H_MARK: u64 = 0x4000000080000000;
const L_UNRESERVED: u64 = L_ALPHANUM | L_MARK;
const H_UNRESERVED: u64 = H_ALPHANUM | H_MARK;
const L_RESERVED: u64 = 0xAC00985000000000;
const H_RESERVED: u64 = 0x28000001;
const L_ESCAPED: u64 = 1;
const L_URIC: u64 = L_RESERVED | L_UNRESERVED | L_ESCAPED;
const H_URIC: u64 = H_RESERVED | H_UNRESERVED;
const L_PCHAR: u64 = L_UNRESERVED | L_ESCAPED | 0x2400185000000000;
const H_PCHAR: u64 = H_UNRESERVED | 0x1;
const L_PATH: u64 = L_PCHAR | 0x800800000000000;
const H_PATH: u64 = H_PCHAR;
const L_DASH: u64 = 0x200000000000;
const L_DOT: u64 = 0x400000000000;
const L_USERINFO: u64 = L_UNRESERVED | L_ESCAPED | 0x2C00185000000000;
const H_USERINFO: u64 = H_UNRESERVED;
const L_REG_NAME: u64 = L_UNRESERVED | L_ESCAPED | 0x2C00185000000000;
const H_REG_NAME: u64 = H_UNRESERVED | 0x1;
const L_SERVER: u64 = L_USERINFO | L_ALPHANUM | L_DASH | 0x400400000000000;
const H_SERVER: u64 = H_USERINFO | H_ALPHANUM | 0x28000001;
const L_SERVER_PERCENT: u64 = L_SERVER | 0x2000000000;
const L_SCHEME: u64 = L_ALPHA | L_DIGIT | 0x680000000000;
const H_SCHEME: u64 = H_ALPHA | H_DIGIT;
const L_SCOPE_ID: u64 = L_ALPHANUM | 0x400000000000;
const H_SCOPE_ID: u64 = H_ALPHANUM | 0x80000000;

/// Parses `s` like `new URI(s)`. `Ok(scheme)` on success; `Err` is the
/// `URISyntaxException.getMessage()` text.
pub(crate) fn parse(s: &str) -> R<Option<String>> {
    let input: Vec<u16> = s.encode_utf16().collect();
    let mut p = Parser {
        input: &input,
        text: s,
        ipv6_bytes: 0,
    };
    p.parse()
}

// port: java.net.URI#match h=????????
fn matches(c: u16, low: u64, high: u64) -> bool {
    match c {
        0 => false,
        1..64 => (1u64 << c) & low != 0,
        64..128 => (1u64 << (c - 64)) & high != 0,
        _ => false,
    }
}

/// `Character.isSpaceChar` (categories Zs, Zl, Zp) for one UTF-16 unit.
fn is_space_char(c: u16) -> bool {
    matches!(
        c,
        0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000
    )
}

fn is_iso_control(c: u16) -> bool {
    c <= 0x1F || (0x7F..=0x9F).contains(&c)
}

struct Parser<'a> {
    input: &'a [u16],
    text: &'a str,
    ipv6_bytes: i32,
}

/// Indices are `i32` like Java's: `scan` returns -1 for "hit an error char".
impl Parser<'_> {
    fn ch(&self, i: i32) -> u16 {
        self.input[i as usize]
    }

    // port: java.net.URI$Parser#fail(String,int) h=????????
    fn fail<T>(&self, reason: &str, p: i32) -> R<T> {
        let text = squeeze_spaces(self.text);
        Err(if p > -1 {
            format!("{reason} at index {p}: {text}")
        } else {
            format!("{reason}: {text}")
        })
    }

    fn fail_expecting<T>(&self, expected: &str, p: i32) -> R<T> {
        self.fail(&format!("Expected {expected}"), p)
    }

    fn at(&self, start: i32, end: i32, c: char) -> bool {
        start < end && self.ch(start) == c as u16
    }

    fn at_str(&self, start: i32, end: i32, s: &str) -> bool {
        let n = s.len() as i32;
        n <= end - start
            && s.bytes()
                .zip(start..)
                .all(|(b, i)| self.ch(i) == u16::from(b))
    }

    fn scan_char(&self, start: i32, end: i32, c: char) -> i32 {
        if self.at(start, end, c) {
            start + 1
        } else {
            start
        }
    }

    fn has(set: &str, c: u16) -> bool {
        set.bytes().any(|b| u16::from(b) == c)
    }

    // port: java.net.URI$Parser#scan(int,int,String,String) h=????????
    fn scan_err(&self, start: i32, end: i32, err: &str, stop: &str) -> i32 {
        let mut p = start;
        while p < end {
            let c = self.ch(p);
            if Self::has(err, c) {
                return -1;
            }
            if Self::has(stop, c) {
                break;
            }
            p += 1;
        }
        p
    }

    fn scan_stop(&self, start: i32, end: i32, stop: &str) -> i32 {
        self.scan_err(start, end, "", stop)
    }

    // port: java.net.URI$Parser#scanEscape h=????????
    fn scan_escape(&self, p: i32, n: i32, c: u16) -> R<i32> {
        if c == u16::from(b'%') {
            if p + 3 <= n
                && matches(self.ch(p + 1), L_HEX, H_HEX)
                && matches(self.ch(p + 2), L_HEX, H_HEX)
            {
                return Ok(p + 3);
            }
            return self.fail("Malformed escape pair", p);
        }
        if c > 128 && !is_space_char(c) && !is_iso_control(c) {
            return Ok(p + 1);
        }
        Ok(p)
    }

    // port: java.net.URI$Parser#scan(int,int,long,long) h=????????
    fn scan(&self, start: i32, n: i32, low: u64, high: u64) -> R<i32> {
        let mut p = start;
        while p < n {
            let c = self.ch(p);
            if matches(c, low, high) {
                p += 1;
                continue;
            }
            if low & L_ESCAPED != 0 {
                let q = self.scan_escape(p, n, c)?;
                if q > p {
                    p = q;
                    continue;
                }
            }
            break;
        }
        Ok(p)
    }

    fn check_chars(&self, start: i32, end: i32, low: u64, high: u64, what: &str) -> R<()> {
        let p = self.scan(start, end, low, high)?;
        if p < end {
            return self.fail(&format!("Illegal character in {what}"), p);
        }
        Ok(())
    }

    // port: java.net.URI$Parser#parse h=????????
    fn parse(&mut self) -> R<Option<String>> {
        let n = self.input.len() as i32;
        let mut scheme = None;
        let mut p = self.scan_err(0, n, "/?#", ":");
        if p >= 0 && self.at(p, n, ':') {
            if p == 0 {
                return self.fail_expecting("scheme name", 0);
            }
            self.check_chars(0, 1, L_ALPHA, H_ALPHA, "scheme name")?;
            self.check_chars(1, p, L_SCHEME, H_SCHEME, "scheme name")?;
            // Scheme chars are ASCII, so UTF-16 and UTF-8 indices agree here.
            scheme = Some(self.text[..p as usize].to_owned());
            p += 1;
            if self.at(p, n, '/') {
                p = self.parse_hierarchical(p, n)?;
            } else {
                let q = self.scan_stop(p, n, "#");
                if q <= p {
                    return self.fail_expecting("scheme-specific part", p);
                }
                self.check_chars(p, q, L_URIC, H_URIC, "opaque part")?;
                p = q;
            }
        } else {
            p = self.parse_hierarchical(0, n)?;
        }
        if self.at(p, n, '#') {
            self.check_chars(p + 1, n, L_URIC, H_URIC, "fragment")?;
            p = n;
        }
        if p < n {
            return self.fail("end of URI", p);
        }
        Ok(scheme)
    }

    // port: java.net.URI$Parser#parseHierarchical h=????????
    fn parse_hierarchical(&mut self, start: i32, n: i32) -> R<i32> {
        let mut p = start;
        if self.at(p, n, '/') && self.at(p + 1, n, '/') {
            p += 2;
            let q = self.scan_stop(p, n, "/?#");
            if q > p {
                p = self.parse_authority(p, q)?;
            } else if q >= n {
                return self.fail_expecting("authority", p);
            }
        }
        let q = self.scan_stop(p, n, "?#");
        self.check_chars(p, q, L_PATH, H_PATH, "path")?;
        p = q;
        if self.at(p, n, '?') {
            p += 1;
            let q = self.scan_stop(p, n, "#");
            self.check_chars(p, q, L_URIC, H_URIC, "query")?;
            p = q;
        }
        Ok(p)
    }

    // port: java.net.URI$Parser#parseAuthority h=????????
    fn parse_authority(&mut self, p: i32, n: i32) -> R<i32> {
        let server_low = if self.scan_stop(p, n, "]") > p {
            L_SERVER_PERCENT
        } else {
            L_SERVER
        };
        let server_chars = self.scan(p, n, server_low, H_SERVER)? == n;
        let qreg = self.scan(p, n, L_REG_NAME, H_REG_NAME)?;
        let reg_chars = qreg == n;
        if reg_chars && !server_chars {
            return Ok(n);
        }
        let skip = reg_chars;
        let mut q = p;
        let mut ex = None;
        if server_chars {
            match self.parse_server(p, n, skip) {
                Ok(r) if r < n && !skip => return self.fail_expecting("end of authority", r),
                Ok(r) if r < n => q = p,
                Ok(r) => q = r,
                Err(e) => ex = Some(e),
            }
        }
        if q < n && !reg_chars {
            if let Some(e) = ex {
                return Err(e);
            }
            return self.fail(
                "Illegal character in authority",
                if server_chars { q } else { qreg },
            );
        }
        Ok(n)
    }

    // port: java.net.URI$Parser#parseServer h=????????
    fn parse_server(&mut self, start: i32, n: i32, skip: bool) -> R<i32> {
        let mut p = start;
        let q = self.scan_err(p, n, "/?#", "@");
        if q >= p && self.at(q, n, '@') {
            self.check_chars(p, q, L_USERINFO, H_USERINFO, "user info")?;
            p = q + 1;
        }
        if self.at(p, n, '[') {
            p += 1;
            let q = self.scan_err(p, n, "/?#", "]");
            if q > p && self.at(q, n, ']') {
                let r = self.scan_stop(p, q, "%");
                if r > p {
                    self.parse_ipv6_reference(p, r)?;
                    if r + 1 == q {
                        return self.fail("scope id expected", -1);
                    }
                    self.check_chars(r + 1, q, L_SCOPE_ID, H_SCOPE_ID, "scope id")?;
                } else {
                    self.parse_ipv6_reference(p, q)?;
                }
                p = q + 1;
            } else {
                return self.fail_expecting("closing bracket for IPv6 address", q);
            }
        } else {
            let mut q = self.parse_ipv4_address(p, n);
            if q <= p {
                q = self.parse_hostname(p, n, skip)?;
            }
            p = q;
        }
        if self.at(p, n, ':') {
            p += 1;
            let q = self.scan_stop(p, n, "/");
            if q > p {
                self.check_chars(p, q, L_DIGIT, H_DIGIT, "port number")?;
                if self.parse_int(p, q).is_none() {
                    return self.fail("Malformed port number", p);
                }
                p = q;
            }
        } else if p < n && skip {
            return Ok(p);
        }
        if p < n {
            return self.fail_expecting("port number", p);
        }
        Ok(p)
    }

    /// `Integer.parseInt` over ASCII digits already checked; `None` on overflow.
    fn parse_int(&self, p: i32, q: i32) -> Option<i32> {
        (p..q).try_fold(0i32, |v, i| {
            v.checked_mul(10)?
                .checked_add(i32::from(self.ch(i)) - i32::from(b'0'))
        })
    }

    // port: java.net.URI$Parser#scanByte h=????????
    fn scan_byte(&self, p: i32, n: i32) -> R<i32> {
        let q = self.scan(p, n, L_DIGIT, H_DIGIT)?;
        if q <= p {
            return Ok(q);
        }
        let mut i = p;
        while self.scan_char(i, q, '0') > i {
            i += 1;
        }
        let significant = q - i;
        if significant < 3 {
            return Ok(q);
        }
        if significant > 3 || self.parse_int(p, q).is_none_or(|v| v > 255) {
            return Ok(p);
        }
        Ok(q)
    }

    // port: java.net.URI$Parser#scanIPv4Address h=????????
    fn scan_ipv4_address(&self, start: i32, n: i32, strict: bool) -> R<i32> {
        let mut p = start;
        let m = self.scan(p, n, L_DIGIT | L_DOT, H_DIGIT)?;
        if m <= p || (strict && m != n) {
            return Ok(-1);
        }
        let mut q;
        // Four bytes separated by three dots, then nothing else up to `m`.
        'scan: {
            for k in 0..4 {
                q = self.scan_byte(p, m)?;
                if q <= p {
                    break 'scan;
                }
                p = q;
                if k < 3 {
                    q = self.scan_char(p, m, '.');
                    if q <= p {
                        break 'scan;
                    }
                    p = q;
                }
            }
            if p >= m {
                return Ok(p);
            }
            q = p;
        }
        if strict {
            return self.fail("Malformed IPv4 address", q);
        }
        Ok(-1)
    }

    fn take_ipv4_address(&self, start: i32, n: i32, expected: &str) -> R<i32> {
        let p = self.scan_ipv4_address(start, n, true)?;
        if p <= start {
            return self.fail_expecting(expected, start);
        }
        Ok(p)
    }

    // port: java.net.URI$Parser#parseIPv4Address h=????????
    fn parse_ipv4_address(&self, start: i32, n: i32) -> i32 {
        let Ok(p) = self.scan_ipv4_address(start, n, false) else {
            return -1;
        };
        if p > start && p < n && self.ch(p) != u16::from(b':') {
            return -1;
        }
        p
    }

    // port: java.net.URI$Parser#parseHostname h=????????
    fn parse_hostname(&self, start: i32, n: i32, skip: bool) -> R<i32> {
        let mut p = start;
        let mut l = -1;
        loop {
            let q = self.scan(p, n, L_ALPHANUM, H_ALPHANUM)?;
            if q <= p {
                break;
            }
            l = p;
            p = q;
            let q = self.scan(p, n, L_ALPHANUM | L_DASH, H_ALPHANUM)?;
            if q > p {
                if self.ch(q - 1) == u16::from(b'-') {
                    return self.fail("Illegal character in hostname", q - 1);
                }
                p = q;
            }
            let q = self.scan_char(p, n, '.');
            if q <= p {
                break;
            }
            p = q;
            if p >= n {
                break;
            }
        }
        if p < n && !self.at(p, n, ':') {
            if skip {
                return Ok(p);
            }
            return self.fail("Illegal character in hostname", p);
        }
        if l < 0 {
            return self.fail_expecting("hostname", start);
        }
        if l > start && !matches(self.ch(l), L_ALPHA, H_ALPHA) {
            return self.fail("Illegal character in hostname", l);
        }
        Ok(p)
    }

    // port: java.net.URI$Parser#parseIPv6Reference h=????????
    fn parse_ipv6_reference(&mut self, start: i32, n: i32) -> R<i32> {
        let mut p = start;
        let mut compressed = false;
        let q = self.scan_hex_seq(p, n)?;
        if q > p {
            p = q;
            if self.at_str(p, n, "::") {
                compressed = true;
                p = self.scan_hex_post(p + 2, n)?;
            } else if self.at(p, n, ':') {
                p = self.take_ipv4_address(p + 1, n, "IPv4 address")?;
                self.ipv6_bytes += 4;
            }
        } else if self.at_str(p, n, "::") {
            compressed = true;
            p = self.scan_hex_post(p + 2, n)?;
        }
        if p < n {
            return self.fail("Malformed IPv6 address", start);
        }
        if self.ipv6_bytes > 16 {
            return self.fail("IPv6 address too long", start);
        }
        if !compressed && self.ipv6_bytes < 16 {
            return self.fail("IPv6 address too short", start);
        }
        if compressed && self.ipv6_bytes == 16 {
            return self.fail("Malformed IPv6 address", start);
        }
        Ok(p)
    }

    // port: java.net.URI$Parser#scanHexPost h=????????
    fn scan_hex_post(&mut self, start: i32, n: i32) -> R<i32> {
        let mut p = start;
        if p == n {
            return Ok(p);
        }
        let q = self.scan_hex_seq(p, n)?;
        if q > p {
            p = q;
            if self.at(p, n, ':') {
                p = self.take_ipv4_address(p + 1, n, "hex digits or IPv4 address")?;
                self.ipv6_bytes += 4;
            }
        } else {
            p = self.take_ipv4_address(p, n, "hex digits or IPv4 address")?;
            self.ipv6_bytes += 4;
        }
        Ok(p)
    }

    // port: java.net.URI$Parser#scanHexSeq h=????????
    fn scan_hex_seq(&mut self, start: i32, n: i32) -> R<i32> {
        let mut p = start;
        let q = self.scan(p, n, L_HEX, H_HEX)?;
        if q <= p || self.at(q, n, '.') {
            return Ok(-1);
        }
        if q > p + 4 {
            return self.fail("IPv6 hexadecimal digit sequence too long", p);
        }
        self.ipv6_bytes += 2;
        p = q;
        while p < n {
            if !self.at(p, n, ':') || self.at(p + 1, n, ':') {
                break;
            }
            p += 1;
            let q = self.scan(p, n, L_HEX, H_HEX)?;
            if q <= p {
                return self.fail_expecting("digits for an IPv6 address", p);
            }
            if self.at(q, n, '.') {
                p -= 1;
                break;
            }
            if q > p + 4 {
                return self.fail("IPv6 hexadecimal digit sequence too long", p);
            }
            self.ipv6_bytes += 2;
            p = q;
        }
        Ok(p)
    }
}

/// The JDK prints the input in `getMessage` without leading and trailing spaces and with
/// space runs collapsed to one (`jdk.internal.util.Exceptions`).
fn squeeze_spaces(s: &str) -> String {
    s.split(' ')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
