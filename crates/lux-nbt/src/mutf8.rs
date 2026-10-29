//! Java modified UTF-8 (`DataInput.readUTF` / `DataOutput.writeUTF`): U+0000 as `C0 80`,
//! every UTF-16 unit (surrogates included) encoded on its own, 1–3 bytes each.

use lux_jcompat::JavaString;

use crate::NbtError;

/// Max encoded byte length (the u16 length prefix).
pub const MAX_LEN: usize = 65535;

/// Encoded byte length of `s`, as `writeUTF` computes it.
pub fn encoded_len(s: &JavaString) -> usize {
    s.units()
        .map(|c| match c {
            0x0001..=0x007F => 1,
            0x0000 | 0x0080..=0x07FF => 2,
            _ => 3,
        })
        .sum()
}

/// `writeUTF`: u16 BE length + modified UTF-8. Fails (writing nothing) above 65535 bytes.
// port: java.io.DataOutputStream#writeUTF h=????????
pub fn write(s: &JavaString, out: &mut Vec<u8>) -> Result<(), NbtError> {
    let len = encoded_len(s);
    let Ok(len16) = u16::try_from(len) else {
        return Err(too_long(s, len));
    };
    out.reserve(2 + len);
    out.extend_from_slice(&len16.to_be_bytes());
    for c in s.units() {
        match c {
            0x0001..=0x007F => out.push(c as u8),
            0x0000 | 0x0080..=0x07FF => {
                out.extend_from_slice(&[0xC0 | (c >> 6) as u8, 0x80 | (c & 0x3F) as u8]);
            }
            _ => out.extend_from_slice(&[
                0xE0 | (c >> 12) as u8,
                0x80 | ((c >> 6) & 0x3F) as u8,
                0x80 | (c & 0x3F) as u8,
            ]),
        }
    }
    Ok(())
}

/// `DataOutputStream.tooLongMsg`. Java reports `slen + toUnsignedLong(utflen32 - slen)`,
/// which is the exact length for any `String` (at most 3 bytes per unit, `slen < 2^31`).
fn too_long(s: &JavaString, len: usize) -> NbtError {
    let units: Vec<u16> = s.units().collect();
    // len > 65535 implies at least 21846 units, so both substrings exist.
    // deviation: a surrogate pair cut by the 8-unit head/tail becomes U+FFFD here; Java keeps the
    // lone surrogate in the message. Affects only the error text, which vanilla can relay to the
    // client in a disconnect reason ("Internal Exception: ...").
    NbtError::StringTooLong {
        head: String::from_utf16_lossy(&units[..8]),
        tail: String::from_utf16_lossy(&units[units.len() - 8..]),
        len,
    }
}

/// Decodes the payload of `readUTF` (without the length prefix). Returns the string and its
/// Java `String.length()` (UTF-16 units), which `NbtAccounter` charges for.
///
/// Accepts what the JDK accepts: raw `00` bytes and overlong 2/3-byte forms.
// port: java.io.DataInputStream#readUTF h=????????
pub fn decode(bytes: &[u8]) -> Result<(JavaString, usize), NbtError> {
    let mut units: Vec<u16> = Vec::with_capacity(bytes.len());
    let n = bytes.len();
    let mut count = 0;
    while count < n {
        let c = u16::from(bytes[count]);
        match c >> 4 {
            0..=7 => {
                count += 1;
                units.push(c);
            }
            12 | 13 => {
                count += 2;
                if count > n {
                    return Err(partial());
                }
                let c2 = u16::from(bytes[count - 1]);
                if c2 & 0xC0 != 0x80 {
                    return Err(around(count));
                }
                units.push(((c & 0x1F) << 6) | (c2 & 0x3F));
            }
            14 => {
                count += 3;
                if count > n {
                    return Err(partial());
                }
                let c2 = u16::from(bytes[count - 2]);
                let c3 = u16::from(bytes[count - 1]);
                if c2 & 0xC0 != 0x80 || c3 & 0xC0 != 0x80 {
                    return Err(around(count - 1));
                }
                units.push(((c & 0x0F) << 12) | ((c2 & 0x3F) << 6) | (c3 & 0x3F));
            }
            _ => return Err(around(count)),
        }
    }
    let n = units.len();
    Ok((JavaString::from_utf16(units), n))
}

