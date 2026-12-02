//! Network NBT: a nameless root (`NbtIo.writeAnyTag` / `readAnyTag`), docs/protocol/00 §14.6.
//!
//! The `ByteBufCodecs` NBT codecs map onto types: [`Tag`] is `TAG`, [`CompoundTag`] is
//! `COMPOUND_TAG` (both with the default 2 MiB / depth-512 quota), [`Trusted`] wraps either for the
//! unlimited-heap `TRUSTED_*` codecs, and [`OptionalCompound`] is `OPTIONAL_COMPOUND_TAG`
//! (End = absent; not the bool-prefixed `Option<T>`).

use crate::EncodeError;
use bytes::{BufMut, BytesMut};
use lux_nbt::{CompoundTag, NbtAccounter, Tag};

use super::{Decode, DecodeError, Encode};

/// `FriendlyByteBuf.writeNbt`: `None` is written as End (`00`). Fails on a string over 65535
/// encoded bytes (vanilla's `EncoderException`).
// port: net.minecraft.network.FriendlyByteBuf#writeNbt(ByteBuf,Tag) h=c46c2764
pub fn write_nbt(w: &mut BytesMut, tag: Option<&Tag>) -> Result<(), EncodeError> {
    std::thread_local! {
        static NBT_SCRATCH: std::cell::RefCell<Vec<u8>> =
            std::cell::RefCell::new(Vec::with_capacity(512));
    }
    NBT_SCRATCH.with(|cell| {
        let mut out = cell.borrow_mut();
        out.clear();
        lux_nbt::write_network(tag.unwrap_or(&Tag::End), &mut out)?;
        w.put_slice(&out);
        if out.capacity() > 65_536 {
            *out = Vec::with_capacity(512);
        }
        Ok(())
    })
}

fn write_compound_nbt(w: &mut BytesMut, tag: &CompoundTag) -> Result<(), EncodeError> {
    std::thread_local! {
        static COMPOUND_SCRATCH: std::cell::RefCell<Vec<u8>> =
            std::cell::RefCell::new(Vec::with_capacity(512));
    }
    COMPOUND_SCRATCH.with(|cell| {
        let mut out = cell.borrow_mut();
        out.clear();
        lux_nbt::write_network_compound(tag, &mut out)?;
        w.put_slice(&out);
        if out.capacity() > 65_536 {
            *out = Vec::with_capacity(512);
        }
        Ok(())
    })
}

/// `FriendlyByteBuf.readNbt(ByteBuf, NbtAccounter)`: End reads as `None`.
// port: net.minecraft.network.FriendlyByteBuf#readNbt(ByteBuf,NbtAccounter) h=8be44c04
pub fn read_nbt(r: &mut &[u8], acc: &mut NbtAccounter) -> Result<Option<Tag>, DecodeError> {
    Ok(match lux_nbt::read_network(r, acc)? {
        Tag::End => None,
        t => Some(t),
    })
}

/// `ByteBufCodecs.tagCodec`: End is an error both ways.
// port: net.minecraft.network.codec.ByteBufCodecs#tagCodec h=69f2a7bc
fn read_tag(r: &mut &[u8], mut acc: NbtAccounter) -> Result<Tag, DecodeError> {
    read_nbt(r, &mut acc)?.ok_or(DecodeError::Invalid("Expected non-null compound tag"))
}

fn write_tag(w: &mut BytesMut, tag: &Tag) -> Result<(), EncodeError> {
    if *tag == Tag::End {
        return Err(EncodeError::Invalid("Expected non-null compound tag"));
    }
    write_nbt(w, Some(tag))
}

// port: net.minecraft.network.codec.ByteBufCodecs#compoundTagCodec h=1a7764eb
fn into_compound(tag: Tag) -> Result<CompoundTag, DecodeError> {
    match tag {
        Tag::Compound(c) => Ok(c),
        // ponytail: vanilla appends the tag as SNBT ("Not a compound tag: <tag>"); add once
        // lux-nbt has an SNBT printer.
        _ => Err(DecodeError::Invalid("Not a compound tag")),
    }
}

impl Encode for Tag {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_tag(w, self)?;
        Ok(())
    }
}

impl Decode for Tag {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        read_tag(r, NbtAccounter::default_quota())
    }
}

impl Encode for CompoundTag {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        write_compound_nbt(w, self)
    }
}

impl Decode for CompoundTag {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        into_compound(Tag::decode(r)?)
    }
}

/// `TRUSTED_TAG` / `TRUSTED_COMPOUND_TAG`: same bytes, unlimited heap quota on read.
#[derive(Debug, Clone, PartialEq)]
pub struct Trusted<T>(pub T);

impl Encode for Trusted<Tag> {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.0.encode(w)?;
        Ok(())
    }
}

impl Decode for Trusted<Tag> {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        read_tag(r, NbtAccounter::unlimited_heap()).map(Trusted)
    }
}

impl Encode for Trusted<CompoundTag> {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        self.0.encode(w)?;
        Ok(())
    }
}

impl Decode for Trusted<CompoundTag> {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        into_compound(Trusted::<Tag>::decode(r)?.0).map(Trusted)
    }
}

/// `OPTIONAL_COMPOUND_TAG` (`FriendlyByteBuf.readNbt(ByteBuf)`): End = `None`, default quota.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OptionalCompound(pub Option<CompoundTag>);

impl Encode for OptionalCompound {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        match &self.0 {
            Some(c) => c.encode(w)?,
            None => write_nbt(w, None)?,
        }
        Ok(())
    }
}

impl Decode for OptionalCompound {
    // port: net.minecraft.network.FriendlyByteBuf#readNbt(ByteBuf) h=bb68a47b
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        read_nbt(r, &mut NbtAccounter::default_quota())?
            .map(into_compound)
            .transpose()
            .map(OptionalCompound)
    }
}
