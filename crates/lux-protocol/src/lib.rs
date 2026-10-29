//! Wire layer: codecs, framing, compression, encryption, legacy ping, and the packets of every
//! connection protocol (`packets/*`) with their composite types (`types/*`).

// Lets `#[derive(Encode, Decode, Packet)]` (which emits `::lux_protocol::…`) work inside this crate.
extern crate self as lux_protocol;

pub mod codec;
pub mod compression;
pub mod crypto;
pub mod frame;
pub mod legacy_ping;
pub mod packets;
pub mod state;
pub mod types;

pub use bytes;
pub use codec::{Decode, DecodeError, Encode, EncodeError};
pub use lux_protocol_derive::{Decode, Encode, Packet};
pub use state::{ConnectionProtocol, PacketFlow};

/// One protocol packet. `ID` is the VarInt written before the fields.
pub trait Packet: Encode + Decode {
    const ID: i32;
    const NAME: &'static str;
    const PROTOCOL: ConnectionProtocol;
    const FLOW: PacketFlow;

    /// Terminal packets switch the connection protocol after being handled (ARCHITECTURE §5.5).
    fn is_terminal(&self) -> bool {
        false
    }

    /// An encode error on a skippable packet drops the packet (debug log) instead of closing
    /// the connection, like vanilla's `SkipPacketEncoderException`.
    // port: net.minecraft.network.protocol.Packet#isSkippable h=f3dc92c5
    fn is_skippable(&self) -> bool {
        false
    }
}
