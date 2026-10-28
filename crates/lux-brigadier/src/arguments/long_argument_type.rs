//! port: com.mojang.brigadier.arguments.LongArgumentType @1.3.11

use crate::context::CommandContext;

numeric_argument_type!(
    LongArgumentType,
    i64,
    "longArg",
    i64::MIN,
    i64::MAX,
    read_long,
    long_too_low,
    long_too_high,
    |n| n.to_string(),
    ["0", "123", "-123"]
);

pub fn long_arg() -> LongArgumentType {
    LongArgumentType::default()
}

pub fn long_arg_min(min: i64) -> LongArgumentType {
    long_arg_range(min, i64::MAX)
}

pub fn long_arg_range(min: i64, max: i64) -> LongArgumentType {
    LongArgumentType::new(min, max)
}

pub fn get_long<S>(context: &CommandContext<S>, name: &str) -> i64 {
    *context.get_argument::<i64>(name)
}
