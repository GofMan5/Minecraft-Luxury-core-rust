//! `NbtIo` plus each tag type's `TagType.load` / `Tag.write`.
//!
//! Network NBT is nameless (`readAnyTag` / `writeAnyTag`); file NBT is a named root whose name
//! is skipped on read and written as `""` (`readUnnamedTag` / `writeUnnamedTagWithFallback`).

use std::io::{self, BufReader, Read, Write};

use flate2::Compression;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;

use crate::{CompoundTag, ListTag, NbtAccounter, NbtError, Tag, mutf8};

// ---------------------------------------------------------------- public API

/// `NbtIo.writeAnyTag` (`FriendlyByteBuf.writeNbt`): type byte, then the payload (none for
/// End). A string over 65535 encoded bytes fails like vanilla's EncoderException; `out` is
/// then left as it was.
// port: net.minecraft.nbt.NbtIo#writeAnyTag h=031a285e
pub fn write_network(tag: &Tag, out: &mut Vec<u8>) -> Result<(), NbtError> {
    let start = out.len();
    let mut w = Writer {
        out,
        fallback: false,
    };
    let r = w.root(tag, false);
    if r.is_err() {
        out.truncate(start);
    }
    r
}

/// `NbtIo.readAnyTag`: a `00` type byte yields `Tag::End` without touching the accounter.
// port: net.minecraft.nbt.NbtIo#readAnyTag h=a27c521e
pub fn read_network(r: &mut &[u8], acc: &mut NbtAccounter) -> Result<Tag, NbtError> {
    let id = read_i8(r)?;
    if id == 0 {
        Ok(Tag::End)
    } else {
        load(r, id, acc)
    }
}

/// `NbtIo.readUnnamedTag`: type byte, name (skipped), payload.
// port: net.minecraft.nbt.NbtIo#readUnnamedTag h=276ef3a5
pub fn read_unnamed<R: Read>(r: &mut R, acc: &mut NbtAccounter) -> Result<Tag, NbtError> {
    let id = read_i8(r)?;
    if id == 0 {
        return Ok(Tag::End);
    }
    let name_len = read_u16(r)?;
    skip(r, u64::from(name_len))?;
    load(r, id, acc)
}

/// `NbtIo.read(DataInput, NbtAccounter)`: an uncompressed named root that must be a compound.
// port: net.minecraft.nbt.NbtIo#read(DataInput,NbtAccounter) h=54affd4f
pub fn read<R: Read>(r: &mut R, acc: &mut NbtAccounter) -> Result<CompoundTag, NbtError> {
    match read_unnamed(r, acc)? {
        Tag::Compound(c) => Ok(c),
        _ => Err(NbtError::RootNotCompound),
    }
}

/// `NbtIo.readCompressed(InputStream, NbtAccounter)`: gzip (multi-member, like
/// `GZIPInputStream`) around [`read`].
// port: net.minecraft.nbt.NbtIo#readCompressed(InputStream,NbtAccounter) h=ca8736c5
pub fn read_compressed<R: Read>(r: R, acc: &mut NbtAccounter) -> Result<CompoundTag, NbtError> {
    read(&mut BufReader::new(MultiGzDecoder::new(r)), acc)
}

/// `NbtIo.writeUnnamedTagWithFallback` bytes: type byte, empty name, payload. A string over
/// 65535 encoded bytes is written as `""` (vanilla's `StringFallbackDataOutput`).
// port: net.minecraft.nbt.NbtIo#writeUnnamedTagWithFallback h=f2903220
pub fn write_unnamed(tag: &Tag, out: &mut Vec<u8>) {
    let mut w = Writer {
        out,
        fallback: true,
    };
    // Fallback mode never fails.
    let _ = w.root(tag, true);
}

/// `NbtIo.write(CompoundTag, DataOutput)`: uncompressed named root.
// port: net.minecraft.nbt.NbtIo#write(CompoundTag,DataOutput) h=7eec89a3
pub fn write<W: Write>(tag: &CompoundTag, mut w: W) -> io::Result<()> {
    let mut buf = Vec::new();
    write_unnamed_compound(tag, &mut buf);
    w.write_all(&buf)?;
    w.flush()
}

/// `NbtIo.writeCompressed(CompoundTag, OutputStream)`: gzip around [`write`]. The compressed
/// bytes are not expected to match the JVM's zlib output; the decompressed bytes do.
// port: net.minecraft.nbt.NbtIo#writeCompressed(CompoundTag,OutputStream) h=12052b71
pub fn write_compressed<W: Write>(tag: &CompoundTag, w: W) -> io::Result<()> {
    let mut buf = Vec::new();
    write_unnamed_compound(tag, &mut buf);
    let mut gz = GzEncoder::new(w, Compression::default());
    gz.write_all(&buf)?;
    gz.finish()?.flush()
}

