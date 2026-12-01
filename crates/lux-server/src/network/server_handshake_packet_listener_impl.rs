//! port: net.minecraft.server.network.ServerHandshakePacketListenerImpl @26.3

use lux_core::chat::Component;
use lux_data::version;
use lux_protocol::ConnectionProtocol;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::handshake::{ClientIntent, Intention, Serverbound};
use lux_protocol::packets::login::LoginDisconnect;

use crate::network::connection::ConnHandle;
use crate::network::server_login_packet_listener_impl::LoginHandler;
use crate::network::server_status_packet_listener_impl::StatusHandler;

pub enum HandshakeOutcome {
    Status(StatusHandler),
    Login(LoginHandler),
    Close,
}

// port: net.minecraft.server.network.ServerHandshakePacketListenerImpl#handleIntention h=1bd697fc
pub fn handle_intention(
    pkt: Serverbound,
    conn: &ConnHandle,
    enable_status: bool,
    accepts_transfers: bool,
    online_mode: bool,
    prevent_proxy_connections: bool,
    compression_threshold: i32,
) -> HandshakeOutcome {
    let Serverbound::Intention(Intention {
        protocol_version,
        intention,
        ..
    }) = pkt
    else {
        return HandshakeOutcome::Close;
    };

    match intention {
        ClientIntent::Status => {
            if !enable_status {
                conn.close_silent();
                return HandshakeOutcome::Close;
            }
            conn.setup_outbound_protocol(ConnectionProtocol::Status);
            conn.setup_inbound_protocol(ConnectionProtocol::Status);
            HandshakeOutcome::Status(StatusHandler::default())
        }
        ClientIntent::Login => begin_login(
            protocol_version,
            false,
            conn,
            online_mode,
            prevent_proxy_connections,
            compression_threshold,
        ),
        ClientIntent::Transfer => {
            if !accepts_transfers {
                conn.setup_outbound_protocol(ConnectionProtocol::Login);
                if let Ok(f) = PreparedFrame::new(&LoginDisconnect {
                    reason: Component::translatable(
                        "multiplayer.disconnect.transfers_disabled",
                        None,
                        vec![],
                    ),
                }) {
                    conn.send_raw_and_close(f);
                } else {
                    conn.close_silent();
                }
                HandshakeOutcome::Close
            } else {
                begin_login(
                    protocol_version,
                    true,
                    conn,
                    online_mode,
                    prevent_proxy_connections,
                    compression_threshold,
                )
            }
        }
    }
}

fn begin_login(
    protocol_version: i32,
    transferred: bool,
    conn: &ConnHandle,
    online_mode: bool,
    prevent_proxy_connections: bool,
    compression_threshold: i32,
) -> HandshakeOutcome {
    conn.setup_outbound_protocol(ConnectionProtocol::Login);
    if protocol_version != version::PROTOCOL {
        let key = if protocol_version < 754 {
            "multiplayer.disconnect.outdated_client"
        } else {
            "multiplayer.disconnect.incompatible"
        };
        let reason = Component::translatable(
            key,
            None,
            vec![lux_core::chat::TranslationArg::Str(version::NAME.into())],
        );
        if let Ok(f) = PreparedFrame::new(&LoginDisconnect { reason }) {
            conn.send_raw_and_close(f);
        } else {
            conn.close_silent();
        }
        return HandshakeOutcome::Close;
    }

    conn.setup_inbound_protocol(ConnectionProtocol::Login);
    HandshakeOutcome::Login(LoginHandler::new(
        online_mode,
        prevent_proxy_connections,
        compression_threshold,
        transferred,
    ))
}
