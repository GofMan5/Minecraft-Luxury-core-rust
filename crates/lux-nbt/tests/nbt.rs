use std::io::Read;

use flate2::read::MultiGzDecoder;
use lux_jcompat::JavaString;
use lux_nbt::{CompoundTag, ListTag, NbtAccounter, NbtError, Tag, io, read_network, write_network};
use proptest::prelude::*;

fn net(tag: &Tag) -> Vec<u8> {
    let mut v = Vec::new();
    write_network(tag, &mut v).unwrap();
    v
}

fn read_net(bytes: &[u8], acc: &mut NbtAccounter) -> Result<Tag, NbtError> {
    read_network(&mut &bytes[..], acc)
}

// ------------------------------------------------------------ known vectors

#[test]
fn scalar_vectors() {
    assert_eq!(net(&Tag::End), [0]);
    assert_eq!(net(&Tag::Byte(-1)), [1, 0xFF]);
    assert_eq!(net(&Tag::Short(0x0102)), [2, 1, 2]);
    assert_eq!(net(&Tag::Int(1)), [3, 0, 0, 0, 1]);
    assert_eq!(
        net(&Tag::Long(-2)),
        [4, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE]
    );
    assert_eq!(net(&Tag::Float(1.0)), [5, 0x3F, 0x80, 0, 0]);
    assert_eq!(net(&Tag::Double(1.0)), [6, 0x3F, 0xF0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(net(&Tag::ByteArray(vec![1, -1])), [7, 0, 0, 0, 2, 1, 0xFF]);
    assert_eq!(net(&Tag::String("\0".into())), [8, 0, 2, 0xC0, 0x80]);
    assert_eq!(net(&Tag::IntArray(vec![1])), [11, 0, 0, 0, 1, 0, 0, 0, 1]);
    assert_eq!(
        net(&Tag::LongArray(vec![1])),
        [12, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1]
    );
    assert_eq!(net(&CompoundTag::new().into()), [10, 0]);
    assert_eq!(net(&ListTag::new().into()), [9, 0, 0, 0, 0, 0]);
}

#[test]
fn homogeneous_list() {
    let l: ListTag = vec![Tag::Int(1), Tag::Int(2)].into();
    assert_eq!(net(&l.into()), [9, 3, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 2]);
}

#[test]
fn mixed_list_is_wrapped_and_unwrapped() {
    let l: ListTag = vec![Tag::Int(1), Tag::String("a".into())].into();
    let bytes = net(&l.clone().into());
    #[rustfmt::skip]
    let expect = [
        9, 10, 0, 0, 0, 2,
        3, 0, 0, 0, 0, 0, 1, 0,
        8, 0, 0, 0, 1, b'a', 0,
    ];
    assert_eq!(bytes, expect);
    assert_eq!(
        read_net(&bytes, &mut NbtAccounter::unlimited_heap()).unwrap(),
        Tag::List(l)
    );
}

#[test]
fn wrapper_compound_in_list_is_rewrapped() {
    let inner: CompoundTag = [("", Tag::Int(5))].into_iter().collect();
    let l: ListTag = vec![Tag::Compound(inner)].into();
    let bytes = net(&l.clone().into());
    #[rustfmt::skip]
    assert_eq!(bytes, [
        9, 10, 0, 0, 0, 1,
        10, 0, 0, 3, 0, 0, 0, 0, 0, 5, 0, 0,
    ]);
    assert_eq!(
        read_net(&bytes, &mut NbtAccounter::unlimited_heap()).unwrap(),
        Tag::List(l)
    );
}

#[test]
fn compound_with_plain_compounds_in_list_written_as_is() {
    let c: CompoundTag = [("a", Tag::Byte(1))].into_iter().collect();
    let l: ListTag = vec![Tag::Compound(c)].into();
    assert_eq!(net(&l.into()), [9, 10, 0, 0, 0, 1, 1, 0, 1, b'a', 1, 0]);
}

/// Hand-built `hello_world.nbt` from the NBT spec: root "hello world" { name: "Bananrama" }.
fn hello_world() -> Vec<u8> {
    let mut v = vec![10, 0, 11];
    v.extend_from_slice(b"hello world");
    v.extend_from_slice(&[8, 0, 4]);
    v.extend_from_slice(b"name");
    v.extend_from_slice(&[0, 9]);
    v.extend_from_slice(b"Bananrama");
    v.push(0);
    v
}

#[test]
fn hello_world_file() {
    let raw = hello_world();
    let c = io::read(&mut &raw[..], &mut NbtAccounter::unlimited_heap()).unwrap();
    assert_eq!(c.get("name"), Some(&Tag::String("Bananrama".into())));
    assert_eq!(c.len(), 1);

    // Written back with an empty root name.
    let mut out = Vec::new();
    io::write(&c, &mut out).unwrap();
    let mut expect = vec![10, 0, 0];
    expect.extend_from_slice(&raw[3 + 11..]);
    assert_eq!(out, expect);

    // gzip round trip.
    let mut gz = Vec::new();
    io::write_compressed(&c, &mut gz).unwrap();
    assert_eq!(&gz[..2], [0x1F, 0x8B]);
    let back = io::read_compressed(&gz[..], &mut NbtAccounter::create(1 << 20)).unwrap();
    assert_eq!(back, c);
}

#[test]
fn file_root_must_be_compound() {
    let raw = [3, 0, 1, b'x', 0, 0, 0, 7];
    let err = io::read(&mut &raw[..], &mut NbtAccounter::unlimited_heap()).unwrap_err();
    assert!(matches!(err, NbtError::RootNotCompound));
    assert_eq!(err.to_string(), "Root tag must be a named compound tag");
}

#[test]
fn compound_key_order_is_java_hashmap_order() {
    // Java: new HashMap<>() with "b","a","c" put in that order iterates a, b, c.
    let c: CompoundTag = [("b", 1i8), ("a", 2), ("c", 3)]
        .map(|(k, v)| (k, Tag::Byte(v)))
        .into_iter()
        .collect();
    let keys: Vec<String> = c.iter().map(|(k, _)| k.to_string()).collect();
    assert_eq!(keys, ["a", "b", "c"]);
}

// ------------------------------------------------------------ strings

#[test]
fn long_string_network_fails_file_falls_back() {
    let long = "a".repeat(65536);
    let mut out = vec![0xAA];
    assert!(matches!(
        write_network(&Tag::String(long.as_str().into()), &mut out),
        Err(NbtError::StringTooLong { len: 65536, .. })
    ));
    assert_eq!(out, [0xAA], "nothing written on failure");

    let c: CompoundTag = [(long.clone(), Tag::String(long.into()))]
        .into_iter()
        .collect();
    let mut file = Vec::new();
    io::write(&c, &mut file).unwrap();
    assert_eq!(file, [10, 0, 0, 8, 0, 0, 0, 0, 0]);

    let ok = Tag::String("a".repeat(65535).into());
    assert_eq!(net(&ok).len(), 1 + 2 + 65535);
}

#[test]
fn mutf8_on_the_wire() {
    assert_eq!(
        net(&Tag::String("😀".into())),
        [8, 0, 6, 0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80]
    );
    // A lone surrogate is kept as-is and accounted as one UTF-16 unit.
    let bytes = [8, 0, 3, 0xED, 0xA0, 0xBD];
    let mut acc = NbtAccounter::unlimited_heap();
    let t = read_net(&bytes, &mut acc).unwrap();
    assert_eq!(t, Tag::String(JavaString::from_utf16(vec![0xD83D])));
    assert_eq!(acc.usage(), 36 + 2);
    assert_eq!(net(&t), bytes);
}

/// Keys U+D800 and U+DC00 are distinct Java strings: two entries, both charged as new keys,
/// and the bytes survive a round trip (Java writes them back unchanged).
#[test]
fn lone_surrogate_keys_stay_distinct() {
    let bytes = [
        10, // compound
        1, 0, 3, 0xED, 0xA0, 0x80, 1, // "\uD800": Byte 1
        1, 0, 3, 0xED, 0xB0, 0x80, 2, // "\uDC00": Byte 2
        0,
    ];
    let mut acc = NbtAccounter::unlimited_heap();
    let Tag::Compound(c) = read_net(&bytes, &mut acc).unwrap() else {
        panic!("not a compound")
    };
    assert_eq!(c.len(), 2);
    // compound 48 + per entry (key 28 + 2·1, byte 9, new key 36).
    assert_eq!(acc.usage(), 48 + 2 * (28 + 2 + 9 + 36));
    let mut sorted: Vec<Vec<u16>> = c.iter().map(|(k, _)| k.units().collect()).collect();
    sorted.sort();
    assert_eq!(sorted, [[0xD800], [0xDC00]]);
    assert!(c.get("\u{FFFD}").is_none());
    assert_eq!(net(&Tag::Compound(c)), bytes);
}

/// `NbtIo.write` goes through `DataOutputStream.writeFloat/writeDouble`
/// (`floatToIntBits`/`doubleToLongBits`): every NaN becomes canonical. The network path
/// (Netty `ByteBuf`) keeps the raw bits.
#[test]
fn nan_bits_file_canonical_network_raw() {
    let f = f32::from_bits(0xFFC0_0001);
    let d = f64::from_bits(0x7FF0_0000_0000_0001);
    assert_eq!(net(&Tag::Float(f)), [5, 0xFF, 0xC0, 0, 1]);
    assert_eq!(net(&Tag::Double(d)), [6, 0x7F, 0xF0, 0, 0, 0, 0, 0, 1]);

    let c: CompoundTag = [("f", Tag::Float(f)), ("d", Tag::Double(d))]
        .into_iter()
        .collect();
    let mut file = Vec::new();
    io::write(&c, &mut file).unwrap();
    let back = io::read(&mut &file[..], &mut NbtAccounter::unlimited_heap()).unwrap();
    let Some(Tag::Float(f2)) = back.get("f") else {
        panic!()
    };
    let Some(Tag::Double(d2)) = back.get("d") else {
        panic!()
    };
    assert_eq!(f2.to_bits(), 0x7FC0_0000);
    assert_eq!(d2.to_bits(), 0x7FF8_0000_0000_0000);

    let mut unnamed = Vec::new();
    io::write_unnamed(&Tag::Float(f), &mut unnamed);
    assert_eq!(unnamed, [5, 0, 0, 0x7F, 0xC0, 0, 0]);
}

/// `FloatTag`/`DoubleTag.TYPE.load` go through `valueOf`: -0.0 on the wire reads as `ZERO`.
#[test]
fn negative_zero_reads_as_zero() {
    let mut acc = NbtAccounter::unlimited_heap();
    let f = read_net(&net(&Tag::Float(-0.0)), &mut acc).unwrap();
    let d = read_net(&net(&Tag::Double(-0.0)), &mut acc).unwrap();
    assert!(matches!(f, Tag::Float(v) if v.to_bits() == 0));
    assert!(matches!(d, Tag::Double(v) if v.to_bits() == 0));
    assert_eq!(net(&f), [5, 0, 0, 0, 0]);
    assert!(matches!(Tag::float(-1.5), Tag::Float(v) if v == -1.5));
    assert!(matches!(Tag::double(f64::NAN), Tag::Double(v) if v.is_nan()));
}

// ------------------------------------------------------------ accounter

#[test]
fn quota_boundary() {
    // Empty compound costs 48.
    assert!(read_net(&[10, 0], &mut NbtAccounter::create(48)).is_ok());
    let err = read_net(&[10, 0], &mut NbtAccounter::create(47)).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Tried to read NBT tag that was too big; tried to allocate: 0 + 48 bytes where max allowed: 47"
    );

    // { "ab": 1b } = 48 + 28 + 2*2 + 9 + 36 = 125.
    let bytes = [10, 1, 0, 2, b'a', b'b', 7, 0];
    let mut acc = NbtAccounter::create(125);
    assert!(read_net(&bytes, &mut acc).is_ok());
    assert_eq!(acc.usage(), 125);
    assert!(read_net(&bytes, &mut NbtAccounter::create(124)).is_err());

    // Duplicate key: the 36 is charged only once.
    let dup = [10, 1, 0, 1, b'a', 1, 1, 0, 1, b'a', 2, 0];
    let mut acc = NbtAccounter::unlimited_heap();
    let t = read_net(&dup, &mut acc).unwrap();
    assert_eq!(acc.usage(), 48 + 2 * (28 + 2 + 9) + 36);
    let Tag::Compound(c) = t else { panic!() };
    assert_eq!(c.get("a"), Some(&Tag::Byte(2)));
}

#[test]
fn array_and_list_accounting() {
    let mut acc = NbtAccounter::unlimited_heap();
    read_net(&[11, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 2], &mut acc).unwrap();
    assert_eq!(acc.usage(), 24 + 8);

    let mut acc = NbtAccounter::unlimited_heap();
    read_net(&[9, 1, 0, 0, 0, 2, 5, 6], &mut acc).unwrap();
    assert_eq!(acc.usage(), 36 + 4 * 2 + 9 * 2);

    // Huge declared length is refused by the quota before any allocation.
    let err = read_net(
        &[12, 0x7F, 0xFF, 0xFF, 0xFF],
        &mut NbtAccounter::default_quota(),
    )
    .unwrap_err();
    assert!(matches!(err, NbtError::TooBig { .. }));
    let err = read_net(
        &[7, 0xFF, 0xFF, 0xFF, 0xFF],
        &mut NbtAccounter::default_quota(),
    )
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Tried to account NBT tag with negative size: -1"
    );
}

