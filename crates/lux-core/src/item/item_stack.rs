//! port: net.minecraft.world.item.ItemStack @26.3 h=ff9525e6
//!
//! Data side only: item id, count and the component patch. Item behaviour and prototype
//! components live in `lux-game`; the wire codec is in `lux-protocol::types::item_stack`.

use crate::identifier::Identifier;
use crate::item::DataComponentPatch;

/// Item id + count + component patch.
#[derive(Clone, PartialEq, Debug)]
pub struct ItemStack {
    pub id: Identifier,
    count: i32,
    pub components: DataComponentPatch,
}

impl ItemStack {
    // port: net.minecraft.world.item.ItemStack#ItemStack(ItemLike,int) h=c985dd0b
    pub fn new(id: Identifier, count: i32) -> ItemStack {
        ItemStack {
            id,
            count,
            components: DataComponentPatch::default(),
        }
    }

    /// `ItemStack.EMPTY`.
    pub fn empty() -> ItemStack {
        ItemStack::new(Identifier::vanilla("air"), 0)
    }

    // port: net.minecraft.world.item.ItemStack#isEmpty h=18f38449
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.count <= 0
            || (self.id.namespace() == crate::identifier::DEFAULT_NAMESPACE
                && self.id.path() == "air")
    }

    // port: net.minecraft.world.item.ItemStack#getCount h=162ee894
    pub fn count(&self) -> i32 {
        if self.is_empty() { 0 } else { self.count }
    }

    // port: net.minecraft.world.item.ItemStack#setCount h=520546be
    pub fn set_count(&mut self, count: i32) {
        self.count = count;
    }

    // port: net.minecraft.world.item.ItemStack#grow h=66c50ea6
    pub fn grow(&mut self, amount: i32) {
        self.set_count(self.count().wrapping_add(amount));
    }

    // port: net.minecraft.world.item.ItemStack#shrink h=466eb7bc
    pub fn shrink(&mut self, amount: i32) {
        self.grow(-amount);
    }

    // port: net.minecraft.world.item.ItemStack#limitSize h=404be85e
    pub fn limit_size(&mut self, max_stack_size: i32) {
        if !self.is_empty() && self.count() > max_stack_size {
            self.set_count(max_stack_size);
        }
    }

    // port: net.minecraft.world.item.ItemStack#copyWithCount h=00cddadb
    pub fn copy_with_count(&self, count: i32) -> ItemStack {
        if self.is_empty() {
            return ItemStack::empty();
        }
        ItemStack {
            count,
            ..self.clone()
        }
    }

    // port: net.minecraft.world.item.ItemStack#split h=9825c3af
    pub fn split(&mut self, amount: i32) -> ItemStack {
        let real = amount.min(self.count());
        let result = self.copy_with_count(real);
        self.shrink(real);
        result
    }

    /// Same item; an empty stack counts as air.
    // port: net.minecraft.world.item.ItemStack#isSameItem h=d9dbc386
    pub fn is_same_item(a: &ItemStack, b: &ItemStack) -> bool {
        a.item() == b.item()
    }

    // port: net.minecraft.world.item.ItemStack#isSameItemSameComponents h=dd9b8081
    pub fn is_same_item_same_components(a: &ItemStack, b: &ItemStack) -> bool {
        Self::is_same_item(a, b) && ((a.is_empty() && b.is_empty()) || a.components == b.components)
    }

    // port: net.minecraft.world.item.ItemStack#matches(ItemStack,ItemStack) h=e3d5049e
    pub fn matches(a: &ItemStack, b: &ItemStack) -> bool {
        a.count() == b.count() && Self::is_same_item_same_components(a, b)
    }

    /// `getItem()`: air when empty.
    fn item(&self) -> Identifier {
        if self.is_empty() {
            Identifier::vanilla("air")
        } else {
            self.id.clone()
        }
    }
}

impl Default for ItemStack {
    fn default() -> Self {
        ItemStack::empty()
    }
}
