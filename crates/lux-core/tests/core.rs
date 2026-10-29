//! Packing, identifier, item-stack and paletted-container checks against vanilla behaviour.

use std::sync::Arc;

use bytes::BytesMut;
use lux_core::chunk::{
    BitStorage, Configuration, IdMap, PaletteKind, PalettedContainer, SimpleBitStorage, Strategy,
};
use lux_core::{BlockPos, Identifier, ItemStack, SectionPos, uuid_util};

#[test]
fn block_pos_as_long() {
    let p = BlockPos::new(1, 2, 3);
    assert_eq!(p.as_long(), (1 << 38) | (3 << 12) | 2);
    assert_eq!(BlockPos::new(-1, -1, -1).as_long(), -1);
    for (x, y, z) in [
        (0, 0, 0),
        (-30_000_000, -64, 29_999_999),
        (33_554_431, 2047, -33_554_432),
    ] {
        let l = BlockPos::as_long_xyz(x, y, z);
        assert_eq!(
            (BlockPos::get_x(l), BlockPos::get_y(l), BlockPos::get_z(l)),
            (x, y, z)
        );
        assert_eq!(BlockPos::of(l), BlockPos::new(x, y, z));
    }
}

#[test]
fn section_pos_packing() {
    assert_eq!(SectionPos::of(1, 2, 3).as_long(), (1 << 42) | (3 << 20) | 2);
    assert_eq!(SectionPos::of(-1, -1, -1).as_long(), -1);
    let s = SectionPos::of(-123_456, -4, 98_765);
    assert_eq!(SectionPos::of_long(s.as_long()), s);
    assert_eq!(
        SectionPos::of_block(&BlockPos::new(-1, 17, 16)),
        SectionPos::of(-1, 1, 1)
    );
}

#[test]
fn identifier_validation() {
    let id = Identifier::parse("minecraft:stone").unwrap();
    assert_eq!((id.namespace(), id.path()), ("minecraft", "stone"));
    assert_eq!(Identifier::parse(":stone").unwrap(), id);
    assert_eq!(Identifier::parse("stone").unwrap(), id);
    assert_eq!(id.to_string(), "minecraft:stone");
    assert_eq!(
        Identifier::parse("my_mod:a/b.c-d").unwrap().path(),
        "a/b.c-d"
    );
    assert_eq!(
        Identifier::parse("Stone").unwrap_err().0,
        "Non [a-z0-9/._-] character in path of location: minecraft:Stone"
    );
    assert_eq!(
        Identifier::parse("Foo:bar").unwrap_err().0,
        "Non [a-z0-9_.-] character in namespace of identifier: Foo:bar"
    );
    assert_eq!(
        Identifier::parse("a:b:c").unwrap_err().0,
        "Non [a-z0-9/._-] character in path of location: a:b:c"
    );
    assert!(Identifier::parse("a/b:c").is_err());
    assert_eq!(Identifier::try_parse("bad path"), None);
    assert!(Identifier::try_build("ns", "p").is_some());
    assert!(Identifier::try_build("n/s", "p").is_none());
}

#[test]
fn offline_uuid() {
    assert_eq!(
        uuid_util::create_offline_player_uuid("Notch").to_string(),
        "b50ad385-829d-3141-a216-7e7d7539ba7f"
    );
}

#[test]
fn item_stack_counts() {
    let stone = Identifier::vanilla("stone");
    let mut s = ItemStack::new(stone.clone(), 10);
    let half = s.split(4);
    assert_eq!((s.count(), half.count()), (6, 4));
    assert!(ItemStack::is_same_item_same_components(&s, &half));
    assert!(!ItemStack::matches(&s, &half));
    let all = s.split(100);
    assert_eq!((all.count(), s.count()), (6, 0));
    assert!(s.is_empty());
    assert!(ItemStack::matches(&s, &ItemStack::empty()));
    assert!(ItemStack::new(Identifier::vanilla("air"), 5).is_empty());
    assert!(ItemStack::empty().copy_with_count(3).is_empty());

    let mut tagged = ItemStack::new(stone, 6);
    tagged.components.put(3, None);
    assert!(!ItemStack::is_same_item_same_components(&all, &tagged));
    tagged.limit_size(1);
    assert_eq!(tagged.count(), 1);
}

#[test]
fn bit_storage_layout() {
    let mut s = SimpleBitStorage::new(5, 13);
    assert_eq!(s.raw().len(), 2);
    s.set(0, 31);
    s.set(11, 1);
    s.set(12, 7);
    assert_eq!(s.raw(), &[31 | (1 << 55), 7]);
    assert_eq!(s.get_and_set(11, 2), 1);
    let mut vals = [0; 13];
    s.unpack(&mut vals);
    assert_eq!(SimpleBitStorage::from_values(5, 13, &vals), s);
    assert_eq!(
        SimpleBitStorage::with_data(5, 13, Some(vec![0; 3])).unwrap_err(),
        "Invalid length given for storage, got: 3 but expected: 2"
    );
}

