//! port: net.minecraft.network.chat.MutableComponent @26.3 h=3ce73ce3
//!
//! `Component` (interface) and `MutableComponent` collapse into one owned tree; the
//! `ComponentContents` implementations become one enum. Resolution, visiting and
//! translation formatting are not ported yet.

use lux_nbt::Tag;

use super::style::{Style, TextColor};
use crate::identifier::Identifier;

/// Translation argument: the primitive kinds vanilla allows, or a nested component.
/// `Number` holds a numeric NBT tag (`Byte`..`Double`) so the Java boxed type survives.
#[derive(Clone, PartialEq, Debug)]
pub enum TranslationArg {
    Str(String),
    Bool(bool),
    Number(Tag),
    Component(Box<Component>),
}

/// Where an `nbt` component reads from. Selector/coordinates kept as raw strings.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DataSource {
    Entity(String),
    Block(String),
    Storage(Identifier),
}

/// Inline object sprite.
#[derive(Clone, PartialEq, Debug)]
pub enum ObjectInfo {
    Atlas {
        atlas: Identifier,
        sprite: Identifier,
    },
    /// deviation: `ResolvableProfile` kept as opaque NBT until profiles get a codec.
    Player { profile: Tag, hat: bool },
}

impl ObjectInfo {
    /// `AtlasSprite.DEFAULT_ATLAS`.
    pub fn default_atlas() -> Identifier {
        Identifier::vanilla("blocks")
    }
}

/// What a component renders before styling and siblings.
#[derive(Clone, PartialEq, Debug)]
pub enum ComponentContents {
    Text(String),
    Translatable {
        key: String,
        fallback: Option<String>,
        args: Vec<TranslationArg>,
    },
    Keybind(String),
    /// `name` is a selector or a plain name, kept uncompiled.
    Score {
        name: String,
        objective: String,
    },
    Selector {
        selector: String,
        separator: Option<Box<Component>>,
    },
    Nbt {
        path: String,
        interpret: bool,
        plain: bool,
        separator: Option<Box<Component>>,
        source: DataSource,
    },
    Object {
        info: ObjectInfo,
        fallback: Option<Box<Component>>,
    },
}

/// Chat component tree.
#[derive(Clone, PartialEq, Debug)]
pub struct Component {
    pub contents: ComponentContents,
    pub siblings: Vec<Component>,
    pub style: Style,
}

impl Component {
    // port: net.minecraft.network.chat.MutableComponent#create h=0379370b
    pub fn create(contents: ComponentContents) -> Component {
        Component {
            contents,
            siblings: Vec::new(),
            style: Style::EMPTY,
        }
    }

    // port: net.minecraft.network.chat.Component#literal h=71f27857
    pub fn literal(text: impl Into<String>) -> Component {
        Self::create(ComponentContents::Text(text.into()))
    }

    // port: net.minecraft.network.chat.Component#empty h=8eaf057e
    pub fn empty() -> Component {
        Self::literal("")
    }

    // port: net.minecraft.network.chat.Component#translatableWithFallback(String,String,Object...) h=8144f3ef
    pub fn translatable(
        key: impl Into<String>,
        fallback: Option<String>,
        args: Vec<TranslationArg>,
    ) -> Component {
        Self::create(ComponentContents::Translatable {
            key: key.into(),
            fallback,
            args,
        })
    }

    // port: net.minecraft.network.chat.Component#keybind h=46eaa1dc
    pub fn keybind(name: impl Into<String>) -> Component {
        Self::create(ComponentContents::Keybind(name.into()))
    }

    // port: net.minecraft.network.chat.MutableComponent#append(Component) h=e9e53d76
    pub fn append(mut self, sibling: Component) -> Component {
        self.siblings.push(sibling);
        self
    }

    // port: net.minecraft.network.chat.MutableComponent#setStyle h=1f6467db
    pub fn set_style(mut self, style: Style) -> Component {
        self.style = style;
        self
    }

    /// Fields set in `patch` override this component's style.
    // port: net.minecraft.network.chat.MutableComponent#withStyle(Style) h=cdd93f3e
    pub fn with_style(mut self, patch: &Style) -> Component {
        self.style = patch.apply_to(&self.style);
        self
    }

    // port: net.minecraft.network.chat.MutableComponent#withColor(TextColor) h=a2ee7e80
    pub fn with_color(mut self, color: TextColor) -> Component {
        self.style = self.style.with_color(Some(color));
        self
    }

    /// Plain text with no siblings and no style collapses to a bare string on the wire.
    // port: net.minecraft.network.chat.Component#tryCollapseToString h=2aba753c
    pub fn try_collapse_to_string(&self) -> Option<&str> {
        match &self.contents {
            ComponentContents::Text(t) if self.siblings.is_empty() && self.style.is_empty() => {
                Some(t)
            }
            _ => None,
        }
    }
}

impl From<&str> for Component {
    fn from(text: &str) -> Component {
        Component::literal(text)
    }
}
