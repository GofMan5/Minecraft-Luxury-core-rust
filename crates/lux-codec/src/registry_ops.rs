//! `RegistryOps`: wraps a `DynamicOps` alongside read-only registry lookups.

use indexmap::IndexMap;

use crate::DataResult;
use crate::dynamic_ops::{DynamicOps, OpsNumber};

pub trait RegistryInfoLookup: Send + Sync {
    fn contains(&self, registry: &str, id: &str) -> bool;
}

#[derive(Default)]
pub struct MapRegistryLookup {
    registries: IndexMap<String, Vec<String>>,
}

impl MapRegistryLookup {
    pub fn insert_registry(&mut self, name: impl Into<String>, ids: Vec<String>) {
        self.registries.insert(name.into(), ids);
    }
}

impl RegistryInfoLookup for MapRegistryLookup {
    fn contains(&self, registry: &str, id: &str) -> bool {
        self.registries
            .get(registry)
            .is_some_and(|list| list.iter().any(|s| s == id))
    }
}

pub struct RegistryOps<'a, O: DynamicOps> {
    pub delegate: &'a O,
    pub lookup: Option<&'a dyn RegistryInfoLookup>,
}

impl<'a, O: DynamicOps> RegistryOps<'a, O> {
    pub fn create(delegate: &'a O, lookup: Option<&'a dyn RegistryInfoLookup>) -> Self {
        Self { delegate, lookup }
    }
}

impl<'a, O: DynamicOps> DynamicOps for RegistryOps<'a, O> {
    type Value = O::Value;

    fn compress_maps(&self) -> bool {
        self.delegate.compress_maps()
    }
    fn empty(&self) -> Self::Value {
        self.delegate.empty()
    }
    fn empty_list(&self) -> Self::Value {
        self.delegate.empty_list()
    }
    fn empty_map(&self) -> Self::Value {
        self.delegate.empty_map()
    }
    fn create_numeric(&self, v: OpsNumber) -> Self::Value {
        self.delegate.create_numeric(v)
    }
    fn create_bool(&self, v: bool) -> Self::Value {
        self.delegate.create_bool(v)
    }
    fn create_string(&self, s: &str) -> Self::Value {
        self.delegate.create_string(s)
    }
    fn create_list(&self, items: Vec<Self::Value>) -> Self::Value {
        self.delegate.create_list(items)
    }
    fn create_map(&self, entries: Vec<(Self::Value, Self::Value)>) -> Self::Value {
        self.delegate.create_map(entries)
    }
    fn create_byte_list(&self, data: &[i8]) -> Self::Value {
        self.delegate.create_byte_list(data)
    }
    fn create_int_list(&self, data: &[i32]) -> Self::Value {
        self.delegate.create_int_list(data)
    }
    fn create_long_list(&self, data: &[i64]) -> Self::Value {
        self.delegate.create_long_list(data)
    }
    fn get_number_value(&self, input: &Self::Value) -> DataResult<OpsNumber> {
        self.delegate.get_number_value(input)
    }
    fn get_boolean_value(&self, input: &Self::Value) -> DataResult<bool> {
        self.delegate.get_boolean_value(input)
    }
    fn get_string_value(&self, input: &Self::Value) -> DataResult<String> {
        self.delegate.get_string_value(input)
    }
    fn get_list(&self, input: &Self::Value) -> DataResult<Vec<Self::Value>> {
        self.delegate.get_list(input)
    }
    fn get_map_values(&self, input: &Self::Value) -> DataResult<Vec<(Self::Value, Self::Value)>> {
        self.delegate.get_map_values(input)
    }
    fn get(&self, map: &Self::Value, key: &str) -> Option<Self::Value> {
        self.delegate.get(map, key)
    }
    fn merge_to_list(&self, list: &Self::Value, value: Self::Value) -> DataResult<Self::Value> {
        self.delegate.merge_to_list(list, value)
    }
    fn merge_to_map(
        &self,
        map: &Self::Value,
        key: Self::Value,
        value: Self::Value,
    ) -> DataResult<Self::Value> {
        self.delegate.merge_to_map(map, key, value)
    }
    fn convert_to<T: DynamicOps>(&self, target: &T, input: &Self::Value) -> DataResult<T::Value> {
        self.delegate.convert_to(target, input)
    }
}
