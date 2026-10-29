//! Component JSON/NBT goldens; expected strings were produced by the vanilla 26.3 codec.

use lux_core::chat::{
    Component, ComponentContents, TranslationArg, from_json, from_nbt, to_json, to_nbt,
};
use lux_nbt::{CompoundTag, ListTag, Tag};
use serde_json::{Value, json};

fn parse(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}

fn decode(s: &str) -> Result<Component, String> {
    from_json(&parse(s))
}

/// Decode `input`, re-encode, compare with vanilla's output; then the output must round-trip
/// through both JSON and NBT.
fn golden(input: &str, expected: &str) {
    let c = decode(input).unwrap_or_else(|e| panic!("{input}: {e}"));
    assert_eq!(to_json(&c).unwrap().to_string(), expected, "{input}");
    assert_eq!(
        from_json(&to_json(&c).unwrap()).unwrap(),
        c,
        "json round-trip {input}"
    );
    // NBT has no booleans, so compare the NBT form after a trip, not the model.
    let nbt = to_nbt(&c).unwrap();
    assert_eq!(
        to_nbt(&from_nbt(&nbt).unwrap()).unwrap(),
        nbt,
        "nbt round-trip {input}"
    );
}

fn same(s: &str) {
    golden(s, s);
}

fn err(input: &str, msg: &str) {
    let e = decode(input).expect_err(input);
    assert!(e.contains(msg), "{input}: got `{e}`, want `{msg}`");
}

