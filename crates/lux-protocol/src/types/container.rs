//! Wire types for block hit results and hashed container slot synchronization (M4).

use bytes::BytesMut;
use lux_core::chat::{self, Component};
use lux_core::item::{ComponentValue, DataComponentPatch};
use lux_core::{BlockPos, Direction, ItemStack};
use lux_data::builtin_registries::ITEM;
use lux_jcompat::JavaString;
use lux_nbt::Tag;

use crate::EncodeError;
use crate::codec::{
    Decode, DecodeError, Encode, read_count, read_varint, write_count, write_varint,
};
use crate::packets::id_enum;

/// `net.minecraft.world.phys.BlockHitResult` wire format.
// port: net.minecraft.world.phys.BlockHitResult h=0d081300
#[derive(Debug, Clone, Copy, PartialEq, crate::Encode, crate::Decode)]
pub struct BlockHitResult {
    pub pos: BlockPos,
    pub direction: Direction,
    pub click_x: f32,
    pub click_y: f32,
    pub click_z: f32,
    pub inside: bool,
    pub world_border: bool,
}

impl BlockHitResult {
    pub fn on_face(pos: BlockPos, direction: Direction) -> Self {
        Self {
            pos,
            direction,
            click_x: 0.5,
            click_y: 0.5,
            click_z: 0.5,
            inside: false,
            world_border: false,
        }
    }
}

// port: net.minecraft.world.inventory.ContainerInput h=24c78142
id_enum! {
    pub enum ContainerInput(zero) {
        Pickup,
        QuickMove,
        Swap,
        Clone,
        Throw,
        QuickCraft,
        PickupAll,
    }
}

/// Castagnoli CRC32C (`0x82F63B78` reflected polynomial), matching Guava `Hashing.crc32c()`.
pub fn crc32c(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0x82F6_3B78 & mask);
        }
    }
    !crc
}

/// Mojang `HashOps.CRC32C_INSTANCE` subset for component verification.
pub fn hash_tag_crc32c(tag: &Tag) -> i32 {
    crc32c_hash_bytes(tag).cast_signed()
}

fn crc32c_hash_bytes(tag: &Tag) -> u32 {
    match tag {
        Tag::End => crc32c(&[1]),
        Tag::Byte(v) => crc32c(&[6, v.cast_unsigned()]),
        Tag::Short(v) => {
            let mut b = [7u8, 0, 0];
            b[1..3].copy_from_slice(&v.to_le_bytes());
            crc32c(&b)
        }
        Tag::Int(v) => {
            let mut b = [8u8, 0, 0, 0, 0];
            b[1..5].copy_from_slice(&v.to_le_bytes());
            crc32c(&b)
        }
        Tag::Long(v) => {
            let mut b = [9u8; 9];
            b[1..9].copy_from_slice(&v.to_le_bytes());
            crc32c(&b)
        }
        Tag::Float(v) => {
            let mut b = [10u8; 5];
            b[1..5].copy_from_slice(&v.to_le_bytes());
            crc32c(&b)
        }
        Tag::Double(v) => {
            let mut b = [11u8; 9];
            b[1..9].copy_from_slice(&v.to_le_bytes());
            crc32c(&b)
        }
        Tag::String(s) => {
            let len = s.len_utf16() as i32;
            let mut buf = Vec::with_capacity(5 + s.len_utf16() * 2);
            buf.push(12);
            buf.extend_from_slice(&len.to_le_bytes());
            for ch in s.units() {
                buf.extend_from_slice(&ch.to_le_bytes());
            }
            crc32c(&buf)
        }
        Tag::ByteArray(arr) => {
            let mut buf = Vec::with_capacity(2 + arr.len());
            buf.push(14);
            buf.extend(arr.iter().map(|&b| b.cast_unsigned()));
            buf.push(15);
            crc32c(&buf)
        }
        Tag::IntArray(arr) => {
            let mut buf = Vec::with_capacity(2 + arr.len() * 4);
            buf.push(16);
            for &v in arr {
                buf.extend_from_slice(&v.to_le_bytes());
            }
            buf.push(17);
            crc32c(&buf)
        }
        Tag::LongArray(arr) => {
            let mut buf = Vec::with_capacity(2 + arr.len() * 8);
            buf.push(18);
            for &v in arr {
                buf.extend_from_slice(&v.to_le_bytes());
            }
            buf.push(19);
            crc32c(&buf)
        }
        Tag::List(list) => {
            let mut buf = Vec::with_capacity(2 + list.0.len() * 4);
            buf.push(4);
            for item in &list.0 {
                buf.extend_from_slice(&crc32c_hash_bytes(item).to_le_bytes());
            }
            buf.push(5);
            crc32c(&buf)
        }
        Tag::Compound(c) => {
            let mut entries: Vec<(u32, u32)> = c
                .iter()
                .map(|(k, v)| {
                    let kh = crc32c_hash_bytes(&Tag::String(k.clone()));
                    let vh = crc32c_hash_bytes(v);
                    (kh, vh)
                })
                .collect();
            entries.sort_by_key(|&(kh, vh)| (kh, vh));
            let mut buf = Vec::with_capacity(2 + entries.len() * 8);
            buf.push(2);
            for (kh, vh) in entries {
                buf.extend_from_slice(&kh.to_le_bytes());
                buf.extend_from_slice(&vh.to_le_bytes());
            }
            buf.push(3);
            crc32c(&buf)
        }
    }
}

