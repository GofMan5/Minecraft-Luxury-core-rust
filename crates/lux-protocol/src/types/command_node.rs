//! Flattened Brigadier tree of the `commands` packet (docs/protocol/05).

use crate::EncodeError;
use bytes::{BufMut, BytesMut};
use lux_core::Identifier;
use lux_data::builtin_registries::COMMAND_ARGUMENT_TYPE;

use crate::codec::{
    Decode, DecodeError, Encode, MAX_STRING_LENGTH, read_count, read_string, read_varint,
    write_count, write_string, write_varint,
};

/// Node flag bits.
pub mod flags {
    /// `flags & TYPE_MASK`: 0 root, 1 literal, 2 argument.
    pub const TYPE_MASK: i8 = 0x03;
    pub const EXECUTABLE: i8 = 0x04;
    pub const REDIRECT: i8 = 0x08;
    pub const CUSTOM_SUGGESTIONS: i8 = 0x10;
    pub const RESTRICTED: i8 = 0x20;
}

/// Optional `min`/`max` of the numeric Brigadier arguments: a flags byte (1 = min, 2 = max), then
/// the present bounds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Bounds<T> {
    pub min: Option<T>,
    pub max: Option<T>,
}

// port: net.minecraft.commands.synchronization.ArgumentUtils#createNumberFlags h=634b458f
impl<T: Encode> Encode for Bounds<T> {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        w.put_u8(u8::from(self.min.is_some()) | u8::from(self.max.is_some()) << 1);
        self.min
            .iter()
            .chain(&self.max)
            .try_for_each(|v| v.encode(w))?;
        Ok(())
    }
}

impl<T: Decode> Decode for Bounds<T> {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let f = u8::decode(r)?;
        Ok(Self {
            min: if f & 1 != 0 {
                Some(T::decode(r)?)
            } else {
                None
            },
            max: if f & 2 != 0 {
                Some(T::decode(r)?)
            } else {
                None
            },
        })
    }
}

/// `StringArgumentType.StringType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, crate::Encode, crate::Decode)]
pub enum StringType {
    SingleWord,
    QuotablePhrase,
    GreedyPhrase,
}

/// Network template of an argument type (`ArgumentTypeInfo.Template`).
#[derive(Debug, Clone, PartialEq)]
pub enum ArgumentProps {
    /// Singleton infos: nothing after the parser id.
    None,
    Float(Bounds<f32>),
    Double(Bounds<f64>),
    Integer(Bounds<i32>),
    Long(Bounds<i64>),
    String(StringType),
    /// `minecraft:entity` / `minecraft:score_holder` flag byte.
    Flags(u8),
    /// `minecraft:time` minimum ticks.
    Time(i32),
    /// Registry key of the `resource*` arguments.
    Registry(Identifier),
}

impl Encode for ArgumentProps {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match self {
            Self::None => {}
            Self::Float(b) => b.encode(w)?,
            Self::Double(b) => b.encode(w)?,
            Self::Integer(b) => b.encode(w)?,
            Self::Long(b) => b.encode(w)?,
            Self::String(t) => t.encode(w)?,
            Self::Flags(f) => w.put_u8(*f),
            Self::Time(t) => t.encode(w)?,
            Self::Registry(k) => k.encode(w)?,
        }
        Ok(())
    }
}

impl ArgumentProps {
    /// Reads the template of `minecraft:command_argument_type` entry `name`.
    fn decode_for(name: &str, r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(match name {
            "brigadier:float" => Self::Float(Decode::decode(r)?),
            "brigadier:double" => Self::Double(Decode::decode(r)?),
            "brigadier:integer" => Self::Integer(Decode::decode(r)?),
            "brigadier:long" => Self::Long(Decode::decode(r)?),
            "brigadier:string" => Self::String(Decode::decode(r)?),
            "minecraft:entity" | "minecraft:score_holder" => Self::Flags(u8::decode(r)?),
            "minecraft:time" => Self::Time(i32::decode(r)?),
            "minecraft:resource_or_tag"
            | "minecraft:resource_or_tag_key"
            | "minecraft:resource"
            | "minecraft:resource_key"
            | "minecraft:resource_selector" => Self::Registry(Decode::decode(r)?),
            _ => Self::None,
        })
    }
}