fn write_unnamed_compound(tag: &CompoundTag, out: &mut Vec<u8>) {
    let mut w = Writer {
        out,
        fallback: true,
    };
    w.out.push(10);
    let _ = w.string("");
    let _ = w.compound(tag);
}

// ---------------------------------------------------------------- reading

fn eof(e: io::Error) -> NbtError {
    if e.kind() == io::ErrorKind::UnexpectedEof {
        NbtError::Eof
    } else {
        NbtError::Io(e)
    }
}

fn read_n<const N: usize, R: Read>(r: &mut R) -> Result<[u8; N], NbtError> {
    let mut b = [0; N];
    r.read_exact(&mut b).map_err(eof)?;
    Ok(b)
}

fn read_i8<R: Read>(r: &mut R) -> Result<i8, NbtError> {
    Ok(i8::from_be_bytes(read_n(r)?))
}

fn read_u16<R: Read>(r: &mut R) -> Result<u16, NbtError> {
    Ok(u16::from_be_bytes(read_n(r)?))
}

fn read_i32<R: Read>(r: &mut R) -> Result<i32, NbtError> {
    Ok(i32::from_be_bytes(read_n(r)?))
}

/// Reads exactly `len` bytes without trusting `len` for the allocation.
fn read_vec<R: Read>(r: &mut R, len: u64) -> Result<Vec<u8>, NbtError> {
    let mut v = Vec::new();
    r.take(len).read_to_end(&mut v).map_err(eof)?;
    if v.len() as u64 == len {
        Ok(v)
    } else {
        Err(NbtError::Eof)
    }
}

fn skip<R: Read>(r: &mut R, len: u64) -> Result<(), NbtError> {
    let n = io::copy(&mut r.take(len), &mut io::sink()).map_err(eof)?;
    if n == len { Ok(()) } else { Err(NbtError::Eof) }
}

/// `readUTF`; returns the string and its UTF-16 length.
fn read_utf<R: Read>(r: &mut R) -> Result<(String, usize), NbtError> {
    let len = read_u16(r)?;
    mutf8::decode(&read_vec(r, u64::from(len))?)
}

/// Payload of an array tag: accounted `24 + per * len`, then `len` BE elements of size `N`.
fn read_array<const N: usize, R: Read, T>(
    r: &mut R,
    acc: &mut NbtAccounter,
    from: fn([u8; N]) -> T,
) -> Result<Vec<T>, NbtError> {
    acc.account_bytes(24)?;
    let len = read_i32(r)?;
    acc.account_bytes_n(N as i64, len)?;
    // len >= 0 here: a negative len failed the accounting above.
    let bytes = read_vec(r, len as u64 * N as u64)?;
    Ok(bytes.as_chunks::<N>().0.iter().map(|c| from(*c)).collect())
}

/// `TagTypes.getType(id).load(input, accounter)`.
// port: net.minecraft.nbt.TagTypes#getType h=593f0357
fn load<R: Read>(r: &mut R, id: i8, acc: &mut NbtAccounter) -> Result<Tag, NbtError> {
    Ok(match id {
        // port: net.minecraft.nbt.EndTag#TYPE h=44e6b242
        0 => {
            acc.account_bytes(8)?;
            Tag::End
        }
        1 => {
            acc.account_bytes(9)?;
            Tag::Byte(read_i8(r)?)
        }
        2 => {
            acc.account_bytes(10)?;
            Tag::Short(i16::from_be_bytes(read_n(r)?))
        }
        3 => {
            acc.account_bytes(12)?;
            Tag::Int(read_i32(r)?)
        }
        4 => {
            acc.account_bytes(16)?;
            Tag::Long(i64::from_be_bytes(read_n(r)?))
        }
        5 => {
            acc.account_bytes(12)?;
            Tag::Float(f32::from_be_bytes(read_n(r)?))
        }
        6 => {
            acc.account_bytes(16)?;
            Tag::Double(f64::from_be_bytes(read_n(r)?))
        }
        // port: net.minecraft.nbt.ByteArrayTag#TYPE h=ef5ad0e5
        7 => Tag::ByteArray(read_array(r, acc, i8::from_be_bytes)?),
        // port: net.minecraft.nbt.StringTag#TYPE h=6de8d813
        8 => {
            acc.account_bytes(36)?;
            let (s, units) = read_utf(r)?;
            acc.account_bytes_n(2, units as i32)?;
            Tag::String(s)
        }
        9 => {
            acc.push_depth()?;
            let l = load_list(r, acc);
            acc.pop_depth();
            Tag::List(l?)
        }
        10 => {
            acc.push_depth()?;
            let c = load_compound(r, acc);
            acc.pop_depth();
            Tag::Compound(c?)
        }
        // port: net.minecraft.nbt.IntArrayTag#TYPE h=0556a769
        11 => Tag::IntArray(read_array(r, acc, i32::from_be_bytes)?),
        // port: net.minecraft.nbt.LongArrayTag#TYPE h=1bf03b8c
        12 => Tag::LongArray(read_array(r, acc, i64::from_be_bytes)?),
        _ => return Err(NbtError::InvalidTagId(id)),
    })
}