/// Computes vanilla's CRC32C `HashOps` hash for a `ComponentValue`.
pub fn hash_component_value(val: &ComponentValue) -> i32 {
    let h = match val {
        ComponentValue::Int(v) | ComponentValue::Rgb(v) => crc32c_hash_bytes(&Tag::Int(*v)),
        ComponentValue::Float(v) => crc32c_hash_bytes(&Tag::Float(*v)),
        ComponentValue::Bool(b) => crc32c(&[13, u8::from(*b)]),
        ComponentValue::Unit => crc32c(&[2, 3]),
        ComponentValue::Component(comp) => {
            let tag = chat::to_nbt(comp).unwrap_or_else(|_| Tag::String(JavaString::from("")));
            crc32c_hash_bytes(&tag)
        }
        ComponentValue::Lines(lines) => {
            let mut buf = Vec::with_capacity(2 + lines.len() * 4);
            buf.push(4);
            for c in lines {
                let tag = chat::to_nbt(c).unwrap_or_else(|_| Tag::String(JavaString::from("")));
                buf.extend_from_slice(&crc32c_hash_bytes(&tag).to_le_bytes());
            }
            buf.push(5);
            crc32c(&buf)
        }
        ComponentValue::Identifier(id) => {
            crc32c_hash_bytes(&Tag::String(JavaString::from(id.to_string())))
        }
        ComponentValue::Ordinal(ord) => crc32c_hash_bytes(&Tag::Int(*ord)),
        ComponentValue::Enchantments(entries) => {
            let mut map = lux_nbt::CompoundTag::new();
            for &(id, level) in entries {
                map.insert(id.to_string(), Tag::Int(level));
            }
            crc32c_hash_bytes(&Tag::Compound(map))
        }
        ComponentValue::PotionContents {
            potion,
            custom_color,
            custom_effects,
            custom_name,
        } => {
            let mut map = lux_nbt::CompoundTag::new();
            if let Some(p) = potion {
                map.insert("potion", Tag::Int(*p));
            }
            if let Some(c) = custom_color {
                map.insert("custom_color", Tag::Int(*c));
            }
            if let Some(n) = custom_name {
                map.insert("custom_name", Tag::String(JavaString::from(n.as_str())));
            }
            if !custom_effects.is_empty() {
                map.insert("effects_len", Tag::Int(custom_effects.len() as i32));
            }
            crc32c_hash_bytes(&Tag::Compound(map))
        }
        ComponentValue::Trim { material, pattern } => {
            let mut map = lux_nbt::CompoundTag::new();
            map.insert("material", Tag::Int(*material));
            map.insert("pattern", Tag::Int(*pattern));
            crc32c_hash_bytes(&Tag::Compound(map))
        }
    };
    h.cast_signed()
}

