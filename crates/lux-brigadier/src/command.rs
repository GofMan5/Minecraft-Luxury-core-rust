//! port: com.mojang.brigadier.Command @1.3.11

use std::sync::Arc;

use crate::context::CommandContext;
use crate::exceptions::CommandSyntaxException;

/// `Command<S>#run`. Identity (`==` in Java) is `Arc::ptr_eq`.
pub type Command<S> =
    Arc<dyn Fn(&CommandContext<S>) -> Result<i32, CommandSyntaxException> + Send + Sync>;

/// `Command.SINGLE_SUCCESS`.
pub const SINGLE_SUCCESS: i32 = 1;
