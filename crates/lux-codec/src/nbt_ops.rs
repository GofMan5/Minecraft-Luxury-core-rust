//! DFU `NbtOps` backed by `lux_nbt::Tag` (`CompoundTag` preserves Java `HashMap` order,
//! `ListTag` wraps heterogeneous elements cleanly as `{"": v}`).

use lux_nbt::{CompoundTag, ListTag, Tag};

use crate::DataResult;
use crate::dynamic_ops::{DynamicOps, OpsNumber};

#[derive(Debug, Clone, Copy, Default)]
pub struct NbtOps;

impl NbtOps {
    pub const INSTANCE: Self = Self;
}

fn grow<T>(f: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(256 << 10, 1 << 20, f)
}

fn is_wrapper(c: &CompoundTag) -> bool {
    c.len() == 1 && c.contains_key("")
}

impl DynamicOps for NbtOps {
    type Value = Tag;

    fn empty(&self) -> Tag {
        Tag::End
    }

    fn empty_list(&self) -> Tag {
        Tag::List(ListTag::new())
    }

    fn empty_map(&self) -> Tag {
        Tag::Compound(CompoundTag::new())
    }

    fn create_numeric(&self, v: OpsNumber) -> Tag {
        match v {
            OpsNumber::Byte(n) => Tag::Byte(n),
            OpsNumber::Short(n) => Tag::Short(n),
            OpsNumber::Int(n) => Tag::Int(n),
            OpsNumber::Long(n) => Tag::Long(n),
            OpsNumber::Float(n) => Tag::float(n),
            OpsNumber::Double(n) => Tag::double(n),
        }
    }

    fn create_bool(&self, v: bool) -> Tag {
        Tag::Byte(if v { 1 } else { 0 })
    }

    fn create_string(&self, s: &str) -> Tag {
        Tag::String(s.into())
    }

    fn create_byte_list(&self, data: &[i8]) -> Tag {
        Tag::ByteArray(data.to_vec())
    }

    fn create_int_list(&self, data: &[i32]) -> Tag {
        Tag::IntArray(data.to_vec())
    }

    fn create_long_list(&self, data: &[i64]) -> Tag {
        Tag::LongArray(data.to_vec())
    }

    fn create_list(&self, items: Vec<Tag>) -> Tag {
        // Pack byte/int/long lists uniformly when all elements match Byte/Int/Long,
        // else preserve exact heterogeneous ListTag with wrapper compounds.
        if !items.is_empty() {
            if items.iter().all(|t| matches!(t, Tag::Byte(_))) {
                return Tag::ByteArray(
                    items
                        .iter()
                        .map(|t| match t {
                            Tag::Byte(b) => *b,
                            _ => 0,
                        })
                        .collect(),
                );
            }
            if items.iter().all(|t| matches!(t, Tag::Int(_))) {
                return Tag::IntArray(
                    items
                        .iter()
                        .map(|t| match t {
                            Tag::Int(n) => *n,
                            _ => 0,
                        })
                        .collect(),
                );
            }
            if items.iter().all(|t| matches!(t, Tag::Long(_))) {
                return Tag::LongArray(
                    items
                        .iter()
                        .map(|t| match t {
                            Tag::Long(n) => *n,
                            _ => 0,
                        })
                        .collect(),
                );
            }
        }
        Tag::List(ListTag(items))
    }

    fn create_map(&self, entries: Vec<(Tag, Tag)>) -> Tag {
        let mut map = CompoundTag::new();
        for (k, v) in entries {
            let ks = match k {
                Tag::String(s) => s,
                other => format!("{other:?}").into(),
            };
            if !matches!(v, Tag::End) {
                map.insert(ks, v);
            }
        }
        Tag::Compound(map)
    }

    fn get_number_value(&self, input: &Tag) -> DataResult<OpsNumber> {
        match *input {
            Tag::Byte(v) => DataResult::Ok(OpsNumber::Byte(v)),
            Tag::Short(v) => DataResult::Ok(OpsNumber::Short(v)),
            Tag::Int(v) => DataResult::Ok(OpsNumber::Int(v)),
            Tag::Long(v) => DataResult::Ok(OpsNumber::Long(v)),
            Tag::Float(v) => DataResult::Ok(OpsNumber::Float(v)),
            Tag::Double(v) => DataResult::Ok(OpsNumber::Double(v)),
            _ => DataResult::error(format!("Not a number: {input:?}")),
        }
    }

    fn get_boolean_value(&self, input: &Tag) -> DataResult<bool> {
        match *input {
            Tag::Byte(v) => DataResult::Ok(v != 0),
            Tag::Short(v) => DataResult::Ok(v != 0),
            Tag::Int(v) => DataResult::Ok(v != 0),
            Tag::Long(v) => DataResult::Ok(v != 0),
            _ => DataResult::error(format!("Not a boolean: {input:?}")),
        }
    }

    fn get_string_value(&self, input: &Tag) -> DataResult<String> {
        match input {
            Tag::String(s) => DataResult::Ok(s.to_string()),
            _ => DataResult::error(format!("Not a string: {input:?}")),
        }
    }

    fn get_list(&self, input: &Tag) -> DataResult<Vec<Tag>> {
        match input {
            Tag::List(l) => DataResult::Ok(
                l.0.iter()
                    .map(|t| match t {
                        Tag::Compound(c) if is_wrapper(c) => c.get("").cloned().unwrap_or(Tag::End),
                        other => other.clone(),
                    })
                    .collect(),
            ),
            Tag::ByteArray(a) => DataResult::Ok(a.iter().map(|&b| Tag::Byte(b)).collect()),
            Tag::IntArray(a) => DataResult::Ok(a.iter().map(|&n| Tag::Int(n)).collect()),
            Tag::LongArray(a) => DataResult::Ok(a.iter().map(|&n| Tag::Long(n)).collect()),
            _ => DataResult::error(format!("Not a list: {input:?}")),
        }
    }

