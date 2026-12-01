//! Packets per connection protocol (docs/protocol/01–05) and the wire codecs of the `lux-core`
//! value types they carry.
//!
//! Every state module has a `Serverbound` / `Clientbound` dispatch enum. Packets this port does not
//! model decode to `Unhandled { id, body }` when the id is valid for the state.
// deviation: all 144 clientbound + 69 serverbound play packets are modeled; remaining non-play
// ids (if any) decode as `Unhandled` rather than rejecting valid registered protocol ids.

pub mod common;
pub mod configuration;
pub mod handshake;
pub mod login;
pub mod play;
pub mod status;

use crate::EncodeError;
use bytes::{Bytes, BytesMut};
use lux_core::chat::{self, Component};
use lux_core::{
    BlockPos, ChunkPos, Direction, GameProfile, GameType, Identifier, Property, PropertyMap,
    SectionPos,
};
use lux_nbt::Tag;

use crate::codec::nbt::Trusted;
use crate::codec::{
    Decode, DecodeError, Encode, MAX_STRING_LENGTH, read_count, read_string, read_varint,
    write_count, write_string, write_varint,
};

// port: net.minecraft.resources.Identifier#STREAM_CODEC h=b0853343
impl Encode for Identifier {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_string(w, &self.to_string(), MAX_STRING_LENGTH)?;
        Ok(())
    }
}

impl Decode for Identifier {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Identifier::parse(&read_string(r, MAX_STRING_LENGTH)?)
            .map_err(|_| DecodeError::Invalid("Invalid identifier"))
    }
}

// port: net.minecraft.network.chat.ComponentSerialization#TRUSTED_STREAM_CODEC h=2c3b4ed2
impl Encode for Component {
    /// Fails when the component has no NBT form (vanilla's `EncoderException`).
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        chat::to_nbt(self)
            .map_err(EncodeError::Component)?
            .encode(w)
    }
}

impl Decode for Component {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        chat::from_nbt(&Trusted::<Tag>::decode(r)?.0)
            .map_err(|_| DecodeError::Invalid("Failed to decode component"))
    }
}

const MAX_PROPERTIES: usize = 16;

// port: net.minecraft.network.codec.ByteBufCodecs#GAME_PROFILE_PROPERTIES h=1ae2974a
impl Encode for PropertyMap {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_count(w, self.values().len(), MAX_PROPERTIES)?;
        for p in self.values() {
            write_string(w, &p.name, 64)?;
            write_string(w, &p.value, MAX_STRING_LENGTH)?;
            match &p.signature {
                Some(s) => {
                    true.encode(w)?;
                    write_string(w, s, 1024)?;
                }
                None => false.encode(w)?,
            }
        }
        Ok(())
    }
}

impl Decode for PropertyMap {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let n = read_count(r, MAX_PROPERTIES)?;
        let mut map = PropertyMap::default();
        for _ in 0..n {
            let mut p = Property::new(read_string(r, 64)?, read_string(r, MAX_STRING_LENGTH)?);
            p.signature = if bool::decode(r)? {
                Some(read_string(r, 1024)?)
            } else {
                None
            };
            map.put(p);
        }
        Ok(map)
    }
}

// port: net.minecraft.network.codec.ByteBufCodecs#GAME_PROFILE h=94979be0
impl Encode for GameProfile {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.id.encode(w)?;
        write_string(w, &self.name, 16)?;
        self.properties.encode(w)?;
        Ok(())
    }
}

impl Decode for GameProfile {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let mut p = GameProfile::new(uuid::Uuid::decode(r)?, read_string(r, 16)?);
        p.properties = PropertyMap::decode(r)?;
        Ok(p)
    }
}

// port: net.minecraft.core.BlockPos#STREAM_CODEC h=4cee35fe
impl Encode for BlockPos {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.as_long().encode(w)?;
        Ok(())
    }
}

impl Decode for BlockPos {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        i64::decode(r).map(BlockPos::of)
    }
}

// port: net.minecraft.world.level.ChunkPos#STREAM_CODEC h=77a61a1f
impl Encode for ChunkPos {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.as_long().encode(w)?;
        Ok(())
    }
}

impl Decode for ChunkPos {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        i64::decode(r).map(ChunkPos::unpack)
    }
}

// port: net.minecraft.core.SectionPos#STREAM_CODEC h=babbbfd8
impl Encode for SectionPos {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.as_long().encode(w)?;
        Ok(())
    }
}

impl Decode for SectionPos {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        i64::decode(r).map(SectionPos::of_long)
    }
}

// port: net.minecraft.core.Direction#STREAM_CODEC h=d2ef67ce
impl Encode for Direction {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.get_3d_data_value());
        Ok(())
    }
}

