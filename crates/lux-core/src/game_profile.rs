//! port: com.mojang.authlib.GameProfile @26.3 h=dcf13d5a
//!
//! Also holds authlib `Property` and `PropertyMap` (insertion-ordered multimap).

use serde_json::{Map, Value};
use uuid::Uuid;

/// Signed (or unsigned) profile property, e.g. `textures`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Property {
    pub name: String,
    pub value: String,
    pub signature: Option<String>,
}

impl Property {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            signature: None,
        }
    }

    // port: com.mojang.authlib.properties.Property#hasSignature h=e2bcab2c
    pub fn has_signature(&self) -> bool {
        self.signature.is_some()
    }
}

/// Immutable multimap name -> properties. Guava `ImmutableMultimap` groups values by key in
/// first-seen key order; `put` keeps that grouping so `values()` iterates like vanilla.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PropertyMap(Vec<Property>);

impl PropertyMap {
    pub const EMPTY: PropertyMap = PropertyMap(Vec::new());

    pub fn put(&mut self, property: Property) {
        let at = self
            .0
            .iter()
            .rposition(|p| p.name == property.name)
            .map_or(self.0.len(), |i| i + 1);
        self.0.insert(at, property);
    }

    pub fn get<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Property> {
        self.0.iter().filter(move |p| p.name == name)
    }

    pub fn values(&self) -> &[Property] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    // port: com.mojang.authlib.properties.PropertyMap$Serializer#deserialize h=baec205a
    pub fn from_json(json: &Value) -> PropertyMap {
        let mut map = PropertyMap::default();
        match json {
            Value::Object(object) => {
                for (key, value) in object {
                    for element in value.as_array().into_iter().flatten() {
                        if let Some(v) = element.as_str() {
                            map.put(Property::new(key.clone(), v));
                        }
                    }
                }
            }
            Value::Array(array) => {
                for object in array.iter().filter_map(Value::as_object) {
                    let field = |k: &str| object.get(k).and_then(Value::as_str).map(String::from);
                    if let (Some(name), Some(value)) = (field("name"), field("value")) {
                        map.put(Property {
                            name,
                            value,
                            signature: field("signature"),
                        });
                    }
                }
            }
            _ => {}
        }
        map
    }

    // port: com.mojang.authlib.properties.PropertyMap$Serializer#serialize h=7d07e40b
    pub fn to_json(&self) -> Value {
        Value::Array(
            self.0
                .iter()
                .map(|p| {
                    let mut o = Map::new();
                    o.insert("name".into(), p.name.clone().into());
                    o.insert("value".into(), p.value.clone().into());
                    if let Some(s) = &p.signature {
                        o.insert("signature".into(), s.clone().into());
                    }
                    Value::Object(o)
                })
                .collect(),
        )
    }
}

/// Player identity: UUID, name and properties (skin textures).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct GameProfile {
    pub id: Uuid,
    pub name: String,
    pub properties: PropertyMap,
}

impl GameProfile {
    pub fn new(id: Uuid, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            properties: PropertyMap::EMPTY,
        }
    }
}
