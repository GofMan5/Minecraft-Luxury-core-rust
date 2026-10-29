//! port: com.mojang.brigadier.exceptions.BuiltInExceptions @1.3.11

use crate::exceptions::{
    BuiltInExceptionProvider, Dynamic2CommandExceptionType, DynamicCommandExceptionType,
    SimpleCommandExceptionType,
};
use crate::literal_message::LiteralMessage;
use lux_jcompat::number::{double_to_string, float_to_string};

/// Brigadier's English `LiteralMessage` provider (the default until replaced).
pub struct BuiltInExceptions;

static DOUBLE_TOO_SMALL: Dynamic2CommandExceptionType<f64, f64> =
    Dynamic2CommandExceptionType::new(|found, min| {
        LiteralMessage::of(format!(
            "Double must not be less than {}, found {}",
            double_to_string(*min),
            double_to_string(*found)
        ))
    });
static DOUBLE_TOO_BIG: Dynamic2CommandExceptionType<f64, f64> =
    Dynamic2CommandExceptionType::new(|found, max| {
        LiteralMessage::of(format!(
            "Double must not be more than {}, found {}",
            double_to_string(*max),
            double_to_string(*found)
        ))
    });
static FLOAT_TOO_SMALL: Dynamic2CommandExceptionType<f32, f32> =
    Dynamic2CommandExceptionType::new(|found, min| {
        LiteralMessage::of(format!(
            "Float must not be less than {}, found {}",
            float_to_string(*min),
            float_to_string(*found)
        ))
    });
static FLOAT_TOO_BIG: Dynamic2CommandExceptionType<f32, f32> =
    Dynamic2CommandExceptionType::new(|found, max| {
        LiteralMessage::of(format!(
            "Float must not be more than {}, found {}",
            float_to_string(*max),
            float_to_string(*found)
        ))
    });
static INTEGER_TOO_SMALL: Dynamic2CommandExceptionType<i32, i32> =
    Dynamic2CommandExceptionType::new(|found, min| {
        LiteralMessage::of(format!(
            "Integer must not be less than {min}, found {found}"
        ))
    });
static INTEGER_TOO_BIG: Dynamic2CommandExceptionType<i32, i32> =
    Dynamic2CommandExceptionType::new(|found, max| {
        LiteralMessage::of(format!(
            "Integer must not be more than {max}, found {found}"
        ))
    });
static LONG_TOO_SMALL: Dynamic2CommandExceptionType<i64, i64> =
    Dynamic2CommandExceptionType::new(|found, min| {
        LiteralMessage::of(format!("Long must not be less than {min}, found {found}"))
    });
static LONG_TOO_BIG: Dynamic2CommandExceptionType<i64, i64> =
    Dynamic2CommandExceptionType::new(|found, max| {
        LiteralMessage::of(format!("Long must not be more than {max}, found {found}"))
    });
static LITERAL_INCORRECT: DynamicCommandExceptionType<str> =
    DynamicCommandExceptionType::new(|expected| {
        LiteralMessage::of(format!("Expected literal {expected}"))
    });
static READER_EXPECTED_START_OF_QUOTE: SimpleCommandExceptionType =
    SimpleCommandExceptionType::new(|| LiteralMessage::of("Expected quote to start a string"));
static READER_EXPECTED_END_OF_QUOTE: SimpleCommandExceptionType =
    SimpleCommandExceptionType::new(|| LiteralMessage::of("Unclosed quoted string"));
static READER_INVALID_ESCAPE: DynamicCommandExceptionType<str> =
    DynamicCommandExceptionType::new(|character| {
        LiteralMessage::of(format!(
            "Invalid escape sequence '{character}' in quoted string"
        ))
    });
static READER_INVALID_BOOL: DynamicCommandExceptionType<str> =
    DynamicCommandExceptionType::new(|value| {
        LiteralMessage::of(format!(
            "Invalid bool, expected true or false but found '{value}'"
        ))
    });
static READER_INVALID_INT: DynamicCommandExceptionType<str> =
    DynamicCommandExceptionType::new(|value| {
        LiteralMessage::of(format!("Invalid integer '{value}'"))
    });
static READER_EXPECTED_INT: SimpleCommandExceptionType =
    SimpleCommandExceptionType::new(|| LiteralMessage::of("Expected integer"));
static READER_INVALID_LONG: DynamicCommandExceptionType<str> =
    DynamicCommandExceptionType::new(|value| LiteralMessage::of(format!("Invalid long '{value}'")));
static READER_EXPECTED_LONG: SimpleCommandExceptionType =
    SimpleCommandExceptionType::new(|| LiteralMessage::of("Expected long"));
static READER_INVALID_DOUBLE: DynamicCommandExceptionType<str> =
    DynamicCommandExceptionType::new(|value| {
        LiteralMessage::of(format!("Invalid double '{value}'"))
    });
static READER_EXPECTED_DOUBLE: SimpleCommandExceptionType =
    SimpleCommandExceptionType::new(|| LiteralMessage::of("Expected double"));
static READER_INVALID_FLOAT: DynamicCommandExceptionType<str> =
    DynamicCommandExceptionType::new(|value| {
        LiteralMessage::of(format!("Invalid float '{value}'"))
    });
static READER_EXPECTED_FLOAT: SimpleCommandExceptionType =
    SimpleCommandExceptionType::new(|| LiteralMessage::of("Expected float"));
