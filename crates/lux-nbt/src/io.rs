//! `NbtIo` plus each tag type's `TagType.load` / `Tag.write`.
//!
//! Network NBT is nameless (`readAnyTag` / `writeAnyTag`); file NBT is a named root whose name
//! is skipped on read and written as `""` (`readUnnamedTag` / `writeUnnamedTagWithFallback`).

use std::io::{self, BufReader, Read, Write};

use flate2::Compression;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;
use lux_jcompat::JavaString;
use lux_jcompat::java_hash::{double_to_long_bits, float_to_int_bits};
use lux_jcompat::java_util::Iter;

use crate::{CompoundTag, ListTag, NbtAccounter, NbtError, Tag, mutf8};

// ---------------------------------------------------------------- public API

/// `NbtIo.writeAnyTag` (`FriendlyByteBuf.writeNbt`): type byte, then the payload (none for
/// End). A string over 65535 encoded bytes fails like vanilla's EncoderException; `out` is
/// then left as it was.
// port: net.minecraft.nbt.NbtIo#writeAnyTag h=031a285e
pub fn write_network(tag: &Tag, out: &mut Vec<u8>) -> Result<(), NbtError> {
    let start = out.len();
    let mut w = Writer { out, file: false };
    let r = w.root(tag, false);
    if r.is_err() {
        out.truncate(start);
    }
    r
}

