//! port: com.mojang.brigadier.context.ParsedArgument @1.3.11

use std::any::Any;
use std::sync::Arc;

use crate::context::StringRange;

/// The parsed value is type-erased; read it back with [`ParsedArgument::get_result`].
#[derive(Clone)]
pub struct ParsedArgument {
    range: StringRange,
    result: Arc<dyn Any + Send + Sync>,
    type_name: &'static str,
}

impl ParsedArgument {
    pub fn new<T: Any + Send + Sync>(start: usize, end: usize, result: T) -> Self {
        Self::from_erased(
            StringRange::between(start, end),
            Arc::new(result),
            std::any::type_name::<T>(),
        )
    }

    pub(crate) fn from_erased(
        range: StringRange,
        result: Arc<dyn Any + Send + Sync>,
        type_name: &'static str,
    ) -> Self {
        Self {
            range,
            result,
            type_name,
        }
    }

    pub fn get_range(&self) -> StringRange {
        self.range
    }

    pub fn get_result<T: Any>(&self) -> Option<&T> {
        self.result.downcast_ref()
    }

    pub fn get_result_any(&self) -> &Arc<dyn Any + Send + Sync> {
        &self.result
    }

    /// `result.getClass()` (Rust type name).
    pub fn result_type_name(&self) -> &'static str {
        self.type_name
    }
}