// port: net.minecraft.network.protocol.game.ClientboundCommandsPacket$NodeStub h=daa07567
#[derive(Debug, Clone, PartialEq)]
pub enum NodeStub {
    /// Root (type 0), an unused type 3, or an argument with an unknown parser id (vanilla's
    /// `null` stub: neither its properties nor its suggestion id are read): nothing is written.
    None,
    Literal(String),
    Argument {
        name: String,
        /// `minecraft:command_argument_type` registry id.
        parser: i32,
        props: ArgumentProps,
        /// Written iff present; must agree with [`flags::CUSTOM_SUGGESTIONS`].
        suggestions: Option<Identifier>,
    },
}

// port: net.minecraft.network.protocol.game.ClientboundCommandsPacket$Entry h=7b7a9d24
/// One node: `flags` is sent as-is, `redirect` only when [`flags::REDIRECT`] is set.
// deviation: the tree is not resolved or validated (vanilla's `NodeResolver` runs client-side).
#[derive(Debug, Clone, PartialEq)]
pub struct CommandNode {
    pub flags: i8,
    pub children: Vec<i32>,
    pub redirect: i32,
    pub stub: NodeStub,
}

impl Encode for CommandNode {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        // Vanilla derives the flags from the node, so a literal/argument stub can never disagree
        // with them. A `None` stub is not checked: a decoded unknown parser keeps its flags.
        let expected = match &self.stub {
            NodeStub::None => None,
            NodeStub::Literal(_) => Some((1, false)),
            NodeStub::Argument { suggestions, .. } => Some((2, suggestions.is_some())),
        };
        if expected.is_some_and(|(kind, suggestions)| {
            self.flags & flags::TYPE_MASK != kind
                || (self.flags & flags::CUSTOM_SUGGESTIONS != 0) != suggestions
        }) {
            return Err(EncodeError::Invalid(
                "command node flags disagree with its stub",
            ));
        }
        self.flags.encode(w)?;
        write_count(w, self.children.len(), i32::MAX as usize)?;
        self.children.iter().for_each(|c| write_varint(w, *c));
        if self.flags & flags::REDIRECT != 0 {
            write_varint(w, self.redirect);
        }
        match &self.stub {
            NodeStub::None => {}
            NodeStub::Literal(s) => write_string(w, s, MAX_STRING_LENGTH)?,
            NodeStub::Argument {
                name,
                parser,
                props,
                suggestions,
            } => {
                write_string(w, name, MAX_STRING_LENGTH)?;
                write_varint(w, *parser);
                props.encode(w)?;
                suggestions.iter().try_for_each(|s| s.encode(w))?;
            }
        }
        Ok(())
    }
}

// port: net.minecraft.network.protocol.game.ClientboundCommandsPacket#readNode h=b508efdd
impl Decode for CommandNode {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let flags = i8::decode(r)?;
        // `readVarIntArray()`: the count may not exceed the readable bytes
        let n = read_count(r, r.len())?;
        let children = (0..n).map(|_| read_varint(r)).collect::<Result<_, _>>()?;
        let redirect = if flags & flags::REDIRECT != 0 {
            read_varint(r)?
        } else {
            0
        };
        let stub = match flags & flags::TYPE_MASK {
            2 => {
                let name = read_string(r, MAX_STRING_LENGTH)?;
                let parser = read_varint(r)?;
                let Some(parser_name) = COMMAND_ARGUMENT_TYPE.name(parser) else {
                    return Ok(Self {
                        flags,
                        children,
                        redirect,
                        stub: NodeStub::None,
                    });
                };
                let props = ArgumentProps::decode_for(parser_name, r)?;
                let suggestions = if flags & flags::CUSTOM_SUGGESTIONS != 0 {
                    Some(Identifier::decode(r)?)
                } else {
                    None
                };
                NodeStub::Argument {
                    name,
                    parser,
                    props,
                    suggestions,
                }
            }
            1 => NodeStub::Literal(read_string(r, MAX_STRING_LENGTH)?),
            _ => NodeStub::None,
        };
        Ok(Self {
            flags,
            children,
            redirect,
            stub,
        })
    }
}
