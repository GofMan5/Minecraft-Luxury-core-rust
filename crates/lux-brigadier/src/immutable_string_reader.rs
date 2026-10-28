//! port: com.mojang.brigadier.ImmutableStringReader @1.3.11

/// Positions and lengths are Java `String` indices (UTF-16 code units).
pub trait ImmutableStringReader {
    fn get_string(&self) -> &str;
    fn get_remaining_length(&self) -> usize;
    fn get_total_length(&self) -> usize;
    fn get_cursor(&self) -> usize;
    fn get_read(&self) -> String;
    fn get_remaining(&self) -> String;
    fn can_read_n(&self, length: usize) -> bool;
    fn can_read(&self) -> bool;
    fn peek(&self) -> char;
    fn peek_at(&self, offset: usize) -> char;

    /// The cursor as the Java `int` stored in exceptions.
    fn get_cursor_i32(&self) -> i32 {
        i32::try_from(self.get_cursor()).unwrap_or(i32::MAX)
    }
}
