//! Transcript normalizer stripping nondeterministic UUIDs, session IDs, and keep-alive cookies.

use lux_client::TranscriptEntry;
use lux_core::chat::{Component, ComponentContents, TranslationArg};
use lux_protocol::ConnectionProtocol;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedPacket {
    pub direction: &'static str,
    pub protocol: ConnectionProtocol,
    pub name: String,
    pub body_len: usize,
}

/// Renders a [`Component`] tree into deterministic text containing literal strings and
/// translation keys/args so tests can match messages without depending on localization files.
pub fn component_summary(c: &Component) -> String {
    let mut out = String::new();
    append_summary(c, &mut out);
    out
}

fn append_summary(c: &Component, out: &mut String) {
    match &c.contents {
        ComponentContents::Text(t) => out.push_str(t),
        ComponentContents::Translatable { key, args, .. } => {
            out.push('[');
            out.push_str(key);
            for arg in args {
                out.push(' ');
                match arg {
                    TranslationArg::Str(s) => out.push_str(s),
                    TranslationArg::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                    TranslationArg::Number(n) => out.push_str(&format!("{n:?}")),
                    TranslationArg::Component(sub) => append_summary(sub, out),
                }
            }
            out.push(']');
        }
        ComponentContents::Keybind(k) => out.push_str(k),
        ComponentContents::Score { name, objective } => {
            out.push_str(name);
            out.push(':');
            out.push_str(objective);
        }
        ComponentContents::Selector { selector, .. } => out.push_str(selector),
        ComponentContents::Nbt { path, .. } => out.push_str(path),
        ComponentContents::Object { .. } => out.push_str("<object>"),
    }
    for sib in &c.siblings {
        append_summary(sib, out);
    }
}

pub fn normalize_transcript(entries: &[TranscriptEntry]) -> Vec<NormalizedPacket> {
    entries
        .iter()
        .map(|e| NormalizedPacket {
            direction: match e.direction {
                lux_client::TranscriptDirection::ClientToServer => "C->S",
                lux_client::TranscriptDirection::ServerToClient => "S->C",
            },
            protocol: e.protocol,
            name: e.packet_name.clone(),
            body_len: e.body.len(),
        })
        .collect()
}
