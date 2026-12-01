//! DFU `JsonOps` backed by `serde_json::Value` (`preserve_order` + `arbitrary_precision`).

use lux_jcompat::number::{double_to_string, float_to_string};
use serde_json::{Map, Number, Value};

use crate::DataResult;
use crate::dynamic_ops::{DynamicOps, OpsNumber};

#[derive(Debug, Clone, Copy, Default)]
pub struct JsonOps {
    pub compressed: bool,
}

impl JsonOps {
    pub const INSTANCE: Self = Self { compressed: false };
    pub const COMPRESSED: Self = Self { compressed: true };
}

fn grow<T>(f: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(256 << 10, 1 << 20, f)
}

pub fn big_decimal_scale(text: &str) -> Result<i32, String> {
    let (mantissa, exp) = text.split_once(['e', 'E']).unwrap_or((text, ""));
    let frac = mantissa.split_once('.').map_or(0, |(_, f)| f.len());
    let neg = exp.starts_with('-');
    let mut digits = exp.strip_prefix(['+', '-']).unwrap_or(exp);
    while digits.len() > 10 && digits.starts_with('0') {
        digits = &digits[1..];
    }
    if digits.len() > 10 {
        return Err("Too many nonzero exponent digits.".into());
    }
    let e = digits.parse::<i64>().unwrap_or(0);
    let e = if neg { -e } else { e };
    let scale = i32::try_from(frac as i64 - e).map_err(|_| "Exponent overflow.".to_owned())?;
    if scale.unsigned_abs() >= 10000 {
        return Err(format!("Number has unsupported scale: {text}"));
    }
    Ok(scale)
}