    fn get_byte_buffer(&self, input: &Tag) -> DataResult<Vec<i8>> {
        match input {
            Tag::ByteArray(a) => DataResult::Ok(a.clone()),
            _ => self.get_list(input).flat_map(|items| {
                let mut out = Vec::with_capacity(items.len());
                for item in &items {
                    match self.get_number_value(item) {
                        DataResult::Ok(n) | DataResult::Partial { result: n, .. } => {
                            out.push(n.as_i64() as i8)
                        }
                        DataResult::Err(e) => return DataResult::Err(e),
                    }
                }
                DataResult::Ok(out)
            }),
        }
    }

    fn get_int_stream(&self, input: &Tag) -> DataResult<Vec<i32>> {
        match input {
            Tag::IntArray(a) => DataResult::Ok(a.clone()),
            _ => self.get_list(input).flat_map(|items| {
                let mut out = Vec::with_capacity(items.len());
                for item in &items {
                    match self.get_number_value(item) {
                        DataResult::Ok(n) | DataResult::Partial { result: n, .. } => {
                            out.push(n.as_i64() as i32)
                        }
                        DataResult::Err(e) => return DataResult::Err(e),
                    }
                }
                DataResult::Ok(out)
            }),
        }
    }

    fn get_long_stream(&self, input: &Tag) -> DataResult<Vec<i64>> {
        match input {
            Tag::LongArray(a) => DataResult::Ok(a.clone()),
            _ => self.get_list(input).flat_map(|items| {
                let mut out = Vec::with_capacity(items.len());
                for item in &items {
                    match self.get_number_value(item) {
                        DataResult::Ok(n) | DataResult::Partial { result: n, .. } => {
                            out.push(n.as_i64())
                        }
                        DataResult::Err(e) => return DataResult::Err(e),
                    }
                }
                DataResult::Ok(out)
            }),
        }
    }

    fn get_map_values(&self, input: &Tag) -> DataResult<Vec<(Tag, Tag)>> {
        match input {
            Tag::Compound(c) => DataResult::Ok(
                c.iter()
                    .map(|(k, v)| (Tag::String(k.clone()), v.clone()))
                    .collect(),
            ),
            _ => DataResult::error(format!("Not a map: {input:?}")),
        }
    }

    fn get(&self, map: &Tag, key: &str) -> Option<Tag> {
        match map {
            Tag::Compound(c) => c.get(key).cloned(),
            _ => None,
        }
    }

    fn merge_to_list(&self, list: &Tag, value: Tag) -> DataResult<Tag> {
        let mut items = match list {
            Tag::End => Vec::new(),
            _ => match self.get_list(list) {
                DataResult::Ok(v) | DataResult::Partial { result: v, .. } => v,
                DataResult::Err(e) => return DataResult::Err(e),
            },
        };
        items.push(value);
        DataResult::Ok(self.create_list(items))
    }

    fn merge_to_map(&self, map: &Tag, key: Tag, value: Tag) -> DataResult<Tag> {
        let Tag::String(ks) = key else {
            return DataResult::error(format!("key is not a string: {key:?}"));
        };
        let mut next = match map {
            Tag::End => CompoundTag::new(),
            Tag::Compound(c) => c.clone(),
            _ => {
                return DataResult::error(format!(
                    "merge_to_map called with non-compound: {map:?}"
                ));
            }
        };
        if !matches!(value, Tag::End) {
            next.insert(ks, value);
        }
        DataResult::Ok(Tag::Compound(next))
    }

    fn convert_to<T: DynamicOps>(&self, target: &T, input: &Tag) -> DataResult<T::Value> {
        grow(|| match input {
            Tag::End => DataResult::Ok(target.empty()),
            Tag::Byte(b) => DataResult::Ok(target.create_byte(*b)),
            Tag::Short(s) => DataResult::Ok(target.create_short(*s)),
            Tag::Int(n) => DataResult::Ok(target.create_int(*n)),
            Tag::Long(n) => DataResult::Ok(target.create_long(*n)),
            Tag::Float(n) => DataResult::Ok(target.create_float(*n)),
            Tag::Double(n) => DataResult::Ok(target.create_double(*n)),
            Tag::String(s) => DataResult::Ok(target.create_string(&s.to_string())),
            Tag::ByteArray(a) => DataResult::Ok(target.create_byte_list(a)),
            Tag::IntArray(a) => DataResult::Ok(target.create_int_list(a)),
            Tag::LongArray(a) => DataResult::Ok(target.create_long_list(a)),
            Tag::List(l) => {
                let mut out = Vec::with_capacity(l.0.len());
                for item in &l.0 {
                    let unwrapped = match item {
                        Tag::Compound(c) if is_wrapper(c) => c.get("").unwrap_or(&Tag::End),
                        other => other,
                    };
                    match self.convert_to(target, unwrapped) {
                        DataResult::Ok(v) | DataResult::Partial { result: v, .. } => out.push(v),
                        DataResult::Err(e) => return DataResult::Err(e),
                    }
                }
                DataResult::Ok(target.create_list(out))
            }
            Tag::Compound(c) => {
                let mut pairs = Vec::with_capacity(c.len());
                for (k, v) in c.iter() {
                    match self.convert_to(target, v) {
                        DataResult::Ok(cv) | DataResult::Partial { result: cv, .. } => {
                            pairs.push((target.create_string(&k.to_string()), cv));
                        }
                        DataResult::Err(e) => return DataResult::Err(e),
                    }
                }
                DataResult::Ok(target.create_map(pairs))
            }
        })
    }
}
