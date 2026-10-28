/// Every failure the vanilla readers/writers can raise, with vanilla's message text.
#[derive(Debug, thiserror::Error)]
pub enum NbtError {
    /// `EOFException` from `DataInput`.
    #[error("unexpected end of NBT data")]
    Eof,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("Invalid tag id: {0}")]
    InvalidTagId(i8),
    #[error("Missing type on ListTag")]
    MissingListType,
    #[error("ListTag length cannot be negative: {0}")]
    NegativeListLength(i32),
    #[error("Tried to account NBT tag with negative size: {0}")]
    NegativeSize(i64),
    #[error(
        "Tried to read NBT tag that was too big; tried to allocate: {usage} + {size} bytes where max allowed: {quota}"
    )]
    TooBig { usage: u64, size: u64, quota: u64 },
    #[error("Tried to read NBT tag with too high complexity, depth > {0}")]
    TooDeep(u32),
    /// `UTFDataFormatException` from `DataInput.readUTF` (JDK message text).
    #[error("{0}")]
    MalformedUtf(String),
    /// `UTFDataFormatException` from `DataOutput.writeUTF`: encoded form exceeds 65535 bytes.
    #[error("encoded string too long: {0} bytes")]
    StringTooLong(usize),
    #[error("Root tag must be a named compound tag")]
    RootNotCompound,
}