#[test]
fn bit_storage_round_trip_all_widths() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    for bits in 1..=32 {
        let size = 300;
        // at 32 bits vanilla still range-checks against 0..=mask, so only non-negative ints fit
        let mask = if bits == 32 {
            i32::MAX as u32
        } else {
            (1u32 << bits) - 1
        };
        let vals: Vec<i32> = (0..size)
            .map(|_| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                ((seed >> 32) as u32 & mask) as i32
            })
            .collect();
        let mut s = SimpleBitStorage::new(bits, size);
        for (i, &v) in vals.iter().enumerate() {
            s.set(i as i32, v);
        }
        for (i, &v) in vals.iter().enumerate() {
            assert_eq!(s.get(i as i32), v, "bits {bits} index {i}");
        }
        assert_eq!(SimpleBitStorage::from_values(bits, size, &vals), s);
    }
}

#[test]
#[should_panic(expected = "The value 32 is not in the specified inclusive range of 0 to 31")]
fn bit_storage_rejects_wide_value() {
    SimpleBitStorage::new(5, 4).set(0, 32);
}

/// Registry of `0..size`, id = value.
struct Ids(i32);

impl IdMap<i32> for Ids {
    fn get_id(&self, value: i32) -> i32 {
        if (0..self.0).contains(&value) {
            value
        } else {
            -1
        }
    }
    fn by_id(&self, id: i32) -> Option<i32> {
        (0..self.0).contains(&id).then_some(id)
    }
    fn size(&self) -> i32 {
        self.0
    }
}

fn blocks(registry: i32) -> Strategy<i32> {
    Strategy::for_block_states(Arc::new(Ids(registry)))
}

fn biomes(registry: i32) -> Strategy<i32> {
    Strategy::for_biomes(Arc::new(Ids(registry)))
}

fn bytes_of(c: &PalettedContainer<i32>) -> Vec<u8> {
    let mut w = BytesMut::new();
    c.write(&mut w);
    assert_eq!(w.len(), c.serialized_size());
    w.to_vec()
}

/// Write, read into a fresh container, and check contents and bytes survive.
fn round_trip(c: &PalettedContainer<i32>, strategy: Strategy<i32>, n: u32) {
    let bytes = bytes_of(c);
    let mut back = PalettedContainer::new(0, strategy);
    let mut input = &bytes[..];
    back.read(&mut input).unwrap();
    assert!(input.is_empty());
    for i in 0..n * n * n {
        let (x, y, z) = (i % n, i / (n * n), (i / n) % n);
        assert_eq!(back.get(x, y, z), c.get(x, y, z));
    }
    assert_eq!(bytes_of(&back), bytes);
}

fn longs(bytes: &[u8]) -> Vec<i64> {
    bytes
        .chunks(8)
        .map(|c| i64::from_be_bytes(c.try_into().unwrap()))
        .collect()
}

#[test]
fn block_container_single_to_linear() {
    let mut c = PalettedContainer::new(0, blocks(1000));
    assert_eq!(bytes_of(&c), [0, 0]);
    assert_eq!(c.get(15, 15, 15), 0);
    round_trip(&c, blocks(1000), 16);

    assert_eq!(c.get_and_set(0, 0, 0, 5), 0);
    assert_eq!(c.get_and_set(1, 0, 0, 5), 0);
    assert_eq!(
        c.configuration(),
        Configuration::Simple {
            kind: PaletteKind::Linear,
            bits: 4
        }
    );
    let b = bytes_of(&c);
    assert_eq!(&b[..4], [4, 2, 0, 5]);
    let l = longs(&b[4..]);
    assert_eq!(l.len(), 256);
    assert_eq!(l[0], 0x11);
    assert!(l[1..].iter().all(|&v| v == 0));
    assert_eq!(c.get_and_set(1, 0, 0, 0), 5);
    round_trip(&c, blocks(1000), 16);
}

#[test]
fn block_container_hashmap_then_global() {
    let mut c = PalettedContainer::new(0, blocks(1000));
    for v in 0..17 {
        c.set(v as u32 % 16, 0, v as u32 / 16, v);
    }
    assert_eq!(
        c.configuration(),
        Configuration::Simple {
            kind: PaletteKind::HashMap,
            bits: 5
        }
    );
    assert_eq!(c.bits_per_entry(), 5);
    let b = bytes_of(&c);
    assert_eq!(&b[..2], [5, 17]);
    assert_eq!(b.len(), 1 + 1 + 17 + 342 * 8);
    // 12 values per long: cell 1 holds indices 12..=16 = ids 12..=16, rest 0
    let cell1 = (0..5).fold(0i64, |acc, k| acc | ((12 + k) << (5 * k)));
    assert_eq!(longs(&b[19..])[1], cell1);
    round_trip(&c, blocks(1000), 16);

    for v in 17..300 {
        c.set(v as u32 % 16, v as u32 / 256, (v as u32 / 16) % 16, v);
    }
    assert_eq!(
        c.configuration(),
        Configuration::Global {
            bits_in_memory: 10,
            bits_in_storage: 9
        }
    );
    let b = bytes_of(&c);
    assert_eq!(b[0], 10);
    assert_eq!(b.len(), 1 + 683 * 8);
    // global ids are stored directly: index 1 holds value 1 at bits 10..20
    assert_eq!(longs(&b[1..])[0] >> 10 & 0x3ff, 1);
    round_trip(&c, blocks(1000), 16);
}

