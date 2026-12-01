//! Golden packet-sequence helpers for comparing server startup and play flows.

use crate::normalize::{NormalizedPacket, normalize_transcript};
use lux_client::TranscriptEntry;

/// Returns ordered packet names (`["C->S minecraft:...", "S->C minecraft:..."]`) for structural
/// ordering checks against the protocol contracts in `docs/protocol/`.
pub fn ordered_packet_names(entries: &[TranscriptEntry]) -> Vec<String> {
    normalize_transcript(entries)
        .into_iter()
        .map(|p: NormalizedPacket| format!("{} {}", p.direction, p.name))
        .collect()
}