static READER_EXPECTED_BOOL: SimpleCommandExceptionType =
    SimpleCommandExceptionType::new(|| LiteralMessage::of("Expected bool"));
static READER_EXPECTED_SYMBOL: DynamicCommandExceptionType<str> =
    DynamicCommandExceptionType::new(|symbol| LiteralMessage::of(format!("Expected '{symbol}'")));
static DISPATCHER_UNKNOWN_COMMAND: SimpleCommandExceptionType =
    SimpleCommandExceptionType::new(|| LiteralMessage::of("Unknown command"));
static DISPATCHER_UNKNOWN_ARGUMENT: SimpleCommandExceptionType =
    SimpleCommandExceptionType::new(|| LiteralMessage::of("Incorrect argument for command"));
static DISPATCHER_EXPECTED_ARGUMENT_SEPARATOR: SimpleCommandExceptionType =
    SimpleCommandExceptionType::new(|| {
        LiteralMessage::of("Expected whitespace to end one argument, but found trailing data")
    });
static DISPATCHER_PARSE_EXCEPTION: DynamicCommandExceptionType<str> =
    DynamicCommandExceptionType::new(|message| {
        LiteralMessage::of(format!("Could not parse command: {message}"))
    });

impl BuiltInExceptionProvider for BuiltInExceptions {
    fn double_too_low(&self) -> &'static Dynamic2CommandExceptionType<f64, f64> {
        &DOUBLE_TOO_SMALL
    }
    fn double_too_high(&self) -> &'static Dynamic2CommandExceptionType<f64, f64> {
        &DOUBLE_TOO_BIG
    }
    fn float_too_low(&self) -> &'static Dynamic2CommandExceptionType<f32, f32> {
        &FLOAT_TOO_SMALL
    }
    fn float_too_high(&self) -> &'static Dynamic2CommandExceptionType<f32, f32> {
        &FLOAT_TOO_BIG
    }
    fn integer_too_low(&self) -> &'static Dynamic2CommandExceptionType<i32, i32> {
        &INTEGER_TOO_SMALL
    }
    fn integer_too_high(&self) -> &'static Dynamic2CommandExceptionType<i32, i32> {
        &INTEGER_TOO_BIG
    }
    fn long_too_low(&self) -> &'static Dynamic2CommandExceptionType<i64, i64> {
        &LONG_TOO_SMALL
    }
    fn long_too_high(&self) -> &'static Dynamic2CommandExceptionType<i64, i64> {
        &LONG_TOO_BIG
    }
    fn literal_incorrect(&self) -> &'static DynamicCommandExceptionType<str> {
        &LITERAL_INCORRECT
    }
    fn reader_expected_start_of_quote(&self) -> &'static SimpleCommandExceptionType {
        &READER_EXPECTED_START_OF_QUOTE
    }
    fn reader_expected_end_of_quote(&self) -> &'static SimpleCommandExceptionType {
        &READER_EXPECTED_END_OF_QUOTE
    }
    fn reader_invalid_escape(&self) -> &'static DynamicCommandExceptionType<str> {
        &READER_INVALID_ESCAPE
    }
    fn reader_invalid_bool(&self) -> &'static DynamicCommandExceptionType<str> {
        &READER_INVALID_BOOL
    }
    fn reader_invalid_int(&self) -> &'static DynamicCommandExceptionType<str> {
        &READER_INVALID_INT
    }
    fn reader_expected_int(&self) -> &'static SimpleCommandExceptionType {
        &READER_EXPECTED_INT
    }
    fn reader_invalid_long(&self) -> &'static DynamicCommandExceptionType<str> {
        &READER_INVALID_LONG
    }
    fn reader_expected_long(&self) -> &'static SimpleCommandExceptionType {
        &READER_EXPECTED_LONG
    }
    fn reader_invalid_double(&self) -> &'static DynamicCommandExceptionType<str> {
        &READER_INVALID_DOUBLE
    }
    fn reader_expected_double(&self) -> &'static SimpleCommandExceptionType {
        &READER_EXPECTED_DOUBLE
    }
    fn reader_invalid_float(&self) -> &'static DynamicCommandExceptionType<str> {
        &READER_INVALID_FLOAT
    }
    fn reader_expected_float(&self) -> &'static SimpleCommandExceptionType {
        &READER_EXPECTED_FLOAT
    }
    fn reader_expected_bool(&self) -> &'static SimpleCommandExceptionType {
        &READER_EXPECTED_BOOL
    }
    fn reader_expected_symbol(&self) -> &'static DynamicCommandExceptionType<str> {
        &READER_EXPECTED_SYMBOL
    }
    fn dispatcher_unknown_command(&self) -> &'static SimpleCommandExceptionType {
        &DISPATCHER_UNKNOWN_COMMAND
    }
    fn dispatcher_unknown_argument(&self) -> &'static SimpleCommandExceptionType {
        &DISPATCHER_UNKNOWN_ARGUMENT
    }
    fn dispatcher_expected_argument_separator(&self) -> &'static SimpleCommandExceptionType {
        &DISPATCHER_EXPECTED_ARGUMENT_SEPARATOR
    }
    fn dispatcher_parse_exception(&self) -> &'static DynamicCommandExceptionType<str> {
        &DISPATCHER_PARSE_EXCEPTION
    }
}
