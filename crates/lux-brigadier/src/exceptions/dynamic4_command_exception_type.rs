//! port: com.mojang.brigadier.exceptions.Dynamic4CommandExceptionType @1.3.11

use crate::exceptions::{CommandExceptionType, CommandSyntaxException};
use crate::immutable_string_reader::ImmutableStringReader;
use crate::message::MessageRef;

/// Java takes `Object` arguments and stringifies them in the message function; here the
/// argument types are generic (`?Sized`, so `str` works). Must live in a `static`.
pub struct Dynamic4CommandExceptionType<A: ?Sized, B: ?Sized, C: ?Sized, D: ?Sized> {
    function: fn(&A, &B, &C, &D) -> MessageRef,
}

impl<A: ?Sized, B: ?Sized, C: ?Sized, D: ?Sized> Dynamic4CommandExceptionType<A, B, C, D> {
    pub const fn new(function: fn(&A, &B, &C, &D) -> MessageRef) -> Self {
        Self { function }
    }

    pub fn create(&'static self, a: &A, b: &B, c: &C, d: &D) -> CommandSyntaxException {
        CommandSyntaxException::new(self.id(), (self.function)(a, b, c, d))
    }

    pub fn create_with_context(
        &'static self,
        reader: &(impl ImmutableStringReader + ?Sized),
        a: &A,
        b: &B,
        c: &C,
        d: &D,
    ) -> CommandSyntaxException {
        CommandSyntaxException::with_context(
            self.id(),
            (self.function)(a, b, c, d),
            reader.get_string(),
            reader.get_cursor_i32(),
        )
    }
}

impl<A: ?Sized, B: ?Sized, C: ?Sized, D: ?Sized> CommandExceptionType
    for Dynamic4CommandExceptionType<A, B, C, D>
{
}
