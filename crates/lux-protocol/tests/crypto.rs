//! Login crypto: session hash vectors, AES/CFB8 vector, RSA round-trip.

use lux_protocol::crypto::{ServerKeyPair, cipher_pair, server_hash};
use rsa::pkcs8::DecodePublicKey;
use rsa::{Pkcs1v15Encrypt, RsaPublicKey};

#[test]
fn server_hash_vectors() {
    // the well-known vectors: SHA-1 of the name alone
    assert_eq!(
        server_hash("Notch", &[], &[]),
        "4ed1f46bbe04bc756bcb17c0c7ce3e4632f06a48"
    );
    assert_eq!(
        server_hash("jeb_", &[], &[]),
        "-7c9d5b0044c130109a5d7b5fb5c317c02b4e28c1"
    );
    assert_eq!(
        server_hash("simon", &[], &[]),
        "88e16a1019277b15d58faf0541e11910eb756f6"
    );
    // the parts are simply concatenated
    assert_eq!(
        server_hash("", b"Not", b"ch"),
        server_hash("Notch", &[], &[])
    );
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn cfb8_vector_and_chunking() {
    // JCE "AES/CFB8/NoPadding" with IV = key, from tests/jvm
    let key: [u8; 16] = core::array::from_fn(|i| i as u8);
    let plain = b"The quick brown fox jumps over the lazy dog";
    let expect = unhex(
        "5eb44639981b73c74762c48f7d973120307c8f1aa88b0e6db30e4abda49393d9828e35c494ff4a4bc6e4f1",
    );
    let (mut e, mut d) = cipher_pair(&key);
    let mut buf = plain.to_vec();
    // encrypting in pieces equals encrypting at once (stream state carries over)
    let (a, b) = buf.split_at_mut(7);
    e.encrypt(a);
    e.encrypt(b);
    assert_eq!(buf, expect);
    for c in buf.chunks_mut(5) {
        d.decrypt(c);
    }
    assert_eq!(&buf[..], plain);
}

#[test]
fn rsa_roundtrip() {
    let kp = ServerKeyPair::generate();
    let der = kp.public_der();
    // SubjectPublicKeyInfo of a 1024-bit key: SEQUENCE of 159 bytes
    assert_eq!(&der[..3], &[0x30, 0x81, 0x9f]);
    assert_eq!(der.len(), 162);
    let pubkey = RsaPublicKey::from_public_key_der(der).unwrap();
    let secret = [0x5Au8; 16];
    let ct = pubkey
        .encrypt(&mut rsa::rand_core::OsRng, Pkcs1v15Encrypt, &secret)
        .unwrap();
    assert_eq!(ct.len(), 128);
    assert_eq!(kp.decrypt(&ct).unwrap(), secret);
    assert!(kp.decrypt(&[0u8; 128]).is_err());
    assert!(kp.decrypt(&[]).is_err());
}