#[test]
fn biome_container_wire_bytes() {
    let mut c = PalettedContainer::new(3, biomes(64));
    assert_eq!(bytes_of(&c), [0, 3]);
    c.set(1, 0, 0, 7);
    assert_eq!(bytes_of(&c), [1, 2, 3, 7, 0, 0, 0, 0, 0, 0, 0, 2]);
    round_trip(&c, biomes(64), 4);
    for v in 0..9 {
        c.set(v as u32 % 4, 1, v as u32 / 4, v);
    }
    assert_eq!(
        c.configuration(),
        Configuration::Global {
            bits_in_memory: 6,
            bits_in_storage: 4
        }
    );
    round_trip(&c, biomes(64), 4);
}

#[test]
fn container_read_errors() {
    let mut c = PalettedContainer::new(0, blocks(1000));
    assert!(c.read(&mut &[][..]).is_err());
    assert_eq!(
        c.read(&mut &[0u8, 0xE8, 0x07][..]).unwrap_err(),
        "No value with id 1000"
    );
    assert_eq!(
        c.read(&mut &[4u8, 17][..]).unwrap_err(),
        "Invalid palette size 17"
    );
    // palette fine, long array truncated
    assert!(c.read(&mut &[4u8, 1, 0, 0, 0][..]).is_err());
    assert!(matches!(c.storage(), BitStorage::Zero(_)));
}

#[test]
fn item_stack_grow_wraps_like_java_int() {
    let mut s = ItemStack::new(Identifier::vanilla("stone"), i32::MAX);
    s.grow(1); // wraps to i32::MIN, no overflow panic in debug
    assert!(s.is_empty());
}

#[test]
fn bit_storage_size_checks() {
    assert_eq!(
        SimpleBitStorage::with_data(5, -1, None).unwrap_err(),
        "Negative storage size -1"
    );
    // `size + valuesPerLong - 1` overflows int in vanilla too; the wrapped length is negative.
    assert_eq!(
        SimpleBitStorage::with_data(1, i32::MAX, Some(Vec::new())).unwrap_err(),
        "Invalid length given for storage, got: 0 but expected: -33554431"
    );
    assert_eq!(
        SimpleBitStorage::with_data(1, i32::MAX, None).unwrap_err(),
        "-33554431"
    );
}

#[test]
fn container_set_and_get_and_set() {
    let mut c = PalettedContainer::new(0, blocks(1000));
    c.set(2, 3, 4, 9);
    assert_eq!(c.get(2, 3, 4), 9);
    assert_eq!(c.get_and_set(2, 3, 4, 1), 9);
    assert_eq!(c.get(2, 3, 4), 1);
}

#[test]
fn container_resizes_keep_every_value() {
    let mut c = PalettedContainer::new(0, blocks(1000));
    let pos = |v: u32| (v % 16, v / 256, (v / 16) % 16);
    // single -> linear -> hash map (5..8 bits) -> global
    for v in 0..300 {
        let (x, y, z) = pos(v);
        c.set(x, y, z, v as i32);
        for w in 0..=v {
            let (x, y, z) = pos(w);
            assert_eq!(c.get(x, y, z), w as i32, "after adding {v}");
        }
    }
}

#[test]
fn container_read_caps_hash_map_palette() {
    let mut c = PalettedContainer::new(0, blocks(1000));
    // 5 bits: a hash map palette of at most 32 entries
    assert_eq!(
        c.read(&mut &[5u8, 33][..]).unwrap_err(),
        "Invalid palette size 33"
    );
}

#[test]
fn container_read_rejects_ids_past_palette() {
    let mut c = PalettedContainer::new(7, blocks(1000));
    let mut bytes = vec![4u8, 1, 0];
    // index 1 holds palette id 3; the palette has one entry
    bytes.extend_from_slice(&0x30i64.to_be_bytes());
    bytes.extend(std::iter::repeat_n(0, 255 * 8));
    assert_eq!(
        c.read(&mut &bytes[..]).unwrap_err(),
        "Palette id 3 out of range (palette size 1)"
    );
    assert_eq!(c.get(1, 0, 0), 7, "container unchanged after a failed read");

    // global storage: ids are registry ids, checked against the registry size
    let mut c = PalettedContainer::new(0, blocks(1000));
    let mut bytes = vec![10u8];
    bytes.extend_from_slice(&1000i64.to_be_bytes());
    bytes.extend(std::iter::repeat_n(0, 682 * 8));
    assert_eq!(
        c.read(&mut &bytes[..]).unwrap_err(),
        "Palette id 1000 out of range (palette size 1000)"
    );
}