impl Decode for Direction {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let id = read_varint(r)?;
        Ok(Direction::VALUES[id.rem_euclid(6) as usize])
    }
}

// port: net.minecraft.world.level.GameType#STREAM_CODEC h=d3b24927
impl Encode for GameType {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.get_id());
        Ok(())
    }
}

impl Decode for GameType {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        read_varint(r).map(GameType::by_id)
    }
}

/// Bytes that run to the end of the packet (`DiscardedPayload` and friends), capped at `MAX`.
// deviation: vanilla skips unknown payload bytes; they are kept here so a proxy/bot can read them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rest<const MAX: usize>(pub Bytes);

impl<const MAX: usize> Encode for Rest<MAX> {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        crate::codec::check_len("payload", self.0.len(), MAX)?;
        w.extend_from_slice(&self.0);
        Ok(())
    }
}

impl<const MAX: usize> Decode for Rest<MAX> {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        if r.len() > MAX {
            return Err(DecodeError::TooLarge {
                what: "payload",
                len: r.len(),
            });
        }
        let b = Bytes::copy_from_slice(r);
        *r = &[];
        Ok(Self(b))
    }
}

/// VarInt-encoded enum backed by `ByIdMap.continuous` with the given out-of-bounds strategy
/// (`wrap` = `WRAP`, `zero` = `ZERO`).
macro_rules! id_enum {
    ($(#[$m:meta])* $vis:vis enum $name:ident ($s:ident) { $($v:ident),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        $vis enum $name { $($v),+ }
        impl $name {
            pub const ALL: &[Self] = &[$(Self::$v),+];
        }
        impl $crate::Encode for $name {
            fn encode(&self, w: &mut ::bytes::BytesMut) -> Result<(), $crate::EncodeError> {
                $crate::codec::write_varint(w, *self as i32);
                Ok(())
            }
        }
        impl $crate::Decode for $name {
            fn decode(r: &mut &[u8]) -> Result<Self, $crate::DecodeError> {
                let id = $crate::codec::read_varint(r)?;
                Ok(Self::ALL[id_enum!(@idx $s, id, Self::ALL.len())])
            }
        }
    };
    (@idx wrap, $id:expr, $n:expr) => { $id.rem_euclid($n as i32) as usize };
    (@idx zero, $id:expr, $n:expr) => {
        usize::try_from($id).ok().filter(|&i| i < $n).unwrap_or(0)
    };
}
pub(crate) use id_enum;

/// Dispatch enum for one direction of one protocol: `decode(id, body)` → typed packet.
macro_rules! dispatch {
    ($(#[$m:meta])* $name:ident, $count:path { $($var:ident($ty:ty)),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq)]
        #[allow(clippy::large_enum_variant, reason = "one short-lived value per packet; boxing would add an allocation to every decode")]
        pub enum $name {
            $($var($ty),)*
            /// A valid id this port does not model; `body` is the packet without its id.
            Unhandled { id: i32, body: ::bytes::Bytes },
        }

        impl $name {
            /// Decodes the body of packet `id` (the id VarInt already stripped).
            pub fn decode(id: i32, body: &[u8]) -> Result<Self, $crate::DecodeError> {
                Ok(match id {
                    $(x if x == <$ty as $crate::Packet>::ID => Self::$var($crate::codec::decode_exact(body)?),)*
                    _ if (0..$count as i32).contains(&id) => Self::Unhandled {
                        id,
                        body: ::bytes::Bytes::copy_from_slice(body),
                    },
                    _ => return Err($crate::DecodeError::BadEnum(id)),
                })
            }

            pub fn id(&self) -> i32 {
                match self {
                    $(Self::$var(_) => <$ty as $crate::Packet>::ID,)*
                    Self::Unhandled { id, .. } => *id,
                }
            }

            /// Writes the id VarInt followed by the body.
            pub fn encode_with_id(&self, w: &mut ::bytes::BytesMut) -> Result<(), $crate::EncodeError> {
                $crate::codec::write_varint(w, self.id());
                match self {
                    $(Self::$var(p) => $crate::Encode::encode(p, w)?,)*
                    Self::Unhandled { body, .. } => w.extend_from_slice(body),
                }
                Ok(())
            }

            pub fn is_terminal(&self) -> bool {
                match self {
                    $(Self::$var(p) => $crate::Packet::is_terminal(p),)*
                    Self::Unhandled { .. } => false,
                }
            }

            pub fn is_skippable(&self) -> bool {
                match self {
                    $(Self::$var(p) => $crate::Packet::is_skippable(p),)*
                    Self::Unhandled { .. } => false,
                }
            }
        }

        $(impl From<$ty> for $name {
            fn from(p: $ty) -> Self {
                Self::$var(p)
            }
        })*
    };
}
pub(crate) use dispatch;
