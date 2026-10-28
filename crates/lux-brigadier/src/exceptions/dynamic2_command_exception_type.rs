//! port: com.mojang.brigadier.exceptions.Dynamic2CommandExceptionType @1.3.11

use crate::exceptions::{CommandExceptionType, CommandSyntaxException};
use crate::immutable_string_reader::ImmutableStringReader;
use crate::message::MessageRef;

/// Java takes `Object` arguments and stringifies them in the message function; here the
/// argument types are generic (`?Sized`, so `str` works). Must live in a `static`.
pub struct Dynamic2CommandExceptionType<A: ?Sized, B: ?Sized> {
    function: fn(&A, &B) -> MessageRef,
}

impl<A: ?Sized, B: ?Sized> Dynamic2CommandExceptionType<A, B> {
    pub const fn new(function: fn(&A, &B) -> MessageRef) -> Self {
        Self { function }
    }

    pub fn create(&'static self, a: &A, b: &B) -> CommandSyntaxException {
        CommandSyntaxException::new(self.id(), (self.function)(a, b))
    }

    pub fn create_with_context(
        &'static self,
        reader: &(impl ImmutableStringReader + ?Sized),
        a: &A,
        b: &B,
    ) -> CommandSyntaxException {
        CommandSyntaxException::with_context(
            self.id(),
            (self.function)(a, b),
            reader.get_string(),
            reader.get_cursor_i32(),
        )
    }
}

impl<A: ?Sized, B: ?Sized> CommandExceptionType for Dynamic2CommandExceptionType<A, B> {}
