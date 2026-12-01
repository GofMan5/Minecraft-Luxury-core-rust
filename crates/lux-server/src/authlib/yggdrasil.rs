//! port: com.mojang.authlib.yggdrasil.YggdrasilMinecraftSessionService @26.3

use std::net::IpAddr;
use std::time::Duration;

use lux_core::{GameProfile, PropertyMap};
use serde_json::Value;
use uuid::Uuid;

pub const DEFAULT_HAS_JOINED_URL: &str =
    "https://sessionserver.mojang.com/session/minecraft/hasJoined";

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("session server unavailable: {0}")]
    Unavailable(String),
}

#[derive(Clone)]
pub struct Yggdrasil {
    http: reqwest::Client,
    base_url: String,
}

impl Default for Yggdrasil {
    fn default() -> Self {
        Self::new(DEFAULT_HAS_JOINED_URL)
    }
}

impl Yggdrasil {
    pub fn new(base_url: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(5))
            .build()
            .expect("reqwest client");
        Self {
            http,
            base_url: base_url.into(),
        }
    }

    pub async fn has_joined(
        &self,
        name: &str,
        server_hash: &str,
        ip: Option<IpAddr>,
    ) -> Result<Option<GameProfile>, AuthError> {
        let sep = if self.base_url.contains('?') {
            '&'
        } else {
            '?'
        };
        let mut url = format!(
            "{}{}username={}&serverId={}",
            self.base_url,
            sep,
            percent_encode(name),
            percent_encode(server_hash)
        );
        if let Some(addr) = ip {
            url.push_str("&ip=");
            url.push_str(&percent_encode(&addr.to_string()));
        }

        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| AuthError::Unavailable(e.to_string()))?;

        let status = resp.status();
        if status.is_server_error() {
            return Err(AuthError::Unavailable(format!("HTTP {status}")));
        }
        if status.is_client_error() {
            return Ok(None);
        }

        let body = resp
            .text()
            .await
            .map_err(|e| AuthError::Unavailable(e.to_string()))?;
        if body.trim().is_empty() {
            return Ok(None);
        }

        let Ok(json) = serde_json::from_str::<Value>(&body) else {
            return Ok(None);
        };
        let Some(raw_id) = json.get("id").and_then(Value::as_str) else {
            return Ok(None);
        };
        let Ok(uuid) = Uuid::parse_str(raw_id) else {
            return Ok(None);
        };
        let properties = json
            .get("properties")
            .map(PropertyMap::from_json)
            .unwrap_or_default();

        // `01-connection-login.md` §11.3: use requested name, not response name.
        Ok(Some(GameProfile {
            id: uuid,
            name: name.to_string(),
            properties,
        }))
    }
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}
