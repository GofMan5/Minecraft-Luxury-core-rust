//! port: com.mojang.brigadier.arguments.IntegerArgumentType @1.3.11

use crate::context::CommandContext;

numeric_argument_type!(
    IntegerArgumentType,
    i32,
    "integer",
    i32::MIN,
    i32::MAX,
    read_int,
    integer_too_low,
    integer_too_high,
    |n| n.to_string(),
    ["0", "123", "-123"]
);

pub fn integer() -> IntegerArgumentType {
    IntegerArgumentType::default()
}

pub fn integer_min(min: i32) -> IntegerArgumentType {
    integer_range(min, i32::MAX)
}

pub fn integer_range(min: i32, max: i32) -> IntegerArgumentType {
    IntegerArgumentType::new(min, max)
}

/// Panics when the argument is missing or not an `i32` (Java's `IllegalArgumentException`).
pub fn get_integer<S>(context: &CommandContext<S>, name: &str) -> i32 {
    *context.get_argument::<i32>(name)
}