fn partial() -> NbtError {
    NbtError::MalformedUtf("malformed input: partial character at end".into())
}

fn around(at: usize) -> NbtError {
    NbtError::MalformedUtf(format!("malformed input around byte {at}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(s: &str) -> Vec<u8> {
        let mut v = Vec::new();
        write(&s.into(), &mut v).unwrap();
        v
    }

    #[test]
    fn vectors() {
        assert_eq!(enc("hi"), [0, 2, 0x68, 0x69]);
        assert_eq!(enc("\0"), [0, 2, 0xC0, 0x80]);
        assert_eq!(enc("😀"), [0, 6, 0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80]);
        assert_eq!(enc("é"), [0, 2, 0xC3, 0xA9]);
        assert_eq!(enc("€"), [0, 3, 0xE2, 0x82, 0xAC]);
        assert_eq!(decode(&[0xC0, 0x80]).unwrap(), ("\0".into(), 1));
        assert_eq!(
            decode(&[0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80]).unwrap(),
            ("😀".into(), 2)
        );
        // JDK accepts a raw zero byte and overlong forms.
        assert_eq!(decode(&[0x00, 0xC1, 0x81]).unwrap(), ("\0A".into(), 2));
    }

    #[test]
    fn lone_surrogate_is_preserved() {
        let bytes = [0xED, 0xA0, 0xBD, 0x41];
        let (s, n) = decode(&bytes).unwrap();
        assert_eq!((s.units().collect::<Vec<_>>(), n), (vec![0xD83D, 0x41], 2));
        let mut v = Vec::new();
        write(&s, &mut v).unwrap();
        assert_eq!(v[2..], bytes);
        let (s, n) = decode(&[0xED, 0xB8, 0x80]).unwrap();
        assert_eq!((s, n), (JavaString::from_utf16(vec![0xDE00]), 1));
    }

    #[test]
    fn malformed_messages() {
        let msg = |b: &[u8]| decode(b).unwrap_err().to_string();
        assert_eq!(msg(&[0x80]), "malformed input around byte 0");
        assert_eq!(msg(&[0x41, 0xF0]), "malformed input around byte 1");
        assert_eq!(msg(&[0xC3]), "malformed input: partial character at end");
        assert_eq!(
            msg(&[0xE2, 0x82]),
            "malformed input: partial character at end"
        );
        assert_eq!(msg(&[0xC3, 0x41]), "malformed input around byte 2");
        assert_eq!(msg(&[0xE2, 0x82, 0x41]), "malformed input around byte 2");
    }

    #[test]
    fn length_limit() {
        let ok = "a".repeat(MAX_LEN);
        assert_eq!(enc(&ok).len(), MAX_LEN + 2);
        let mut v = vec![1];
        let err = write(&"a".repeat(MAX_LEN + 1).into(), &mut v).unwrap_err();
        assert_eq!(
            err.to_string(),
            "encoded string (aaaaaaaa...aaaaaaaa) too long: 65536 bytes"
        );
        assert_eq!(v, [1], "nothing written on failure");
        // 21846 three-byte chars = 65538 bytes (message checked against JDK 25).
        assert_eq!(
            write(&"€".repeat(21846).into(), &mut Vec::new())
                .unwrap_err()
                .to_string(),
            "encoded string (€€€€€€€€...€€€€€€€€) too long: 65538 bytes"
        );
        let s = format!("0123456{}9abcdef", "€".repeat(21845));
        assert_eq!(
            write(&s.into(), &mut Vec::new()).unwrap_err().to_string(),
            "encoded string (0123456€...€9abcdef) too long: 65549 bytes"
        );
        // Cuts through a surrogate pair like `substring` does (the half prints as U+FFFD).
        let s = format!("1234567😀{}", "a".repeat(65535));
        assert_eq!(
            write(&s.into(), &mut Vec::new()).unwrap_err().to_string(),
            "encoded string (1234567\u{FFFD}...aaaaaaaa) too long: 65548 bytes"
        );
        assert_eq!(encoded_len(&"\0".repeat(10).into()), 20);
    }
}
