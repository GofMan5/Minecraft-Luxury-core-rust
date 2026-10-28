//! port: com.mojang.brigadier.exceptions.Dynamic3CommandExceptionType @1.3.11

use crate::exceptions::{CommandExceptionType, CommandSyntaxException};
use crate::immutable_string_reader::ImmutableStringReader;
use crate::message::MessageRef;

/// Java takes `Object` arguments and stringifies them in the message function; here the
/// argument types are generic (`?Sized`, so `str` works). Must live in a `static`.
pub struct Dynamic3CommandExceptionType<A: ?Sized, B: ?Sized, C: ?Sized> {
    function: fn(&A, &B, &C) -> MessageRef,
}

impl<A: ?Sized, B: ?Sized, C: ?Sized> Dynamic3CommandExceptionType<A, B, C> {
    pub const fn new(function: fn(&A, &B, &C) -> MessageRef) -> Self {
        Self { function }
    }

    pub fn create(&'static self, a: &A, b: &B, c: &C) -> CommandSyntaxException {
        CommandSyntaxException::new(self.id(), (self.function)(a, b, c))
    }

    pub fn create_with_context(
        &'static self,
        reader: &(impl ImmutableStringReader + ?Sized),
        a: &A,
        b: &B,
        c: &C,
    ) -> CommandSyntaxException {
        CommandSyntaxException::with_context(
            self.id(),
            (self.function)(a, b, c),
            reader.get_string(),
            reader.get_cursor_i32(),
        )
    }
}

impl<A: ?Sized, B: ?Sized, C: ?Sized> CommandExceptionType
    for Dynamic3CommandExceptionType<A, B, C>
{
}
