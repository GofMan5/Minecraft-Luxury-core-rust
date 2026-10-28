//! port: com.mojang.brigadier.arguments

/// The four numeric argument types differ only in their number type, name and bounds.
macro_rules! numeric_argument_type {
    (
        $name:ident, $num:ty, $java_name:literal, $min:expr, $max:expr,
        $read:ident, $too_low:ident, $too_high:ident, $to_string:expr, $examples:expr
    ) => {
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct $name {
            minimum: $num,
            maximum: $num,
        }

        impl $name {
            pub fn new(minimum: $num, maximum: $num) -> Self {
                Self { minimum, maximum }
            }

            pub fn get_minimum(&self) -> $num {
                self.minimum
            }

            pub fn get_maximum(&self) -> $num {
                self.maximum
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new($min, $max)
            }
        }

        impl $crate::arguments::ArgumentType for $name {
            type Output = $num;

            fn parse(
                &self,
                reader: &mut $crate::StringReader,
            ) -> Result<$num, $crate::exceptions::CommandSyntaxException> {
                use $crate::ImmutableStringReader as _;
                let start = reader.get_cursor();
                let result = reader.$read()?;
                let provider = $crate::exceptions::built_in_exceptions();
                if result < self.minimum {
                    reader.set_cursor(start);
                    return Err(provider.$too_low().create_with_context(
                        reader,
                        &result,
                        &self.minimum,
                    ));
                }
                if result > self.maximum {
                    reader.set_cursor(start);
                    return Err(provider.$too_high().create_with_context(
                        reader,
                        &result,
                        &self.maximum,
                    ));
                }
                Ok(result)
            }

            fn get_examples(&self) -> Vec<String> {
                $examples.iter().map(|s| (*s).to_owned()).collect()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let to_string: fn($num) -> String = $to_string;
                #[allow(clippy::float_cmp)]
                let (default_min, default_max) = (self.minimum == $min, self.maximum == $max);
                if default_min && default_max {
                    write!(f, "{}()", $java_name)
                } else if default_max {
                    write!(f, "{}({})", $java_name, to_string(self.minimum))
                } else {
                    write!(
                        f,
                        "{}({}, {})",
                        $java_name,
                        to_string(self.minimum),
                        to_string(self.maximum)
                    )
                }
            }
        }
    };
}

pub mod argument_type;
pub mod bool_argument_type;
pub mod double_argument_type;
pub mod float_argument_type;
pub mod integer_argument_type;
pub mod long_argument_type;
pub mod string_argument_type;

pub use argument_type::{ArgumentType, ErasedArgumentType};
pub use bool_argument_type::{BoolArgumentType, bool_arg, get_bool};
pub use double_argument_type::{
    DoubleArgumentType, double_arg, double_arg_min, double_arg_range, get_double,
};
pub use float_argument_type::{
    FloatArgumentType, float_arg, float_arg_min, float_arg_range, get_float,
};
pub use integer_argument_type::{
    IntegerArgumentType, get_integer, integer, integer_min, integer_range,
};
pub use long_argument_type::{LongArgumentType, get_long, long_arg, long_arg_min, long_arg_range};
pub use string_argument_type::{
    StringArgumentType, StringType, escape_if_required, get_string, greedy_string, string, word,
};
