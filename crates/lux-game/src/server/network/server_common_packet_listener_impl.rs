//! port: net.minecraft.server.network.ServerCommonPacketListenerImpl @26.3

use std::sync::atomic::Ordering;

use lux_core::chat::Component;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::configuration;
use lux_protocol::packets::play;

use crate::server::network::connection::ConnRef;

pub const KEEP_ALIVE_INTERVAL_MS: i64 = 15_000;

/// Keepalive timer (`ServerCommonPacketListenerImpl#keepConnectionAlive`).
pub fn keep_connection_alive(conn: &ConnRef, now_millis: i64, in_play: bool) {
    let shared = conn.common();
    let last = shared.keep_alive_time.load(Ordering::Relaxed);
    if now_millis - last < KEEP_ALIVE_INTERVAL_MS {
        return;
    }
    if shared.keep_alive_pending.load(Ordering::Relaxed) {
        conn.disconnect(Component::translatable("disconnect.timeout", None, vec![]));
        return;
    }
    if shared.closed.load(Ordering::Relaxed) {
        conn.disconnect(Component::translatable("disconnect.timeout", None, vec![]));
        return;
    }
    shared.keep_alive_pending.store(true, Ordering::Relaxed);
    shared.keep_alive_time.store(now_millis, Ordering::Relaxed);
    shared
        .keep_alive_challenge
        .store(now_millis, Ordering::Relaxed);

    let frame = if in_play {
        PreparedFrame::new(&play::ClientboundKeepAlive { id: now_millis })
    } else {
        PreparedFrame::new(&configuration::ClientboundKeepAlive { id: now_millis })
    };
    if let Ok(f) = frame {
        conn.send(f);
    }
}

/// Handles `ServerboundKeepAlive` on either IO or region/game thread.
// port: net.minecraft.server.network.ServerCommonPacketListenerImpl#handleKeepAlive h=b4c21dc5
pub fn handle_keep_alive(conn: &ConnRef, challenge: i64, now_millis: i64) {
    let shared = conn.common();
    if shared.keep_alive_pending.load(Ordering::Relaxed)
        && challenge == shared.keep_alive_challenge.load(Ordering::Relaxed)
    {
        let sent_at = shared.keep_alive_time.load(Ordering::Relaxed);
        let rtt = (now_millis - sent_at).clamp(0, i32::MAX as i64) as i32;
        let old = shared.latency.load(Ordering::Relaxed);
        let next = (old * 3 + rtt) / 4;
        shared.latency.store(next, Ordering::Relaxed);
        shared.keep_alive_pending.store(false, Ordering::Relaxed);
    } else {
        conn.disconnect(Component::translatable("disconnect.timeout", None, vec![]));
    }
}
