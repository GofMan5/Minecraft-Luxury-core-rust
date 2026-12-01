//! port: net.minecraft.network.chat.ComponentSerialization @26.3 h=751cd5ca
//!
//! deviation: hand-written serializer, DFU codecs in M2. Both wire forms go through one
//! `Dyn` tree (the DynamicOps view): JSON and NBT differ only at the edges and in how
//! booleans read. Error texts follow vanilla JsonOps where it matters (validation, hover
//! events); NbtOps words structural errors differently and those stay in JsonOps form. The encoder trusts the model and
//! does not re-run decode-side validation.

use std::cell::Cell;

use lux_jcompat::number::{double_to_string, float_to_string};
use lux_nbt::{CompoundTag, ListTag, Tag};
use serde_json::{Map, Number, Value};
use uuid::Uuid;

use super::component::{Component, ComponentContents, DataSource, ObjectInfo, TranslationArg};
use super::style::{ClickEvent, HoverEvent, Style, TextColor};
use crate::identifier::Identifier;
use crate::uuid_util::{uuid_from_int_array, uuid_to_int_array};

type R<T> = Result<T, String>;

/// Format-neutral value. `Num` holds `Byte`..`Double`, `Arr` holds the NBT array tags.
/// `JNum` is a JSON number kept as its text: Gson converts lazily, so a malformed one fails
/// only where something reads it, and each reader converts differently.
///
/// deviation: serde_json hands over the exponent rewritten (`1E5` as `1e+5`), so error texts
/// show that form, and the 1024-char string rule counts the added `+`: a 1023-char literal
/// with an unsigned exponent is a number in Gson and a string here.
#[derive(Clone, Debug)]
enum Dyn {
    Bool(bool),
    Num(Tag),
    JNum(String),
    Str(String),
    List(Vec<Dyn>),
    Map(Vec<(String, Dyn)>),
    Arr(Tag),
    /// JSON `null`. A map field holding it reads as absent (`get`).
    Null,
}

// ---- public API ----

/// Every recursive step runs under `grow`, which continues on a fresh heap segment when the
/// native stack runs low, so nesting is bounded only by the input's own limits (NBT depth 512
/// from the accounter, Gson's nesting limit for JSON text), as in vanilla. Vanilla accepts 510
/// nested separators from the network; here they decode even on a 1 MiB thread stack.
/// Only the codec is stack-safe: derived Clone/Debug/Drop of a tree at input depth recurse
/// natively and need a stack of at least 2 MiB.
const RED_ZONE: usize = 256 << 10;
const STACK_SIZE: usize = 1 << 20;

fn grow<T>(f: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(RED_ZONE, STACK_SIZE, f)
}

/// deviation: fuzzy decoding retries a failed subtree once per candidate type, which is
/// exponential in nesting depth (vanilla spins for minutes to hours). Total `component` calls
/// are capped at `WORK_PER_NODE` per input node plus `WORK_FLOOR`, and the total size of
/// their error texts (which embed the input and nested errors) at `BYTES_PER_NODE` per node
/// plus `BYTES_FLOOR`; an input that needs more is rejected with `TOO_COMPLEX` where vanilla
/// would eventually decode it. Only chains that keep matching a wrong fuzzy candidate deep
/// down (about 15+ levels) get there.
const WORK_PER_NODE: isize = 8;
const WORK_FLOOR: isize = 1 << 16;
const BYTES_PER_NODE: isize = 64 << 10;
const BYTES_FLOOR: isize = 64 << 20;
const TOO_COMPLEX: &str = "Component too complex to decode";

/// Component -> JSON (`ComponentSerialization.CODEC` over `JsonOps`).
pub fn to_json(c: &Component) -> R<Value> {
    Ok(dyn_to_json(&encode(c)?))
}

/// Component -> NBT (`ComponentSerialization.CODEC` over `NbtOps`), the network form.
pub fn to_nbt(c: &Component) -> R<Tag> {
    dyn_to_tag(&encode(c)?)
}

/// Style -> NBT (`Style.Serializer.MAP_CODEC` over `NbtOps`).
pub fn style_to_nbt(s: &Style) -> R<Tag> {
    let mut o = Obj::default();
    encode_style(&mut o, s)?;
    dyn_to_tag(&o.done())
}

/// Style <- NBT (`Style.Serializer.MAP_CODEC` over `NbtOps`).
pub fn style_from_nbt(t: &Tag) -> R<Style> {
    let mut nodes = 0;
    let d = tag_to_dyn(t, &mut nodes);
    let m = map_of(&d)?;
    let dec = Dec {
        nbt: true,
        work: Cell::new(WORK_PER_NODE.saturating_mul(nodes as isize) + WORK_FLOOR),
        bytes: Cell::new(BYTES_PER_NODE.saturating_mul(nodes as isize) + BYTES_FLOOR),
    };
    dec.style(m)
}

pub fn from_json(v: &Value) -> R<Component> {
    let mut nodes = 0;
    let d = json_to_dyn(v, &mut nodes)?;
    decode(false, &d, nodes)
}

pub fn from_nbt(t: &Tag) -> R<Component> {
    let mut nodes = 0;
    let d = tag_to_dyn(t, &mut nodes);
    decode(true, &d, nodes)
}

fn decode(nbt: bool, d: &Dyn, nodes: usize) -> R<Component> {
    let dec = Dec {
        nbt,
        work: Cell::new(WORK_PER_NODE.saturating_mul(nodes as isize) + WORK_FLOOR),
        bytes: Cell::new(BYTES_PER_NODE.saturating_mul(nodes as isize) + BYTES_FLOOR),
    };
    let r = dec.component(d);
    if dec.work.get() < 0 {
        return Err(TOO_COMPLEX.into());
    }
    r.map_err(|e| strip(&e).to_owned())
}

// ---- format edges ----

fn json_to_dyn(v: &Value, nodes: &mut usize) -> R<Dyn> {
    grow(|| json_to_dyn_at(v, nodes))
}

fn json_to_dyn_at(v: &Value, nodes: &mut usize) -> R<Dyn> {
    *nodes += 1;
    Ok(match v {
        Value::Null => Dyn::Null,
        Value::Bool(b) => Dyn::Bool(*b),
        // Gson reads a number literal of 1024+ chars as a string primitive.
        Value::Number(n) if n.as_str().len() >= 1024 => Dyn::Str(n.as_str().into()),
        Value::Number(n) => Dyn::JNum(n.as_str().into()),
        Value::String(s) => Dyn::Str(s.clone()),
        Value::Array(a) => {
            let mut l = Vec::with_capacity(a.len());
            for v in a {
                l.push(json_to_dyn(v, nodes)?);
            }
            Dyn::List(l)
        }
        Value::Object(o) => {
            let mut m = Vec::with_capacity(o.len());
            for (k, v) in o {
                m.push((k.clone(), json_to_dyn(v, nodes)?));
            }
            Dyn::Map(m)
        }
    })
}
/// Mirrors DFU `JsonOps#convertTo` (no DFU sources in the reference tree, so no anchor).
///
/// The number arm of `convertTo`: a value that is integral by its decimal text (`1.0`, `1e2`)
/// and in long range takes the smallest of byte/short/int/long; anything else is rounded to
/// double and kept as float when that is exact, so infinities and underflow become floats.
/// Zeros come out positive (`FloatTag.valueOf` / `DoubleTag.valueOf`).
fn json_number(text: &str) -> R<Tag> {
    big_decimal_scale(text)?;
    if let Some(i) = long_value_exact(text) {
        return Ok(int_tag(i));
    }
    let d = text.parse::<f64>().unwrap_or(f64::NAN);
    Ok(if f64::from(d as f32) == d {
        Tag::float(d as f32)
    } else {
        Tag::double(d)
    })
}