fn nested_compounds(n: usize) -> Vec<u8> {
    // n nested compounds: {"":{"":...{}}}
    let mut v = vec![10];
    for _ in 1..n {
        v.extend_from_slice(&[10, 0, 0]);
    }
    v.extend(std::iter::repeat_n(0, n));
    v
}

/// Runs `f` on a thread with `mb` MiB of stack (reading is iterative, so depth needs none).
fn with_stack(mb: usize, f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(mb << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn depth_boundary() {
    with_stack(1, depth_boundary_inner);
}

fn depth_boundary_inner() {
    let deep = nested_compounds(512);
    let mut acc = NbtAccounter::unlimited_heap();
    let tag = read_net(&deep, &mut acc).unwrap();
    assert_eq!(acc.depth(), 0);
    // Both writers handle the same depth (they are iterative too).
    assert_eq!(net(&tag), deep);
    let Tag::Compound(c) = &tag else { panic!() };
    let mut file = Vec::new();
    io::write(c, &mut file).unwrap();
    assert_eq!(file[..3], [10, 0, 0]);
    assert_eq!(file[3..], deep[1..]);

    let mut acc = NbtAccounter::unlimited_heap();
    let err = read_net(&nested_compounds(513), &mut acc).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Tried to read NBT tag with too high complexity, depth > 512"
    );
    assert_eq!(acc.depth(), 0);
    // Truncated mid-nesting: every open container is popped.
    let cut = nested_compounds(300);
    let mut acc = NbtAccounter::unlimited_heap();
    let err = read_net(&cut[..cut.len() - 5], &mut acc).unwrap_err();
    assert!(matches!(err, NbtError::Eof));
    assert_eq!(acc.depth(), 0);

    // Lists count too: 511 compounds + 1 list at the bottom.
    let with_list = |compounds: usize| {
        let mut v = vec![10];
        for _ in 1..compounds {
            v.extend_from_slice(&[10, 0, 0]);
        }
        v.extend_from_slice(&[9, 0, 0, 0, 0, 0, 0, 0]);
        v.extend(std::iter::repeat_n(0, compounds));
        v
    };
    assert!(read_net(&with_list(511), &mut NbtAccounter::unlimited_heap()).is_ok());
    assert!(matches!(
        read_net(&with_list(512), &mut NbtAccounter::unlimited_heap()),
        Err(NbtError::TooDeep(512))
    ));
}

#[test]
fn malformed_lists_and_ids() {
    let acc = || NbtAccounter::unlimited_heap();
    let e = |b: &[u8]| read_net(b, &mut acc()).unwrap_err().to_string();
    assert_eq!(
        e(&[9, 3, 0xFF, 0xFF, 0xFF, 0xFF]),
        "ListTag length cannot be negative: -1"
    );
    assert_eq!(e(&[9, 0, 0, 0, 0, 1]), "Missing type on ListTag");
    assert_eq!(e(&[9, 0xF0, 0, 0, 0, 1]), "Invalid tag id: -16");
    assert!(read_net(&[9, 0xF0, 0, 0, 0, 0], &mut acc()).is_ok());
    assert_eq!(e(&[13]), "Invalid tag id: 13");
    assert_eq!(e(&[10, 13, 0, 0]), "Invalid tag id: 13");
    assert!(matches!(
        read_net(&[3, 0, 0], &mut acc()),
        Err(NbtError::Eof)
    ));
    assert!(matches!(read_net(&[], &mut acc()), Err(NbtError::Eof)));
    assert!(matches!(
        read_net(&[7, 0, 0, 0, 5, 1], &mut acc()),
        Err(NbtError::Eof)
    ));
}

// ------------------------------------------------------------ proptest

fn arb_tag() -> impl Strategy<Value = Tag> {
    let leaf = prop_oneof![
        any::<i8>().prop_map(Tag::Byte),
        any::<i16>().prop_map(Tag::Short),
        any::<i32>().prop_map(Tag::Int),
        any::<i64>().prop_map(Tag::Long),
        // Any bits, NaN included: NaN trees are compared by bytes only.
        // Built through valueOf like every vanilla tag, so no -0.0.
        any::<u32>().prop_map(|b| Tag::float(f32::from_bits(b))),
        any::<u64>().prop_map(|b| Tag::double(f64::from_bits(b))),
        prop::collection::vec(any::<i8>(), 0..8).prop_map(Tag::ByteArray),
        "\\PC{0,6}".prop_map(|s| Tag::String(s.into())),
        // Arbitrary UTF-16, lone surrogates included.
        prop::collection::vec(any::<u16>(), 0..4)
            .prop_map(|u| Tag::String(JavaString::from_utf16(u))),
        prop::collection::vec(any::<i32>(), 0..4).prop_map(Tag::IntArray),
        prop::collection::vec(any::<i64>(), 0..4).prop_map(Tag::LongArray),
    ];
    leaf.prop_recursive(5, 64, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(|v| Tag::List(v.into())),
            prop::collection::vec(("\\PC{0,4}", inner), 0..6)
                .prop_map(|kv| Tag::Compound(kv.into_iter().collect())),
        ]
    })
}

