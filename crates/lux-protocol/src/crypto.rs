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

use rsa::pkcs8::EncodePublicKey;
use rsa::rand_core::OsRng;
use rsa::{Pkcs1v15Encrypt, RsaPrivateKey, RsaPublicKey};
use sha1::{Digest, Sha1};

pub type Cfb8Enc = cfb8::Encryptor<aes::Aes128>;
pub type Cfb8Dec = cfb8::Decryptor<aes::Aes128>;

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
    use cfb8::cipher::KeyIvInit;
    (
        Cfb8Enc::new(secret.into(), secret.into()),
        Cfb8Dec::new(secret.into(), secret.into()),
    )
}

// port: net.minecraft.util.Crypt#digestData(String,PublicKey,SecretKey) h=c8943d53
/// The session-server hash: SHA-1 over ISO-8859-1(server_id) ‖ secret ‖ public DER, printed as
/// Java `new BigInteger(digest).toString(16)` (signed, lowercase, no leading zeros).
pub fn server_hash(server_id: &str, secret: &[u8], public_der: &[u8]) -> String {
    // ISO-8859-1 encoder: anything above U+00FF (one code point) becomes '?'
    let id: Vec<u8> = server_id
        .chars()
        .map(|c| u8::try_from(c).unwrap_or(b'?'))
        .collect();
    let mut d: [u8; 20] = Sha1::new()
        .chain_update(&id)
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
    let hex: String = d.iter().map(|b| format!("{b:02x}")).collect();
    let hex = hex.trim_start_matches('0');
    match (negative, hex.is_empty()) {
        (_, true) => "0".to_owned(),
        (true, false) => format!("-{hex}"),
        (false, false) => hex.to_owned(),
    }
}
