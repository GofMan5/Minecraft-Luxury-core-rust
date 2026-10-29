//! port: net.minecraft.world.level.chunk.Palette @26.3 h=19b899c0
//!
//! The four palette implementations (single value, linear, hash map, global) as one enum.
//! `PaletteResize` callbacks become `Err(new_bits)` from `id_for`; the container resizes.

use bytes::{Buf, BytesMut};

use crate::varint;

/// `net.minecraft.core.IdMap`: the global value ↔ network id mapping (block-state or
/// biome registry).
pub trait IdMap<T> {
    /// Network id of `value`, `-1` if absent.
    fn get_id(&self, value: T) -> i32;
    fn by_id(&self, id: i32) -> Option<T>;
    fn size(&self) -> i32;

    // port: net.minecraft.core.IdMap#byIdOrThrow h=67c3577c
    fn by_id_or_throw(&self, id: i32) -> Result<T, String> {
        self.by_id(id)
            .ok_or_else(|| format!("No value with id {id}"))
    }
}

/// Local id → value mapping of one container.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Palette<T> {
    /// `None` until the first `id_for`.
    Single(Option<T>),
    Linear {
        bits: i32,
        values: Vec<T>,
    },
    /// ponytail: linear scan instead of an identity hash map; ≤256 entries, swap in a map
    /// if profiling shows it.
    HashMap {
        bits: i32,
        values: Vec<T>,
    },
    Global,
}

/// `MissingPaletteEntryException`.
fn missing(index: i32) -> String {
    format!("Missing Palette entry for index {index}.")
}

impl<T: Copy + Eq> Palette<T> {
    /// Local id for `value`, adding it if there is room; `Err(bits)` asks the owner to
    /// resize to `bits` and retry.
    // port: net.minecraft.world.level.chunk.LinearPalette#idFor h=79fd5f04
    pub fn id_for(&mut self, value: T, global: &dyn IdMap<T>) -> Result<i32, i32> {
        match self {
            Palette::Single(Some(v)) if *v != value => Err(1),
            Palette::Single(v) => {
                *v = Some(value);
                Ok(0)
            }
            Palette::Linear { bits, values } => {
                if let Some(i) = values.iter().position(|v| *v == value) {
                    Ok(i as i32)
                } else if values.len() < 1 << *bits {
                    values.push(value);
                    Ok(values.len() as i32 - 1)
                } else {
                    Err(*bits + 1)
                }
            }
            Palette::HashMap { bits, values } => match values.iter().position(|v| *v == value) {
                Some(i) => Ok(i as i32),
                None => {
                    values.push(value);
                    let id = values.len() as i32 - 1;
                    if id >= 1 << *bits {
                        Err(*bits + 1)
                    } else {
                        Ok(id)
                    }
                }
            },
            Palette::Global => Ok(global.get_id(value).max(0)),
        }
    }

    // port: net.minecraft.world.level.chunk.HashMapPalette#valueFor h=5a181361
    pub fn value_for(&self, index: i32, global: &dyn IdMap<T>) -> Result<T, String> {
        match self {
            Palette::Single(v) => v
                .filter(|_| index == 0)
                .ok_or_else(|| format!("Missing Palette entry for id {index}.")),
            Palette::Linear { values, .. } | Palette::HashMap { values, .. } => {
                usize::try_from(index)
                    .ok()
                    .and_then(|i| values.get(i).copied())
                    .ok_or_else(|| missing(index))
            }
            Palette::Global => global.by_id(index).ok_or_else(|| missing(index)),
        }
    }

    // port: net.minecraft.world.level.chunk.LinearPalette#read h=f41aeb42
    pub fn read(&mut self, input: &mut impl Buf, global: &dyn IdMap<T>) -> Result<(), String> {
        let capacity = match self {
            Palette::Linear { bits, .. } | Palette::HashMap { bits, .. } => 1 << *bits,
            _ => i32::MAX,
        };
        match self {
            Palette::Single(v) => *v = Some(global.by_id_or_throw(varint::read(input)?)?),
            Palette::Linear { values, .. } | Palette::HashMap { values, .. } => {
                let size = varint::read(input)?;
                // deviation: vanilla's linear palette dies on an array index and the hash map
                // grows without bound; both reject more than 1<<bits entries here.
                if !(0..=capacity).contains(&size) {
                    return Err(format!("Invalid palette size {size}"));
                }
                values.clear();
                for _ in 0..size {
                    values.push(global.by_id_or_throw(varint::read(input)?)?);
                }
            }
            Palette::Global => {}
        }
        Ok(())
    }

    /// Panics on an uninitialized single-value palette, as vanilla does.
    // port: net.minecraft.world.level.chunk.SingleValuePalette#write h=22ff1357
    pub fn write(&self, out: &mut BytesMut, global: &dyn IdMap<T>) {
        match self {
            Palette::Single(v) => varint::write(out, global.get_id(Self::init(v))),
            Palette::Linear { values, .. } | Palette::HashMap { values, .. } => {
                varint::write(out, values.len() as i32);
                for v in values {
                    varint::write(out, global.get_id(*v));
                }
            }
            Palette::Global => {}
        }
    }

    // port: net.minecraft.world.level.chunk.LinearPalette#getSerializedSize h=cf054023
    pub fn serialized_size(&self, global: &dyn IdMap<T>) -> usize {
        match self {
            Palette::Single(v) => varint::byte_size(global.get_id(Self::init(v))),
            Palette::Linear { values, .. } | Palette::HashMap { values, .. } => {
                varint::byte_size(values.len() as i32)
                    + values
                        .iter()
                        .map(|v| varint::byte_size(global.get_id(*v)))
                        .sum::<usize>()
            }
            Palette::Global => 0,
        }
    }

    // port: net.minecraft.world.level.chunk.GlobalPalette#getSize h=c6451068
    pub fn size(&self, global: &dyn IdMap<T>) -> i32 {
        match self {
            Palette::Single(_) => 1,
            Palette::Linear { values, .. } | Palette::HashMap { values, .. } => values.len() as i32,
            Palette::Global => global.size(),
        }
    }

    fn init(v: &Option<T>) -> T {
        v.expect("Use of an uninitialized palette")
    }
}