fn has_nan(t: &Tag) -> bool {
    match t {
        Tag::Float(f) => f.is_nan(),
        Tag::Double(d) => d.is_nan(),
        Tag::List(l) => l.0.iter().any(has_nan),
        Tag::Compound(c) => c.iter().any(|(_, v)| has_nan(v)),
        _ => false,
    }
}

proptest! {
    #[test]
    fn network_round_trip(tag in arb_tag()) {
        let bytes = net(&tag);
        let mut acc = NbtAccounter::unlimited_heap();
        let mut rest = &bytes[..];
        let back = read_network(&mut rest, &mut acc).unwrap();
        prop_assert!(rest.is_empty());
        prop_assert_eq!(acc.depth(), 0);
        prop_assert_eq!(net(&back), bytes);
        if !has_nan(&tag) {
            prop_assert_eq!(back, tag);
        }
    }

    #[test]
    fn file_round_trip(kv in prop::collection::vec(("\\PC{0,4}", arb_tag()), 0..6)) {
        let c: CompoundTag = kv.into_iter().collect();
        let mut out = Vec::new();
        io::write(&c, &mut out).unwrap();
        let back = io::read(&mut &out[..], &mut NbtAccounter::unlimited_heap()).unwrap();
        let mut again = Vec::new();
        io::write(&back, &mut again).unwrap();
        prop_assert_eq!(again, out);
    }
}

