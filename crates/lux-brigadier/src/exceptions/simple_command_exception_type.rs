//! port: com.mojang.brigadier.exceptions.SimpleCommandExceptionType @1.3.11

use std::fmt;
use std::sync::{Arc, LazyLock};

use crate::exceptions::{CommandExceptionType, CommandSyntaxException};
use crate::immutable_string_reader::ImmutableStringReader;
use crate::message::MessageRef;

/// Must be stored in a `static` (identity, see [`CommandExceptionType`]). The message is built
/// lazily on first use so that `static`s can hold it.
pub struct SimpleCommandExceptionType {
    message: LazyLock<MessageRef, fn() -> MessageRef>,
}

impl SimpleCommandExceptionType {
    pub const fn new(message: fn() -> MessageRef) -> Self {
        Self {
            message: LazyLock::new(message),
        }
    }

    pub fn create(&'static self) -> CommandSyntaxException {
        CommandSyntaxException::new(self.id(), Arc::clone(&self.message))
    }

    pub fn create_with_context(
        &'static self,
        reader: &(impl ImmutableStringReader + ?Sized),
    ) -> CommandSyntaxException {
        CommandSyntaxException::with_context(
            self.id(),
            Arc::clone(&self.message),
            reader.get_string(),
            reader.get_cursor_i32(),
        )
    }
}

impl CommandExceptionType for SimpleCommandExceptionType {}

impl fmt::Display for SimpleCommandExceptionType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message.get_string())
    }
}
