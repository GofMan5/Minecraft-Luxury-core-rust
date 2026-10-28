//! port: com.mojang.brigadier.ResultConsumer @1.3.11

use std::sync::Arc;

use crate::context::CommandContext;

/// `onCommandComplete(context, success, result)`.
pub type ResultConsumer<S> = Arc<dyn Fn(&CommandContext<S>, bool, i32) + Send + Sync>;