#[test]
fn round_trips_match_vanilla() {
    same(r#""hello""#);
    same(r#"{"text":"a","bold":true}"#);
    same(r#"{"text":"a","extra":["b",{"text":"c","color":"red"}]}"#);
    same(
        r#"{"translate":"chat.type.text","with":["Steve",{"text":"hi","color":"red"},5,true,2.5]}"#,
    );
    same(r#"{"translate":"x.y","fallback":"Fallback"}"#);
    same(r#"{"translate":"k","with":["plain"]}"#);
    same(
        r##"{"text":"s","color":"#123456","shadow_color":-2130771968,"bold":true,"italic":false,"underlined":true,"strikethrough":true,"obfuscated":false,"click_event":{"command":"/say hi","action":"run_command"},"hover_event":{"value":"tip","action":"show_text"},"insertion":"ins","font":"minecraft:uniform"}"##,
    );
    same(r#"{"keybind":"key.jump"}"#);
    same(r#"{"score":{"name":"@p","objective":"obj"}}"#);
    same(r#"{"selector":"@a","separator":", "}"#);
    same(r#"{"text":"u","click_event":{"url":"https://example.com","action":"open_url"}}"#);
    same(r#"{"text":"u","click_event":{"page":3,"action":"change_page"}}"#);
    same(r#"{"text":"u","click_event":{"value":"v","action":"copy_to_clipboard"}}"#);
    same(r#"{"text":"u","click_event":{"id":"my:id","payload":{"n":7},"action":"custom"}}"#);
    same(
        r#"{"text":"u","hover_event":{"id":"minecraft:pig","uuid":[16909060,84281096,151653132,219025168],"name":"Pig","action":"show_entity"}}"#,
    );
    same(r#"{"text":"c","color":"gold"}"#);
    same(r#"{"text":"x","click_event":{"command":"/a","action":"suggest_command"}}"#);
    same(
        r#"{"text":"x","hover_event":{"id":"minecraft:stone","components":{"minecraft:max_stack_size":5},"action":"show_item"}}"#,
    );
    same(r#"{"keybind":"a","bold":false}"#);
}

#[test]
fn decode_normalizes_like_vanilla() {
    golden(
        r#"["a",{"text":"b","bold":true},"c"]"#,
        r#"{"text":"a","extra":[{"text":"b","bold":true},"c"]}"#,
    );
    golden(
        r#"[["a","b"],{"text":"c","extra":["d"]}]"#,
        r#"{"text":"a","extra":["b",{"text":"c","extra":["d"]}]}"#,
    );
    golden(
        r#"{"nbt":"Pos","entity":"@s","interpret":true}"#,
        r#"{"nbt":"Pos","interpret":true,"entity":"@s"}"#,
    );
    same(r#"{"nbt":"a.b","separator":"|","storage":"foo:bar"}"#);
    same(r#"{"nbt":"Items","block":"1 2 3"}"#);
    golden(
        r#"{"nbt":"a","source":"storage","storage":"x:y","entity":"@s"}"#,
        r#"{"nbt":"a","storage":"x:y"}"#,
    );
    golden(
        r#"{"type":"text","text":"x","translate":"ignored"}"#,
        r#""x""#,
    );
    golden(r#"{"text":"x","translate":"k"}"#, r#""x""#);
    golden(
        r#"{"text":"x","shadow_color":[1.0,0.0,0.0,0.5]}"#,
        r#"{"text":"x","shadow_color":2147418112}"#,
    );
    golden(
        r#"{"text":"x","shadow_color":1.7}"#,
        r#"{"text":"x","shadow_color":1}"#,
    );
    golden(
        r#"{"sprite":"item/apple"}"#,
        r#"{"sprite":"minecraft:item/apple"}"#,
    );
    same(r#"{"player":{"name":"Steve"}}"#);
    golden(
        r#"{"atlas":"minecraft:items","sprite":"a","fallback":"f"}"#,
        r#"{"atlas":"minecraft:items","sprite":"minecraft:a","fallback":"f"}"#,
    );
    golden(
        r#"{"player":"Steve","hat":false}"#,
        r#"{"player":{"name":"Steve"},"hat":false}"#,
    );
    golden(
        r#"{"translate":"k","with":[1,"s",{"text":"t"},{"text":"b","bold":true},true]}"#,
        r#"{"translate":"k","with":[1,"s","t",{"text":"b","bold":true},true]}"#,
    );
    golden(
        r#"{"translate":"k","with":[1,300,70000,10000000000,1.5,0.1,-0.0,1e300,1.0]}"#,
        r#"{"translate":"k","with":[1,300,70000,10000000000,1.5,0.1,0,1.0E300,1]}"#,
    );
    golden(r#"{"translate":"k","fallback":5}"#, r#"{"translate":"k"}"#);
    golden(r#"{"translate":"k","fallback":{}}"#, r#"{"translate":"k"}"#);
    golden(r#"{"translate":"k","with":[]}"#, r#"{"translate":"k"}"#);
    golden(
        r#"{"text":"x","hover_event":{"id":"minecraft:stone","action":"show_item","count":1,"components":{}}}"#,
        r#"{"text":"x","hover_event":{"id":"minecraft:stone","action":"show_item"}}"#,
    );
    golden(
        r#"{"text":"x","hover_event":{"id":"minecraft:stone","count":5,"action":"show_item"}}"#,
        r#"{"text":"x","hover_event":{"id":"minecraft:stone","count":5,"action":"show_item"}}"#,
    );
    golden(
        r#"{"text":"x","hover_event":{"value":["a","b"],"action":"show_text"}}"#,
        r#"{"text":"x","hover_event":{"value":{"text":"a","extra":["b"]},"action":"show_text"}}"#,
    );
    golden(
        r#"{"text":"x","hover_event":{"id":"minecraft:pig","uuid":"01020304-0506-0708-090a-0b0c0d0e0f10","action":"show_entity"}}"#,
        r#"{"text":"x","hover_event":{"id":"minecraft:pig","uuid":[16909060,84281096,151653132,219025168],"action":"show_entity"}}"#,
    );
    golden(
        r##"{"text":"x","color":"#ff0000"}"##,
        r##"{"text":"x","color":"#FF0000"}"##,
    );
    golden(
        r#"{"text":"x","font":"default"}"#,
        r#"{"text":"x","font":"minecraft:default"}"#,
    );
    golden(r#"{"text":""}"#, r#""""#);
}

#[test]
fn decode_errors() {
    err(r#"{"text":"a","extra":[]}"#, "List must have contents");
    err("[]", "List must have contents");
    err(
        r#"{"text":"u","click_event":{"path":"/x","action":"open_file"}}"#,
        "Click event type not allowed: OPEN_FILE",
    );
    err("{}", "No matching codec found");
    err(r#"{"text":5}"#, "No matching codec found");
    err(r#"{"text":"x","bold":1}"#, "Not a boolean: 1");
    err(r#"{"text":"x","bold":"true"}"#, "Not a boolean");
    err(
        r#"{"type":"nbt","nbt":"a","entity":"@s","interpret":true,"plain":true}"#,
        "'interpret' and 'plain' flags can't be both on",
    );
    err(r#"{"type":"nope","text":"x"}"#, "Unknown element id: nope");
    err(
        r#"{"text":"u","click_event":{"url":"ftp://a","action":"open_url"}}"#,
        "Unsupported protocol in URI: ftp://a: ftp://a",
    );
    err(
        r#"{"text":"u","click_event":{"url":"example.com","action":"open_url"}}"#,
        "Missing protocol in URI: example.com: example.com",
    );
    err(
        r#"{"text":"u","click_event":{"command":"/a§b","action":"run_command"}}"#,
        "Disallowed chat character: '§'",
    );
    err(
        r#"{"text":"u","click_event":{"page":0,"action":"change_page"}}"#,
        "Value must be positive: 0",
    );
    err(
        r#"{"text":"u","click_event":{"dialog":"my:dialog","action":"show_dialog"}}"#,
        "",
    );
    err(
        r#"{"text":"x","hover_event":{"id":"minecraft:stone","count":100,"action":"show_item"}}"#,
        "Value must be within range [1;99]: 100",
    );
    err(
        r#"{"text":"x","hover_event":{"id":"minecraft:pig","uuid":"0102030405060708090a0b0c0d0e0f10","action":"show_entity"}}"#,
        "Invalid UUID",
    );
    err(r##"{"text":"x","color":"#1000000"}"##, "out of range");
    err(r##"{"text":"x","color":"#-1"}"##, "out of range");
    err(
        r##"{"text":"x","color":"#zz"}"##,
        "Invalid color value: #zz",
    );
    err(r#"{"text":"x","color":"pink"}"#, "Invalid color name: pink");
    err(r#"{"player":"Ste ve"}"#, "No matching codec found");
    err(
        r#"{"type":"object","object":"player","player":"Ste ve"}"#,
        "Player name contained disallowed characters: 'Ste ve'",
    );
}

fn compound<const N: usize>(entries: [(&str, Tag); N]) -> Tag {
    Tag::Compound(entries.into_iter().collect::<CompoundTag>())
}

fn s(v: &str) -> Tag {
    Tag::String(v.into())
}

#[test]
fn nbt_form_matches_vanilla() {
    let c = decode(
        r#"{"translate":"chat.type.text","with":["Steve",{"text":"hi","color":"red"},5,true,2.5]}"#,
    )
    .unwrap();
    let expected = compound([
        ("translate", s("chat.type.text")),
        (
            "with",
            Tag::List(ListTag(vec![
                s("Steve"),
                compound([("text", s("hi")), ("color", s("red"))]),
                Tag::Byte(5),
                Tag::Byte(1),
                // Decoded from JSON, so float (vanilla's `Component.translatable(.., 2.5)` gives double).
                Tag::Float(2.5),
            ])),
        ),
    ]);
    assert_eq!(to_nbt(&c).unwrap(), expected);

    let c = decode(r#"{"translate":"k","with":[1,300,70000,10000000000,1.5,0.1,-0.0,1e300,1.0]}"#)
        .unwrap();
    let Tag::Compound(t) = to_nbt(&c).unwrap() else {
        panic!()
    };
    let Some(Tag::List(with)) = t.get("with") else {
        panic!()
    };
    assert_eq!(
        with.0,
        vec![
            Tag::Byte(1),
            Tag::Short(300),
            Tag::Int(70000),
            Tag::Long(10_000_000_000),
            Tag::Float(1.5),
            Tag::Double(0.1),
            Tag::Byte(0),
            Tag::Double(1e300),
            Tag::Byte(1),
        ]
    );
}

#[test]
fn custom_payload_types_follow_json_numbers() {
    let c = decode(
        r#"{"text":"u","click_event":{"id":"my:id","payload":{"n":7,"f":1.5,"d":0.1,"b":true,"l":[1,2],"m":[1,"a"],"s":"x","big":100000,"e":[]},"action":"custom"}}"#,
    )
    .unwrap();
    let Tag::Compound(root) = to_nbt(&c).unwrap() else {
        panic!()
    };
    let Some(Tag::Compound(click)) = root.get("click_event") else {
        panic!()
    };
    let expected = compound([
        ("n", Tag::Byte(7)),
        ("f", Tag::Float(1.5)),
        ("d", Tag::Double(0.1)),
        ("b", Tag::Byte(1)),
        ("l", Tag::List(ListTag(vec![Tag::Byte(1), Tag::Byte(2)]))),
        ("m", Tag::List(ListTag(vec![Tag::Byte(1), s("a")]))),
        ("s", s("x")),
        ("big", Tag::Int(100_000)),
        ("e", Tag::List(ListTag(vec![]))),
    ]);
    assert_eq!(click.get("payload"), Some(&expected));
    // Booleans do not survive NBT: JSON gets 1 back.
    let back = to_json(&from_nbt(&to_nbt(&c).unwrap()).unwrap()).unwrap();
    assert_eq!(back["click_event"]["payload"]["b"], json!(1));
}

#[test]
fn nbt_booleans_are_numbers() {
    let t = compound([
        ("text", s("x")),
        ("bold", Tag::Byte(1)),
        ("italic", Tag::Int(0)),
    ]);
    assert_eq!(
        to_json(&from_nbt(&t).unwrap()).unwrap(),
        json!({"text":"x","bold":true,"italic":false})
    );
}

/// Runs `f` on a 1 MiB thread (the Windows main-thread default), so deep inputs are checked
/// against a small stack in debug builds.
fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn deep_nesting_decodes_on_a_small_stack() {
    // Vanilla accepts 510 nested separators from the network (NBT depth limit 512).
    type Wrap = fn(Tag) -> Tag;
    let kinds: [(&str, Wrap); 5] = [
        ("separator", |t| {
            compound([("selector", s("@a")), ("separator", t)])
        }),
        ("extra", |t| {
            compound([("text", s("a")), ("extra", Tag::List(ListTag(vec![t])))])
        }),
        ("with", |t| {
            compound([("translate", s("k")), ("with", Tag::List(ListTag(vec![t])))])
        }),
        ("fallback", |t| {
            compound([("sprite", s("a:b")), ("fallback", t)])
        }),
        ("hover_event", |t| {
            let h = compound([("action", s("show_text")), ("value", t)]);
            compound([("text", s("a")), ("hover_event", h)])
        }),
    ];
    for (name, wrap) in kinds {
        let r = on_small_stack(move || {
            let mut t = compound([("text", s("x")), ("bold", Tag::Byte(1))]);
            for _ in 0..510 {
                t = wrap(t);
            }
            let c = from_nbt(&t)?;
            to_nbt(&c)?;
            to_json(&c).map(|_| ())
        });
        assert_eq!(r, Ok(()), "{name}");
    }

    let r = on_small_stack(|| {
        // not `json!`: interpolating a value serializes it recursively
        let mut v = json!({"text": "x"});
        for _ in 0..1000 {
            let mut o = serde_json::Map::new();
            o.insert("text".into(), "a".into());
            o.insert("extra".into(), Value::Array(vec![v]));
            v = Value::Object(o);
        }
        let r = from_json(&v).map(|_| ());
        // serde_json drops recursively; unwind the tree by hand so the test itself fits.
        while let Some(next) = v.get_mut("extra").map(|e| e[0].take()) {
            v = next;
        }
        r
    });
    assert_eq!(r, Ok(()), "json extra");
}

#[test]
fn custom_payload_keeps_deep_data() {
    // 509 compounds around a leaf: NBT depth 512 with the click event and the root.
    let mut p = compound([("v", Tag::Int(1))]);
    for _ in 0..508 {
        p = compound([("p", p)]);
    }
    let click = compound([("action", s("custom")), ("id", s("a:b")), ("payload", p)]);
    let t = compound([("text", s("u")), ("click_event", click)]);
    let r = on_small_stack(move || from_nbt(&t).map(|_| ()));
    assert_eq!(r, Ok(()));
}

#[test]
fn fuzzy_decoding_budget_allows_vanilla_sized_chains() {
    // Every level matches selector, then nbt, then fails late on the colour; vanilla decodes
    // it up to depth 14 at least (about 50 ms at depth 10).
    let mut s = String::from(r#"{"x":1}"#);
    for _ in 0..14 {
        s = format!(r#"{{"selector":"@a","nbt":"a","entity":"@s","color":"bad","separator":{s}}}"#);
    }
    let s = format!(r#"{{"nbt":"a","entity":"@s","separator":{s}}}"#);
    assert!(decode(&s).is_ok());
}

#[test]
fn json_numbers_narrow_like_json_ops() {
    let arg = |n: &str| {
        let c = decode(&format!(r#"{{"translate":"k","with":[{n}]}}"#)).unwrap();
        let ComponentContents::Translatable { args, .. } = c.contents else {
            panic!("{n}")
        };
        match &args[0] {
            TranslationArg::Number(t) => t.clone(),
            a => panic!("{n}: {a:?}"),
        }
    };
    for (n, t) in [
        ("1.00000000000000000001", Tag::Float(1.0)),
        ("4503599627370497.5", Tag::Double(4503599627370497.5)),
        ("1e-400", Tag::Float(0.0)),
        ("1e400", Tag::Float(f32::INFINITY)),
        ("-1e400", Tag::Float(f32::NEG_INFINITY)),
        ("1.0", Tag::Byte(1)),
        ("1.50e1", Tag::Byte(15)),
        ("12E-1", Tag::Double(1.2)),
        ("-0.0", Tag::Byte(0)),
        ("-1e-400", Tag::Float(0.0)),
        ("1e9999", Tag::Float(f32::INFINITY)),
        ("1e-9999", Tag::Float(0.0)),
        ("1E-9998", Tag::Float(0.0)),
        ("1e000000000000005", Tag::Int(100000)),
        ("1e+00000000000000000000000002", Tag::Byte(100)),
        ("300", Tag::Short(300)),
        ("70000", Tag::Int(70000)),
        ("9223372036854775807", Tag::Long(i64::MAX)),
        ("-9223372036854775808", Tag::Long(i64::MIN)),
        ("9223372036854775808", Tag::Float(9.223372e18)),
        ("0.1", Tag::Double(0.1)),
        ("0.5", Tag::Float(0.5)),
    ] {
        let got = arg(n);
        assert!(
            got == t
                || matches!((&got, &t), (Tag::Float(a), Tag::Float(b)) if a.to_bits() == b.to_bits()),
            "{n}: {got:?} vs {t:?}"
        );
    }
}

/// Gson's `NumberFormatException`s, in `BigDecimal`'s check order; JDK-measured. Texts show
/// serde_json's exponent form (`e+`), see `Dyn::JNum`.
#[test]
fn json_number_limits_match_gson() {
    let with = |n: &str| format!(r#"{{"translate":"k","with":[{n}]}}"#);
    for (n, msg) in [
        ("0e10000", "Number has unsupported scale: 0e+10000"),
        ("-0e10000", "Number has unsupported scale: -0e+10000"),
        ("100e-10000", "Number has unsupported scale: 100e-10000"),
        ("0.10E-9998", "Number has unsupported scale: 0.10e-9998"),
        (
            "1e2147483647",
            "Number has unsupported scale: 1e+2147483647",
        ),
        (
            "1e2147483648",
            "Number has unsupported scale: 1e+2147483648",
        ),
        ("0e999999999999", "Too many nonzero exponent digits."),
        ("1e12345678901", "Too many nonzero exponent digits."),
        ("1e-2147483648", "Exponent overflow."),
        ("1.5e-2147483647", "Exponent overflow."),
        ("1e9999999999", "Exponent overflow."),
    ] {
        err(&with(n), msg);
    }
    // 1024+ chars (sign, dot and exponent included) read as a string.
    let arg = |n: &str| {
        let c = decode(&with(n)).unwrap();
        let ComponentContents::Translatable { args, .. } = c.contents else {
            panic!()
        };
        args[0].clone()
    };
    let ones = |k| "1".repeat(k);
    assert!(
        matches!(arg(&ones(1023)), TranslationArg::Number(Tag::Float(f)) if f == f32::INFINITY)
    );
    assert_eq!(arg(&ones(1024)), TranslationArg::Str(ones(1024)));
    let frac = |k| format!("0.{}", "1".repeat(k));
    assert!(matches!(
        arg(&frac(1021)),
        TranslationArg::Number(Tag::Double(_))
    ));
    assert_eq!(arg(&frac(1022)), TranslationArg::Str(frac(1022)));
    assert_eq!(
        decode(&format!(r#"{{"text":{}}}"#, ones(1024))).unwrap(),
        Component::literal(ones(1024))
    );

    // Conversion is lazy: an unread or wrong-typed number does not throw.
    assert!(decode(r#"{"text":"a","x":0e10000}"#).is_ok());
    err(r#"{"text":"a","bold":0e10000}"#, "Not a boolean: 0e+10000");
    err(r#"{"text":"a","bold":1.50}"#, "Not a boolean: 1.50");
    err(r#"{"text":"a","color":0e10000}"#, "Not a string: 0e+10000");
    // A throw is not swallowed by fuzzy, lenient or list fallbacks.
    err(
        r#"[{"text":"a"},{"translate":"k","with":[0e10000]}]"#,
        "Number has unsupported scale",
    );
    err(
        r#"{"nbt":"a","entity":"@s","separator":{"translate":"k","with":[0e10000]}}"#,
        "Number has unsupported scale",
    );
    err(
        r#"{"text":"u","click_event":{"action":"custom","id":"a:b","payload":[1e-2147483648]}}"#,
        "Exponent overflow.",
    );
    // argb channels go through Float.parseFloat: no limits.
    let shadow = |s: &str| {
        decode(&format!(r#"{{"text":"x","shadow_color":{s}}}"#)).map(|c| c.style.shadow_color)
    };
    assert_eq!(shadow("[0e999999999999,0,0,1]"), Ok(Some(-16777216)));
    assert_eq!(shadow("[1e9999,0,0,1]"), Ok(Some(-65536)));
    assert_eq!(shadow("-7.9"), Ok(Some(-7)));
    err(
        r#"{"text":"x","shadow_color":0e10000}"#,
        "Number has unsupported scale",
    );
}

/// Int fields read `LazilyParsedNumber.intValue`: BigDecimal truncation keeping the low 32 bits.
#[test]
fn json_int_fields_wrap_like_big_decimal() {
    let page = |p: &str| {
        decode(&format!(
            r#"{{"text":"u","click_event":{{"page":{p},"action":"change_page"}}}}"#
        ))
    };
    err(
        r#"{"text":"u","click_event":{"page":3000000000.5,"action":"change_page"}}"#,
        "Value must be positive: -1294967296",
    );
    err(
        r#"{"text":"u","click_event":{"page":1e400,"action":"change_page"}}"#,
        "Value must be positive: 0",
    );
    for (p, v) in [
        ("1e20", 1661992960),
        ("-3000000000.5e0", 1294967296),
        ("-2147483649", 2147483647),
        ("12345678901234567890123", 1900168395),
        ("1.9e1", 19),
    ] {
        let c = page(p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_eq!(
            c.style.click_event,
            Some(lux_core::chat::ClickEvent::ChangePage(v)),
            "{p}"
        );
    }
    err(
        r#"{"text":"h","hover_event":{"action":"show_item","id":"a:b","count":1e400}}"#,
        "Value must be within range [1;99]: 0",
    );
    let c = decode(r#"{"text":"h","hover_event":{"action":"show_entity","id":"pig","uuid":[1e20,1.5,-3000000000.5,3]}}"#).unwrap();
    let Some(lux_core::chat::HoverEvent::ShowEntity { uuid, .. }) = c.style.hover_event else {
        panic!()
    };
    assert_eq!(
        lux_core::uuid_util::uuid_to_int_array(uuid),
        [1661992960, 1, 1294967296, 3]
    );
}

#[test]
fn json_payload_zeros_are_positive() {
    let c = decode(r#"{"text":"u","click_event":{"action":"custom","id":"a:b","payload":[-1e-400,4.9e-400,-4.9e-324,-0.0e1,1.50]}}"#).unwrap();
    let Some(lux_core::chat::ClickEvent::Custom {
        payload: Some(Tag::List(l)),
        ..
    }) = c.style.click_event
    else {
        panic!()
    };
    let bits: Vec<_> =
        l.0.iter()
            .map(|t| match t {
                Tag::Float(f) => format!("f{:x}", f.to_bits()),
                Tag::Double(d) => format!("d{:x}", d.to_bits()),
                t => format!("{t:?}"),
            })
            .collect();
    assert_eq!(
        bits,
        [
            "f0",
            "f0",
            format!("d{:x}", (-4.9e-324f64).to_bits()).as_str(),
            "Byte(0)",
            "f3fc00000"
        ]
    );
}

#[test]
fn fuzzy_decoding_is_bounded() {
    let mut s = String::from(r#"{"x":1}"#);
    for _ in 0..30 {
        s = format!(r#"{{"selector":"@a","nbt":"a","separator":{s}}}"#);
    }
    let v = parse(&s);
    let t = std::time::Instant::now();
    assert!(from_json(&v).is_err());
    // rejected, not hung; debug builds are several times slower
    let limit = if cfg!(debug_assertions) { 20 } else { 2 };
    assert!(t.elapsed().as_secs() < limit, "took {:?}", t.elapsed());
}

/// `(input, vanilla result)`: `ERR <message>` or the re-encoded JSON. From the JVM.
fn vectors<A: AsRef<str>, B: AsRef<str>>(cases: &[(A, B)]) {
    for (input, want) in cases {
        let (input, want) = (input.as_ref(), want.as_ref());
        let got = match decode(input) {
            Ok(c) => to_json(&c).unwrap().to_string(),
            Err(e) => format!("ERR {e}"),
        };
        assert_eq!(got, want, "{input}");
    }
}

#[test]
fn json_nulls_in_arrays_are_rejected() {
    vectors(&[
        (
            r#"{"text":"x","extra":[null]}"#,
            "ERR Failed to parse either. First: Failed to parse either. First: Not a string: null; Second: Not a json array: null; Second: Not a JSON object: null; List must have contents",
        ),
        (
            r#"{"translate":"k","with":[null]}"#,
            r#"ERR Failed to parse either. First: Failed to parse either. First: Not a string: {"translate":"k","with":[null]}; Second: Not a json array: {"translate":"k","with":[null]}; Second: No matching codec found"#,
        ),
        (
            r#"{"type":"translatable","translate":"k","with":[1,null]}"#,
            "ERR Failed to parse either. First: This value needs to be parsed as component; Second: Failed to parse either. First: Failed to parse either. First: Not a string: null; Second: Not a json array: null; Second: Not a JSON object: null",
        ),
        // a null object member is just absent
        (r#"{"text":"x","y":null}"#, r#""x""#),
        (r#"{"text":"a","shadow_color":null}"#, r#""a""#),
        // but nested in opaque NBT (custom payloads, item patches) it throws
        (
            r#"{"text":"a","click_event":{"action":"custom","id":"a:b","payload":{"x":{"y":null}}}}"#,
            NPE,
        ),
        // deviation: vanilla says "Not a number: null missed input: ..." here
        (
            r#"{"text":"a","hover_event":{"action":"show_item","id":"minecraft:stone","components":{"minecraft:damage":null}}}"#,
            NPE,
        ),
    ]);
}

const NPE: &str = r#"ERR java.lang.NullPointerException: Cannot invoke "com.google.gson.JsonElement.getAsJsonPrimitive()" because "input" is null"#;

#[test]
fn deviations_are_pinned() {
    vectors(&[
        // inline dialogs are not validated (vanilla rejects `{}`)
        (
            r#"{"text":"a","click_event":{"action":"show_dialog","dialog":{}}}"#,
            r#"{"text":"a","click_event":{"dialog":{},"action":"show_dialog"}}"#,
        ),
        // fullwidth digits are read in UUID strings, other Unicode digits are not
        (
            r#"{"text":"a","hover_event":{"action":"show_entity","id":"minecraft:pig","uuid":"１-2-3-4-ａ"}}"#,
            r#"{"text":"a","hover_event":{"id":"minecraft:pig","uuid":[1,131075,262144,10],"action":"show_entity"}}"#,
        ),
        (
            r#"{"text":"a","hover_event":{"action":"show_entity","id":"minecraft:pig","uuid":"١-2-3-4-5"}}"#,
            r#"ERR Failed to parse either. First: Not a json array: "١-2-3-4-5"; Second: Invalid UUID ١-2-3-4-5: Error at index 0 in: "١""#,
        ),
    ]);
    // NBT uuids get JsonOps texts (NbtOps says "Not a list")
    let hover = compound([
        ("action", s("show_entity")),
        ("id", s("minecraft:pig")),
        ("uuid", Tag::Int(5)),
    ]);
    assert_eq!(
        from_nbt(&compound([("text", s("a")), ("hover_event", hover)])).unwrap_err(),
        "Failed to parse either. First: Not a json array: 5; Second: Not a string: 5"
    );
}

#[test]
fn deep_plain_separators_decode() {
    let mut sep = Tag::List(ListTag(vec![Tag::Int(5)]));
    for _ in 0..508 {
        sep = Tag::List(ListTag(vec![sep]));
    }
    let t = compound([("nbt", s("a")), ("entity", s("@s")), ("separator", sep)]);
    from_nbt(&t).unwrap();
    // built directly: serde_json's parser stops at depth 128, Gson's stops at 255
    let mut j = json!([5]);
    for _ in 0..249 {
        j = json!([j]);
    }
    from_json(&json!({"nbt": "a", "entity": "@s", "separator": j})).unwrap();
}

#[test]
fn list_and_either_texts_match_vanilla() {
    vectors(&[
        (
            r#"{"type":"translatable","translate":"k","with":1}"#,
            "ERR Not a json array: 1",
        ),
        (
            r#"["b",1]"#,
            "ERR Failed to parse either. First: Failed to parse either. First: Not a string: 1; Second: Not a json array: 1; Second: Not a JSON object: 1",
        ),
        (
            r#"{"type":"text","text":1}"#,
            r#"ERR Failed to parse either. First: Failed to parse either. First: Not a string: {"type":"text","text":1}; Second: Not a json array: {"type":"text","text":1}; Second: Not a string: 1"#,
        ),
    ]);
}

#[test]
fn uuid_strings_parse_like_java() {
    let input = |u: &str| {
        format!(
            r#"{{"text":"a","hover_event":{{"action":"show_entity","id":"pig","uuid":"{u}"}}}}"#
        )
    };
    let ok = |u: &str, ints: &str| {
        let out = format!(
            r#"{{"text":"a","hover_event":{{"id":"minecraft:pig","uuid":{ints},"action":"show_entity"}}}}"#
        );
        (input(u), out)
    };
    let bad = |u: &str, e: &str| {
        let out = format!(
            r#"ERR Failed to parse either. First: Not a json array: "{u}"; Second: Invalid UUID {u}: {e}"#
        );
        (input(u), out)
    };
    vectors(&[
        ok("+1-2-3-4-5", "[1,131075,262144,5]"),
        ok("1-+2-3-4-5", "[1,131075,262144,5]"),
        ok("00000000000000000-2-3-4-5", "[0,131075,262144,5]"),
        ok("1-2-3-4-7fffffffffffffff", "[1,131075,327679,-1]"),
        bad(
            "0-0-0-0-00000000000g",
            r#"Error at index 11 in: "00000000000g""#,
        ),
        bad(
            "0000000000000000000000000000000000000",
            "UUID string too large",
        ),
        bad("1--3-4-5", r#"For input string: "" under radix 16"#),
        bad("1-2-3-4", "Invalid UUID string: 1-2-3-4"),
        bad("1-2-3-4-5-6", "Invalid UUID string: 1-2-3-4-5-6"),
        bad(
            "1-2-3-4-12345678901234567",
            r#"Error at index 16 in: "12345678901234567""#,
        ),
        bad(
            "1-2-3-4-8000000000000000",
            r#"Error at index 15 in: "8000000000000000""#,
        ),
        bad("1-2-3-4-0x5", r#"Error at index 1 in: "0x5""#),
        bad("+-2-3-4-5", r#"Error at index 1 in: "+""#),
        bad(
            "a-b-c-d-\u{e9}\u{e9}",
            "Error at index 0 in: \"\u{e9}\u{e9}\"",
        ),
        bad("", "Invalid UUID string: "),
    ]);
}

#[test]
fn argb_texts_match_vanilla() {
    let c = |v: &str| format!(r#"{{"text":"a","shadow_color":{v}}}"#);
    vectors(&[
        (
            c(r#""x""#),
            r#"ERR Failed to parse either. First: Not a number: "x"; Second: Not a json array: "x""#,
        ),
        (
            c("[1,2]"),
            "ERR Failed to parse either. First: Not a number: [1,2]; Second: Input is not a list of 4 elements",
        ),
        (c("[1,2,3,4,5]"), "ERR Input is not a list of 4 elements"),
        (
            c(r#"[1,2,3,"x"]"#),
            r#"ERR Failed to parse either. First: Not a number: [1,2,3,"x"]; Second: Not a number: "x"; Input is not a list of 4 elements"#,
        ),
        (
            c(r#"[1,2,3,4,"x",6]"#),
            r#"ERR Not a number: "x"; Input is not a list of 4 elements"#,
        ),
        (
            c("[]"),
            "ERR Failed to parse either. First: Not a number: []; Second: Input is not a list of 4 elements",
        ),
    ]);
}

#[test]
fn player_profiles_validate_and_normalize() {
    let p = |v: &str| format!(r#"{{"type":"object","object":"player","player":{v}}}"#);
    let ok = |v: &str| format!(r#"{{"player":{v}}}"#);
    let long = format!("[{}]", vec![r#"{"name":"a","value":"v"}"#; 17].join(","));
    let either = |v: &str, second: &str| {
        format!(
            "ERR Failed to parse either. First: Failed to parse either. First: Not a string: {0}; Second: Not a json array: {0}; Second: {second}",
            p(v)
        )
    };
    vectors(&[
        (
            p(
                r#"{"properties":{"b":["x"],"a":["y","z"]},"name":"z","id":[0,0,0,1],"model":"slim","elytra":"e","cape":"c","texture":"t"}"#,
            ),
            ok(
                r#"{"id":[0,0,0,1],"name":"z","properties":[{"name":"b","value":"x"},{"name":"a","value":"y"},{"name":"a","value":"z"}],"texture":"minecraft:t","cape":"minecraft:c","elytra":"minecraft:e","model":"slim"}"#,
            ),
        ),
        (
            p(r#"{"properties":[{"name":"b","value":"v"},{"name":"a","value":"w"},{"name":"b","value":"u"}]}"#),
            ok(r#"{"properties":[{"name":"b","value":"v"},{"name":"b","value":"u"},{"name":"a","value":"w"}]}"#),
        ),
        (
            p(r#"{"properties":[{"signature":"s","value":"v","name":"a","x":1}]}"#),
            ok(r#"{"properties":[{"name":"a","value":"v","signature":"s"}]}"#),
        ),
        (p(r#"{"x":5,"properties":[]}"#), ok("{}")),
        (
            p(r#"{"name":"ab","x":5,"texture":"a:b"}"#),
            ok(r#"{"name":"ab","texture":"a:b"}"#),
        ),
        (p(r#""ab""#), ok(r#"{"name":"ab"}"#)),
        (
            p(&format!(r#"{{"id":[1,2,3,4],"name":"ab","properties":{long}}}"#)),
            "ERR List is too long: 17, expected range [0-16]; List is too long: 17, expected range [0-16]".into(),
        ),
        (
            p(r#"{"id":[1,2,3,4],"name":"ab","properties":5}"#),
            "ERR Failed to parse either. First: Not a JSON object: 5; Second: Not a json array: 5; Failed to parse either. First: Not a JSON object: 5; Second: Not a json array: 5".into(),
        ),
        (
            p(r#"{"id":[1,2,3,4,5],"name":"ab","properties":{"a":"x"}}"#),
            r#"ERR Not a json array: "x" missed input: {"a":"x"}; Input is not a list of 4 ints; Not a json array: "x" missed input: {"a":"x"}; Input is not a list of 4 ints"#.into(),
        ),
        (
            p(r#"{"texture":5,"model":"nope"}"#),
            "ERR Unknown element name:nope; Not a string: 5".into(),
        ),
        (
            p(r#"{"texture":"a:b","cape":"Q"}"#),
            "ERR Not a valid resource location: Q Non [a-z0-9/._-] character in path of location: minecraft:Q".into(),
        ),
        (
            p("5"),
            either("5", "Failed to parse either. First: Not a JSON object: 5; Second: Not a string: 5"),
        ),
        (
            p(r#""a b""#),
            either(
                r#""a b""#,
                r#"Failed to parse either. First: Not a JSON object: "a b"; Second: Player name contained disallowed characters: 'a b'"#,
            ),
        ),
        (
            p(r#""aaaaaaaaaaaaaaaaa""#),
            either(
                r#""aaaaaaaaaaaaaaaaa""#,
                r#"Failed to parse either. First: Not a JSON object: "aaaaaaaaaaaaaaaaa"; Second: String "aaaaaaaaaaaaaaaaa" is too long: 17, expected range [0-16]"#,
            ),
        ),
    ]);
}

#[test]
fn unknown_event_action_message() {
    assert_eq!(
        decode(r#"{"text":"u","click_event":{"action":"nope"}}"#).unwrap_err(),
        "Unknown element name:nope"
    );
    assert_eq!(
        decode(r#"{"text":"u","hover_event":{"action":"nope"}}"#).unwrap_err(),
        "Unknown element name:nope"
    );
}

#[test]
fn custom_payload_numbers_print_like_gson() {
    let payload = |c: &Component| to_json(c).unwrap()["click_event"]["payload"].to_string();
    let mut tag = CompoundTag::new();
    tag.insert("d", Tag::Double(1e20));
    tag.insert("f", Tag::Float(1.5e-7));
    tag.insert("n", Tag::Double(-0.0));
    let t = compound([
        ("text", s("u")),
        (
            "click_event",
            compound([
                ("action", s("custom")),
                ("id", s("my:id")),
                ("payload", Tag::Compound(tag)),
            ]),
        ),
    ]);
    let c = from_nbt(&t).unwrap();
    assert_eq!(payload(&c), r#"{"d":1.0E20,"f":1.5E-7,"n":-0.0}"#);
}

#[test]
fn open_url_uses_java_uri_syntax() {
    let url = |u: &str| {
        let v = json!({"text": "u", "click_event": {"action": "open_url", "url": u}});
        from_json(&v).map(|_| ())
    };
    for (u, msg) in [
        (
            "https://a b",
            "Illegal character in authority at index 9: https://a b",
        ),
        (
            "https://ex.com/%zz",
            "Malformed escape pair at index 15: https://ex.com/%zz",
        ),
        (
            "https://a.com/p?q#f g",
            "Illegal character in fragment at index 19: https://a.com/p?q#f g",
        ),
        (
            "ftp://a.com",
            "Unsupported protocol in URI: ftp://a.com: ftp://a.com",
        ),
        ("a.com", "Missing protocol in URI: a.com: a.com"),
        ("https:", "Expected scheme-specific part at index 6: https:"),
        ("https://", "Expected authority at index 8: https://"),
        (
            "https://[1:2]/",
            "IPv6 address too short at index 9: https://[1:2]/",
        ),
        (
            "1https://x",
            "Illegal character in scheme name at index 0: 1https://x",
        ),
        ("https://[::1%]/", "scope id expected: https://[::1%]/"),
        // the JDK trims the echoed input and collapses space runs
        (
            " https://a",
            "Illegal character in scheme name at index 0: https://a",
        ),
        (
            "https://a  b ",
            "Illegal character in authority at index 9: https://a b",
        ),
        ("  a.com", "Illegal character in path at index 0: a.com"),
    ] {
        assert_eq!(url(u), Err(msg.to_owned()), "{u}");
    }
    for u in [
        "https://[::1]:80/x",
        "https://-a.com/",
        "https://a.com:x/",
        "https://1.2.3.400/",
        "https://a_b.com/",
        "https://user@host:8080/é",
        "https:opaque",
        "https://a.com:99999999999/",
        "https://[::1%eth0]/",
        "https://a.1com/",
        "HTTP://A.COM",
    ] {
        assert_eq!(url(u), Ok(()), "{u}");
    }
}

#[test]
fn json_nan_and_infinity_print_like_gson() {
    let mut tag = CompoundTag::new();
    tag.insert("d", Tag::Double(f64::NAN));
    tag.insert("f", Tag::Float(f32::NEG_INFINITY));
    let t = compound([
        ("text", s("u")),
        (
            "click_event",
            compound([
                ("action", s("custom")),
                ("id", s("my:id")),
                ("payload", Tag::Compound(tag)),
            ]),
        ),
    ]);
    let json = to_json(&from_nbt(&t).unwrap()).unwrap();
    assert_eq!(
        json["click_event"]["payload"].to_string(),
        r#"{"d":NaN,"f":-Infinity}"#
    );
}

/// Every record field and list element is decoded; the first thrown error wins, else the
/// first error. Each case was checked against the vanilla codec.
#[test]
fn thrown_errors_win_over_earlier_errors() {
    let scale = |n: &str| format!("Number has unsupported scale: {n}e+10000");
    for (input, n) in [
        // A component argument is converted whole first (`ExtraCodecs.JAVA`).
        (
            r#"{"translate":"x","with":[{"text":"b","x":1e10000}]}"#,
            "1",
        ),
        (r#"{"translate":"x","with":[{"text":"b"},[1e10000]]}"#, "1"),
        (
            r#"{"translate":"x","with":[{"text":"b","shadow_color":[0.5,1e10000,0.5,0.5]}]}"#,
            "1",
        ),
        (
            r#"{"translate":"x","with":[[1e10000],{"text":"b","shadow_color":6e10000}]}"#,
            "1",
        ),
        // An earlier plain error does not hide a later throw.
        (r#"{"keybind":"k","translate":5,"with":[1e10000]}"#, "1"),
        (
            r#"{"nbt":"a","entity":"@s","separator":["x",5,{"text":"b","shadow_color":1e10000}]}"#,
            "1",
        ),
        (
            r#"{"nbt":"a","separator":{"text":"b","shadow_color":1e10000}}"#,
            "1",
        ),
        (
            r#"{"text":"a","extra":[5,{"text":"b","shadow_color":1e10000}]}"#,
            "1",
        ),
        (r#"{"text":5,"shadow_color":1e10000}"#, "1"),
        (r#"{"text":"a","color":"nope","shadow_color":1e10000}"#, "1"),
        (r#"{"text":"a","shadow_color":1e10000,"color":"nope"}"#, "1"),
        (
            r#"{"text":"a","color":"nope","click_event":{"action":"change_page","page":1e10000}}"#,
            "1",
        ),
        (
            r#"{"text":"a","click_event":{"action":"change_page","page":1e10000},"color":"nope"}"#,
            "1",
        ),
        (
            r#"{"text":"a","click_event":{"action":"custom","id":"!!","payload":1e10000}}"#,
            "1",
        ),
        (
            r#"{"text":"a","hover_event":{"action":"show_entity","id":"!!","uuid":[1,2,3,1e10000]}}"#,
            "1",
        ),
        (
            r#"{"text":"a","hover_event":{"action":"show_entity","id":5,"uuid":[1,2],"name":{"text":"b","shadow_color":1e10000}}}"#,
            "1",
        ),
        (
            r#"{"text":"a","hover_event":{"action":"show_item","id":"!!","count":8e10000}}"#,
            "8",
        ),
        (
            r#"{"object":"atlas","sprite":"!!","fallback":{"text":"b","shadow_color":6e10000}}"#,
            "6",
        ),
        // Among several throws, the codec's field order decides, not the key order.
        (r#"{"text":"a","shadow_color":2e10000,"bold":1e10000}"#, "2"),
        (
            r#"{"text":"a","extra":[{"text":"b","shadow_color":2e10000},{"text":"c","shadow_color":3e10000}]}"#,
            "2",
        ),
        (
            r#"{"text":"a","click_event":{"action":"change_page","page":3e10000},"shadow_color":2e10000}"#,
            "2",
        ),
        (
            r#"{"text":"a","hover_event":{"action":"show_text","value":4e10000},"click_event":{"action":"change_page","page":3e10000}}"#,
            "3",
        ),
        (
            r#"{"translate":"x","with":[5e10000],"extra":[6e10000],"shadow_color":7e10000}"#,
            "5",
        ),
        // A number where a component goes is rejected unconverted.
        (
            r#"{"text":"a","extra":[6e10000],"shadow_color":7e10000}"#,
            "7",
        ),
        (
            r#"{"selector":"@s","separator":6e10000,"shadow_color":7e10000}"#,
            "7",
        ),
        (
            r#"{"text":"a","hover_event":{"action":"show_entity","id":"x:y","uuid":[1,2,3,8e10000],"name":6e10000}}"#,
            "8",
        ),
    ] {
        err(input, &scale(n));
    }
}

#[test]
/// Record fields and list elements keep every message, the latest first (JVM-verified).
fn errors_join_like_dfu() {
    for (input, msg) in [
        (
            r#"{"text":"a","color":"nope","bold":3}"#,
            "Not a boolean: 3; Invalid color name: nope",
        ),
        (
            r#"{"text":"a","italic":5,"bold":3,"font":7}"#,
            "Not a string: 7; Not a boolean: 5; Not a boolean: 3",
        ),
        (
            r#"{"text":"a","color":"c1","bold":3,"italic":4,"underlined":5,"strikethrough":6,"obfuscated":7,"insertion":8,"font":9}"#,
            "Not a string: 9; Not a string: 8; Not a boolean: 7; Not a boolean: 6; \
             Not a boolean: 5; Not a boolean: 4; Not a boolean: 3; Invalid color name: c1",
        ),
        (
            r#"[{"text":"a","bold":3},{"text":"b","bold":4}]"#,
            "Not a boolean: 4; Not a boolean: 3",
        ),
        (
            r#"{"text":"a","extra":[{"text":"b","bold":3},{"text":"c","bold":4},{"text":"d","bold":5}]}"#,
            "Not a boolean: 5; Not a boolean: 4; Not a boolean: 3",
        ),
        (
            r#"{"text":"a","extra":[{"text":"b","bold":3}],"bold":4}"#,
            "Not a boolean: 4; Not a boolean: 3",
        ),
        (
            r#"{"translate":"x","fallback":5,"bold":4}"#,
            "Not a boolean: 4",
        ),
        (
            r#"{"text":"a","hover_event":{"action":"show_item","id":"!!","count":0}}"#,
            "Value must be within range [1;99]: 0; Not a valid resource location: !!",
        ),
    ] {
        let e = decode(input).expect_err(input);
        assert!(e.starts_with(msg), "{input}: got `{e}`, want `{msg}`");
    }
}

#[test]
fn plain_errors_stay_plain() {
    for (input, msg) in [
        // An int stream checks every element's type before converting any.
        (
            r#"{"text":"a","hover_event":{"action":"show_entity","id":"x:y","uuid":["x",8e10000]}}"#,
            "Some elements are not ints",
        ),
        (
            r#"{"text":"a","shadow_color":[1e10000,"x",1,1]}"#,
            "Not a number",
        ),
    ] {
        let e = decode(input).expect_err(input);
        assert!(!e.contains("unsupported scale"), "{input}: thrown `{e}`");
        assert!(e.contains(msg), "{input}: got `{e}`, want `{msg}`");
    }
}

/// JVM output of `ComponentSerialization.CODEC.parse(JsonOps)` for hover events.
#[test]
fn hover_errors_match_vanilla() {
    let x = "Unknown registry key in ResourceKey[minecraft:root / minecraft:entity_type]: x:y";
    let hover = |h: &str| format!(r#"{{"text":"a","hover_event":{{{h}}}}}"#);
    for (h, msg) in [
        (
            r#""action":"show_entity","id":"!!","uuid":5,"name":{"text":"n","bold":3}"#,
            "Not a boolean: 3; Failed to parse either. First: Not a json array: 5; Second: Not a string: 5; \
             Not a valid resource location: !! Non [a-z0-9/._-] character in path of location: minecraft:!!"
                .to_owned(),
        ),
        (
            r#""action":"show_entity","id":"x:y","uuid":"zz""#,
            format!("Failed to parse either. First: Not a json array: \"zz\"; Second: Invalid UUID zz: Invalid UUID string: zz; {x}"),
        ),
        (
            r#""action":"show_entity","id":"x:y","uuid":[1,2,3]"#,
            format!("Failed to parse either. First: Input is not a list of 4 ints; Second: Not a string: [1,2,3]; {x}"),
        ),
        (
            r#""action":"show_entity","id":"x:y","uuid":["a",2,3,4]"#,
            format!("Failed to parse either. First: Some elements are not ints: [\"a\",2,3,4]; Second: Not a string: [\"a\",2,3,4]; {x}"),
        ),
        (
            r#""action":"show_entity","id":"x:y","uuid":{"a":1}"#,
            format!("Failed to parse either. First: Not a json array: {{\"a\":1}}; Second: Not a string: {{\"a\":1}}; {x}"),
        ),
        (
            r#""action":"show_entity","id":"pig","uuid":[1,2,3,4,5]"#,
            "Input is not a list of 4 ints".to_owned(),
        ),
        (
            r#""action":"show_entity","uuid":[1,2,3,4]"#,
            r#"No key id in MapLike[{"action":"show_entity","uuid":[1,2,3,4]}]"#.to_owned(),
        ),
        (
            r#""action":"show_entity","id":"x:y","uuid":[1,2,3,4],"name":5"#,
            format!("Failed to parse either. First: Failed to parse either. First: Not a string: 5; Second: Not a json array: 5; Second: Not a JSON object: 5; {x}"),
        ),
        (
            r#""action":"show_entity","id":"x:y","uuid":[1,2,3,4],"name":[]"#,
            format!("Failed to parse either. First: Failed to parse either. First: Not a string: []; Second: List must have contents; Second: Not a JSON object: []; {x}"),
        ),
        (
            r#""action":"show_item","id":"x:y""#,
            "Unknown registry key in ResourceKey[minecraft:root / minecraft:item]: x:y".to_owned(),
        ),
        (r#""action":"show_item","id":"air""#, "Item must not be minecraft:air".to_owned()),
    ] {
        let input = hover(h);
        assert_eq!(decode(&input).expect_err(&input), msg, "{input}");
    }
    assert!(
        decode(&hover(
            r#""action":"show_entity","id":"pig","uuid":[1.5,2,3,4]"#
        ))
        .is_ok()
    );
}
