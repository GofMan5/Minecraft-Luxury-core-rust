//! port: com.mojang.brigadier.RedirectModifier @1.3.11

use std::sync::Arc;

use crate::context::CommandContext;
use crate::exceptions::CommandSyntaxException;

/// `RedirectModifier<S>#apply`: the sources to continue with.
pub type RedirectModifier<S> =
    Arc<dyn Fn(&CommandContext<S>) -> Result<Vec<S>, CommandSyntaxException> + Send + Sync>;