const TOO_MANY_DIGITS: &str = "Too many nonzero exponent digits.";
const EXPONENT_OVERFLOW: &str = "Exponent overflow.";
const UNSUPPORTED_SCALE: &str = "Number has unsupported scale: ";
/// Gson hands a JSON null inside a converted subtree to `getAsJsonPrimitive`.
const NPE: &str = "java.lang.NullPointerException: Cannot invoke \"com.google.gson.JsonElement.getAsJsonPrimitive()\" because \"input\" is null";

/// Gson `NumberLimits.parseBigDecimal` on JSON number text: the `BigDecimal(String)` checks in
/// Java's order, then Gson's scale cap. Returns the scale. These are `NumberFormatException`s
/// in vanilla: they escape every DataResult, see `thrown`.
fn big_decimal_scale(text: &str) -> R<i32> {
    let (mantissa, exp) = text.split_once(['e', 'E']).unwrap_or((text, ""));
    let frac = mantissa.split_once('.').map_or(0, |(_, f)| f.len());
    let neg = exp.starts_with('-');
    let mut digits = exp.strip_prefix(['+', '-']).unwrap_or(exp);
    while digits.len() > 10 && digits.starts_with('0') {
        digits = &digits[1..];
    }
    if digits.len() > 10 {
        return Err(TOO_MANY_DIGITS.into());
    }
    let e = digits.parse::<i64>().unwrap_or(0);
    let e = if neg { -e } else { e };
    let scale = i32::try_from(frac as i64 - e).map_err(|_| EXPONENT_OVERFLOW.to_owned())?;
    if scale.unsigned_abs() >= 10000 {
        return Err(format!("{UNSUPPORTED_SCALE}{text}"));
    }
    Ok(scale)
}

/// Whether `e` stands for a Java exception rather than a DataResult error: lenient fields
/// and fuzzy or dispatch fallbacks must not swallow it.
fn thrown(e: &str) -> bool {
    e.starts_with(UNSUPPORTED_SCALE) || e == TOO_MANY_DIGITS || e == EXPONENT_OVERFLOW || e == NPE
}

/// Gson `LazilyParsedNumber.intValue`: an int, else a long narrowed, else
/// `BigDecimal.intValue` (truncate toward zero, keep the low 32 bits).
fn int_value(text: &str) -> R<i32> {
    if let Ok(i) = text.parse::<i32>() {
        return Ok(i);
    }
    if let Ok(l) = text.parse::<i64>() {
        return Ok(l as i32);
    }
    let scale = big_decimal_scale(text)?;
    let mantissa = text.split(['e', 'E']).next().unwrap_or(text);
    let digits: Vec<u32> = mantissa.chars().filter_map(|c| c.to_digit(10)).collect();
    // value = digits * 10^-scale; its integer part is the first `len - scale` digits.
    let mut v = 0u32;
    for i in 0..(digits.len() as i64 - i64::from(scale)).max(0) {
        let d = digits.get(i as usize).copied().unwrap_or(0);
        v = v.wrapping_mul(10).wrapping_add(d);
    }
    Ok(if mantissa.starts_with('-') {
        v.wrapping_neg()
    } else {
        v
    } as i32)
}

/// `new BigDecimal(text).longValueExact()` on JSON number text; `None` where Java throws.
fn long_value_exact(text: &str) -> Option<i64> {
    let (mantissa, exp) = match text.find(['e', 'E']) {
        Some(i) => (&text[..i], text[i + 1..].parse::<i64>().ok()?),
        None => (text, 0),
    };
    let (neg, mantissa) = match mantissa.strip_prefix('-') {
        Some(m) => (true, m),
        None => (false, mantissa),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let all = format!("{int}{frac}");
    let digits = all.trim_start_matches('0');
    // value = digits * 10^shift
    let shift = exp.checked_sub(frac.len() as i64)?;
    let kept = if shift < 0 {
        let cut = usize::try_from(shift.unsigned_abs()).ok()?;
        let (head, tail) = digits.split_at(digits.len().saturating_sub(cut));
        if tail.bytes().any(|b| b != b'0') {
            return None;
        }
        head.to_owned()
    } else if digits.is_empty() {
        String::new()
    } else if digits.len() as i64 + shift > 19 {
        return None;
    } else {
        format!("{digits}{}", "0".repeat(shift as usize))
    };
    let v = if kept.is_empty() {
        0
    } else {
        kept.parse::<i128>().ok()?
    };
    i64::try_from(if neg { -v } else { v }).ok()
}

fn int_tag(i: i64) -> Tag {
    if let Ok(b) = i8::try_from(i) {
        Tag::Byte(b)
    } else if let Ok(s) = i16::try_from(i) {
        Tag::Short(s)
    } else if let Ok(n) = i32::try_from(i) {
        Tag::Int(n)
    } else {
        Tag::Long(i)
    }
}

fn dyn_to_json(d: &Dyn) -> Value {
    grow(|| dyn_to_json_at(d))
}

fn dyn_to_json_at(d: &Dyn) -> Value {
    match d {
        Dyn::Bool(b) => Value::Bool(*b),
        Dyn::Num(t) => num_to_json(t),
        Dyn::JNum(s) => Value::Number(Number::from_string_unchecked(s.clone())),
        Dyn::Str(s) => Value::String(s.clone()),
        Dyn::List(l) => {
            let mut out = Vec::with_capacity(l.len());
            for d in l {
                out.push(dyn_to_json(d));
            }
            Value::Array(out)
        }
        Dyn::Map(m) => {
            let mut o = Map::new();
            for (k, v) in m {
                o.insert(k.clone(), dyn_to_json(v));
            }
            Value::Object(o)
        }
        Dyn::Arr(t) => Value::Array(array_items(t).iter().map(num_to_json).collect()),
        Dyn::Null => Value::Null,
    }
}

fn num_to_json(t: &Tag) -> Value {
    match *t {
        Tag::Byte(v) => v.into(),
        Tag::Short(v) => v.into(),
        Tag::Int(v) => v.into(),
        Tag::Long(v) => v.into(),
        // Gson prints `Float.toString` / `Double.toString` text ("0.1", "1.0E20", "NaN").
        Tag::Float(v) => java_number(float_to_string(v)),
        Tag::Double(v) => java_number(double_to_string(v)),
        _ => Value::Null,
    }
}

/// Keeps the Java text verbatim; serde_json's own parser would normalise `1.0E20` to `1.0e+20`.
/// NaN and the infinities come out as bare words, like Gson's writer prints them.
fn java_number(s: String) -> Value {
    Value::Number(Number::from_string_unchecked(s))
}

fn array_items(t: &Tag) -> Vec<Tag> {
    match t {
        Tag::ByteArray(a) => a.iter().map(|&v| Tag::Byte(v)).collect(),
        Tag::IntArray(a) => a.iter().map(|&v| Tag::Int(v)).collect(),
        Tag::LongArray(a) => a.iter().map(|&v| Tag::Long(v)).collect(),
        _ => Vec::new(),
    }
}

fn tag_to_dyn(t: &Tag, nodes: &mut usize) -> Dyn {
    grow(|| tag_to_dyn_at(t, nodes))
}

fn tag_to_dyn_at(t: &Tag, nodes: &mut usize) -> Dyn {
    *nodes += 1;
    match t {
        Tag::End => Dyn::Map(Vec::new()),
        Tag::String(s) => Dyn::Str(s.to_string()),
        Tag::List(l) => {
            let mut out = Vec::with_capacity(l.0.len());
            for t in &l.0 {
                out.push(tag_to_dyn(t, nodes));
            }
            Dyn::List(out)
        }
        Tag::Compound(c) => {
            let mut m = Vec::new();
            for (k, v) in c.iter() {
                m.push((k.to_string(), tag_to_dyn(v, nodes)));
            }
            Dyn::Map(m)
        }
        Tag::ByteArray(_) | Tag::IntArray(_) | Tag::LongArray(_) => Dyn::Arr(t.clone()),
        n => Dyn::Num(n.clone()),
    }
}

/// The converters use plain loops: iterator adaptor chains cost several large frames per
/// level in debug builds.
fn dyn_to_tag(d: &Dyn) -> R<Tag> {
    grow(|| dyn_to_tag_at(d))
}

fn dyn_to_tag_at(d: &Dyn) -> R<Tag> {
    Ok(match d {
        Dyn::Bool(b) => Tag::Byte(i8::from(*b)),
        Dyn::Num(t) | Dyn::Arr(t) => t.clone(),
        Dyn::JNum(s) => json_number(s)?,
        Dyn::Str(s) => Tag::String(s.as_str().into()),
        Dyn::Null => return Err(NPE.into()),
        Dyn::List(l) => {
            let mut out = Vec::with_capacity(l.len());
            for d in l {
                out.push(dyn_to_tag(d)?);
            }
            Tag::List(ListTag(out))
        }
        Dyn::Map(m) => {
            let mut c = CompoundTag::new();
            // `JsonOps#convertTo` reads every field, so a null one throws like a top-level null.
            for (k, v) in m {
                c.insert(k.as_str(), dyn_to_tag(v)?);
            }
            Tag::Compound(c)
        }
    })
}

/// Compact JSON text of `d`, written directly: a `Value` would print and drop recursively.
fn show(d: &Dyn) -> String {
    let mut out = String::new();
    show_into(d, &mut out);
    out
}

thread_local! {
    /// Set while `first_ok` runs a candidate whose error text is thrown away: printing the
    /// input there would make deep fuzzy chains quadratic.
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

fn show_into(d: &Dyn, out: &mut String) {
    if QUIET.get() {
        return;
    }
    grow(|| match d {
        Dyn::List(l) => {
            out.push('[');
            for (i, v) in l.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                show_into(v, out);
            }
            out.push(']');
        }
        Dyn::Map(m) => show_map_into(m, out),
        leaf => out.push_str(&dyn_to_json(leaf).to_string()),
    })
}

fn show_map_into(m: &M, out: &mut String) {
    out.push('{');
    for (i, (k, v)) in m.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&Value::from(k.as_str()).to_string());
        out.push(':');
        show_into(v, out);
    }
    out.push('}');
}