// ------------------------------------------------------------ vanilla files

fn collect_nbt(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            collect_nbt(&p, out);
        } else if p.extension().is_some_and(|x| x == "nbt") {
            out.push(p);
        }
    }
}

/// `LUX_VANILLA_DIR=<dir with *.nbt> cargo test -p lux-nbt vanilla_files`: every gzipped
/// vanilla file must read and re-serialize to the same decompressed bytes (root name aside).
#[test]
fn vanilla_files() {
    let Some(dir) = std::env::var_os("LUX_VANILLA_DIR") else {
        eprintln!("LUX_VANILLA_DIR not set, skipping");
        return;
    };
    let mut files = Vec::new();
    collect_nbt(dir.as_ref(), &mut files);
    assert!(!files.is_empty(), "no *.nbt under {dir:?}");
    let mut reordered = 0;
    for f in &files {
        let gz = std::fs::read(f).unwrap();
        let mut raw = Vec::new();
        MultiGzDecoder::new(&gz[..]).read_to_end(&mut raw).unwrap();
        let tag = io::read_compressed(&gz[..], &mut NbtAccounter::uncompressed_quota())
            .unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        let mut out = Vec::new();
        io::write(&tag, &mut out).unwrap();
        let name_len = usize::from(u16::from_be_bytes([raw[1], raw[2]]));
        assert_eq!(raw[0], out[0]);
        if out[3..] != raw[3 + name_len..] {
            // A file saved from a HashMap that once grew larger (keys later removed by
            // DataFixers; HashMap never shrinks) has a different key order than a freshly read
            // map. Vanilla re-saves it in the fresh order too, so require equal content and a
            // stable re-serialization instead.
            let back = io::read(&mut &out[..], &mut NbtAccounter::unlimited_heap()).unwrap();
            assert_eq!(back, tag, "{}: content differs", f.display());
            let mut again = Vec::new();
            io::write(&back, &mut again).unwrap();
            assert!(again == out, "{}: unstable re-serialization", f.display());
            reordered += 1;
        }
    }
    eprintln!(
        "{} vanilla files round-tripped, {reordered} with old-capacity key order",
        files.len()
    );
}
