//! port: net.minecraft.network.chat.Style @26.3 h=d61db761
//!
//! Also holds `TextColor`, `ClickEvent` and `HoverEvent` (one value family, one file).

use lux_nbt::Tag;
use uuid::Uuid;

use super::component::Component;
use crate::identifier::Identifier;

/// RGB text color, optionally one of the 16 named legacy colors.
/// Equality is by `value` only; the name only affects serialization.
#[derive(Clone, Copy, Debug)]
pub struct TextColor {
    value: i32,
    name: Option<&'static str>,
}

impl PartialEq for TextColor {
    // port: net.minecraft.network.chat.TextColor#equals h=1ed7ae82
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl Eq for TextColor {}

const fn named(name: &'static str, rgb: i32) -> TextColor {
    TextColor {
        value: rgb & 0xFF_FFFF,
        name: Some(name),
    }
}

impl TextColor {
    pub const BLACK: TextColor = named("black", 0);
    pub const DARK_BLUE: TextColor = named("dark_blue", 170);
    pub const DARK_GREEN: TextColor = named("dark_green", 43520);
    pub const DARK_AQUA: TextColor = named("dark_aqua", 43690);
    pub const DARK_RED: TextColor = named("dark_red", 11141120);
    pub const DARK_PURPLE: TextColor = named("dark_purple", 11141290);
    pub const GOLD: TextColor = named("gold", 16755200);
    pub const GRAY: TextColor = named("gray", 11184810);
    pub const DARK_GRAY: TextColor = named("dark_gray", 5592405);
    pub const BLUE: TextColor = named("blue", 5592575);
    pub const GREEN: TextColor = named("green", 5635925);
    pub const AQUA: TextColor = named("aqua", 5636095);
    pub const RED: TextColor = named("red", 16733525);
    pub const LIGHT_PURPLE: TextColor = named("light_purple", 16733695);
    pub const YELLOW: TextColor = named("yellow", 16777045);
    pub const WHITE: TextColor = named("white", 16777215);

    const NAMED: [TextColor; 16] = [
        Self::BLACK,
        Self::DARK_BLUE,
        Self::DARK_GREEN,
        Self::DARK_AQUA,
        Self::DARK_RED,
        Self::DARK_PURPLE,
        Self::GOLD,
        Self::GRAY,
        Self::DARK_GRAY,
        Self::BLUE,
        Self::GREEN,
        Self::AQUA,
        Self::RED,
        Self::LIGHT_PURPLE,
        Self::YELLOW,
        Self::WHITE,
    ];

    // port: net.minecraft.network.chat.TextColor#fromRgb h=aec5d649
    pub const fn from_rgb(rgb: i32) -> TextColor {
        TextColor {
            value: rgb & 0xFF_FFFF,
            name: None,
        }
    }

    // port: net.minecraft.network.chat.TextColor#getValue h=386a909b
    pub fn get_value(self) -> i32 {
        self.value
    }

    // port: net.minecraft.network.chat.TextColor#serialize h=d1338e36
    pub fn serialize(self) -> String {
        match self.name {
            Some(n) => n.to_string(),
            None => format!("#{:06X}", self.value),
        }
    }

    // port: net.minecraft.network.chat.TextColor#parseColor h=86ddccea
    pub fn parse_color(color: &str) -> Result<TextColor, String> {
        if let Some(hex) = color.strip_prefix('#') {
            return match i32::from_str_radix(hex, 16) {
                Ok(v) if (0..=0xFF_FFFF).contains(&v) => Ok(Self::from_rgb(v)),
                Ok(_) => Err(format!("Color value out of range: {color}")),
                Err(_) => Err(format!("Invalid color value: {color}")),
            };
        }
        Self::NAMED
            .into_iter()
            .find(|c| c.name == Some(color))
            .ok_or_else(|| format!("Invalid color name: {color}"))
    }
}

/// Click action attached to a style.
#[derive(Clone, PartialEq, Debug)]
pub enum ClickEvent {
    /// Validated to have an `http`/`https` scheme when decoded.
    OpenUrl(String),
    RunCommand(String),
    SuggestCommand(String),
    /// deviation: dialog holder kept as opaque NBT until dialogs are ported.
    ShowDialog(Tag),
    ChangePage(i32),
    CopyToClipboard(String),
    Custom {
        id: Identifier,
        payload: Option<Tag>,
    },
}

impl ClickEvent {
    // port: net.minecraft.network.chat.ClickEvent$Action#getSerializedName h=f2f5feff
    pub fn action_name(&self) -> &'static str {
        match self {
            ClickEvent::OpenUrl(_) => "open_url",
            ClickEvent::RunCommand(_) => "run_command",
            ClickEvent::SuggestCommand(_) => "suggest_command",
            ClickEvent::ShowDialog(_) => "show_dialog",
            ClickEvent::ChangePage(_) => "change_page",
            ClickEvent::CopyToClipboard(_) => "copy_to_clipboard",
            ClickEvent::Custom { .. } => "custom",
        }
    }
}

/// Tooltip shown on hover.
#[derive(Clone, PartialEq, Debug)]
pub enum HoverEvent {
    ShowText(Box<Component>),
    /// `components` is the raw data-component patch (opaque until item components are typed).
    ShowItem {
        id: Identifier,
        count: i32,
        components: Option<Tag>,
    },
    ShowEntity {
        id: Identifier,
        uuid: Uuid,
        name: Option<Box<Component>>,
    },
}