/// `Number.intValue()`: long wraps, floating point saturates (NaN -> 0).
fn num_i32(t: &Tag) -> i32 {
    match *t {
        Tag::Byte(v) => v.into(),
        Tag::Short(v) => v.into(),
        Tag::Int(v) => v,
        Tag::Long(v) => v as i32,
        Tag::Float(v) => v as i32,
        Tag::Double(v) => v as i32,
        _ => 0,
    }
}

fn num_f32(t: &Tag) -> f32 {
    match *t {
        Tag::Float(v) => v,
        Tag::Double(v) => v as f32,
        Tag::Long(v) => v as f32,
        ref t => num_i32(t) as f32,
    }
}

// ---- encode ----

#[derive(Default)]
struct Obj {
    entries: Vec<(String, Dyn)>,
}

impl Obj {
    fn put(&mut self, k: &str, v: Dyn) {
        self.entries.push((k.to_owned(), v));
    }
    fn str(&mut self, k: &str, v: &str) {
        self.put(k, Dyn::Str(v.to_owned()));
    }
    fn id(&mut self, k: &str, v: &Identifier) {
        self.put(k, Dyn::Str(v.to_string()));
    }
    fn tag(&mut self, k: &str, t: &Tag) {
        self.put(k, tag_to_dyn(t, &mut 0));
    }
    fn component(&mut self, k: &str, c: &Component) -> R<()> {
        let v = encode(c)?;
        self.put(k, v);
        Ok(())
    }
    fn opt_component(&mut self, k: &str, v: &Option<Box<Component>>) -> R<()> {
        v.as_ref().map_or(Ok(()), |c| self.component(k, c))
    }
    fn list(&mut self, k: &str, items: impl Iterator<Item = R<Dyn>>) -> R<()> {
        let l = items.collect::<R<_>>()?;
        self.put(k, Dyn::List(l));
        Ok(())
    }
    fn done(self) -> Dyn {
        Dyn::Map(self.entries)
    }
}

fn encode(c: &Component) -> R<Dyn> {
    grow(|| encode_at(c))
}

fn encode_at(c: &Component) -> R<Dyn> {
    if let Some(s) = c.try_collapse_to_string() {
        return Ok(Dyn::Str(s.to_owned()));
    }
    let mut o = Obj::default();
    encode_contents(&mut o, &c.contents)?;
    if !c.siblings.is_empty() {
        o.list("extra", c.siblings.iter().map(encode))?;
    }
    encode_style(&mut o, &c.style)?;
    Ok(o.done())
}

fn encode_contents(o: &mut Obj, contents: &ComponentContents) -> R<()> {
    match contents {
        ComponentContents::Text(t) => o.str("text", t),
        ComponentContents::Translatable {
            key,
            fallback,
            args,
        } => {
            o.str("translate", key);
            if let Some(f) = fallback {
                o.str("fallback", f);
            }
            if !args.is_empty() {
                o.list("with", args.iter().map(encode_arg))?;
            }
        }
        ComponentContents::Keybind(k) => o.str("keybind", k),
        ComponentContents::Score { name, objective } => {
            let mut s = Obj::default();
            s.str("name", name);
            s.str("objective", objective);
            o.put("score", s.done());
        }
        ComponentContents::Selector {
            selector,
            separator,
        } => {
            o.str("selector", selector);
            o.opt_component("separator", separator)?;
        }
        ComponentContents::Nbt {
            path,
            interpret,
            plain,
            separator,
            source,
        } => {
            o.str("nbt", path);
            if *interpret {
                o.put("interpret", Dyn::Bool(true));
            }
            if *plain {
                o.put("plain", Dyn::Bool(true));
            }
            o.opt_component("separator", separator)?;
            match source {
                DataSource::Entity(s) => o.str("entity", s),
                DataSource::Block(s) => o.str("block", s),
                DataSource::Storage(id) => o.id("storage", id),
            }
        }
        ComponentContents::Object { info, fallback } => {
            match info {
                ObjectInfo::Atlas { atlas, sprite } => {
                    if *atlas != ObjectInfo::default_atlas() {
                        o.id("atlas", atlas);
                    }
                    o.id("sprite", sprite);
                }
                ObjectInfo::Player { profile, hat } => {
                    o.put("player", encode_profile(profile));
                    if !hat {
                        o.put("hat", Dyn::Bool(false));
                    }
                }
            }
            o.opt_component("fallback", fallback)?;
        }
    }
    Ok(())
}

/// A decoded profile compound, keys in `ResolvableProfile.CODEC` field order.
fn encode_profile(t: &Tag) -> Dyn {
    fn ordered(t: &Tag, keys: &[&str]) -> Dyn {
        let Tag::Compound(c) = t else {
            return tag_to_dyn(t, &mut 0);
        };
        let field = |k: &&str| {
            let v = match c.get(k)? {
                Tag::List(l) => Dyn::List(
                    l.0.iter()
                        .map(|p| ordered(p, &["name", "value", "signature"]))
                        .collect(),
                ),
                v => tag_to_dyn(v, &mut 0),
            };
            Some(((*k).to_owned(), v))
        };
        Dyn::Map(keys.iter().filter_map(field).collect())
    }
    ordered(
        t,
        &[
            "id",
            "name",
            "properties",
            "texture",
            "cape",
            "elytra",
            "model",
        ],
    )
}