// port: net.minecraft.nbt.ListTag#TYPE h=d8d07be0
fn load_list<R: Read>(r: &mut R, acc: &mut NbtAccounter) -> Result<ListTag, NbtError> {
    acc.account_bytes(36)?;
    let ty = read_i8(r)?;
    let count = read_i32(r)?;
    if count < 0 {
        return Err(NbtError::NegativeListLength(count));
    }
    if ty == 0 && count > 0 {
        return Err(NbtError::MissingListType);
    }
    acc.account_bytes_n(4, count)?;
    let mut list = ListTag::new();
    for _ in 0..count {
        list.push_and_unwrap(load(r, ty, acc)?);
    }
    Ok(list)
}

// port: net.minecraft.nbt.CompoundTag#TYPE h=bbfa3f62
fn load_compound<R: Read>(r: &mut R, acc: &mut NbtAccounter) -> Result<CompoundTag, NbtError> {
    acc.account_bytes(48)?;
    let mut c = CompoundTag::new();
    loop {
        let ty = read_i8(r)?;
        if ty == 0 {
            return Ok(c);
        }
        let (key, units) = read_utf(r)?;
        acc.account_bytes(28)?;
        acc.account_bytes_n(2, units as i32)?;
        let tag = load(r, ty, acc)?;
        if c.insert(key, tag).is_none() {
            acc.account_bytes(36)?;
        }
    }
}

// ---------------------------------------------------------------- writing

struct Writer<'a> {
    out: &'a mut Vec<u8>,
    /// File path: over-long strings become `""` instead of failing.
    fallback: bool,
}

impl Writer<'_> {
    fn root(&mut self, tag: &Tag, named: bool) -> Result<(), NbtError> {
        self.out.push(tag.id());
        if tag.id() != 0 {
            if named {
                self.string("")?;
            }
            self.payload(tag)?;
        }
        Ok(())
    }

    // port: net.minecraft.nbt.NbtIo$StringFallbackDataOutput#writeUTF h=4a08e5c1
    fn string(&mut self, s: &str) -> Result<(), NbtError> {
        match mutf8::write(s, self.out) {
            Err(NbtError::StringTooLong(_)) if self.fallback => mutf8::write("", self.out),
            r => r,
        }
    }

    fn len(&mut self, n: usize) {
        // Java array/list lengths are ints; a Rust Vec beyond i32::MAX is not representable.
        self.out.extend_from_slice(&(n as i32).to_be_bytes());
    }

    fn payload(&mut self, tag: &Tag) -> Result<(), NbtError> {
        match tag {
            Tag::End => {}
            Tag::Byte(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::Short(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::Int(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::Long(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::Float(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::Double(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::ByteArray(v) => {
                self.len(v.len());
                self.out.extend(v.iter().map(|b| *b as u8));
            }
            Tag::String(s) => self.string(s)?,
            Tag::List(l) => self.list(l)?,
            Tag::Compound(c) => self.compound(c)?,
            Tag::IntArray(v) => {
                self.len(v.len());
                v.iter()
                    .for_each(|x| self.out.extend_from_slice(&x.to_be_bytes()));
            }
            Tag::LongArray(v) => {
                self.len(v.len());
                v.iter()
                    .for_each(|x| self.out.extend_from_slice(&x.to_be_bytes()));
            }
        }
        Ok(())
    }

    // port: net.minecraft.nbt.ListTag#write h=15d89e92
    fn list(&mut self, l: &ListTag) -> Result<(), NbtError> {
        let ty = l.element_type();
        self.out.push(ty);
        self.len(l.0.len());
        for t in &l.0 {
            match t {
                // wrapIfNeeded: a compound list writes non-wrapper compounds as-is…
                Tag::Compound(c) if ty == 10 && !c.is_wrapper() => self.compound(c)?,
                // …and everything else as {"": t}.
                _ if ty == 10 => {
                    self.named("", t)?;
                    self.out.push(0);
                }
                _ => self.payload(t)?,
            }
        }
        Ok(())
    }

    // port: net.minecraft.nbt.CompoundTag#write h=f9cbd86a
    fn compound(&mut self, c: &CompoundTag) -> Result<(), NbtError> {
        for (k, v) in c {
            self.named(k, v)?;
        }
        self.out.push(0);
        Ok(())
    }

    // port: net.minecraft.nbt.CompoundTag#writeNamedTag h=2a6796fd
    fn named(&mut self, name: &str, tag: &Tag) -> Result<(), NbtError> {
        self.out.push(tag.id());
        if tag.id() != 0 {
            self.string(name)?;
            self.payload(tag)?;
        }
        Ok(())
    }
}
