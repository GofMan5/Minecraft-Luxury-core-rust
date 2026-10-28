//! port: com.mojang.brigadier.Message @1.3.11

use std::any::Any;
use std::sync::Arc;

/// `com.mojang.brigadier.Message`. `lux-game` implements it for `Component`; recover the concrete
/// type with `(&*msg as &dyn Any).downcast_ref::<Component>()` (vanilla's `instanceof Component`).
pub trait Message: Any + Send + Sync {
    fn get_string(&self) -> String;

    /// `hashCode()`, used when suggestions with tooltips go through a `HashSet`.
    // deviation: Java's default is the identity hash (random per run); a constant keeps iteration
    // order deterministic. Implementors with value equality should override with their Java hash.
    fn java_hash(&self) -> i32 {
        0
    }

    /// `equals(Object)`; reference equality by default, like `Object.equals`.
    fn java_equals(&self, other: &dyn Message) -> bool {
        std::ptr::addr_eq(std::ptr::from_ref(self), std::ptr::from_ref(other))
    }
}

/// Shared message handle: exceptions and suggestions are cloned where Java shares the reference.
pub type MessageRef = Arc<dyn Message>;