fn encode_arg(a: &TranslationArg) -> R<Dyn> {
    Ok(match a {
        TranslationArg::Str(s) => Dyn::Str(s.clone()),
        TranslationArg::Bool(b) => Dyn::Bool(*b),
        TranslationArg::Number(n) => Dyn::Num(n.clone()),
        TranslationArg::Component(c) => encode(c)?,
    })
}

fn encode_style(o: &mut Obj, s: &Style) -> R<()> {
    if let Some(c) = s.color {
        o.put("color", Dyn::Str(c.serialize()));
    }
    if let Some(c) = s.shadow_color {
        o.put("shadow_color", Dyn::Num(Tag::Int(c)));
    }
    for (k, v) in [
        ("bold", s.bold),
        ("italic", s.italic),
        ("underlined", s.underlined),
        ("strikethrough", s.strikethrough),
        ("obfuscated", s.obfuscated),
    ] {
        if let Some(b) = v {
            o.put(k, Dyn::Bool(b));
        }
    }
    if let Some(c) = &s.click_event {
        let v = encode_click(c);
        o.put("click_event", v);
    }
    if let Some(h) = &s.hover_event {
        let v = encode_hover(h)?;
        o.put("hover_event", v);
    }
    if let Some(i) = &s.insertion {
        o.str("insertion", i);
    }
    if let Some(f) = &s.font {
        o.id("font", f);
    }
    Ok(())
}

fn encode_click(c: &ClickEvent) -> Dyn {
    let mut o = Obj::default();
    match c {
        ClickEvent::OpenUrl(u) => o.str("url", u),
        ClickEvent::RunCommand(s) | ClickEvent::SuggestCommand(s) => o.str("command", s),
        ClickEvent::ShowDialog(d) => o.tag("dialog", d),
        ClickEvent::ChangePage(p) => o.put("page", Dyn::Num(Tag::Int(*p))),
        ClickEvent::CopyToClipboard(v) => o.str("value", v),
        ClickEvent::Custom { id, payload } => {
            o.id("id", id);
            if let Some(p) = payload {
                o.tag("payload", p);
            }
        }
    }
    o.str("action", c.action_name());
    o.done()
}

fn encode_hover(h: &HoverEvent) -> R<Dyn> {
    let mut o = Obj::default();
    match h {
        HoverEvent::ShowText(c) => o.component("value", c)?,
        HoverEvent::ShowItem {
            id,
            count,
            components,
        } => {
            o.id("id", id);
            if *count != 1 {
                o.put("count", Dyn::Num(Tag::Int(*count)));
            }
            if let Some(c) = components {
                o.tag("components", c);
            }
        }
        HoverEvent::ShowEntity { id, uuid, name } => {
            o.id("id", id);
            o.put(
                "uuid",
                Dyn::Arr(Tag::IntArray(uuid_to_int_array(*uuid).to_vec())),
            );
            o.opt_component("name", name)?;
        }
    }
    o.str("action", h.action_name());
    Ok(o.done())
}

// ---- decode ----

type M = [(String, Dyn)];

fn get<'a>(m: &'a M, k: &str) -> Option<&'a Dyn> {
    m.iter()
        .find(|(key, v)| key == k && !matches!(v, Dyn::Null))
        .map(|(_, v)| v)
}

fn req<'a>(m: &'a M, k: &str) -> R<&'a Dyn> {
    get(m, k).ok_or_else(|| {
        let mut out = format!("No key {k} in MapLike[");
        show_map_into(m, &mut out);
        out + "]"
    })
}

fn str_of(d: &Dyn) -> R<&str> {
    match d {
        Dyn::Str(s) => Ok(s),
        _ => Err(format!("Not a string: {}", show(d))),
    }
}

fn map_of(d: &Dyn) -> R<&M> {
    match d {
        Dyn::Map(m) => Ok(m),
        _ => Err(format!("Not a JSON object: {}", show(d))),
    }
}

fn list_of(d: &Dyn) -> R<&[Dyn]> {
    match d {
        Dyn::List(l) => Ok(l),
        _ => Err(format!("Not a json array: {}", show(d))),
    }
}

fn int_of(d: &Dyn) -> R<i32> {
    match d {
        Dyn::Num(t) => Ok(num_i32(t)),
        Dyn::JNum(s) => int_value(s),
        _ => Err(format!("Not a number: {}", show(d))),
    }
}

/// `nonEmptyListOf`: the list codec, then a check on the elements it kept. When every
/// element fails without a partial result nothing is kept, so the check fails too.
fn non_empty<T>(l: &[Dyn], f: impl Fn(&Dyn) -> R<T>) -> R<Vec<T>> {
    const EMPTY: &str = "List must have contents";
    if l.is_empty() {
        return Err(EMPTY.into());
    }
    let mut kept = false;
    let r = all(l.iter().map(|d| {
        let r = f(d);
        kept |= r.as_ref().map_or_else(|e| has_partial(e), |_| true);
        r
    }));
    match r {
        Err(e) if !kept && !thrown(&e) => Err(format!("{}; {EMPTY}", strip(&e))),
        r => r,
    }
}

fn id_of(d: &Dyn) -> R<Identifier> {
    Identifier::read(str_of(d)?)
}

/// An optional field keeps a partial result (absent) when its value fails.
fn opt<T>(m: &M, k: &str, f: impl FnOnce(&Dyn) -> R<T>) -> R<Option<T>> {
    get(m, k).map(f).transpose().map_err(mark)
}

/// Prefix marking an error that carries a partial result (DFU `DataResult.Error`'s
/// `partialValue`): the either codecs then report it bare, without the other branch.
const PARTIAL: char = '\u{1}';

fn mark(e: String) -> String {
    if thrown(&e) || has_partial(&e) {
        e
    } else {
        format!("{PARTIAL}{e}")
    }
}

fn has_partial(e: &str) -> bool {
    e.starts_with(PARTIAL)
}

fn ok_or_partial<T>(r: &R<T>) -> bool {
    r.as_ref().map_or_else(|e| has_partial(e), |_| true)
}

fn strip(e: &str) -> &str {
    e.strip_prefix(PARTIAL).unwrap_or(e)
}

/// `Codec.either` / `withAlternative` once both branches failed.
fn either_err(first: String, second: String) -> String {
    if has_partial(&first) {
        return first;
    }
    if has_partial(&second) {
        return second;
    }
    format!("Failed to parse either. First: {first}; Second: {second}")
}

/// `lenientOptionalFieldOf`: a malformed value reads as absent.
fn lenient<T>(m: &M, k: &str, f: impl FnOnce(&Dyn) -> R<T>) -> R<Option<T>> {
    match get(m, k).map(f) {
        Some(Ok(v)) => Ok(Some(v)),
        Some(Err(e)) if thrown(&e) => Err(e),
        _ => Ok(None),
    }
}

/// A thrown error returns at once; any other is kept for `merge`.
fn soft<T>(r: R<T>) -> R<R<T>> {
    match r {
        Err(e) if thrown(&e) => Err(e),
        r => Ok(r),
    }
}

/// `DataResult.apply2` and the list collector keep every message, the latest first, joined
/// by "; ".
fn merge(errs: Vec<String>) -> String {
    let v: Vec<&str> = errs.iter().rev().map(|e| strip(e)).collect();
    v.join("; ")
}

