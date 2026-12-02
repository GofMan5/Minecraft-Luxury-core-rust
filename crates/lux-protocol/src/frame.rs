//! Length-prefixed framing + optional compression envelope + optional AES/CFB8 (§10.4).
//! Sans-IO: callers feed raw socket bytes into `FrameReader` and send what `FrameWriter` appends.

use std::sync::{Arc, OnceLock};

use bytes::{Buf, BufMut, Bytes, BytesMut};

use crate::codec::{DecodeError, read_varint, varint_size, write_varint};
use crate::compression::{decompress_tls, deflate, deflate_fast};
use crate::crypto::{Cfb8Dec, Cfb8Enc, cipher_pair};
use crate::{EncodeError, Packet};

/// Largest frame body a 3-byte VarInt header can describe.
pub const MAX_FRAME_BODY: usize = (1 << 21) - 1;

/// Any of these ends the connection (vanilla: `DecoderException`/`EncoderException` → disconnect).
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("length wider than 21-bit")]
    HeaderTooWide,
    #[error("Frame length cannot be zero")]
    ZeroLength,
    #[error("Badly compressed packet - size of {size} is below server threshold of {threshold}")]
    BelowThreshold { size: i32, threshold: u32 },
    #[error("Badly compressed packet - size of {0} is larger than protocol maximum of 8388608")]
    TooLarge(usize),
    #[error(
        "Badly compressed packet - actual length of uncompressed payload {actual} is does not match declared size {declared}"
    )]
    SizeMismatch { actual: usize, declared: usize },
    #[error("corrupt zlib stream: {0}")]
    Inflate(std::io::Error),
    #[error(transparent)]
    Decode(#[from] DecodeError),
    #[error(transparent)]
    Encode(#[from] EncodeError),
    #[error("Packet too big (is {0}, should be less than 8388608)")]
    PacketTooBig(usize),
    #[error("Packet too large: size {0} is over 8")]
    FrameTooLarge(usize),
}

pub struct FrameReader {
    buf: BytesMut,
    cipher: Option<Cfb8Dec>,
    threshold: Option<u32>,
}

impl Default for FrameReader {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameReader {
    pub fn new() -> Self {
        FrameReader {
            buf: BytesMut::new(),
            cipher: None,
            threshold: None,
        }
    }

    // port: net.minecraft.network.CipherDecoder#decode h=4263aa26
    /// Appends raw socket bytes, decrypting them if encryption is on.
    pub fn push(&mut self, data: &[u8]) {
        let start = self.buf.len();
        self.buf.extend_from_slice(data);
        if let Some(c) = &mut self.cipher {
            c.decrypt(&mut self.buf[start..]);
        }
    }

    // port: net.minecraft.network.Varint21FrameDecoder#decode h=736c1dbb
    /// Next packet body (`VarInt id + fields`), or `None` until more bytes arrive.
    pub fn next_frame(&mut self) -> Result<Option<Bytes>, FrameError> {
        let Some(header) = self
            .buf
            .iter()
            .take(3)
            .position(|b| b & 0x80 == 0)
            .map(|i| i + 1)
        else {
            return if self.buf.len() >= 3 {
                Err(FrameError::HeaderTooWide)
            } else {
                Ok(None)
            };
        };
        let len = read_varint(&mut &self.buf[..header])? as usize;
        if len == 0 {
            return Err(FrameError::ZeroLength);
        }
        if self.buf.len() < header + len {
            return Ok(None);
        }
        self.buf.advance(header);
        let body = self.buf.split_to(len).freeze();
        if self.buf.is_empty() && self.buf.capacity() > 4_096 {
            self.buf = BytesMut::new();
        }
        match self.threshold {
            None => Ok(Some(body)),
            Some(t) => decompress_tls(body, t).map(Some),
        }
    }

    /// Bytes already buffered after `enable_encryption` are not decrypted: call it right after
    /// the `key` packet is taken out, when vanilla installs its decoder.
    pub fn enable_encryption(&mut self, secret: &[u8; 16]) {
        self.cipher = Some(cipher_pair(secret).1);
    }

    pub fn set_compression(&mut self, threshold: Option<u32>) {
        self.threshold = threshold;
    }
}

#[derive(Clone)]
pub struct PreparedFrame {
    inner: Arc<PreparedFrameInner>,
}

struct PreparedFrameInner {
    payload: FramePayload,
    cached_wire: OnceLock<(Option<u32>, Bytes)>,
}

enum FramePayload {
    Raw {
        body: Bytes,
        compressed: OnceLock<Bytes>,
    },
    Compact {
        raw_len: usize,
        compressed: Bytes,
        uncompressed: OnceLock<Bytes>,
    },
}

impl PreparedFrame {
    pub fn new<P: Packet>(p: &P) -> Result<Self, EncodeError> {
        let mut w = BytesMut::with_capacity(64);
        write_varint(&mut w, P::ID);
        p.encode(&mut w)?;
        Ok(PreparedFrame {
            inner: Arc::new(PreparedFrameInner {
                payload: FramePayload::Raw {
                    body: w.freeze(),
                    compressed: OnceLock::new(),
                },
                cached_wire: OnceLock::new(),
            }),
        })
    }

    /// Encodes `p` and drops the uncompressed body buffer immediately when compression
    /// applies (`raw_len >= threshold`), saving dozens of kilobytes per chunk in RAM.
    pub fn new_compact<P: Packet>(p: &P, threshold: Option<u32>) -> Result<Self, EncodeError> {
        Self::new_compact_inner(p, threshold, false)
    }

    /// Fast-compression variant (`level 2` Zlib) for high-throughput bulk streaming packets
    /// such as `LevelChunkWithLight`.
    pub fn new_compact_fast<P: Packet>(p: &P, threshold: Option<u32>) -> Result<Self, EncodeError> {
        Self::new_compact_inner(p, threshold, true)
    }

    fn new_compact_inner<P: Packet>(
        p: &P,
        threshold: Option<u32>,
        fast: bool,
    ) -> Result<Self, EncodeError> {
        std::thread_local! {
            static COMPACT_ENCODE_SCRATCH: std::cell::RefCell<BytesMut> =
                std::cell::RefCell::new(BytesMut::with_capacity(32_768));
        }

        if fast && let Some(t) = threshold {
            return COMPACT_ENCODE_SCRATCH.with(|cell| {
                let mut w = cell.borrow_mut();
                w.clear();
                write_varint(&mut w, P::ID);
                p.encode(&mut w)?;
                let out = if w.len() >= t as usize {
                    let raw_len = w.len();
                    let compressed = deflate_fast(&w);
                    PreparedFrame {
                        inner: Arc::new(PreparedFrameInner {
                            payload: FramePayload::Compact {
                                raw_len,
                                compressed,
                                uncompressed: OnceLock::new(),
                            },
                            cached_wire: OnceLock::new(),
                        }),
                    }
                } else {
                    PreparedFrame {
                        inner: Arc::new(PreparedFrameInner {
                            payload: FramePayload::Raw {
                                body: Bytes::copy_from_slice(&w),
                                compressed: OnceLock::new(),
                            },
                            cached_wire: OnceLock::new(),
                        }),
                    }
                };
                if w.capacity() > 262_144 {
                    *w = BytesMut::with_capacity(32_768);
                }
                Ok(out)
            });
        }

        let cap = if fast { 16_384 } else { 256 };
        let mut w = BytesMut::with_capacity(cap);
        write_varint(&mut w, P::ID);
        p.encode(&mut w)?;
        if let Some(t) = threshold
            && w.len() >= t as usize
        {
            let raw_len = w.len();
            let compressed = if fast { deflate_fast(&w) } else { deflate(&w) };
            return Ok(PreparedFrame {
                inner: Arc::new(PreparedFrameInner {
                    payload: FramePayload::Compact {
                        raw_len,
                        compressed,
                        uncompressed: OnceLock::new(),
                    },
                    cached_wire: OnceLock::new(),
                }),
            });
        }
        Ok(PreparedFrame {
            inner: Arc::new(PreparedFrameInner {
                payload: FramePayload::Raw {
                    body: w.freeze(),
                    compressed: OnceLock::new(),
                },
                cached_wire: OnceLock::new(),
            }),
        })
    }

    /// Wire length estimate without forcing decompression on compact precompressed frames.
    #[inline]
    pub fn approx_wire_len(&self) -> usize {
        match &self.inner.payload {
            FramePayload::Raw { body, .. } => body.len() + 8,
            FramePayload::Compact { compressed, .. } => compressed.len() + 12,
        }
    }

    /// `VarInt id + fields`.
    pub fn body(&self) -> &Bytes {
        match &self.inner.payload {
            FramePayload::Raw { body, .. } => body,
            FramePayload::Compact {
                raw_len,
                compressed,
                uncompressed,
            } => uncompressed.get_or_init(|| {
                let mut out = Vec::with_capacity(*raw_len);
                let _ = std::io::Read::read_to_end(
                    &mut flate2::bufread::ZlibDecoder::new(&compressed[..]),
                    &mut out,
                );
                Bytes::from(out)
            }),
        }
    }

    /// Forces pre-compression on a worker thread so writer tasks only encrypt.
    pub fn precompress(&self) {
        if let FramePayload::Raw { body, compressed } = &self.inner.payload {
            let _ = compressed.get_or_init(|| deflate(body));
        }
    }

    /// The full unencrypted frame for a connection with this compression threshold.
    pub fn frame_for(&self, threshold: Option<u32>) -> Result<Bytes, FrameError> {
        let mut out = BytesMut::new();
        self.write_into(threshold, &mut out)?;
        Ok(out.freeze())
    }

    // port: net.minecraft.network.Varint21LengthFieldPrepender#encode h=0ae54f1b
    fn write_into(&self, threshold: Option<u32>, out: &mut BytesMut) -> Result<(), FrameError> {
        if let Some((cached_thr, wire)) = self.inner.cached_wire.get()
            && *cached_thr == threshold
        {
            out.put_slice(wire);
            return Ok(());
        }
        let start = out.len();
        self.write_into_uncached(threshold, out)?;
        if Arc::strong_count(&self.inner) > 1 && self.inner.cached_wire.get().is_none() {
            let _ = self
                .inner
                .cached_wire
                .set((threshold, Bytes::copy_from_slice(&out[start..])));
        }
        Ok(())
    }

    fn write_into_uncached(
        &self,
        threshold: Option<u32>,
        out: &mut BytesMut,
    ) -> Result<(), FrameError> {
        if let FramePayload::Compact {
            raw_len,
            compressed,
            ..
        } = &self.inner.payload
            && let Some(t) = threshold
            && *raw_len >= t as usize
        {
            if *raw_len > crate::compression::MAXIMUM_UNCOMPRESSED_LENGTH {
                return Err(FrameError::PacketTooBig(*raw_len));
            }
            let frame_len = varint_size(*raw_len as i32) + compressed.len();
            if frame_len > MAX_FRAME_BODY {
                return Err(FrameError::FrameTooLarge(frame_len));
            }
            out.reserve(varint_size(frame_len as i32) + frame_len);
            write_varint(out, frame_len as i32);
            write_varint(out, *raw_len as i32);
            out.put_slice(compressed);
            return Ok(());
        }

        let body = self.body();
        let Some(t) = threshold else {
            if body.len() > MAX_FRAME_BODY {
                return Err(FrameError::FrameTooLarge(body.len()));
            }
            out.reserve(varint_size(body.len() as i32) + body.len());
            write_varint(out, body.len() as i32);
            out.put_slice(body);
            return Ok(());
        };

        if body.len() > crate::compression::MAXIMUM_UNCOMPRESSED_LENGTH {
            return Err(FrameError::PacketTooBig(body.len()));
        }
        if body.len() < t as usize {
            let frame_len = 1 + body.len();
            if frame_len > MAX_FRAME_BODY {
                return Err(FrameError::FrameTooLarge(frame_len));
            }
            out.reserve(varint_size(frame_len as i32) + frame_len);
            write_varint(out, frame_len as i32);
            out.put_u8(0);
            out.put_slice(body);
        } else {
            let deflated: &[u8] = match &self.inner.payload {
                FramePayload::Raw { body, compressed } => compressed.get_or_init(|| deflate(body)),
                FramePayload::Compact { compressed, .. } => compressed,
            };
            let frame_len = varint_size(body.len() as i32) + deflated.len();
            if frame_len > MAX_FRAME_BODY {
                return Err(FrameError::FrameTooLarge(frame_len));
            }
            out.reserve(varint_size(frame_len as i32) + frame_len);
            write_varint(out, frame_len as i32);
            write_varint(out, body.len() as i32);
            out.put_slice(deflated);
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct FrameWriter {
    cipher: Option<Cfb8Enc>,
    threshold: Option<u32>,
}

impl FrameWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn write<P: Packet>(&mut self, p: &P, out: &mut BytesMut) -> Result<(), FrameError> {
        self.write_prepared(&PreparedFrame::new(p)?, out)
    }

    // port: net.minecraft.network.CipherEncoder#encode h=554b04ec
    /// Appends one frame to `out`, encrypted if encryption is on. On error nothing is appended
    /// and the cipher state is untouched.
    pub fn write_prepared(
        &mut self,
        f: &PreparedFrame,
        out: &mut BytesMut,
    ) -> Result<(), FrameError> {
        let start = out.len();
        f.write_into(self.threshold, out)?;
        if let Some(c) = &mut self.cipher {
            c.encrypt(&mut out[start..]);
        }
        Ok(())
    }

    pub fn enable_encryption(&mut self, secret: &[u8; 16]) {
        self.cipher = Some(cipher_pair(secret).0);
    }

    pub fn set_compression(&mut self, threshold: Option<u32>) {
        self.threshold = threshold;
    }
}