/// Zero-clone `NbtIo.writeAnyTag` directly from a `&CompoundTag` reference.
pub fn write_network_compound(tag: &CompoundTag, out: &mut Vec<u8>) -> Result<(), NbtError> {
    let start = out.len();
    let mut w = Writer { out, file: false };
    w.out.push(10);
    let r = w.compound(tag);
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
/// 65535 encoded bytes is written as `""` (vanilla's `StringFallbackDataOutput`); floats and
/// doubles go through `floatToIntBits`/`doubleToLongBits`, so every NaN is canonical.
// port: net.minecraft.nbt.NbtIo#writeUnnamedTagWithFallback h=f2903220
pub fn write_unnamed(tag: &Tag, out: &mut Vec<u8>) {
    let mut w = Writer { out, file: true };
    // Fallback mode never fails.
    let _ = w.root(tag, true);
}

/// `NbtIo.write(CompoundTag, DataOutput)`: uncompressed named root. As with
/// [`write_unnamed`], NaNs are written canonical (`floatToIntBits`/`doubleToLongBits`).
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
    let mut w = Writer { out, file: true };
    w.out.push(10);
    let _ = w.string(&JavaString::EMPTY);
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
fn read_utf<R: Read>(r: &mut R) -> Result<(JavaString, usize), NbtError> {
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

/// A list or compound whose children are still being read.
enum Open {
    List {
        list: ListTag,
        ty: i8,
        left: i32,
    },
    /// `key` is the name of the child being read.
    Compound {
        c: CompoundTag,
        key: JavaString,
    },
}

/// `TagTypes.getType(id).load(input, accounter)`.
///
/// Iterative rather than recursive (vanilla recurses), so depth 512 needs no deep native
/// stack; the order of reads, accounting and depth push/pop is vanilla's.
// port: net.minecraft.nbt.TagTypes#getType h=593f0357
// deviation: vanilla's `NbtIo.readTagSafe` wraps an IOException from here (EOF, bad UTF,
// invalid tag id) in `ReportedNbtException` (crash report "Loading NBT data"); the port
// returns the underlying `NbtError` (`Eof`, `InvalidTagId`, ...) unwrapped.
fn load<R: Read>(r: &mut R, id: i8, acc: &mut NbtAccounter) -> Result<Tag, NbtError> {
    let mut open = Vec::new();
    let res = load_open(r, id, acc, &mut open);
    if res.is_err() {
        // Vanilla's `finally { accounter.popDepth(); }` of every container still open.
        open.iter().for_each(|_| acc.pop_depth());
    }
    res
}

fn load_open<R: Read>(
    r: &mut R,
    mut id: i8,
    acc: &mut NbtAccounter,
    open: &mut Vec<Open>,
) -> Result<Tag, NbtError> {
    loop {
        // Start a tag of type `id`; `done` is set once a whole tag has been read.
        let mut done = match id {
            // port: net.minecraft.nbt.ListTag#TYPE h=d8d07be0
            9 => {
                acc.push_depth()?;
                open.push(Open::List {
                    list: ListTag::new(),
                    ty: 0,
                    left: 0,
                });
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
                if let Some(Open::List { ty: t, left, .. }) = open.last_mut() {
                    (*t, *left) = (ty, count);
                }
                None
            }
            // port: net.minecraft.nbt.CompoundTag#TYPE h=bbfa3f62
            10 => {
                acc.push_depth()?;
                open.push(Open::Compound {
                    c: CompoundTag::new(),
                    key: JavaString::EMPTY,
                });
                acc.account_bytes(48)?;
                None
            }
            _ => Some(load_leaf(r, id, acc)?),
        };
        // Hand finished tags to their parent until one needs another child.
        loop {
            let Some(top) = open.last_mut() else {
                return Ok(done.expect("a tag finishes before the stack empties"));
            };
            match top {
                Open::List { list, ty, left } => {
                    if let Some(t) = done.take() {
                        list.push_and_unwrap(t);
                    }
                    if *left > 0 {
                        *left -= 1;
                        id = *ty;
                        break;
                    }
                }
                Open::Compound { c, key } => {
                    if let Some(t) = done.take()
                        && c.insert(std::mem::take(key), t).is_none()
                    {
                        acc.account_bytes(36)?;
                    }
                    let ty = read_i8(r)?;
                    if ty != 0 {
                        let (k, units) = read_utf(r)?;
                        acc.account_bytes(28)?;
                        acc.account_bytes_n(2, units as i32)?;
                        *key = k;
                        id = ty;
                        break;
                    }
                }
            }
            acc.pop_depth();
            done = Some(match open.pop() {
                Some(Open::List { list, .. }) => Tag::List(list),
                Some(Open::Compound { c, .. }) => Tag::Compound(c),
                None => unreachable!(),
            });
        }
    }
}

/// Every tag type except list and compound.
fn load_leaf<R: Read>(r: &mut R, id: i8, acc: &mut NbtAccounter) -> Result<Tag, NbtError> {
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
            Tag::float(f32::from_be_bytes(read_n(r)?))
        }
        6 => {
            acc.account_bytes(16)?;
            Tag::double(f64::from_be_bytes(read_n(r)?))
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
        // port: net.minecraft.nbt.IntArrayTag#TYPE h=0556a769
        11 => Tag::IntArray(read_array(r, acc, i32::from_be_bytes)?),
        // port: net.minecraft.nbt.LongArrayTag#TYPE h=1bf03b8c
        12 => Tag::LongArray(read_array(r, acc, i64::from_be_bytes)?),
        _ => return Err(NbtError::InvalidTagId(id)),
    })
}

// ---------------------------------------------------------------- writing

struct Writer<'a> {
    out: &'a mut Vec<u8>,
    /// File path (`DataOutputStream`): over-long strings become `""` instead of failing, and
    /// floats go through `floatToIntBits`/`doubleToLongBits` (canonical NaN). The network
    /// path (Netty `ByteBuf.writeFloat`) writes the raw bits.
    file: bool,
}

