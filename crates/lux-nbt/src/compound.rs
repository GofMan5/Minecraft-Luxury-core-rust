use lux_jcompat::JavaHashMap;
use lux_jcompat::java_util::Iter;

use crate::Tag;

/// `CompoundTag`: a Java `HashMap<String, Tag>`, so it is written in Java iteration order.
#[derive(Debug, Default, PartialEq)]
pub struct CompoundTag(JavaHashMap<String, Tag>);

impl CompoundTag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, key: &str) -> Option<&Tag> {
        self.0.get(key)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Tag> {
        self.0.get_mut(key)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// `put`: returns the previous value.
    pub fn insert(&mut self, key: impl Into<String>, tag: impl Into<Tag>) -> Option<Tag> {
        self.0.insert(key.into(), tag.into())
    }

    pub fn remove(&mut self, key: &str) -> Option<Tag> {
        self.0.remove(key)
    }

    /// Entries in Java `HashMap` iteration order.
    pub fn iter(&self) -> Iter<'_, String, Tag> {
        self.0.iter()
    }

    /// `ListTag.isWrapper`: exactly one entry, keyed `""`.
    pub(crate) fn is_wrapper(&self) -> bool {
        self.len() == 1 && self.contains_key("")
    }
}

/// `CompoundTag.copy()`: a fresh `new HashMap<>()` filled in this map's iteration order
/// (not `new HashMap<>(m)`, which pre-sizes and can reorder).
// port: net.minecraft.nbt.CompoundTag#copy h=1f0633c5
impl Clone for CompoundTag {
    fn clone(&self) -> Self {
        Self(self.0.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
    }
}

impl<'a> IntoIterator for &'a CompoundTag {
    type Item = (&'a String, &'a Tag);
    type IntoIter = Iter<'a, String, Tag>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<K: Into<String>, V: Into<Tag>> FromIterator<(K, V)> for CompoundTag {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        Self(
            iter.into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    }
}

impl From<JavaHashMap<String, Tag>> for CompoundTag {
    fn from(m: JavaHashMap<String, Tag>) -> Self {
        Self(m)
    }
}