/// `RecordCodecBuilder`: binds each field, decoded in codec order. A Java exception escapes
/// at once; otherwise every field is decoded and all their errors are merged. The result
/// keeps a partial value iff every field has one.
macro_rules! record {
    ($($f:ident = $e:expr),+ $(,)?) => {
        $(let $f = soft($e)?;)+
        let partial = $(ok_or_partial(&$f))&&+;
        let ($($f,)+) = match ($($f,)+) {
            ($(Ok($f),)+) => ($($f,)+),
            ($($f,)+) => {
                let e = merge([$($f.err()),+].into_iter().flatten().collect());
                return Err(if partial { mark(e) } else { e });
            }
        };
    };
}

/// A list codec: every element is decoded, see `record!`. The elements that decoded are
/// kept as a partial result.
fn all<T>(items: impl Iterator<Item = R<T>>) -> R<Vec<T>> {
    let mut out = Vec::new();
    let mut errs = Vec::new();
    for r in items {
        match soft(r)? {
            Ok(v) => out.push(v),
            Err(e) => errs.push(e),
        }
    }
    if errs.is_empty() {
        Ok(out)
    } else {
        Err(mark(merge(errs)))
    }
}

/// `JsonOps#convertTo` without building the result: only a number can fail.
fn check_numbers(d: &Dyn) -> R<()> {
    grow(|| match d {
        Dyn::JNum(s) => big_decimal_scale(s).map(drop),
        Dyn::List(l) => l.iter().try_for_each(check_numbers),
        Dyn::Map(m) => m.iter().try_for_each(|(_, v)| check_numbers(v)),
        Dyn::Null => Err(NPE.into()),
        _ => Ok(()),
    })
}

/// The first attempt that decodes; a thrown error ends the search.
fn first_ok<T>(mut attempts: impl Iterator<Item = R<T>>) -> R<T> {
    loop {
        let was = QUIET.replace(true);
        let next = attempts.next();
        QUIET.set(was);
        let Some(r) = next else { break };
        match r {
            Err(e) if !thrown(&e) => {}
            r => return r,
        }
    }
    Err("No matching codec found".into())
}

/// `either(either(string, list), map)` failing on all three; `list` is the list branch's error.
/// JsonOps texts: NbtOps words its errors differently (module doc).
fn not_component(d: &Dyn, list: &str) -> String {
    let s = show(d);
    format!(
        "Failed to parse either. First: Failed to parse either. First: Not a string: {s}; Second: {list}; Second: Not a JSON object: {s}"
    )
}

struct Dec {
    /// NbtOps reads booleans from any number; JsonOps only from JSON booleans.
    nbt: bool,
    /// Remaining `component` calls, see `WORK_PER_NODE`. Negative once exhausted; failures
    /// it causes may be swallowed by fuzzy or lenient fields, so `decode` re-checks it.
    work: Cell<isize>,
    /// Remaining error-text bytes, see `BYTES_PER_NODE`; exhausting it exhausts `work`.
    bytes: Cell<isize>,
}

impl Dec {
    fn bool_of(&self, d: &Dyn) -> R<bool> {
        match d {
            Dyn::Bool(b) => Ok(*b),
            Dyn::Num(t) if self.nbt => Ok(num_i32(t) as i8 != 0),
            _ => Err(format!("Not a boolean: {}", show(d))),
        }
    }

    fn component(&self, d: &Dyn) -> R<Component> {
        self.work.set(self.work.get() - 1);
        if self.work.get() < 0 {
            return Err(TOO_COMPLEX.into());
        }
        let r = grow(|| self.component_at(d));
        if let Err(e) = &r {
            self.bytes.set(self.bytes.get() - e.len() as isize);
            if self.bytes.get() < 0 {
                self.work.set(-1);
            }
        }
        r
    }

    fn component_at(&self, d: &Dyn) -> R<Component> {
        match d {
            Dyn::Str(s) => Ok(Component::literal(s.clone())),
            Dyn::List(l) => match non_empty(l, |i| self.component(i)) {
                Err(e) if !has_partial(&e) && !thrown(&e) => Err(not_component(d, &e)),
                r => r.map(create_from_list),
            },
            Dyn::Map(m) => self.full(m).map_err(|e| {
                if has_partial(&e) || thrown(&e) {
                    return e;
                }
                let s = show(d);
                either_err(
                    either_err(
                        format!("Not a string: {s}"),
                        format!("Not a json array: {s}"),
                    ),
                    e,
                )
            }),
            _ => Err(not_component(d, &format!("Not a json array: {}", show(d)))),
        }
    }

    fn boxed(&self, d: &Dyn) -> R<Box<Component>> {
        self.component(d).map(Box::new)
    }

    fn full(&self, m: &M) -> R<Component> {
        record! {
            contents = self.contents(m),
            siblings = opt(m, "extra", |d| non_empty(list_of(d)?, |c| self.component(c))),
            style = self.style(m),
        }
        Ok(Component {
            contents,
            siblings: siblings.unwrap_or_default(),
            style,
        })
    }

    fn contents(&self, m: &M) -> R<ComponentContents> {
        const TYPES: [&str; 7] = [
            "text",
            "translatable",
            "keybind",
            "score",
            "selector",
            "nbt",
            "object",
        ];
        if let Some(t) = get(m, "type") {
            let t = str_of(t)?;
            return self
                .contents_of(t, m)
                .unwrap_or_else(|| Err(format!("Unknown element id: {t}")));
        }
        first_ok(TYPES.iter().filter_map(|t| self.contents_of(t, m)))
    }

    fn contents_of(&self, t: &str, m: &M) -> Option<R<ComponentContents>> {
        Some(match t {
            "text" => req(m, "text")
                .and_then(str_of)
                .map(|s| ComponentContents::Text(s.into())),
            "translatable" => self.translatable(m),
            "keybind" => req(m, "keybind")
                .and_then(str_of)
                .map(|s| ComponentContents::Keybind(s.into())),
            "score" => (|| {
                let s = map_of(req(m, "score")?)?;
                record! {
                    name = req(s, "name").and_then(str_of),
                    objective = req(s, "objective").and_then(str_of),
                }
                Ok(ComponentContents::Score {
                    name: name.into(),
                    objective: objective.into(),
                })
            })(),
            // deviation: the selector text is not parsed (vanilla runs `EntitySelectorParser`)
            // until the brigadier EntitySelector port lands; any string is accepted.
            "selector" => (|| {
                record! {
                    selector = req(m, "selector").and_then(str_of),
                    separator = opt(m, "separator", |d| self.boxed(d)),
                }
                Ok(ComponentContents::Selector {
                    selector: selector.into(),
                    separator,
                })
            })(),
            "nbt" => self.nbt_contents(m),
            "object" => self.object(m),
            _ => return None,
        })
    }

    fn translatable(&self, m: &M) -> R<ComponentContents> {
        record! {
            key = req(m, "translate").and_then(str_of),
            fallback = lenient(m, "fallback", |d| str_of(d).map(String::from)),
            args = opt(m, "with", |d| all(list_of(d)?.iter().map(|a| self.arg(a)))),
        }
        Ok(ComponentContents::Translatable {
            key: key.to_owned(),
            fallback,
            args: args.unwrap_or_default(),
        })
    }

