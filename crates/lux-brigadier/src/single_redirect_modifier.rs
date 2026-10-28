//! port: com.mojang.brigadier.SingleRedirectModifier @1.3.11

use std::sync::Arc;

use crate::context::CommandContext;
use crate::exceptions::CommandSyntaxException;

pub type SingleRedirectModifier<S> =
    Arc<dyn Fn(&CommandContext<S>) -> Result<S, CommandSyntaxException> + Send + Sync>;