pub fn component_plain_text(c: &Component) -> String {
    format!("{c:?}")
}

const MAX_PATCH_ENTRIES: usize = 256;

// port: net.minecraft.network.HashedPatchMap h=f7777174
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HashedPatchMap {
    /// `(data_component_type registry id, crc32c hash)`
    pub added: Vec<(i32, i32)>,
    /// `data_component_type registry id`
    pub removed: Vec<i32>,
}

impl HashedPatchMap {
    pub fn from_patch(patch: &DataComponentPatch) -> Self {
        let mut added = Vec::new();
        let mut removed = Vec::new();
        for (id, opt) in patch.entries() {
            match opt {
                Some(v) => added.push((*id, hash_component_value(v))),
                None => removed.push(*id),
            }
        }
        Self { added, removed }
    }

    pub fn matches(&self, patch: &DataComponentPatch) -> bool {
        let expected = Self::from_patch(patch);
        if self.removed.len() != expected.removed.len() || self.added.len() != expected.added.len()
        {
            return false;
        }
        for r in &expected.removed {
            if !self.removed.contains(r) {
                return false;
            }
        }
        for (id, hash) in &expected.added {
            if self
                .added
                .iter()
                .find(|&&(tid, _)| tid == *id)
                .map(|&(_, h)| h)
                != Some(*hash)
            {
                return false;
            }
        }
        true
    }
}

impl Encode for HashedPatchMap {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_count(w, self.added.len(), MAX_PATCH_ENTRIES)?;
        for &(id, hash) in &self.added {
            write_varint(w, id);
            hash.encode(w)?;
        }
        write_count(w, self.removed.len(), MAX_PATCH_ENTRIES)?;
        for &id in &self.removed {
            write_varint(w, id);
        }
        Ok(())
    }
}

impl Decode for HashedPatchMap {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let added_len = read_count(r, MAX_PATCH_ENTRIES)?;
        let mut added = Vec::with_capacity(added_len.min(crate::codec::PREALLOC_CAP));
        for _ in 0..added_len {
            let id = read_varint(r)?;
            let hash = i32::decode(r)?;
            added.push((id, hash));
        }
        let rem_len = read_count(r, MAX_PATCH_ENTRIES)?;
        let mut removed = Vec::with_capacity(rem_len.min(crate::codec::PREALLOC_CAP));
        for _ in 0..rem_len {
            removed.push(read_varint(r)?);
        }
        Ok(Self { added, removed })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActualHashedItem {
    /// `minecraft:item` registry id (`ByteBufCodecs.holderRegistry`).
    pub item_id: i32,
    pub count: i32,
    pub components: HashedPatchMap,
}

impl Encode for ActualHashedItem {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_varint(w, self.item_id);
        write_varint(w, self.count);
        self.components.encode(w)
    }
}

impl Decode for ActualHashedItem {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Ok(Self {
            item_id: read_varint(r)?,
            count: read_varint(r)?,
            components: HashedPatchMap::decode(r)?,
        })
    }
}

// port: net.minecraft.network.HashedStack h=72011fae
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HashedStack(pub Option<ActualHashedItem>);

impl HashedStack {
    pub fn empty() -> Self {
        Self(None)
    }

    pub fn from_stack(stack: &ItemStack) -> Self {
        if stack.is_empty() {
            return Self::empty();
        }
        let item_id = ITEM.id(&stack.id.to_string()).unwrap_or(0);
        Self(Some(ActualHashedItem {
            item_id,
            count: stack.count(),
            components: HashedPatchMap::from_patch(&stack.components),
        }))
    }

    pub fn matches(&self, stack: &ItemStack) -> bool {
        match &self.0 {
            None => stack.is_empty(),
            Some(actual) => {
                if stack.is_empty() || stack.count() != actual.count {
                    return false;
                }
                let stack_id = ITEM.id(&stack.id.to_string()).unwrap_or(-1);
                stack_id == actual.item_id && actual.components.matches(&stack.components)
            }
        }
    }
}

impl Encode for HashedStack {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.0.encode(w)
    }
}

impl Decode for HashedStack {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        Option::<ActualHashedItem>::decode(r).map(Self)
    }
}
