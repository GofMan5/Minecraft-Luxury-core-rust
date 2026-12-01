//! port: net.minecraft.server.network.ServerGamePacketListenerImpl @26.3

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use lux_jcompat::IntOpenHashSet;

static START_TIME: OnceLock<Instant> = OnceLock::new();
static LOGGED_UNHANDLED: OnceLock<Mutex<IntOpenHashSet>> = OnceLock::new();

pub fn monotonic_millis() -> i64 {
    let start = START_TIME.get_or_init(Instant::now);
    start.elapsed().as_millis() as i64
}

/// `StringUtil.isAllowedChatCharacter`: rejects `§` (U+00A7), control chars (< 0x20), and DEL (0x7F).
// port: net.minecraft.util.StringUtil#isAllowedChatCharacter h=8093fe73
pub fn is_allowed_chat(s: &str) -> bool {
    s.chars()
        .all(|c| c != '\u{00A7}' && c >= ' ' && c != '\u{007F}')
}

pub fn log_unhandled_once(packet_id: i32) {
    let set = LOGGED_UNHANDLED.get_or_init(|| Mutex::new(IntOpenHashSet::new()));
    let mut guard = set.lock().expect("unhandled log lock");
    if guard.insert(packet_id) {
        let name = lux_data::packets::play::serverbound::NAMES
            .get(packet_id as usize)
            .copied()
            .unwrap_or("unknown");
        tracing::debug!(packet_id, name, "ignoring unhandled M1 play packet");
    }
}
