//! port: com.mojang.brigadier.exceptions.CommandSyntaxException @1.3.11

use std::fmt;

use crate::exceptions::CommandExceptionTypeId;
use crate::message::MessageRef;
use crate::string_reader::substring;

#[derive(Clone)]
pub struct CommandSyntaxException {
    type_: CommandExceptionTypeId,
    message: MessageRef,
    input: Option<String>,
    cursor: i32,
}

impl CommandSyntaxException {
    pub const CONTEXT_AMOUNT: i32 = 10;

    pub fn new(type_: CommandExceptionTypeId, message: MessageRef) -> Self {
        Self {
            type_,
            message,
            input: None,
            cursor: -1,
        }
    }

    pub fn with_context(
        type_: CommandExceptionTypeId,
        message: MessageRef,
        input: impl Into<String>,
        cursor: i32,
    ) -> Self {
        Self {
            type_,
            message,
            input: Some(input.into()),
            cursor,
        }
    }

    // port: com.mojang.brigadier.exceptions.CommandSyntaxException#getMessage h=951d7d11
    pub fn get_message(&self) -> String {
        let mut message = self.message.get_string();
        if let Some(context) = self.get_context() {
            message = format!("{message} at position {}: {context}", self.cursor);
        }
        message
    }

    pub fn get_raw_message(&self) -> &MessageRef {
        &self.message
    }

    // port: com.mojang.brigadier.exceptions.CommandSyntaxException#getContext h=31db3f04
    pub fn get_context(&self) -> Option<String> {
        let input = self.input.as_deref()?;
        if self.cursor < 0 {
            return None;
        }
        let len = lux_jcompat::string::utf16_len(input);
        let cursor = len.min(usize::try_from(self.cursor).expect("cursor >= 0"));
        let mut builder = String::new();
        if cursor > Self::CONTEXT_AMOUNT as usize {
            builder.push_str("...");
        }
        builder.push_str(&substring(
            input,
            cursor.saturating_sub(Self::CONTEXT_AMOUNT as usize),
            cursor,
        ));
        builder.push_str("<--[HERE]");
        Some(builder)
    }

    pub fn get_type(&self) -> CommandExceptionTypeId {
        self.type_
    }

    pub fn get_input(&self) -> Option<&str> {
        self.input.as_deref()
    }

    pub fn get_cursor(&self) -> i32 {
        self.cursor
    }
}

impl fmt::Display for CommandSyntaxException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.get_message())
    }
}

impl fmt::Debug for CommandSyntaxException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CommandSyntaxException({:?})", self.get_message())
    }
}

impl std::error::Error for CommandSyntaxException {}