    /// Primitive first; anything else must be a component, collapsed to a string when plain.
    /// The primitive branch (`ExtraCodecs.JAVA`) converts the whole subtree before rejecting
    /// it, so a bad number anywhere in it throws.
    fn arg(&self, d: &Dyn) -> R<TranslationArg> {
        let not_primitive = |e: String| {
            if thrown(&e) {
                return e;
            }
            either_err("This value needs to be parsed as component".into(), e)
        };
        Ok(match d {
            Dyn::Str(s) => TranslationArg::Str(s.clone()),
            Dyn::Bool(b) => TranslationArg::Bool(*b),
            Dyn::Num(n) => TranslationArg::Number(n.clone()),
            Dyn::JNum(s) => TranslationArg::Number(json_number(s)?),
            Dyn::Null => return Err(not_primitive(not_component(d, "Not a json array: null"))),
            _ => {
                check_numbers(d)?;
                let c = self.component(d).map_err(not_primitive)?;
                match c.try_collapse_to_string() {
                    Some(s) => TranslationArg::Str(s.to_owned()),
                    None => TranslationArg::Component(Box::new(c)),
                }
            }
        })
    }

    fn nbt_contents(&self, m: &M) -> R<ComponentContents> {
        // deviation: the path text is not parsed (vanilla runs `NbtPathArgument`) until the
        // brigadier NbtPath port lands; any string is accepted.
        record! {
            path = req(m, "nbt").and_then(str_of),
            interpret = lenient(m, "interpret", |d| self.bool_of(d)),
            plain = lenient(m, "plain", |d| self.bool_of(d)),
            separator = lenient(m, "separator", |d| self.boxed(d)),
            source = data_source(m),
        }
        let (interpret, plain) = (interpret.unwrap_or(false), plain.unwrap_or(false));
        if interpret && plain {
            return Err("'interpret' and 'plain' flags can't be both on".into());
        }
        Ok(ComponentContents::Nbt {
            path: path.to_owned(),
            interpret,
            plain,
            separator,
            source,
        })
    }

    fn object(&self, m: &M) -> R<ComponentContents> {
        let atlas = |m: &M| -> R<ObjectInfo> {
            record! {
                atlas = opt(m, "atlas", id_of),
                sprite = req(m, "sprite").and_then(id_of),
            }
            Ok(ObjectInfo::Atlas {
                atlas: atlas.unwrap_or_else(ObjectInfo::default_atlas),
                sprite,
            })
        };
        let player = |m: &M| -> R<ObjectInfo> {
            record! {
                profile = req(m, "player").and_then(profile),
                hat = opt(m, "hat", |d| self.bool_of(d)),
            }
            Ok(ObjectInfo::Player {
                profile,
                hat: hat.unwrap_or(true),
            })
        };
        record! {
            info = dispatch(m, "object", &[("atlas", &atlas), ("player", &player)]),
            fallback = opt(m, "fallback", |d| self.boxed(d)),
        }
        Ok(ComponentContents::Object { info, fallback })
    }

    fn style(&self, m: &M) -> R<Style> {
        let b = |k| opt(m, k, |d| self.bool_of(d));
        record! {
            color = opt(m, "color", |d| TextColor::parse_color(str_of(d)?)),
            shadow_color = opt(m, "shadow_color", argb),
            bold = b("bold"),
            italic = b("italic"),
            underlined = b("underlined"),
            strikethrough = b("strikethrough"),
            obfuscated = b("obfuscated"),
            click_event = opt(m, "click_event", |d| self.click(map_of(d)?)),
            hover_event = opt(m, "hover_event", |d| self.hover(map_of(d)?)),
            insertion = opt(m, "insertion", |d| str_of(d).map(String::from)),
            font = opt(m, "font", id_of),
        }
        Ok(Style {
            color,
            shadow_color,
            bold,
            italic,
            underlined,
            strikethrough,
            obfuscated,
            click_event,
            hover_event,
            insertion,
            font,
        })
    }

    fn click(&self, m: &M) -> R<ClickEvent> {
        let s = |k| req(m, k).and_then(str_of).map(String::from);
        Ok(match str_of(req(m, "action")?)? {
            "open_url" => ClickEvent::OpenUrl(validate_uri(&s("url")?)?),
            "open_file" => return Err("Click event type not allowed: OPEN_FILE".into()),
            "run_command" => ClickEvent::RunCommand(chat_string(s("command")?)?),
            "suggest_command" => ClickEvent::SuggestCommand(chat_string(s("command")?)?),
            "show_dialog" => ClickEvent::ShowDialog(dialog(req(m, "dialog")?)?),
            "change_page" => {
                let p = int_of(req(m, "page")?)?;
                if p <= 0 {
                    return Err(format!("Value must be positive: {p}"));
                }
                ClickEvent::ChangePage(p)
            }
            "copy_to_clipboard" => ClickEvent::CopyToClipboard(s("value")?),
            "custom" => {
                record! {
                    id = req(m, "id").and_then(id_of),
                    payload = get(m, "payload").map(dyn_to_tag).transpose(),
                }
                ClickEvent::Custom { id, payload }
            }
            a => return Err(format!("Unknown element name:{a}")),
        })
    }

    fn hover(&self, m: &M) -> R<HoverEvent> {
        Ok(match str_of(req(m, "action")?)? {
            "show_text" => HoverEvent::ShowText(self.boxed(req(m, "value")?)?),
            "show_item" => {
                // deviation: the patch is opaque NBT, so every value is converted: a bad number
                // or a null throws where vanilla first rejects an unknown component type or
                // decodes the value (`{"minecraft:damage":null}` is "Not a number: null").
                record! {
                    id = req(m, "id").and_then(id_of).and_then(|id| {
                        let id = registered(&lux_data::builtin_registries::ITEM, id)?;
                        if id.to_string() == "minecraft:air" {
                            return Err("Item must not be minecraft:air".into());
                        }
                        Ok(id)
                    }),
                    count = opt(m, "count", int_of).and_then(|c| match c.unwrap_or(1) {
                        c @ 1..=99 => Ok(c),
                        c => Err(format!("Value must be within range [1;99]: {c}")),
                    }),
                    components = opt(m, "components", |d| match map_of(d)? {
                        [] => Ok(None),
                        c => dyn_to_tag(&Dyn::Map(c.to_vec())).map(Some),
                    }),
                }
                HoverEvent::ShowItem {
                    id,
                    count,
                    components: components.flatten(),
                }
            }
            "show_entity" => {
                record! {
                    id = req(m, "id")
                        .and_then(id_of)
                        .and_then(|id| registered(&lux_data::builtin_registries::ENTITY_TYPE, id)),
                    uuid = req(m, "uuid").and_then(lenient_uuid),
                    name = opt(m, "name", |d| self.boxed(d)),
                }
                HoverEvent::ShowEntity { id, uuid, name }
            }
            a => return Err(format!("Unknown element name:{a}")),
        })
    }
}

type Variant<'a, T> = (&'a str, &'a dyn Fn(&M) -> R<T>);

