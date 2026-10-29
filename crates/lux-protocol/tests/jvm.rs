//! Cross-check against the real vanilla jar. `tests/jvm/Vectors.java` (run on JDK 25 with the
//! server classpath) prints reference vectors; `tests/data/vanilla_vectors.txt` is a saved copy
//! that every `cargo test` replays. `cargo test -p lux-protocol --test jvm -- --ignored` re-runs
//! the JVM live (skips if the reference tree is absent). Regenerate the fixture by redirecting the
//! JVM's stdout into it after a vanilla update.
//!
//! Packet level: `tests/fixtures/vanilla_packets.txt` holds every `via!` frame of `tests/packets.rs`
//! with the verdict of `tools/vectors/packets/Driver.java` (vanilla decodes it with registries
//! loaded, leaves no bytes, re-encodes it identically). `vanilla_packets` replays it on every run;
//! `cargo test -p lux-protocol --test jvm -- --ignored regen_vanilla_packets` rebuilds it.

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
    v.encode(&mut w).unwrap();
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
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/jvm/Vectors.java");
    java(&src, &[])
}

/// Runs a single-file Java program on JDK 25 with the vanilla server classpath (cwd = vanilla).
fn java(src: &Path, args: &[&std::ffi::OsStr]) -> Option<String> {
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
    let out = Command::new(java)
        .arg("-cp")
        .arg(cp)
        .arg(src)
        .args(args)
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

const PACKETS_FIXTURE: &str = "tests/fixtures/vanilla_packets.txt";

/// Verdicts other than `OK` that are vanilla behaviour, not codec bugs.
fn expected_non_ok(verdict: &str) -> bool {
    // Vanilla reads an unknown custom payload / query / query answer into a Discarded payload and
    // writes its body back empty (a discarded answer as present: `01`).
    verdict.starts_with("DIFF minecraft:custom_payload ")
        || verdict.starts_with("DIFF minecraft:custom_query ")
        || verdict.starts_with("DIFF minecraft:custom_query_answer ")
        // `command_node_props` is a codec-coverage tree with a self-redirecting root.
        || verdict.contains("Server sent an impossible command tree")
}

/// Our decoder must also take the frame and give back the same bytes.
fn rust_round_trip(dispatch: &str, frame: &[u8]) -> Result<Vec<u8>, String> {
    use lux_protocol::packets::{configuration, handshake, login, play, status};
    macro_rules! rt {
        ($($name:literal => $d:ty),* $(,)?) => {
            match dispatch {
                $($name => {
                    let mut r = frame;
                    let id = read_varint(&mut r).map_err(|e| format!("{e:?}"))?;
                    let p = <$d>::decode(id, r).map_err(|e| format!("{e:?}"))?;
                    let mut w = BytesMut::new();
                    p.encode_with_id(&mut w).map_err(|e| format!("{e:?}"))?;
                    Ok(w.to_vec())
                })*
                _ => Err(format!("unknown dispatch {dispatch}")),
            }
        };
    }
    rt! {
        "handshake::Serverbound" => handshake::Serverbound,
        "status::Serverbound" => status::Serverbound,
        "status::Clientbound" => status::Clientbound,
        "login::Serverbound" => login::Serverbound,
        "login::Clientbound" => login::Clientbound,
        "cfg::Serverbound" => configuration::Serverbound,
        "cfg::Clientbound" => configuration::Clientbound,
        "Serverbound" => play::Serverbound,
        "Clientbound" => play::Clientbound,
    }
}

fn check_packets(fixture: &str) {
    let mut n = 0;
    for line in fixture.lines() {
        let [dispatch, h, verdict]: [&str; 3] = line.splitn(3, '|').collect::<Vec<_>>()[..]
            .try_into()
            .unwrap();
        assert!(
            verdict.starts_with("OK ") || expected_non_ok(verdict),
            "vanilla: {line}"
        );
        assert_eq!(
            hex(&rust_round_trip(dispatch, &unhex(h)).unwrap()),
            h,
            "{line}"
        );
        n += 1;
    }
    assert!(n > 100, "only {n} frames");
}

#[test]
fn vanilla_packets() {
    check_packets(include_str!("fixtures/vanilla_packets.txt"));
}

#[test]
#[ignore = "needs D:/Projects/mc-reference (JDK 25 + vanilla 26.3 jar); rewrites the fixture"]
fn regen_vanilla_packets() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let frames = std::env::temp_dir().join(format!("lux_frames_{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&frames);
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let st = Command::new(cargo)
        .args(["test", "-p", "lux-protocol", "--test", "packets"])
        .env("LUX_DUMP_FRAMES", &frames)
        .current_dir(root)
        .status()
        .unwrap();
    assert!(st.success());
    // sorted and deduplicated so reruns diff cleanly
    let set: std::collections::BTreeSet<String> = std::fs::read_to_string(&frames)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    let lines: Vec<String> = set.into_iter().collect();
    std::fs::write(&frames, lines.join("\n") + "\n").unwrap();
    let driver = root.join("../../tools/vectors/packets/Driver.java");
    let Some(out) = java(&driver, &[frames.as_os_str()]) else {
        return;
    };
    let _ = std::fs::remove_file(&frames);
    check_packets(&out);
    std::fs::write(root.join(PACKETS_FIXTURE), out).unwrap();
}
