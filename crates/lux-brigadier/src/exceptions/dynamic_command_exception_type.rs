//! port: com.mojang.brigadier.exceptions.DynamicCommandExceptionType @1.3.11

use crate::exceptions::{CommandExceptionType, CommandSyntaxException};
use crate::immutable_string_reader::ImmutableStringReader;
use crate::message::MessageRef;

/// Java takes `Object` arguments and stringifies them in the message function; here the
/// argument types are generic (`?Sized`, so `str` works). Must live in a `static`.
pub struct DynamicCommandExceptionType<A: ?Sized> {
    function: fn(&A) -> MessageRef,
}

impl<A: ?Sized> DynamicCommandExceptionType<A> {
    pub const fn new(function: fn(&A) -> MessageRef) -> Self {
        Self { function }
    }

    pub fn create(&'static self, arg: &A) -> CommandSyntaxException {
        CommandSyntaxException::new(self.id(), (self.function)(arg))
    }

    pub fn create_with_context(
        &'static self,
        reader: &(impl ImmutableStringReader + ?Sized),
        arg: &A,
    ) -> CommandSyntaxException {
        CommandSyntaxException::with_context(
            self.id(),
            (self.function)(arg),
            reader.get_string(),
            reader.get_cursor_i32(),
        )
    }
}

impl<A: ?Sized> CommandExceptionType for DynamicCommandExceptionType<A> {}