impl HoverEvent {
    // port: net.minecraft.network.chat.HoverEvent$Action#getSerializedName h=f2f5feff
    pub fn action_name(&self) -> &'static str {
        match self {
            HoverEvent::ShowText(_) => "show_text",
            HoverEvent::ShowItem { .. } => "show_item",
            HoverEvent::ShowEntity { .. } => "show_entity",
        }
    }
}

/// Text formatting; every field is "inherit" when `None`.
/// Value semantics make vanilla's `EMPTY` identity checks unnecessary: an all-`None`
/// style *is* `EMPTY`.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Style {
    pub color: Option<TextColor>,
    pub shadow_color: Option<i32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underlined: Option<bool>,
    pub strikethrough: Option<bool>,
    pub obfuscated: Option<bool>,
    pub click_event: Option<ClickEvent>,
    pub hover_event: Option<HoverEvent>,
    pub insertion: Option<String>,
    /// Only the `Resource` font description has a codec, so the id is stored directly.
    pub font: Option<Identifier>,
}

impl Style {
    pub const EMPTY: Style = Style {
        color: None,
        shadow_color: None,
        bold: None,
        italic: None,
        underlined: None,
        strikethrough: None,
        obfuscated: None,
        click_event: None,
        hover_event: None,
        insertion: None,
        font: None,
    };

    // port: net.minecraft.network.chat.Style#isEmpty h=8fd9a92f
    pub fn is_empty(&self) -> bool {
        *self == Self::EMPTY
    }

    // port: net.minecraft.network.chat.Style#withColor(TextColor) h=cac88141
    pub fn with_color(self, color: Option<TextColor>) -> Style {
        Style { color, ..self }
    }

    // port: net.minecraft.network.chat.Style#withColor(int) h=55299ec3
    pub fn with_color_rgb(self, color: i32) -> Style {
        self.with_color(Some(TextColor::from_rgb(color)))
    }

    // port: net.minecraft.network.chat.Style#withShadowColor h=7e9c95eb
    pub fn with_shadow_color(self, shadow_color: i32) -> Style {
        Style {
            shadow_color: Some(shadow_color),
            ..self
        }
    }

    // port: net.minecraft.network.chat.Style#withoutShadow h=408cbaed
    pub fn without_shadow(self) -> Style {
        self.with_shadow_color(0)
    }

    // port: net.minecraft.network.chat.Style#withBold h=e160e597
    pub fn with_bold(self, bold: Option<bool>) -> Style {
        Style { bold, ..self }
    }

    // port: net.minecraft.network.chat.Style#withItalic h=28511edf
    pub fn with_italic(self, italic: Option<bool>) -> Style {
        Style { italic, ..self }
    }

    // port: net.minecraft.network.chat.Style#withUnderlined h=8e61b4b1
    pub fn with_underlined(self, underlined: Option<bool>) -> Style {
        Style { underlined, ..self }
    }

    // port: net.minecraft.network.chat.Style#withStrikethrough h=69db8eb6
    pub fn with_strikethrough(self, strikethrough: Option<bool>) -> Style {
        Style {
            strikethrough,
            ..self
        }
    }

    // port: net.minecraft.network.chat.Style#withObfuscated h=555e9055
    pub fn with_obfuscated(self, obfuscated: Option<bool>) -> Style {
        Style { obfuscated, ..self }
    }

    // port: net.minecraft.network.chat.Style#withClickEvent h=a5c47f6d
    pub fn with_click_event(self, click_event: Option<ClickEvent>) -> Style {
        Style {
            click_event,
            ..self
        }
    }

    // port: net.minecraft.network.chat.Style#withHoverEvent h=735a999a
    pub fn with_hover_event(self, hover_event: Option<HoverEvent>) -> Style {
        Style {
            hover_event,
            ..self
        }
    }

    // port: net.minecraft.network.chat.Style#withInsertion h=70cfda55
    pub fn with_insertion(self, insertion: Option<String>) -> Style {
        Style { insertion, ..self }
    }

    // port: net.minecraft.network.chat.Style#withFont h=b363346c
    pub fn with_font(self, font: Option<Identifier>) -> Style {
        Style { font, ..self }
    }

    /// Fields set on `self` win; unset ones fall back to `other`.
    // port: net.minecraft.network.chat.Style#applyTo h=5286fc78
    pub fn apply_to(&self, other: &Style) -> Style {
        Style {
            color: self.color.or(other.color),
            shadow_color: self.shadow_color.or(other.shadow_color),
            bold: self.bold.or(other.bold),
            italic: self.italic.or(other.italic),
            underlined: self.underlined.or(other.underlined),
            strikethrough: self.strikethrough.or(other.strikethrough),
            obfuscated: self.obfuscated.or(other.obfuscated),
            click_event: self
                .click_event
                .clone()
                .or_else(|| other.click_event.clone()),
            hover_event: self
                .hover_event
                .clone()
                .or_else(|| other.hover_event.clone()),
            insertion: self.insertion.clone().or_else(|| other.insertion.clone()),
            font: self.font.clone().or_else(|| other.font.clone()),
        }
    }
}
