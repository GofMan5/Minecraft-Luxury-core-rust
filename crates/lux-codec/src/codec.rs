//! DFU `Codec<A>` and `MapCodec<A>` traits + standard combinators.

use std::marker::PhantomData;

use indexmap::IndexMap;

use crate::DataResult;
use crate::dynamic_ops::{DynamicOps, OpsNumber};

pub trait Codec<A> {
    fn encode<O: DynamicOps>(&self, input: &A, ops: &O, prefix: O::Value) -> DataResult<O::Value>;
    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<A>;

    fn encode_start<O: DynamicOps>(&self, ops: &O, input: &A) -> DataResult<O::Value> {
        self.encode(input, ops, ops.empty())
    }
}

pub trait MapCodec<A> {
    fn encode_map<O: DynamicOps>(
        &self,
        input: &A,
        ops: &O,
        entries: &mut Vec<(O::Value, O::Value)>,
    ) -> DataResult<()>;
    fn decode_map<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<A>;
}

impl<A, M: MapCodec<A>> Codec<A> for M {
    fn encode<O: DynamicOps>(&self, input: &A, ops: &O, prefix: O::Value) -> DataResult<O::Value> {
        let mut entries = Vec::new();
        self.encode_map(input, ops, &mut entries).flat_map(|()| {
            let mut acc = if ops.get_map_values(&prefix).is_ok() {
                prefix
            } else {
                ops.empty_map()
            };
            for (k, v) in entries {
                match ops.merge_to_map(&acc, k, v) {
                    DataResult::Ok(m) | DataResult::Partial { result: m, .. } => acc = m,
                    DataResult::Err(e) => return DataResult::Err(e),
                }
            }
            DataResult::Ok(acc)
        })
    }

    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<A> {
        self.decode_map(ops, input)
    }
}

pub struct BoolCodec;
impl Codec<bool> for BoolCodec {
    fn encode<O: DynamicOps>(
        &self,
        input: &bool,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        DataResult::Ok(ops.create_bool(*input))
    }
    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<bool> {
        ops.get_boolean_value(input)
    }
}

pub struct ByteCodec;
impl Codec<i8> for ByteCodec {
    fn encode<O: DynamicOps>(
        &self,
        input: &i8,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        DataResult::Ok(ops.create_byte(*input))
    }
    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<i8> {
        ops.get_number_value(input).map(|n| n.as_i64() as i8)
    }
}

pub struct ShortCodec;
impl Codec<i16> for ShortCodec {
    fn encode<O: DynamicOps>(
        &self,
        input: &i16,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        DataResult::Ok(ops.create_short(*input))
    }
    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<i16> {
        ops.get_number_value(input).map(|n| n.as_i64() as i16)
    }
}

pub struct IntCodec;
impl Codec<i32> for IntCodec {
    fn encode<O: DynamicOps>(
        &self,
        input: &i32,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        DataResult::Ok(ops.create_int(*input))
    }
    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<i32> {
        ops.get_number_value(input).map(|n| n.as_i64() as i32)
    }
}

pub struct LongCodec;
impl Codec<i64> for LongCodec {
    fn encode<O: DynamicOps>(
        &self,
        input: &i64,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        DataResult::Ok(ops.create_long(*input))
    }
    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<i64> {
        ops.get_number_value(input).map(OpsNumber::as_i64)
    }
}

pub struct FloatCodec;
impl Codec<f32> for FloatCodec {
    fn encode<O: DynamicOps>(
        &self,
        input: &f32,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        DataResult::Ok(ops.create_float(*input))
    }
    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<f32> {
        ops.get_number_value(input).map(|n| n.as_f64() as f32)
    }
}

pub struct DoubleCodec;
impl Codec<f64> for DoubleCodec {
    fn encode<O: DynamicOps>(
        &self,
        input: &f64,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        DataResult::Ok(ops.create_double(*input))
    }
    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<f64> {
        ops.get_number_value(input).map(OpsNumber::as_f64)
    }
}

pub struct StringCodec;
impl Codec<String> for StringCodec {
    fn encode<O: DynamicOps>(
        &self,
        input: &String,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        DataResult::Ok(ops.create_string(input))
    }
    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<String> {
        ops.get_string_value(input)
    }
}