pub fn long_value_exact(text: &str) -> Option<i64> {
    let (mantissa, exp) = match text.find(['e', 'E']) {
        Some(i) => (&text[..i], text[i + 1..].parse::<i64>().ok()?),
        None => (text, 0),
    };
    let (neg, mantissa) = match mantissa.strip_prefix('-') {
        Some(m) => (true, m),
        None => (false, mantissa),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let all = format!("{int}{frac}");
    let digits = all.trim_start_matches('0');
    let shift = exp.checked_sub(frac.len() as i64)?;
    let kept = if shift < 0 {
        let cut = usize::try_from(shift.unsigned_abs()).ok()?;
        let (head, tail) = digits.split_at(digits.len().saturating_sub(cut));
        if tail.bytes().any(|b| b != b'0') {
            return None;
        }
        head.to_owned()
    } else if digits.is_empty() {
        String::new()
    } else if digits.len() as i64 + shift > 19 {
        return None;
    } else {
        format!("{digits}{}", "0".repeat(shift as usize))
    };
    let v = if kept.is_empty() {
        0
    } else {
        kept.parse::<i128>().ok()?
    };
    i64::try_from(if neg { -v } else { v }).ok()
}

pub fn narrow_json_number_str(text: &str) -> Result<OpsNumber, String> {
    big_decimal_scale(text)?;
    if let Some(i) = long_value_exact(text) {
        return Ok(if let Ok(b) = i8::try_from(i) {
            OpsNumber::Byte(b)
        } else if let Ok(s) = i16::try_from(i) {
            OpsNumber::Short(s)
        } else if let Ok(n) = i32::try_from(i) {
            OpsNumber::Int(n)
        } else {
            OpsNumber::Long(i)
        });
    }
    let d = text.parse::<f64>().unwrap_or(f64::NAN);
    Ok(if f64::from(d as f32) == d {
        OpsNumber::Float(d as f32)
    } else {
        OpsNumber::Double(d)
    })
}

impl DynamicOps for JsonOps {
    type Value = Value;

    fn compress_maps(&self) -> bool {
        self.compressed
    }

    fn empty(&self) -> Value {
        Value::Null
    }

    fn empty_list(&self) -> Value {
        Value::Array(Vec::new())
    }

    fn empty_map(&self) -> Value {
        Value::Object(Map::new())
    }

    fn create_numeric(&self, v: OpsNumber) -> Value {
        match v {
            OpsNumber::Byte(n) => Value::from(n),
            OpsNumber::Short(n) => Value::from(n),
            OpsNumber::Int(n) => Value::from(n),
            OpsNumber::Long(n) => Value::from(n),
            OpsNumber::Float(n) => Value::Number(Number::from_string_unchecked(float_to_string(n))),
            OpsNumber::Double(n) => {
                Value::Number(Number::from_string_unchecked(double_to_string(n)))
            }
        }
    }

    fn create_bool(&self, v: bool) -> Value {
        Value::Bool(v)
    }

    fn create_string(&self, s: &str) -> Value {
        Value::String(s.to_owned())
    }

    fn create_list(&self, items: Vec<Value>) -> Value {
        Value::Array(items)
    }

    fn create_map(&self, entries: Vec<(Value, Value)>) -> Value {
        let mut map = Map::new();
        for (k, v) in entries {
            if let Value::String(ks) = k {
                map.insert(ks, v);
            } else if let Some(s) = k.as_str() {
                map.insert(s.to_owned(), v);
            } else {
                map.insert(k.to_string(), v);
            }
        }
        Value::Object(map)
    }

    fn get_number_value(&self, input: &Value) -> DataResult<OpsNumber> {
        match input {
            Value::Number(n) => match narrow_json_number_str(n.as_str()) {
                Ok(num) => DataResult::Ok(num),
                Err(e) => DataResult::error(e),
            },
            Value::Bool(b) if self.compressed => {
                DataResult::Ok(OpsNumber::Byte(if *b { 1 } else { 0 }))
            }
            Value::String(s) if self.compressed => match narrow_json_number_str(s) {
                Ok(num) => DataResult::Ok(num),
                Err(e) => DataResult::error(format!("Not a number: {input}: {e}")),
            },
            _ => DataResult::error(format!("Not a number: {input}")),
        }
    }

    fn get_boolean_value(&self, input: &Value) -> DataResult<bool> {
        match input {
            Value::Bool(b) => DataResult::Ok(*b),
            _ => DataResult::error(format!("Not a boolean: {input}")),
        }
    }

    fn get_string_value(&self, input: &Value) -> DataResult<String> {
        match input {
            Value::String(s) => DataResult::Ok(s.clone()),
            Value::Number(n) if self.compressed => DataResult::Ok(n.as_str().to_owned()),
            Value::Bool(b) if self.compressed => DataResult::Ok(b.to_string()),
            _ => DataResult::error(format!("Not a string: {input}")),
        }
    }

    fn get_list(&self, input: &Value) -> DataResult<Vec<Value>> {
        match input {
            Value::Array(arr) => DataResult::Ok(arr.clone()),
            _ => DataResult::error(format!("Not a list: {input}")),
        }
    }

    fn get_map_values(&self, input: &Value) -> DataResult<Vec<(Value, Value)>> {
        match input {
            Value::Object(map) => DataResult::Ok(
                map.iter()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, v)| (Value::String(k.clone()), v.clone()))
                    .collect(),
            ),
            _ => DataResult::error(format!("Not a JSON object: {input}")),
        }
    }

    fn get(&self, map: &Value, key: &str) -> Option<Value> {
        match map {
            Value::Object(obj) => obj.get(key).filter(|v| !v.is_null()).cloned(),
            _ => None,
        }
    }

    fn merge_to_list(&self, list: &Value, value: Value) -> DataResult<Value> {
        match list {
            Value::Null => DataResult::Ok(Value::Array(vec![value])),
            Value::Array(arr) => {
                let mut next = arr.clone();
                next.push(value);
                DataResult::Ok(Value::Array(next))
            }
            _ => DataResult::error(format!("merge_to_list called with non-list: {list}")),
        }
    }

    fn merge_to_map(&self, map: &Value, key: Value, value: Value) -> DataResult<Value> {
        let ks = match key {
            Value::String(s) => s,
            other => {
                if self.compressed {
                    other.to_string()
                } else {
                    return DataResult::error(format!("key is not a string: {other}"));
                }
            }
        };
        match map {
            Value::Null => {
                let mut out = Map::new();
                out.insert(ks, value);
                DataResult::Ok(Value::Object(out))
            }
            Value::Object(obj) => {
                let mut out = obj.clone();
                out.insert(ks, value);
                DataResult::Ok(Value::Object(out))
            }
            _ => DataResult::error(format!("merge_to_map called with non-map: {map}")),
        }
    }

    fn convert_to<T: DynamicOps>(&self, target: &T, input: &Value) -> DataResult<T::Value> {
        grow(|| match input {
            Value::Null => DataResult::Ok(target.empty()),
            Value::Bool(b) => DataResult::Ok(target.create_bool(*b)),
            Value::Number(n) if n.as_str().len() >= 1024 => {
                DataResult::Ok(target.create_string(n.as_str()))
            }
            Value::Number(n) => match narrow_json_number_str(n.as_str()) {
                Ok(num) => DataResult::Ok(target.create_numeric(num)),
                Err(e) => DataResult::error(e),
            },
            Value::String(s) => DataResult::Ok(target.create_string(s)),
            Value::Array(arr) => {
                let mut out = Vec::with_capacity(arr.len());
                for item in arr {
                    match self.convert_to(target, item) {
                        DataResult::Ok(v) => out.push(v),
                        DataResult::Partial { result: v, .. } => out.push(v),
                        DataResult::Err(e) => return DataResult::Err(e),
                    }
                }
                DataResult::Ok(target.create_list(out))
            }
            Value::Object(obj) => {
                let mut pairs = Vec::with_capacity(obj.len());
                for (k, v) in obj {
                    if v.is_null() {
                        continue;
                    }
                    match self.convert_to(target, v) {
                        DataResult::Ok(cv) => pairs.push((target.create_string(k), cv)),
                        DataResult::Partial { result: cv, .. } => {
                            pairs.push((target.create_string(k), cv))
                        }
                        DataResult::Err(e) => return DataResult::Err(e),
                    }
                }
                DataResult::Ok(target.create_map(pairs))
            }
        })
    }
}
