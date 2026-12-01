use lux_codec::codec::{Codec, FieldOf, IntCodec, ListCodec, StringCodec};
use lux_codec::extra_codecs::{IntRangeCodec, NonEmptyStringCodec, UuidIntArrayCodec};
use lux_codec::{
    DataResult, DynamicOps, JsonOps, MapRegistryLookup, NbtOps, RegistryOps, lenient_json, snbt,
};
use lux_nbt::{CompoundTag, ListTag, Tag};
use proptest::prelude::*;

#[test]
fn data_result_combines_errors_with_semicolon_space() {
    let a: DataResult<i32> = DataResult::partial(1, "first issue");
    let b: DataResult<i32> = DataResult::error("second issue");
    let c = a.apply2(b, |x, y| x + y);
    assert_eq!(c.result(), Err("first issue; second issue".into()));

    let p1 = DataResult::partial(10, "warn a");
    let p2 = DataResult::partial(20, "warn b");
    let p3 = p1.apply2(p2, |x, y| x + y);
    assert_eq!(p3.clone().result_or_partial(), Ok(30));
    assert_eq!(p3.result(), Err("warn a; warn b".into()));
}

#[test]
fn json_ops_to_nbt_ops_narrows_numbers_and_roundtrips() {
    let raw = r#"{
        // comment in lenient JSON
        unquoted_key: 'single quoted',
        tiny: 42,
        integral_decimal: 120.0,
        sci: 1e3,
        pi: 3.141592653589793,
        mixed: [1, "hello", true,],
        nested: { deep: -100000, },
    }"#;
    let jv = lenient_json::parse_str(raw).unwrap();
    let tag = JsonOps::INSTANCE
        .convert_to(&NbtOps::INSTANCE, &jv)
        .unwrap_tag();
    let Tag::Compound(c) = &tag else {
        panic!("expected compound");
    };
    assert_eq!(
        c.get("unquoted_key"),
        Some(&Tag::String("single quoted".into()))
    );
    assert_eq!(c.get("tiny"), Some(&Tag::Byte(42)));
    assert_eq!(c.get("integral_decimal"), Some(&Tag::Byte(120)));
    assert_eq!(c.get("sci"), Some(&Tag::Short(1000)));
    assert_eq!(
        c.get("nested"),
        Some(&Tag::Compound({
            let mut m = CompoundTag::new();
            m.insert("deep", Tag::Int(-100000));
            m
        }))
    );
    // Back through NbtOps -> JsonOps preserves values semantically
    let back = NbtOps::INSTANCE
        .convert_to(&JsonOps::INSTANCE, &tag)
        .result()
        .unwrap();
    assert_eq!(back["unquoted_key"], "single quoted");
    assert_eq!(back["tiny"].as_i64(), Some(42));
}

trait UnwrapTag {
    fn unwrap_tag(self) -> Tag;
}
impl UnwrapTag for DataResult<Tag> {
    fn unwrap_tag(self) -> Tag {
        self.result().unwrap()
    }
}

#[test]
fn snbt_parse_and_format_all_types() {
    let input = r#"{flag:true, byte:-5b, short:300s, int:123456, long:9876543210L, float:1.5f, dbl:2.25d, bytes:[B;1b,2b], ints:[I;10,20], longs:[L;100L,-200L], mixed:[1,"two",{k:3}], escaped:"line1\n\"quoted\""}"#;
    let parsed = snbt::parse_compound(input).unwrap();
    let formatted = snbt::format_compound(&parsed);
    let reparsed = snbt::parse_compound(&formatted).unwrap();
    assert_eq!(parsed, reparsed);
}

#[test]
fn codecs_extra_codecs_and_registry_ops() {
    let list_c = ListCodec::new(IntCodec);
    let encoded = list_c
        .encode_start(&NbtOps::INSTANCE, &vec![1, 2, 3])
        .result()
        .unwrap();
    assert_eq!(encoded, Tag::IntArray(vec![1, 2, 3]));
    assert_eq!(
        list_c.decode(&NbtOps::INSTANCE, &encoded).result(),
        Ok(vec![1, 2, 3])
    );

    assert!(
        NonEmptyStringCodec
            .decode(&JsonOps::INSTANCE, &serde_json::json!(""))
            .is_err()
    );
    assert!(
        IntRangeCodec::POSITIVE
            .decode(&JsonOps::INSTANCE, &serde_json::json!(0))
            .is_err()
    );
    assert_eq!(
        IntRangeCodec::POSITIVE
            .decode(&JsonOps::INSTANCE, &serde_json::json!(7))
            .result(),
        Ok(7)
    );

    let uuid_arr = UuidIntArrayCodec
        .decode(&NbtOps::INSTANCE, &Tag::IntArray(vec![1, 2, 3, 4]))
        .result()
        .unwrap();
    assert_eq!(uuid_arr, [1, 2, 3, 4]);

    let f_req = FieldOf::required("name", StringCodec);
    let f_opt = FieldOf::optional("count", IntCodec, 1);
    let m = serde_json::json!({ "name": "steve" });
    assert_eq!(
        f_req.decode(&JsonOps::INSTANCE, &m).result().unwrap(),
        "steve"
    );
    assert_eq!(f_opt.decode(&JsonOps::INSTANCE, &m).result().unwrap(), 1);

    let mut lookup = MapRegistryLookup::default();
    lookup.insert_registry("minecraft:worldgen/biome", vec!["minecraft:plains".into()]);
    let rops = RegistryOps::create(&JsonOps::INSTANCE, Some(&lookup));
    assert!(
        rops.lookup
            .unwrap()
            .contains("minecraft:worldgen/biome", "minecraft:plains")
    );
}

#[test]
fn vanilla_generated_data_files_convert_cleanly_through_json_ops_when_present() {
    let dir = std::path::Path::new(r"D:\Projects\mc-reference\vanilla\generated\data\minecraft");
    if !dir.is_dir() {
        return;
    }
    let mut stack = vec![dir.to_path_buf()];
    let mut checked = 0usize;
    while let Some(cur) = stack.pop() {
        for entry in std::fs::read_dir(&cur).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|e| e == "json") {
                let text = std::fs::read_to_string(&p).unwrap();
                let jv = lenient_json::parse_str(&text)
                    .unwrap_or_else(|e| panic!("failed parsing {}: {e}", p.display()));
                let tag = JsonOps::INSTANCE
                    .convert_to(&NbtOps::INSTANCE, &jv)
                    .result()
                    .unwrap_or_else(|e| panic!("failed JsonOps->NbtOps {}: {e}", p.display()));
                assert!(!matches!(tag, Tag::End), "empty tag for {}", p.display());
                checked += 1;
            }
        }
    }
    assert!(
        checked > 5000,
        "expected thousands of vanilla data JSONs, got {checked}"
    );
}

proptest! {
    #[test]
    fn snbt_scalars_and_simple_compounds_roundtrip(a in any::<i32>(), b in any::<i8>(), s in "[a-zA-Z0-9_ ]{0,24}") {
        let mut c = CompoundTag::new();
        c.insert("a", Tag::Int(a));
        c.insert("b", Tag::Byte(b));
        c.insert("s", Tag::String(s.clone().into()));
        let text = snbt::format_compound(&c);
        let parsed = snbt::parse_compound(&text).unwrap();
        prop_assert_eq!(parsed, c);
        let _ = ListTag::new();
    }
}
