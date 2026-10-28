//! port: com.mojang.brigadier.exceptions.BuiltInExceptionProvider @1.3.11

use std::sync::OnceLock;

use crate::exceptions::{
    BuiltInExceptions, Dynamic2CommandExceptionType, DynamicCommandExceptionType,
    SimpleCommandExceptionType,
};

/// Argument types are fixed per exception (Java passes boxed `Object`s): numbers as their
/// primitive, everything else as `str` (chars as `String.valueOf(c)`).
/// Two-argument range errors take `(found, bound)`.
pub trait BuiltInExceptionProvider: Sync {
    fn double_too_low(&self) -> &'static Dynamic2CommandExceptionType<f64, f64>;
    fn double_too_high(&self) -> &'static Dynamic2CommandExceptionType<f64, f64>;
    fn float_too_low(&self) -> &'static Dynamic2CommandExceptionType<f32, f32>;
    fn float_too_high(&self) -> &'static Dynamic2CommandExceptionType<f32, f32>;
    fn integer_too_low(&self) -> &'static Dynamic2CommandExceptionType<i32, i32>;
    fn integer_too_high(&self) -> &'static Dynamic2CommandExceptionType<i32, i32>;
    fn long_too_low(&self) -> &'static Dynamic2CommandExceptionType<i64, i64>;
    fn long_too_high(&self) -> &'static Dynamic2CommandExceptionType<i64, i64>;
    fn literal_incorrect(&self) -> &'static DynamicCommandExceptionType<str>;
    fn reader_expected_start_of_quote(&self) -> &'static SimpleCommandExceptionType;
    fn reader_expected_end_of_quote(&self) -> &'static SimpleCommandExceptionType;
    fn reader_invalid_escape(&self) -> &'static DynamicCommandExceptionType<str>;
    fn reader_invalid_bool(&self) -> &'static DynamicCommandExceptionType<str>;
    fn reader_invalid_int(&self) -> &'static DynamicCommandExceptionType<str>;
    fn reader_expected_int(&self) -> &'static SimpleCommandExceptionType;
    fn reader_invalid_long(&self) -> &'static DynamicCommandExceptionType<str>;
    fn reader_expected_long(&self) -> &'static SimpleCommandExceptionType;
    fn reader_invalid_double(&self) -> &'static DynamicCommandExceptionType<str>;
    fn reader_expected_double(&self) -> &'static SimpleCommandExceptionType;
    fn reader_invalid_float(&self) -> &'static DynamicCommandExceptionType<str>;
    fn reader_expected_float(&self) -> &'static SimpleCommandExceptionType;
    fn reader_expected_bool(&self) -> &'static SimpleCommandExceptionType;
    fn reader_expected_symbol(&self) -> &'static DynamicCommandExceptionType<str>;
    fn dispatcher_unknown_command(&self) -> &'static SimpleCommandExceptionType;
    fn dispatcher_unknown_argument(&self) -> &'static SimpleCommandExceptionType;
    fn dispatcher_expected_argument_separator(&self) -> &'static SimpleCommandExceptionType;
    fn dispatcher_parse_exception(&self) -> &'static DynamicCommandExceptionType<str>;
}

static PROVIDER: OnceLock<&'static dyn BuiltInExceptionProvider> = OnceLock::new();

/// `CommandSyntaxException.BUILT_IN_EXCEPTIONS`.
pub fn built_in_exceptions() -> &'static dyn BuiltInExceptionProvider {
    *PROVIDER.get_or_init(|| &BuiltInExceptions)
}

/// `CommandSyntaxException.BUILT_IN_EXCEPTIONS = provider` (vanilla's `SharedConstants`
/// bootstrap installs `BrigadierExceptions`). Returns `false` if a provider is already in place.
// deviation: settable once, before first use; Java's static field can be reassigned at any time.
pub fn set_built_in_exceptions(provider: &'static dyn BuiltInExceptionProvider) -> bool {
    PROVIDER.set(provider).is_ok()
}