impl Writer<'_> {
    fn root(&mut self, tag: &Tag, named: bool) -> Result<(), NbtError> {
        self.out.push(tag.id());
        if tag.id() != 0 {
            if named {
                self.string(&JavaString::EMPTY)?;
            }
            self.payload(tag)?;
        }
        Ok(())
    }

    // port: net.minecraft.nbt.NbtIo$StringFallbackDataOutput#writeUTF h=4a08e5c1
    fn string(&mut self, s: &JavaString) -> Result<(), NbtError> {
        match mutf8::write(s, self.out) {
            Err(NbtError::StringTooLong { .. }) if self.file => {
                mutf8::write(&JavaString::EMPTY, self.out)
            }
            r => r,
        }
    }

    fn len(&mut self, n: usize) {
        // Java array/list lengths are ints; a Rust Vec beyond i32::MAX is not representable.
        self.out.extend_from_slice(&(n as i32).to_be_bytes());
    }

    fn payload(&mut self, tag: &Tag) -> Result<(), NbtError> {
        self.nested(Vec::new(), Some(tag))
    }

    fn compound(&mut self, c: &CompoundTag) -> Result<(), NbtError> {
        self.nested(vec![Frame::Compound(c.iter())], None)
    }

    /// Lists and compounds, iterative rather than recursive (vanilla recurses) so depth 512
    /// needs no deep native stack; the bytes are vanilla's. `next` is a payload to write before
    /// resuming the innermost open container.
    fn nested<'t>(
        &mut self,
        mut open: Vec<Frame<'t>>,
        mut next: Option<&'t Tag>,
    ) -> Result<(), NbtError> {
        loop {
            match next.take() {
                // port: net.minecraft.nbt.ListTag#write h=15d89e92
                Some(Tag::List(l)) => {
                    let ty = l.element_type();
                    self.out.push(ty);
                    self.len(l.0.len());
                    open.push(Frame::List {
                        wrap: ty == 10,
                        items: l.0.iter(),
                    });
                }
                Some(Tag::Compound(c)) => open.push(Frame::Compound(c.iter())),
                Some(t) => self.leaf(t)?,
                None => {}
            }
            let Some(top) = open.last_mut() else {
                return Ok(());
            };
            match top {
                Frame::List { wrap, items } => match items.next() {
                    // wrapIfNeeded: a compound list writes non-wrapper compounds as-is…
                    Some(t @ Tag::Compound(c)) if *wrap && !c.is_wrapper() => next = Some(t),
                    // …and everything else as {"": t}.
                    Some(t) if *wrap => {
                        open.push(Frame::End);
                        next = self.named(&JavaString::EMPTY, t)?;
                    }
                    Some(t) => next = Some(t),
                    None => {
                        open.pop();
                    }
                },
                // port: net.minecraft.nbt.CompoundTag#write h=f9cbd86a
                Frame::Compound(entries) => match entries.next() {
                    Some((k, v)) => next = self.named(k, v)?,
                    None => {
                        self.out.push(0);
                        open.pop();
                    }
                },
                Frame::End => {
                    self.out.push(0);
                    open.pop();
                }
            }
        }
    }

    /// Writes the type byte and, unless End, the name; returns the payload still to write.
    // port: net.minecraft.nbt.CompoundTag#writeNamedTag h=2a6796fd
    fn named<'t>(&mut self, name: &JavaString, tag: &'t Tag) -> Result<Option<&'t Tag>, NbtError> {
        self.out.push(tag.id());
        if tag.id() == 0 {
            return Ok(None);
        }
        self.string(name)?;
        Ok(Some(tag))
    }

    /// Payload of every tag type except list and compound.
    fn leaf(&mut self, tag: &Tag) -> Result<(), NbtError> {
        match tag {
            Tag::End => {}
            Tag::Byte(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::Short(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::Int(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::Long(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::Float(v) if self.file => self
                .out
                .extend_from_slice(&float_to_int_bits(*v).to_be_bytes()),
            Tag::Double(v) if self.file => self
                .out
                .extend_from_slice(&double_to_long_bits(*v).to_be_bytes()),
            Tag::Float(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::Double(v) => self.out.extend_from_slice(&v.to_be_bytes()),
            Tag::ByteArray(v) => {
                self.len(v.len());
                self.out.extend(v.iter().map(|b| *b as u8));
            }
            Tag::String(s) => self.string(s)?,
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
            Tag::List(_) | Tag::Compound(_) => unreachable!("handled by `nested`"),
        }
        Ok(())
    }
}

/// A list or compound whose children are still being written.
enum Frame<'t> {
    /// `wrap`: a compound-typed list, whose other elements are written as `{"": t}`.
    List {
        wrap: bool,
        items: std::slice::Iter<'t, Tag>,
    },
    Compound(Iter<'t, JavaString, Tag>),
    /// Closes a `{"": t}` wrapper once `t` is written.
    End,
}
