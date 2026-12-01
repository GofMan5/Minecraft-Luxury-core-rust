//! port: net.minecraft.world.level.storage.CommandStorage @26.3

use std::sync::RwLock;

use indexmap::IndexMap;
use lux_core::Identifier;
use lux_nbt::{CompoundTag, Tag};

#[derive(Debug, Default)]
pub struct CommandStorage {
    /// Namespaces mapped to `(path -> CompoundTag)`.
    namespaces: IndexMap<String, IndexMap<String, CompoundTag>>,
}

impl CommandStorage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: &Identifier) -> CompoundTag {
        self.namespaces
            .get(id.namespace())
            .and_then(|m| m.get(id.path()))
            .cloned()
            .unwrap_or_default()
    }

    pub fn set(&mut self, id: &Identifier, tag: CompoundTag) {
        if tag.is_empty() {
            if let Some(ns) = self.namespaces.get_mut(id.namespace()) {
                ns.shift_remove(id.path());
                if ns.is_empty() {
                    self.namespaces.shift_remove(id.namespace());
                }
            }
        } else {
            self.namespaces
                .entry(id.namespace().to_owned())
                .or_default()
                .insert(id.path().to_owned(), tag);
        }
    }

    pub fn keys(&self) -> Vec<Identifier> {
        let mut out = Vec::new();
        for (ns, paths) in &self.namespaces {
            for p in paths.keys() {
                if let Ok(id) = Identifier::from_namespace_and_path(ns, p) {
                    out.push(id);
                }
            }
        }
        out
    }

    pub fn to_nbt(&self) -> CompoundTag {
        let mut root = CompoundTag::new();
        for (ns, paths) in &self.namespaces {
            let mut contents = CompoundTag::new();
            for (p, tag) in paths {
                contents.insert(p.as_str(), Tag::Compound(tag.clone()));
            }
            let mut container = CompoundTag::new();
            container.insert("contents", Tag::Compound(contents));
            root.insert(ns.as_str(), Tag::Compound(container));
        }
        root
    }
}

#[derive(Debug, Default)]
pub struct SharedCommandStorage {
    inner: RwLock<CommandStorage>,
}

impl SharedCommandStorage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: &Identifier) -> CompoundTag {
        self.inner.read().expect("storage lock").get(id)
    }

    pub fn set(&self, id: &Identifier, tag: CompoundTag) {
        self.inner.write().expect("storage lock").set(id, tag);
    }

    pub fn with_mut<R>(&self, id: &Identifier, f: impl FnOnce(&mut CompoundTag) -> R) -> R {
        let mut guard = self.inner.write().expect("storage lock");
        let mut cur = guard.get(id);
        let res = f(&mut cur);
        guard.set(id, cur);
        res
    }

    pub fn keys(&self) -> Vec<Identifier> {
        self.inner.read().expect("storage lock").keys()
    }
}
