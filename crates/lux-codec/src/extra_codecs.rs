//! Mojang `ExtraCodecs` helpers (`non_empty_string`, bounded numbers, int-array UUID).

use crate::DataResult;
use crate::codec::Codec;
use crate::dynamic_ops::{DynamicOps, OpsNumber};

pub struct NonEmptyStringCodec;
impl Codec<String> for NonEmptyStringCodec {
    fn encode<O: DynamicOps>(
        &self,
        input: &String,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        if input.is_empty() {
            return DataResult::error("String must not be empty");
        }
        DataResult::Ok(ops.create_string(input))
    }

    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<String> {
        ops.get_string_value(input).flat_map(|s| {
            if s.is_empty() {
                DataResult::error("String must not be empty")
            } else {
                DataResult::Ok(s)
            }
        })
    }
}

pub struct IntRangeCodec {
    pub min: i32,
    pub max: i32,
}

impl IntRangeCodec {
    pub const POSITIVE: Self = Self {
        min: 1,
        max: i32::MAX,
    };
    pub const NON_NEGATIVE: Self = Self {
        min: 0,
        max: i32::MAX,
    };
}

impl Codec<i32> for IntRangeCodec {
    fn encode<O: DynamicOps>(
        &self,
        input: &i32,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        if *input < self.min || *input > self.max {
            return DataResult::error(format!(
                "Value {input} outside of range [{}:{}]",
                self.min, self.max
            ));
        }
        DataResult::Ok(ops.create_int(*input))
    }

    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<i32> {
        ops.get_number_value(input).flat_map(|n: OpsNumber| {
            let v = n.as_i64();
            if v < i64::from(self.min) || v > i64::from(self.max) {
                DataResult::error(format!(
                    "Value {v} outside of range [{}:{}]",
                    self.min, self.max
                ))
            } else {
                DataResult::Ok(v as i32)
            }
        })
    }
}

pub struct UuidIntArrayCodec;
impl Codec<[i32; 4]> for UuidIntArrayCodec {
    fn encode<O: DynamicOps>(
        &self,
        input: &[i32; 4],
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        DataResult::Ok(ops.create_int_list(input))
    }

    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<[i32; 4]> {
        ops.get_int_stream(input).flat_map(|ints| {
            if ints.len() != 4 {
                DataResult::error(format!(
                    "The UUID array is not the expected length (4): got {}",
                    ints.len()
                ))
            } else {
                DataResult::Ok([ints[0], ints[1], ints[2], ints[3]])
            }
        })
    }
}
