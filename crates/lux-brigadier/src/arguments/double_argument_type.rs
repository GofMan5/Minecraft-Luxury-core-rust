//! port: com.mojang.brigadier.arguments.DoubleArgumentType @1.3.11

use crate::context::CommandContext;
use lux_jcompat::number::double_to_string;

numeric_argument_type!(
    DoubleArgumentType,
    f64,
    "double",
    -f64::MAX,
    f64::MAX,
    read_double,
    double_too_low,
    double_too_high,
    double_to_string,
    ["0", "1.2", ".5", "-1", "-.5", "-1234.56"]
);

pub fn double_arg() -> DoubleArgumentType {
    DoubleArgumentType::default()
}

pub fn double_arg_min(min: f64) -> DoubleArgumentType {
    double_arg_range(min, f64::MAX)
}

pub fn double_arg_range(min: f64, max: f64) -> DoubleArgumentType {
    DoubleArgumentType::new(min, max)
}

pub fn get_double<S>(context: &CommandContext<S>, name: &str) -> f64 {
    *context.get_argument::<f64>(name)
}
