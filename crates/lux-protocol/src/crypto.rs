//! Login cryptography (docs/protocol/01-connection-login.md §4).
//!
//! # RUSTSEC-2023-0071 (Marvin attack on `rsa`)
//! `rsa` 0.9 PKCS#1 v1.5 decryption is not constant-time, which in principle leaks the private
//! key through timing over many decryptions. Mitigations here and in the caller:
//! - the key pair is generated fresh per process (vanilla does the same) and never persisted,
//!   so a leaked key protects nothing after a restart and nothing is signed with it;
//! - `decrypt` is only reachable from the login `key` packet, once per connection, and only in
//!   state `KEY` — the server crate must keep the per-IP login throttle in front of it, which caps
//!   the number of timing samples an attacker can collect;
//! - the only secret it protects is one connection's AES key, which the attacker chose anyway
//!   for his own connection; recovering the private key allows MITM of other logins in the same
//!   process lifetime, which is the residual risk.
//!
//! - the private-key operation is RSA-blinded (`decrypt_blinded`), so only the padding check
//!   remains as a timing source.
//!
//! Revisit when `rsa` 0.10 (constant-time `crypto-bigint` backend) is pinned.

use aes::cipher::{BlockCipherEncrypt, KeyInit};
use rsa::pkcs8::EncodePublicKey;
use rsa::rand_core::OsRng;
use rsa::{Pkcs1v15Encrypt, RsaPrivateKey, RsaPublicKey};
use sha1::{Digest, Sha1};

/// Fast safe-Rust AES-128/CFB8 encryptor maintaining the 128-bit shift register in a `u128`.
#[derive(Clone)]
pub struct Cfb8Enc {
    cipher: aes::Aes128Enc,
    iv: u128,
}

impl Cfb8Enc {
    #[inline]
    pub fn encrypt(&mut self, data: &mut [u8]) {
        let mut iv = self.iv;
        for b in data.iter_mut() {
            let mut block = aes::Block::from(iv.to_be_bytes());
            self.cipher.encrypt_block(&mut block);
            let c = *b ^ block[0];
            *b = c;
            iv = (iv << 8) | u128::from(c);
        }
        self.iv = iv;
    }
}

/// Fast safe-Rust AES-128/CFB8 decryptor batching 16 independent lookahead blocks per
/// `Aes128Enc::encrypt_blocks` call (VAES/AES-NI pipelining) with zero `unsafe`.
#[derive(Clone)]
pub struct Cfb8Dec {
    cipher: aes::Aes128Enc,
    iv: u128,
}

impl Cfb8Dec {
    #[inline]
    pub fn decrypt(&mut self, data: &mut [u8]) {
        let mut iv = self.iv;
        let (chunks, tail) = data.as_chunks_mut::<16>();
        for chunk in chunks {
            let mut win = [0u8; 32];
            win[..16].copy_from_slice(&iv.to_be_bytes());
            win[16..].copy_from_slice(chunk);
            let mut blocks: [aes::Block; 16] = std::array::from_fn(|k| {
                let mut b = [0u8; 16];
                b.copy_from_slice(&win[k..k + 16]);
                aes::Block::from(b)
            });
            self.cipher.encrypt_blocks(&mut blocks);
            iv = u128::from_be_bytes(*chunk);
            for k in 0..16 {
                chunk[k] ^= blocks[k][0];
            }
        }
        for b in tail.iter_mut() {
            let c = *b;
            let mut block = aes::Block::from(iv.to_be_bytes());
            self.cipher.encrypt_block(&mut block);
            *b = c ^ block[0];
            iv = (iv << 8) | u128::from(c);
        }
        self.iv = iv;
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("RSA decryption failed")]
    Rsa(#[from] rsa::Error),
}

// port: net.minecraft.util.Crypt#generateKeyPair h=f9fbaa8a
pub struct ServerKeyPair {
    key: RsaPrivateKey,
    der: Vec<u8>,
}

impl ServerKeyPair {
    /// RSA-1024, as vanilla. Panics only if the OS RNG fails.
    pub fn generate() -> Self {
        let key = RsaPrivateKey::new(&mut OsRng, 1024).expect("RSA key generation");
        let der = RsaPublicKey::from(&key)
            .to_public_key_der()
            .expect("SPKI DER encoding")
            .as_bytes()
            .to_vec();
        ServerKeyPair { key, der }
    }

    /// X.509 `SubjectPublicKeyInfo` DER, as sent in clientbound `hello`.
    pub fn public_der(&self) -> &[u8] {
        &self.der
    }

    // port: net.minecraft.util.Crypt#decryptUsingKey h=c07eec20
    /// RSA/ECB/PKCS1Padding decryption of a `key` packet field.
    pub fn decrypt(&self, data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        // blinded: plain `decrypt` in 0.9 runs the private exponentiation without blinding
        Ok(self
            .key
            .decrypt_blinded(&mut OsRng, Pkcs1v15Encrypt, data)?)
    }
}

// port: net.minecraft.util.Crypt#getCipher h=ba74f876
/// AES-128/CFB8 with IV = key. One instance per direction, never reset.
pub fn cipher_pair(secret: &[u8; 16]) -> (Cfb8Enc, Cfb8Dec) {
    let cipher = aes::Aes128Enc::new(secret.into());
    let iv = u128::from_be_bytes(*secret);
    (
        Cfb8Enc {
            cipher: cipher.clone(),
            iv,
        },
        Cfb8Dec { cipher, iv },
    )
}

// port: net.minecraft.util.Crypt#digestData(String,PublicKey,SecretKey) h=c8943d53
/// The session-server hash: SHA-1 over ISO-8859-1(server_id) ‖ secret ‖ public DER, printed as
/// Java `new BigInteger(digest).toString(16)` (signed, lowercase, no leading zeros).
pub fn server_hash(server_id: &str, secret: &[u8], public_der: &[u8]) -> String {
    let mut sha = Sha1::new();
    if server_id.is_ascii() {
        sha.update(server_id.as_bytes());
    } else {
        // ISO-8859-1 encoder: anything above U+00FF becomes '?'
        let id: Vec<u8> = server_id
            .chars()
            .map(|c| u8::try_from(c).unwrap_or(b'?'))
            .collect();
        sha.update(&id);
    }
    let mut d: [u8; 20] = sha
        .chain_update(secret)
        .chain_update(public_der)
        .finalize()
        .into();
    let negative = d[0] & 0x80 != 0;
    if negative {
        // two's-complement negate the 160-bit big-endian value
        let mut carry = true;
        for b in d.iter_mut().rev() {
            let (v, c) = (!*b).overflowing_add(carry as u8);
            *b = v;
            carry = c;
        }
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut raw = [0u8; 40];
    for (i, &b) in d.iter().enumerate() {
        raw[i * 2] = HEX[(b >> 4) as usize];
        raw[i * 2 + 1] = HEX[(b & 0x0F) as usize];
    }
    let first_nz = raw.iter().position(|&b| b != b'0');
    match (negative, first_nz) {
        (_, None) => "0".to_owned(),
        (true, Some(pos)) => {
            let hex_str = std::str::from_utf8(&raw[pos..]).expect("ascii hex");
            let mut out = String::with_capacity(1 + hex_str.len());
            out.push('-');
            out.push_str(hex_str);
            out
        }
        (false, Some(pos)) => std::str::from_utf8(&raw[pos..])
            .expect("ascii hex")
            .to_owned(),
    }
}