/// `ExtraCodecs.LateBoundIdMapper` + fuzzy fallback: an explicit `key` picks the variant,
/// otherwise the first variant that decodes wins.
fn dispatch<T>(m: &M, key: &str, variants: &[Variant<'_, T>]) -> R<T> {
    if let Some(k) = get(m, key) {
        let k = str_of(k)?;
        return match variants.iter().find(|(name, _)| *name == k) {
            Some((_, f)) => f(m),
            None => Err(format!("Unknown element id: {k}")),
        };
    }
    first_ok(variants.iter().map(|(_, f)| f(m)))
}

fn data_source(m: &M) -> R<DataSource> {
    let s = |k| req(m, k).and_then(str_of).map(String::from);
    dispatch(
        m,
        "source",
        &[
            ("entity", &|_| s("entity").map(DataSource::Entity)),
            ("block", &|_| s("block").map(DataSource::Block)),
            ("storage", &|m| {
                Ok(DataSource::Storage(id_of(req(m, "storage")?)?))
            }),
        ],
    )
}

// port: net.minecraft.network.chat.ComponentSerialization#createFromList h=6b8a3aee
fn create_from_list(items: Vec<Component>) -> Component {
    let mut it = items.into_iter();
    let first = it.next().unwrap_or_else(Component::empty);
    it.fold(first, Component::append)
}

/// `ARGB_COLOR_CODEC`: an int, or `[r, g, b, a]` floats.
fn argb(d: &Dyn) -> R<i32> {
    if let Dyn::Num(_) | Dyn::JNum(_) = d {
        return int_of(d);
    }
    let not_int = || format!("Not a number: {}", show(d));
    let l = list_of(d).map_err(|e| either_err(not_int(), e))?;
    // Mth.floor(f * 255.0F), masked to a byte by ARGB.color.
    let ch = |f: f32| ((f * 255.0).floor() as i32) & 0xFF;
    let mut kept = Vec::new();
    let mut errs = Vec::new();
    for e in l {
        match e {
            Dyn::Num(t) => kept.push(num_f32(t)),
            // Gson `LazilyParsedNumber.floatValue` is `Float.parseFloat`: no scale checks.
            Dyn::JNum(s) => kept.push(s.parse::<f32>().unwrap_or(f32::NAN)),
            _ => errs.push(format!("Not a number: {}", show(e))),
        }
    }
    // The float list keeps the numbers it read; the size check then runs on them.
    const LEN: &str = "Input is not a list of 4 elements";
    let with_len = |errs: Vec<String>| {
        let e = merge(errs);
        if e.is_empty() {
            LEN.to_owned()
        } else {
            format!("{e}; {LEN}")
        }
    };
    match kept[..] {
        [r, g, b, a] if errs.is_empty() => Ok((ch(a) << 24) | (ch(r) << 16) | (ch(g) << 8) | ch(b)),
        [_, _, _, _] => Err(mark(merge(errs))),
        _ if kept.len() > 4 => Err(mark(with_len(errs))),
        _ => Err(either_err(not_int(), with_len(errs))),
    }
}

/// `ResolvableProfile.CODEC`: a full map, or a bare player name. Kept as the compound the
/// codec would encode: `id`, `name`, `properties`, then the skin patch.
fn profile(d: &Dyn) -> R<Tag> {
    let first = match profile_full(d) {
        Err(e) if !thrown(&e) => e,
        r => return r.map(Tag::from),
    };
    match player_name(d) {
        Ok(name) => {
            let mut c = CompoundTag::new();
            c.insert("name", Tag::String(name.into()));
            Ok(c.into())
        }
        Err(second) => Err(either_err(first, second)),
    }
}

/// `ResolvableProfile.FULL_CODEC`: `mapEither(STORED_GAME_PROFILE, Partial)` and the skin patch.
fn profile_full(d: &Dyn) -> R<CompoundTag> {
    let m = map_of(d)?;
    let stored = || -> R<_> {
        record! {
            id = req(m, "id").and_then(uuid_codec),
            name = req(m, "name").and_then(player_name),
            properties = opt(m, "properties", property_map),
        }
        Ok((Some(id), Some(name), properties))
    };
    let partial = || -> R<_> {
        record! {
            name = opt(m, "name", player_name),
            id = opt(m, "id", uuid_codec),
            properties = opt(m, "properties", property_map),
        }
        Ok((id, name, properties))
    };
    let either = match stored() {
        Err(s) if !thrown(&s) => match partial() {
            Err(p) if !thrown(&p) => {
                let e = format!("{}; {}", strip(&p), strip(&s));
                Err(if has_partial(&s) { mark(e) } else { e })
            }
            r => r,
        },
        r => r,
    };
    let model = |d: &Dyn| match str_of(d)? {
        m @ ("wide" | "slim") => Ok(m.to_owned()),
        m => Err(format!("Unknown element name:{m}")),
    };
    record! {
        either = either,
        texture = opt(m, "texture", id_of),
        cape = opt(m, "cape", id_of),
        elytra = opt(m, "elytra", id_of),
        model = opt(m, "model", model),
    }
    let (id, name, properties) = either;
    let mut c = CompoundTag::new();
    if let Some(id) = id {
        c.insert("id", Tag::IntArray(uuid_to_int_array(id).to_vec()));
    }
    if let Some(name) = name {
        c.insert("name", Tag::String(name.into()));
    }
    if let Some(p) = properties.filter(|p| !p.is_empty()) {
        c.insert("properties", Tag::List(ListTag(p)));
    }
    for (k, v) in [("texture", texture), ("cape", cape), ("elytra", elytra)] {
        if let Some(v) = v {
            c.insert(k, Tag::String(v.to_string().into()));
        }
    }
    if let Some(model) = model {
        c.insert("model", Tag::String(model.into()));
    }
    Ok(c)
}

/// `ExtraCodecs.PLAYER_NAME`.
fn player_name(d: &Dyn) -> R<String> {
    let name = sized_string(d, 16)?;
    if !is_valid_player_name(&name) {
        return Err(format!(
            "Player name contained disallowed characters: '{name}'"
        ));
    }
    Ok(name)
}

/// `Codec.string(0, max)` / `Codec.sizeLimitedString(max)`.
fn sized_string(d: &Dyn, max: usize) -> R<String> {
    let s = str_of(d)?;
    let n = lux_jcompat::string::utf16_len(s);
    if n > max {
        return Err(format!(
            "String \"{s}\" is too long: {n}, expected range [0-{max}]"
        ));
    }
    Ok(s.to_owned())
}

/// `ExtraCodecs.PROPERTY_MAP`: `{name: [value...]}` or a list of properties, as the property
/// list it encodes to, grouped by name in first-seen order (`ImmutableMultimap`).
fn property_map(d: &Dyn) -> R<Vec<Tag>> {
    let property = |name: &str, value: &str, signature: Option<&String>| {
        let mut c = CompoundTag::new();
        c.insert("name", Tag::String(name.into()));
        c.insert("value", Tag::String(value.into()));
        if let Some(s) = signature {
            c.insert("signature", Tag::String(s.as_str().into()));
        }
        Tag::Compound(c)
    };
    let as_map = || -> R<Vec<Tag>> {
        let m = map_of(d)?;
        let mut out = Vec::new();
        let mut errs = Vec::new();
        for (k, v) in m {
            match soft(list_of(v).and_then(|l| all(l.iter().map(str_of))))? {
                Ok(vs) => out.extend(vs.into_iter().map(|v| property(k, v, None))),
                Err(e) => errs.push(e),
            }
        }
        if !errs.is_empty() {
            return Err(mark(format!("{} missed input: {}", merge(errs), show(d))));
        }
        if m.len() > 16 {
            return Err(format!(
                "Cannot have more than 16 properties, but was {}",
                m.len()
            ));
        }
        Ok(out)
    };
    let as_list = || -> R<Vec<Tag>> {
        let l = list_of(d)?;
        if l.len() > 16 {
            return Err(mark(format!(
                "List is too long: {}, expected range [0-16]",
                l.len()
            )));
        }
        let props = all(l.iter().map(|p| {
            let m = map_of(p)?;
            record! {
                name = req(m, "name").and_then(|d| sized_string(d, 64)),
                value = req(m, "value").and_then(|d| sized_string(d, 32767)),
                signature = opt(m, "signature", |d| sized_string(d, 1024)),
            }
            Ok((name, value, signature))
        }))?;
        let mut names: Vec<&String> = Vec::new();
        for (n, ..) in &props {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        Ok(names
            .iter()
            .flat_map(|n| props.iter().filter(move |p| &p.0 == *n))
            .map(|(n, v, s)| property(n, v, s.as_ref()))
            .collect())
    };
    let first = match as_map() {
        Err(e) if !thrown(&e) => e,
        r => return r,
    };
    match as_list() {
        Err(e) if !thrown(&e) => Err(either_err(first, e)),
        r => r,
    }
}

// port: net.minecraft.util.StringUtil#isValidPlayerName h=89b5e1d3
fn is_valid_player_name(name: &str) -> bool {
    lux_jcompat::string::utf16_len(name) <= 16 && name.chars().all(|c| c > ' ' && c < '\u{7f}')
}

/// deviation: dialogs are not registered yet, so only inline definitions decode, and those
/// are not validated: any map is accepted (`{}` too, which vanilla rejects) and converted
/// whole, so a bad number or a null throws where vanilla fails the dialog codec plainly or
/// drops the field.
fn dialog(d: &Dyn) -> R<Tag> {
    match d {
        Dyn::Map(_) => dyn_to_tag(d),
        _ => Err(format!("Unknown registry element: {}", show(d))),
    }
}

// port: net.minecraft.util.StringUtil#isAllowedChatCharacter h=8093fe73
fn is_allowed_chat_character(c: char) -> bool {
    c != '\u{a7}' && c >= ' ' && c != '\u{7f}'
}

/// `ExtraCodecs.CHAT_STRING`.
fn chat_string(s: String) -> R<String> {
    match s.chars().find(|&c| !is_allowed_chat_character(c)) {
        Some(c) => Err(format!("Disallowed chat character: '{c}'")),
        None => Ok(s),
    }
}

// port: net.minecraft.util.Util#parseAndValidateUntrustedUri h=4fa4f4ba
fn validate_uri(uri: &str) -> R<String> {
    let reason = match super::uri::parse(uri)? {
        None => "Missing protocol in URI: ",
        Some(s) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => {
            return Ok(uri.to_owned());
        }
        Some(_) => "Unsupported protocol in URI: ",
    };
    Err(format!("{reason}{uri}: {uri}"))
}

/// `UUIDUtil.CODEC`: an int stream of exactly four.
fn uuid_codec(d: &Dyn) -> R<Uuid> {
    // deviation: JsonOps texts also for NBT input (NbtOps says "Not a list"). Text only.
    let ints: Vec<i32> = match d {
        Dyn::Arr(t) => array_items(t).iter().map(num_i32).collect(),
        // `getIntStream` checks every element is a number before converting any.
        Dyn::List(l) if l.iter().all(|i| matches!(i, Dyn::Num(_) | Dyn::JNum(_))) => {
            l.iter().map(int_of).collect::<R<_>>()?
        }
        Dyn::List(_) => return Err(format!("Some elements are not ints: {}", show(d))),
        _ => return Err(format!("Not a json array: {}", show(d))),
    };
    // `Util.fixedSize` keeps the first four of a longer stream as a partial result.
    const LEN: &str = "Input is not a list of 4 ints";
    match ints.len() {
        4 => Ok(uuid_from_int_array(ints.try_into().unwrap())),
        n if n > 4 => Err(mark(LEN.into())),
        _ => Err(LEN.into()),
    }
}

/// `UUIDUtil.LENIENT_CODEC`: four ints, or the hyphenated string form.
fn lenient_uuid(d: &Dyn) -> R<Uuid> {
    let first = match uuid_codec(d) {
        Err(e) if !thrown(&e) => e,
        r => return r,
    };
    let second = match d {
        Dyn::Str(s) => match uuid_from_string(s) {
            Ok(u) => return Ok(u),
            Err(e) => format!("Invalid UUID {s}: {e}"),
        },
        _ => format!("Not a string: {}", show(d)),
    };
    Err(either_err(first, second))
}

/// `Registry#byNameCodec` lookup.
fn registered(reg: &lux_data::Registry, id: Identifier) -> R<Identifier> {
    match reg.id(&id.to_string()) {
        Some(_) => Ok(id),
        None => Err(format!(
            "Unknown registry key in ResourceKey[minecraft:root / {}]: {id}",
            reg.name
        )),
    }
}

/// Java `UUID.fromString`, the exception message as the error.
fn uuid_from_string(s: &str) -> R<Uuid> {
    let u: Vec<u16> = s.encode_utf16().collect();
    if u.len() > 36 {
        return Err("UUID string too large".into());
    }
    let dash = |from: usize| {
        u.get(from..)?
            .iter()
            .position(|&c| c == u16::from(b'-'))
            .map(|i| i + from)
    };
    let d1 = dash(0);
    let d2 = d1.and_then(|d| dash(d + 1));
    let d3 = d2.and_then(|d| dash(d + 1));
    let d4 = d3.and_then(|d| dash(d + 1));
    let (Some(d1), Some(d2), Some(d3), Some(d4)) = (d1, d2, d3, d4) else {
        return Err(format!("Invalid UUID string: {s}"));
    };
    if dash(d4 + 1).is_some() {
        return Err(format!("Invalid UUID string: {s}"));
    }
    let p0 = parse_long_hex(&u[..d1])?;
    let p1 = parse_long_hex(&u[d1 + 1..d2])?;
    let p2 = parse_long_hex(&u[d2 + 1..d3])?;
    let p3 = parse_long_hex(&u[d3 + 1..d4])?;
    let p4 = parse_long_hex(&u[d4 + 1..])?;
    let hi = ((p0 & 0xFFFF_FFFF) << 32) | ((p1 & 0xFFFF) << 16) | (p2 & 0xFFFF);
    let lo = ((p3 & 0xFFFF) << 48) | (p4 & 0xFFFF_FFFF_FFFF);
    Ok(Uuid::from_u64_pair(hi as u64, lo as u64))
}

/// Java `Character.digit(c, 16)`.
/// deviation: of the non-ASCII decimal digits only the fullwidth ones are read; Java also
/// reads every other BMP `Nd` digit (`"\u{661}-2-3-4-5"` decodes there).
fn hex_digit(c: u16) -> i32 {
    match c {
        0x30..=0x39 => i32::from(c) - 0x30,
        0x41..=0x46 => i32::from(c) - 0x41 + 10,
        0x61..=0x66 => i32::from(c) - 0x61 + 10,
        0xFF10..=0xFF19 => i32::from(c) - 0xFF10,
        0xFF21..=0xFF26 => i32::from(c) - 0xFF21 + 10,
        0xFF41..=0xFF46 => i32::from(c) - 0xFF41 + 10,
        _ => -1,
    }
}

/// Java `Long.parseLong(CharSequence, begin, end, 16)` over UTF-16 units, the exception
/// message as the error.
fn parse_long_hex(u: &[u16]) -> R<i64> {
    let text = || String::from_utf16_lossy(u);
    let Some(&first) = u.first() else {
        return Err("For input string: \"\" under radix 16".into());
    };
    let sign = first == u16::from(b'-') || first == u16::from(b'+');
    let mut digit = if sign { !0xFF } else { hex_digit(first) };
    let mut i = 1;
    if digit >= 0 || (sign && u.len() > 1) {
        let limit = if first == u16::from(b'-') {
            i64::MIN
        } else {
            i64::MIN + 1
        };
        let multmin = limit / 16;
        let mut result = -i64::from(digit & 0xFF);
        let mut in_range = true;
        while i < u.len() {
            digit = hex_digit(u[i]);
            i += 1;
            if digit < 0 {
                break;
            }
            in_range =
                result > multmin || (result == multmin && i64::from(digit) <= 16 * multmin - limit);
            if !in_range {
                break;
            }
            result = 16 * result - i64::from(digit);
        }
        if in_range && i == u.len() && digit >= 0 {
            return Ok(if first == u16::from(b'-') {
                result
            } else {
                -result
            });
        }
    }
    let at = i - usize::from(digit >= -1);
    Err(format!("Error at index {at} in: \"{}\"", text()))
}