pub struct ListCodec<C, A>(pub C, PhantomData<fn() -> A>);
impl<C, A> ListCodec<C, A> {
    pub fn new(codec: C) -> Self {
        Self(codec, PhantomData)
    }
}
impl<A, C: Codec<A>> Codec<Vec<A>> for ListCodec<C, A> {
    fn encode<O: DynamicOps>(
        &self,
        input: &Vec<A>,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        let mut items = Vec::with_capacity(input.len());
        let mut errors = Vec::new();
        for elem in input {
            match self.0.encode_start(ops, elem) {
                DataResult::Ok(v) => items.push(v),
                DataResult::Partial {
                    result: v,
                    errors: mut e,
                } => {
                    items.push(v);
                    errors.append(&mut e);
                }
                DataResult::Err(mut e) => errors.append(&mut e),
            }
        }
        if errors.is_empty() {
            DataResult::Ok(ops.create_list(items))
        } else if items.len() == input.len() {
            DataResult::Partial {
                result: ops.create_list(items),
                errors,
            }
        } else {
            DataResult::Err(errors)
        }
    }

    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<Vec<A>> {
        ops.get_list(input).flat_map(|raw| {
            let mut out = Vec::with_capacity(raw.len());
            let mut errors = Vec::new();
            for item in &raw {
                match self.0.decode(ops, item) {
                    DataResult::Ok(v) => out.push(v),
                    DataResult::Partial {
                        result: v,
                        errors: mut e,
                    } => {
                        out.push(v);
                        errors.append(&mut e);
                    }
                    DataResult::Err(mut e) => errors.append(&mut e),
                }
            }
            if errors.is_empty() {
                DataResult::Ok(out)
            } else {
                DataResult::Err(errors)
            }
        })
    }
}

pub struct UnboundedMapCodec<K, V>(pub K, pub V);
impl<K: Codec<String>, V: Codec<T>, T> Codec<IndexMap<String, T>> for UnboundedMapCodec<K, V> {
    fn encode<O: DynamicOps>(
        &self,
        input: &IndexMap<String, T>,
        ops: &O,
        _prefix: O::Value,
    ) -> DataResult<O::Value> {
        let mut pairs = Vec::with_capacity(input.len());
        for (k, v) in input {
            let ek = match self.0.encode_start(ops, k) {
                DataResult::Ok(r) | DataResult::Partial { result: r, .. } => r,
                DataResult::Err(e) => return DataResult::Err(e),
            };
            let ev = match self.1.encode_start(ops, v) {
                DataResult::Ok(r) | DataResult::Partial { result: r, .. } => r,
                DataResult::Err(e) => return DataResult::Err(e),
            };
            pairs.push((ek, ev));
        }
        DataResult::Ok(ops.create_map(pairs))
    }

    fn decode<O: DynamicOps>(&self, ops: &O, input: &O::Value) -> DataResult<IndexMap<String, T>> {
        ops.get_map_values(input).flat_map(|pairs| {
            let mut out = IndexMap::with_capacity(pairs.len());
            for (k, v) in &pairs {
                let dk = match self.0.decode(ops, k) {
                    DataResult::Ok(r) | DataResult::Partial { result: r, .. } => r,
                    DataResult::Err(e) => return DataResult::Err(e),
                };
                let dv = match self.1.decode(ops, v) {
                    DataResult::Ok(r) | DataResult::Partial { result: r, .. } => r,
                    DataResult::Err(e) => return DataResult::Err(e),
                };
                out.insert(dk, dv);
            }
            DataResult::Ok(out)
        })
    }
}

pub struct FieldOf<C, A> {
    pub name: &'static str,
    pub codec: C,
    pub default: Option<A>,
}

impl<C, A> FieldOf<C, A> {
    pub fn required(name: &'static str, codec: C) -> Self {
        Self {
            name,
            codec,
            default: None,
        }
    }

    pub fn optional(name: &'static str, codec: C, default: A) -> Self {
        Self {
            name,
            codec,
            default: Some(default),
        }
    }

    pub fn decode<O: DynamicOps>(&self, ops: &O, map: &O::Value) -> DataResult<A>
    where
        C: Codec<A>,
        A: Clone,
    {
        match ops.get(map, self.name) {
            Some(v) => self.codec.decode(ops, &v),
            None => match &self.default {
                Some(d) => DataResult::Ok(d.clone()),
                None => DataResult::error(format!("No key {} in map", self.name)),
            },
        }
    }

    pub fn encode<O: DynamicOps>(
        &self,
        ops: &O,
        val: &A,
        entries: &mut Vec<(O::Value, O::Value)>,
    ) -> DataResult<()>
    where
        C: Codec<A>,
        A: PartialEq,
    {
        if self.default.as_ref().is_some_and(|d| d == val) {
            return DataResult::Ok(());
        }
        match self.codec.encode_start(ops, val) {
            DataResult::Ok(v) | DataResult::Partial { result: v, .. } => {
                entries.push((ops.create_string(self.name), v));
                DataResult::Ok(())
            }
            DataResult::Err(e) => DataResult::Err(e),
        }
    }
}
