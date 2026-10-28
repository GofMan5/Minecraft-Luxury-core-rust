//! port: com.mojang.brigadier.exceptions.DynamicNCommandExceptionType @1.3.11

use crate::exceptions::{CommandExceptionType, CommandSyntaxException};
use crate::immutable_string_reader::ImmutableStringReader;
use crate::message::MessageRef;

/// Varargs exception type. Must live in a `static`.
pub struct DynamicNCommandExceptionType<A> {
    function: fn(&[A]) -> MessageRef,
}

impl<A> DynamicNCommandExceptionType<A> {
    pub const fn new(function: fn(&[A]) -> MessageRef) -> Self {
        Self { function }
    }

    /// Vanilla quirk kept: `create(Object a, Object... args)` drops `a` and formats only `args`.
    pub fn create(&'static self, _a: &A, args: &[A]) -> CommandSyntaxException {
        CommandSyntaxException::new(self.id(), (self.function)(args))
    }

    pub fn create_with_context(
        &'static self,
        reader: &(impl ImmutableStringReader + ?Sized),
        args: &[A],
    ) -> CommandSyntaxException {
        CommandSyntaxException::with_context(
            self.id(),
            (self.function)(args),
            reader.get_string(),
            reader.get_cursor_i32(),
        )
    }
}

impl<A> CommandExceptionType for DynamicNCommandExceptionType<A> {}
