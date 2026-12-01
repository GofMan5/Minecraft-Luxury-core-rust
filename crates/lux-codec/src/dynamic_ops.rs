//! DFU `DynamicOps` abstraction for format-independent serialization (JSON, NBT, etc.).

use crate::DataResult;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OpsNumber {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
}

impl OpsNumber {
    pub fn as_i64(self) -> i64 {
        match self {
            Self::Byte(v) => i64::from(v),
            Self::Short(v) => i64::from(v),
            Self::Int(v) => i64::from(v),
            Self::Long(v) => v,
            Self::Float(v) => v as i64,
            Self::Double(v) => v as i64,
        }
    }

    pub fn as_f64(self) -> f64 {
        match self {
            Self::Byte(v) => f64::from(v),
            Self::Short(v) => f64::from(v),
            Self::Int(v) => f64::from(v),
            Self::Long(v) => v as f64,
            Self::Float(v) => f64::from(v),
            Self::Double(v) => v,
        }
    }
}

pub trait DynamicOps {
    type Value: Clone;

    fn compress_maps(&self) -> bool {
        false
    }

    fn empty(&self) -> Self::Value;
    fn empty_list(&self) -> Self::Value;
    fn empty_map(&self) -> Self::Value;

    fn create_numeric(&self, v: OpsNumber) -> Self::Value;
    fn create_bool(&self, v: bool) -> Self::Value;
    fn create_byte(&self, v: i8) -> Self::Value {
        self.create_numeric(OpsNumber::Byte(v))
    }
    fn create_short(&self, v: i16) -> Self::Value {
        self.create_numeric(OpsNumber::Short(v))
    }
    fn create_int(&self, v: i32) -> Self::Value {
        self.create_numeric(OpsNumber::Int(v))
    }
    fn create_long(&self, v: i64) -> Self::Value {
        self.create_numeric(OpsNumber::Long(v))
    }
    fn create_float(&self, v: f32) -> Self::Value {
        self.create_numeric(OpsNumber::Float(v))
    }
    fn create_double(&self, v: f64) -> Self::Value {
        self.create_numeric(OpsNumber::Double(v))
    }
    fn create_string(&self, s: &str) -> Self::Value;
    fn create_list(&self, items: Vec<Self::Value>) -> Self::Value;
    fn create_map(&self, entries: Vec<(Self::Value, Self::Value)>) -> Self::Value;

    fn create_byte_list(&self, data: &[i8]) -> Self::Value {
        self.create_list(data.iter().map(|&b| self.create_byte(b)).collect())
    }
    fn create_int_list(&self, data: &[i32]) -> Self::Value {
        self.create_list(data.iter().map(|&v| self.create_int(v)).collect())
    }
    fn create_long_list(&self, data: &[i64]) -> Self::Value {
        self.create_list(data.iter().map(|&v| self.create_long(v)).collect())
    }

    fn get_number_value(&self, input: &Self::Value) -> DataResult<OpsNumber>;
    fn get_boolean_value(&self, input: &Self::Value) -> DataResult<bool>;
    fn get_string_value(&self, input: &Self::Value) -> DataResult<String>;
    fn get_list(&self, input: &Self::Value) -> DataResult<Vec<Self::Value>>;
    fn get_map_values(&self, input: &Self::Value) -> DataResult<Vec<(Self::Value, Self::Value)>>;

    fn get_byte_buffer(&self, input: &Self::Value) -> DataResult<Vec<i8>> {
        self.get_list(input).flat_map(|items| {
            let mut out = Vec::with_capacity(items.len());
            for item in &items {
                match self.get_number_value(item) {
                    DataResult::Ok(n) => out.push(n.as_i64() as i8),
                    DataResult::Partial { result: n, .. } => out.push(n.as_i64() as i8),
                    DataResult::Err(e) => return DataResult::Err(e),
                }
            }
            DataResult::Ok(out)
        })
    }

    fn get_int_stream(&self, input: &Self::Value) -> DataResult<Vec<i32>> {
        self.get_list(input).flat_map(|items| {
            let mut out = Vec::with_capacity(items.len());
            for item in &items {
                match self.get_number_value(item) {
                    DataResult::Ok(n) => out.push(n.as_i64() as i32),
                    DataResult::Partial { result: n, .. } => out.push(n.as_i64() as i32),
                    DataResult::Err(e) => return DataResult::Err(e),
                }
            }
            DataResult::Ok(out)
        })
    }

    fn get_long_stream(&self, input: &Self::Value) -> DataResult<Vec<i64>> {
        self.get_list(input).flat_map(|items| {
            let mut out = Vec::with_capacity(items.len());
            for item in &items {
                match self.get_number_value(item) {
                    DataResult::Ok(n) => out.push(n.as_i64()),
                    DataResult::Partial { result: n, .. } => out.push(n.as_i64()),
                    DataResult::Err(e) => return DataResult::Err(e),
                }
            }
            DataResult::Ok(out)
        })
    }

    fn get(&self, map: &Self::Value, key: &str) -> Option<Self::Value>;

    fn merge_to_list(&self, list: &Self::Value, value: Self::Value) -> DataResult<Self::Value>;
    fn merge_to_map(
        &self,
        map: &Self::Value,
        key: Self::Value,
        value: Self::Value,
    ) -> DataResult<Self::Value>;

    fn convert_to<T: DynamicOps>(&self, target: &T, input: &Self::Value) -> DataResult<T::Value>;
}
