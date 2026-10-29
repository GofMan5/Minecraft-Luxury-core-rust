//! port: com.mojang.brigadier.arguments.FloatArgumentType @1.3.11

use crate::context::CommandContext;
use lux_jcompat::number::float_to_string;

numeric_argument_type!(
    FloatArgumentType,
    f32,
    "float",
    -f32::MAX,
    f32::MAX,
    read_float,
    float_too_low,
    float_too_high,
    float_to_string,
    ["0", "1.2", ".5", "-1", "-.5", "-1234.56"]
);

pub fn float_arg() -> FloatArgumentType {
    FloatArgumentType::default()
}

pub fn float_arg_min(min: f32) -> FloatArgumentType {
    float_arg_range(min, f32::MAX)
}

pub fn float_arg_range(min: f32, max: f32) -> FloatArgumentType {
    FloatArgumentType::new(min, max)
}

pub fn get_float<S>(context: &CommandContext<S>, name: &str) -> f32 {
    *context.get_argument::<f32>(name)
}
