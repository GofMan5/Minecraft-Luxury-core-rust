//! port: net.minecraft.world.level.entity.EntityTickList @26.3

use lux_jcompat::IntOpenHashMap;

/// Insertion/fastutil-ordered active entity tick list.
#[derive(Debug, Default)]
pub struct EntityTickList<T> {
    active: IntOpenHashMap<T>,
}

impl<T> EntityTickList<T> {
    pub fn new() -> Self {
        Self {
            active: IntOpenHashMap::new(),
        }
    }

    pub fn add(&mut self, id: i32, entity: T) {
        self.active.insert(id, entity);
    }

    pub fn remove(&mut self, id: i32) -> Option<T> {
        self.active.remove(&id)
    }

    pub fn get(&self, id: i32) -> Option<&T> {
        self.active.get(&id)
    }

    pub fn get_mut(&mut self, id: i32) -> Option<&mut T> {
        self.active.get_mut(&id)
    }

    pub fn contains(&self, id: i32) -> bool {
        self.active.contains_key(&id)
    }

    pub fn len(&self) -> usize {
        self.active.len()
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&i32, &T)> {
        self.active.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&i32, &mut T)> {
        self.active.iter_mut()
    }

    pub fn ids(&self) -> Vec<i32> {
        self.active.iter().map(|(&id, _)| id).collect()
    }
}
