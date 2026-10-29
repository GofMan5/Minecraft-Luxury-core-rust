//! port: net.minecraft.core.particles.ParticleTypes @26.3
//!
//! Particle options on the wire: a `minecraft:particle_type` registry id followed by the options
//! codec of that type. The option classes are tiny, so they share this module.

use bytes::BytesMut;
use lux_core::BlockPos;
use lux_data::builtin_registries::{PARTICLE_TYPE, POSITION_SOURCE_TYPE};
use lux_jcompat::mth;

use crate::EncodeError;
use crate::codec::{Decode, DecodeError, Encode, read_varint, write_varint};
use crate::types::item_stack::ItemStackTemplate;

/// One `ParticleOptions` value.
#[derive(Debug, Clone, PartialEq)]
pub struct Particle {
    /// `minecraft:particle_type` registry id.
    pub type_id: i32,
    pub options: ParticleOptions,
}

/// The per-type payload; which variant a type carries is fixed by `ParticleTypes` registration.
#[derive(Debug, Clone, PartialEq)]
pub enum ParticleOptions {
    /// `SimpleParticleType`: no payload.
    Simple,
    /// `BlockParticleOption`: a block state id.
    Block(i32),
    Geyser {
        water_blocks: i32,
    },
    GeyserBase {
        water_blocks: i32,
        burst_impulse_base: f32,
    },
    Power(f32),
    /// `scale` is clamped to `[0.01, 4.0]` on decode, like the vanilla constructor.
    Dust {
        color: i32,
        scale: f32,
    },
    DustColorTransition {
        from_color: i32,
        to_color: i32,
        scale: f32,
    },
    Spell {
        color: i32,
        power: f32,
    },
    Color(i32),
    SculkCharge(f32),
    Vibration {
        destination: PositionSource,
        arrival_in_ticks: i32,
    },
    Trail {
        target: [f64; 3],
        color: i32,
        duration: i32,
    },
    Shriek(i32),
    /// `ItemParticleOption`.
    Item(ItemStackTemplate),
}

// port: net.minecraft.world.level.gameevent.PositionSource#STREAM_CODEC h=b53b75a0
#[derive(Debug, Clone, PartialEq)]
pub enum PositionSource {
    Block(BlockPos),
    Entity { id: i32, y_offset: f32 },
}

// port: net.minecraft.core.particles.ScalableParticleOptionsBase#ScalableParticleOptionsBase(float) h=21d5a2d2
fn clamp_scale(scale: f32) -> f32 {
    mth::clamp_f32(scale, 0.01, 4.0)
}

// port: net.minecraft.core.particles.ParticleTypes#STREAM_CODEC h=cc62d9b0
impl Encode for Particle {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.type_id);
        match &self.options {
            ParticleOptions::Simple => {}
            ParticleOptions::Block(state) => write_varint(w, *state),
            ParticleOptions::Geyser { water_blocks } => water_blocks.encode(w)?,
            ParticleOptions::GeyserBase {
                water_blocks,
                burst_impulse_base,
            } => {
                water_blocks.encode(w)?;
                burst_impulse_base.encode(w)?;
            }
            ParticleOptions::Power(v) | ParticleOptions::SculkCharge(v) => v.encode(w)?,
            ParticleOptions::Dust { color, scale } => {
                color.encode(w)?;
                scale.encode(w)?;
            }
            ParticleOptions::DustColorTransition {
                from_color,
                to_color,
                scale,
            } => {
                from_color.encode(w)?;
                to_color.encode(w)?;
                scale.encode(w)?;
            }
            ParticleOptions::Spell { color, power } => {
                color.encode(w)?;
                power.encode(w)?;
            }
            ParticleOptions::Color(c) => c.encode(w)?,
            ParticleOptions::Vibration {
                destination,
                arrival_in_ticks,
            } => {
                destination.encode(w)?;
                write_varint(w, *arrival_in_ticks);
            }
            ParticleOptions::Trail {
                target,
                color,
                duration,
            } => {
                target.encode(w)?;
                color.encode(w)?;
                write_varint(w, *duration);
            }
            ParticleOptions::Shriek(delay) => write_varint(w, *delay),
            ParticleOptions::Item(item) => item.encode(w)?,
        }
        Ok(())
    }
}

impl Decode for Particle {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let type_id = read_varint(r)?;
        let name = PARTICLE_TYPE
            .name(type_id)
            .ok_or(DecodeError::Invalid("Unknown particle type"))?;
        let options = match name.strip_prefix("minecraft:").unwrap_or(name) {
            "block" | "block_marker" | "falling_dust" | "dust_pillar" | "block_crumble" => {
                ParticleOptions::Block(read_varint(r)?)
            }
            "geyser" | "geyser_plume" => ParticleOptions::Geyser {
                water_blocks: i32::decode(r)?,
            },
            "geyser_base" | "geyser_poof" => ParticleOptions::GeyserBase {
                water_blocks: i32::decode(r)?,
                burst_impulse_base: f32::decode(r)?,
            },
            "dragon_breath" => ParticleOptions::Power(f32::decode(r)?),
            "dust" => ParticleOptions::Dust {
                color: i32::decode(r)?,
                scale: clamp_scale(f32::decode(r)?),
            },
            "dust_color_transition" => ParticleOptions::DustColorTransition {
                from_color: i32::decode(r)?,
                to_color: i32::decode(r)?,
                scale: clamp_scale(f32::decode(r)?),
            },
            "effect" | "instant_effect" => ParticleOptions::Spell {
                color: i32::decode(r)?,
                power: f32::decode(r)?,
            },
            "entity_effect" | "tinted_leaves" | "flash" => ParticleOptions::Color(i32::decode(r)?),
            "sculk_charge" => ParticleOptions::SculkCharge(f32::decode(r)?),
            "item" => ParticleOptions::Item(ItemStackTemplate::decode(r)?),
            "vibration" => ParticleOptions::Vibration {
                destination: PositionSource::decode(r)?,
                arrival_in_ticks: read_varint(r)?,
            },
            "trail" => ParticleOptions::Trail {
                target: Decode::decode(r)?,
                color: i32::decode(r)?,
                duration: read_varint(r)?,
            },
            "shriek" => ParticleOptions::Shriek(read_varint(r)?),
            _ => ParticleOptions::Simple,
        };
        Ok(Self { type_id, options })
    }
}

impl Encode for PositionSource {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match self {
            Self::Block(pos) => {
                write_varint(w, position_source_id("minecraft:block"));
                pos.encode(w)?;
            }
            Self::Entity { id, y_offset } => {
                write_varint(w, position_source_id("minecraft:entity"));
                write_varint(w, *id);
                y_offset.encode(w)?;
            }
        }
        Ok(())
    }
}

impl Decode for PositionSource {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let id = read_varint(r)?;
        match POSITION_SOURCE_TYPE.name(id) {
            Some("minecraft:block") => Ok(Self::Block(BlockPos::decode(r)?)),
            Some("minecraft:entity") => Ok(Self::Entity {
                id: read_varint(r)?,
                y_offset: f32::decode(r)?,
            }),
            _ => Err(DecodeError::Invalid("Unknown position source type")),
        }
    }
}

fn position_source_id(name: &str) -> i32 {
    POSITION_SOURCE_TYPE
        .id(name)
        .expect("built-in position source type")
}
