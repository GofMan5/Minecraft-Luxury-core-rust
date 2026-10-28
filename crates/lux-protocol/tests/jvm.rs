//! Cross-check against the real vanilla jar. `tests/jvm/Vectors.java` (run on JDK 25 with the
//! server classpath) prints reference vectors; `tests/data/vanilla_vectors.txt` is a saved copy
//! that every `cargo test` replays. `cargo test -p lux-protocol --test jvm -- --ignored` re-runs
//! the JVM live (skips if the reference tree is absent). Regenerate the fixture by redirecting the
//! JVM's stdout into it after a vanilla update.

use bytes::{Bytes, BytesMut};
use lux_protocol::Encode;
use lux_protocol::codec::*;
use lux_protocol::compression::{decompress, deflate};
use lux_protocol::crypto::{cipher_pair, server_hash};
use std::path::Path;
use std::process::Command;

const REF: &str = "D:/Projects/mc-reference";

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn utf16hex(s: &str) -> String {
    s.encode_utf16().map(|x| format!("{x:04x}")).collect()
}

fn from_utf16hex(s: &str) -> String {
    let units: Vec<u16> = (0..s.len())
        .step_by(4)
        .map(|i| u16::from_str_radix(&s[i..i + 4], 16).unwrap())
        .collect();
    String::from_utf16(&units).unwrap()
}

fn enc<T: Encode>(v: &T) -> String {
    let mut w = BytesMut::new();
    v.encode(&mut w);
    hex(&w)
}

/// Java `Long.toHexString(doubleToRawLongBits)` triple; `-0.0` and `+0.0` compare equal.
fn f64s(s: &str) -> [u64; 3] {
    let v: Vec<u64> = s
        .split(',')
        .map(|x| u64::from_str_radix(x, 16).unwrap())
        .collect();
    [v[0], v[1], v[2]].map(|b| if f64::from_bits(b) == 0.0 { 0 } else { b })
}

fn run_java() -> Option<String> {
    let java = Path::new(REF).join("jdk25/bin/java.exe");
    let java = if java.exists() {
        java
    } else {
        Path::new(REF).join("jdk25/bin/java")
    };
    let vanilla = Path::new(REF).join("vanilla");
    let jar = vanilla.join("server-inner-26.3.jar");
    if !java.exists() || !jar.exists() {
        eprintln!("skipping: no JDK 25 / vanilla jar under {REF}");
        return None;
    }
    let mut cp = vec![jar];
    let mut stack = vec![vanilla.join("libraries")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "jar") {
                cp.push(p);
            }
        }
    }
    let cp = std::env::join_paths(cp).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/jvm/Vectors.java");
    let out = Command::new(java)
        .arg("-cp")
        .arg(cp)
        .arg(src)
        .current_dir(&vanilla)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(String::from_utf8(out.stdout).unwrap())
}

#[test]
fn fixture_vectors() {
    check(include_str!("data/vanilla_vectors.txt"));
}

#[test]
#[ignore = "needs D:/Projects/mc-reference (JDK 25 + vanilla 26.3 jar)"]
fn live_jvm_vectors() {
    if let Some(out) = run_java() {
        check(&out);
    }
}

fn check(out: &str) {
    let mut seen = std::collections::BTreeMap::<&str, usize>::new();
    for line in out.lines() {
        let f: Vec<&str> = line.trim_end().split('|').collect();
        *seen.entry(f[0]).or_default() += 1;
        match f[0] {
            "varint" => assert_eq!(enc(&VarInt(f[1].parse().unwrap())), f[2], "{line}"),
            "varlong" => assert_eq!(enc(&VarLong(f[1].parse().unwrap())), f[2], "{line}"),
            "string_w" => {
                let s = from_utf16hex(f[1]);
                assert_eq!(enc(&s), f[2], "{line}");
                assert_eq!(decode_exact::<String>(&unhex(f[2])).unwrap(), s);
            }
            "string_r" => {
                let raw = unhex(f[1]);
                let mut w = BytesMut::new();
                write_varint(&mut w, raw.len() as i32);
                w.extend_from_slice(&raw);
                assert_eq!(
                    utf16hex(&decode_exact::<String>(&w).unwrap()),
                    f[2],
                    "{line}"
                );
            }
            "angle" => {
                let deg = f32::from_bits(u32::from_str_radix(f[1], 16).unwrap());
                assert_eq!(
                    (Angle::from_degrees(deg).0 as u8).to_string(),
                    f[2],
                    "{line}"
                );
            }
            "unangle" => {
                let b: i8 = f[1].parse().unwrap();
                assert_eq!(
                    format!("{:x}", Angle(b).degrees().to_bits()),
                    f[2],
                    "{line}"
                );
            }
            "lpvec3" => {
                let input = f64s(f[1]).map(f64::from_bits);
                assert_eq!(enc(&LpVec3(input)), f[2], "{line}");
                let back = decode_exact::<LpVec3>(&unhex(f[2])).unwrap().0;
                assert_eq!(
                    back.map(|x| if x == 0.0 { 0 } else { x.to_bits() }),
                    f64s(f[3]),
                    "{line}"
                );
            }
            "bitset" => {
                let mut s = BitSet::default();
                let list = f[1].trim_start_matches('[').trim_end_matches(']');
                list.split(',')
                    .filter(|x| !x.is_empty())
                    .for_each(|i| s.set(i.parse().unwrap(), true));
                assert_eq!(hex(&s.to_bytes()), f[2], "{line}");
                let words = f[3].len() / 16;
                assert_eq!(
                    enc(&s),
                    format!("{}{}", hex(&[words as u8]), f[3]),
                    "{line}"
                );
            }
            "cfb8" => {
                let (k, p) = f[1].split_once(',').unwrap();
                let key: [u8; 16] = unhex(k).try_into().unwrap();
                let mut buf = unhex(p);
                cipher_pair(&key).0.encrypt(&mut buf);
                assert_eq!(hex(&buf), f[2], "{line}");
            }
            "server_hash" => {
                let p: Vec<&str> = f[1].split(',').collect();
                assert_eq!(
                    server_hash(&from_utf16hex(p[0]), &unhex(p[1]), &unhex(p[2])),
                    f[2],
                    "{line}"
                );
            }
            "zlib" => {
                let raw = unhex(f[1]);
                let z = unhex(f[2]);
                assert!(deflate(&raw).len() <= z.len() + 8); // zlib-rs is not byte-identical to JDK zlib
                let mut env = BytesMut::new();
                write_varint(&mut env, raw.len() as i32);
                env.extend_from_slice(&z);
                assert_eq!(&decompress(Bytes::from(env), 256).unwrap()[..], &raw[..]);
            }
            k => panic!("unknown vector kind {k}"),
        }
    }
    let want = [
        ("angle", 12),
        ("bitset", 8),
        ("cfb8", 1),
        ("lpvec3", 10),
        ("server_hash", 2),
        ("string_r", 4008),
        ("string_w", 4),
        ("unangle", 7),
        ("varint", 12),
        ("varlong", 9),
        ("zlib", 1),
    ];
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), want);
}
