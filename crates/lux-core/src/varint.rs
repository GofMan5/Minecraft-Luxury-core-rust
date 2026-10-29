//! port: net.minecraft.network.VarInt @26.3 h=0882f407
//!
//! Private copy for the chunk wire format; `lux-protocol` sits downstream and has its own.

use bytes::{Buf, BufMut};

// port: net.minecraft.network.VarInt#getByteSize h=c927326c
pub(crate) fn byte_size(value: i32) -> usize {
    (1..5)
        .find(|i| value & (-1i32 << (i * 7)) == 0)
        .unwrap_or(5) as usize
}

// port: net.minecraft.network.VarInt#write h=bca07ae9
pub(crate) fn write(out: &mut impl BufMut, value: i32) {
    let mut v = value as u32;
    while v & !0x7F != 0 {
        out.put_u8((v & 0x7F) as u8 | 0x80);
        v >>= 7;
    }
    out.put_u8(v as u8);
}

// port: net.minecraft.network.VarInt#read h=756219c6
pub(crate) fn read(input: &mut impl Buf) -> Result<i32, String> {
    let mut out = 0i32;
    let mut bytes = 0;
    loop {
        let b = input.try_get_u8().map_err(|e| e.to_string())?;
        out |= i32::from(b & 0x7F).wrapping_shl(bytes * 7);
        bytes += 1;
        if bytes > 5 {
            return Err("VarInt too big".into());
        }
        if b & 0x80 == 0 {
            return Ok(out);
        }
    }
}
