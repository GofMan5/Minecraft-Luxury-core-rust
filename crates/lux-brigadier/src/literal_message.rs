//! port: com.mojang.brigadier.LiteralMessage @1.3.11

use std::fmt;
use std::sync::Arc;

use crate::message::{Message, MessageRef};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiteralMessage {
    string: String,
}

impl LiteralMessage {
    pub fn new(string: impl Into<String>) -> Self {
        Self {
            string: string.into(),
        }
    }

    /// `new LiteralMessage(s)` as a [`MessageRef`].
    pub fn of(string: impl Into<String>) -> MessageRef {
        Arc::new(Self::new(string))
    }
}

impl Message for LiteralMessage {
    fn get_string(&self) -> String {
        self.string.clone()
    }
}

impl fmt::Display for LiteralMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.string)
    }
}
