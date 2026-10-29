//! fastutil open-addressing hash maps/sets (`Int2ObjectOpenHashMap`, `Long2ObjectOpenHashMap`,
//! `Object2ObjectOpenHashMap`, `IntOpenHashSet`, `LongOpenHashSet`, `ObjectOpenHashSet`) with
//! fastutil 8.5.18's slot layout, resize points and iteration order.
//!
//! One generic table backs all of them; the [`KeyStrategy`] decides how a key is hashed and
//! whether it is the "null key" (`0` for primitive maps) that fastutil keeps in the extra slot `n`.
//! Iteration visits slot `n` first, then slots `n-1` down to `0` — exactly fastutil's iterator
//! and `forEach` when the map is not modified while iterating.

use std::borrow::Borrow;
use std::fmt;
use std::marker::PhantomData;

use crate::JavaHash;

/// `it.unimi.dsi.fastutil.HashCommon` pieces used by the open hash tables.
pub mod hash_common {
    // port: it.unimi.dsi.fastutil.HashCommon#mix(int)
    pub fn mix(x: i32) -> i32 {
        let h = x.wrapping_mul(-1_640_531_527);
        h ^ ((h as u32) >> 16) as i32
    }

    // port: it.unimi.dsi.fastutil.HashCommon#mix(long)
    pub fn mix_long(x: i64) -> i64 {
        let mut h = x.wrapping_mul(-7_046_029_254_386_353_131);
        h ^= ((h as u64) >> 32) as i64;
        h ^ ((h as u64) >> 16) as i64
    }

    // port: it.unimi.dsi.fastutil.HashCommon#nextPowerOfTwo(long)
    pub fn next_power_of_two(x: i64) -> i64 {
        // Java masks the shift distance to 6 bits, so 0 and 1 both give 1.
        1i64.wrapping_shl(64 - x.wrapping_sub(1).leading_zeros())
    }

    // port: it.unimi.dsi.fastutil.HashCommon#maxFill(int,float)
    pub fn max_fill(n: i32, f: f32) -> i32 {
        ((f64::from(n) * f64::from(f)).ceil() as i32).min(n.wrapping_sub(1))
    }

    // port: it.unimi.dsi.fastutil.HashCommon#arraySize(int,float)
    pub fn array_size(expected: i32, f: f32) -> i32 {
        let s = 2i64.max(next_power_of_two(
            (f64::from(expected) / f64::from(f)).ceil() as i64,
        ));
        assert!(
            s <= 1 << 30,
            "Too large ({expected} expected elements with load factor {f})"
        );
        s as i32
    }
}

use hash_common::{array_size, max_fill, mix, mix_long};

/// `Hash.DEFAULT_LOAD_FACTOR`.
pub const DEFAULT_LOAD_FACTOR: f32 = 0.75;
/// `Hash.DEFAULT_INITIAL_SIZE` (expected elements of the no-arg constructors).
pub const DEFAULT_INITIAL_SIZE: usize = 16;

/// How a key type is placed in an open hash table.
pub trait KeyStrategy<K: ?Sized> {
    /// The key fastutil stores in the extra slot `n` (`0` for primitive keys; objects: never,
    /// since Rust keys cannot be `null`).
    fn is_null(k: &K) -> bool;
    /// `HashCommon.mix(hash)` truncated to `int`; the table index is this `& mask`.
    fn mixed(k: &K) -> i32;
}

/// Primitive `int`/`long` keys (`Int2*`, `Long2*`, `IntOpenHashSet`, `LongOpenHashSet`).
pub enum Prim {}
/// Object keys hashed by Java `hashCode()` (`Object2*`, `ObjectOpenHashSet`).
pub enum Obj {}

impl KeyStrategy<i32> for Prim {
    fn is_null(k: &i32) -> bool {
        *k == 0
    }
    fn mixed(k: &i32) -> i32 {
        mix(*k)
    }
}

impl KeyStrategy<i64> for Prim {
    fn is_null(k: &i64) -> bool {
        *k == 0
    }
    fn mixed(k: &i64) -> i32 {
        mix_long(*k) as i32
    }
}

impl<K: JavaHash + ?Sized> KeyStrategy<K> for Obj {
    fn is_null(_: &K) -> bool {
        false
    }
    fn mixed(k: &K) -> i32 {
        mix(k.java_hash())
    }
}

/// Open-addressing hash map with fastutil semantics; use the aliases below.
pub struct OpenHashMap<K, V, S> {
    /// `n + 1` slots; slot `n` holds the null key.
    key: Vec<Option<K>>,
    value: Vec<Option<V>>,
    contains_null_key: bool,
    n: usize,
    mask: usize,
    max_fill: usize,
    min_n: usize,
    size: usize,
    _strategy: PhantomData<fn() -> S>,
}

pub type IntOpenHashMap<V> = OpenHashMap<i32, V, Prim>;
pub type LongOpenHashMap<V> = OpenHashMap<i64, V, Prim>;
pub type ObjOpenHashMap<K, V> = OpenHashMap<K, V, Obj>;

fn n_for(expected: usize) -> usize {
    array_size(
        i32::try_from(expected).expect("expected size overflows int"),
        DEFAULT_LOAD_FACTOR,
    ) as usize
}

fn fill_for(n: usize) -> usize {
    max_fill(n as i32, DEFAULT_LOAD_FACTOR) as usize
}

impl<K, V, S> OpenHashMap<K, V, S> {
    /// `new XOpenHashMap()` — 16 expected elements, load factor 0.75.
    pub fn new() -> Self {
        Self::with_expected(DEFAULT_INITIAL_SIZE)
    }

    /// `new XOpenHashMap(expected)`.
    pub fn with_expected(expected: usize) -> Self {
        let n = n_for(expected);
        Self {
            key: std::iter::repeat_with(|| None).take(n + 1).collect(),
            value: std::iter::repeat_with(|| None).take(n + 1).collect(),
            contains_null_key: false,
            n,
            mask: n - 1,
            max_fill: fill_for(n),
            min_n: n,
            size: 0,
            _strategy: PhantomData,
        }
    }

    pub fn len(&self) -> usize {
        self.size
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    /// Current table size `n` (power of two).
    pub fn capacity(&self) -> usize {
        self.n
    }

    // port: it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap#clear
    pub fn clear(&mut self) {
        if self.size != 0 {
            self.size = 0;
            self.contains_null_key = false;
            self.key.iter_mut().for_each(|k| *k = None);
            self.value.iter_mut().for_each(|v| *v = None);
        }
    }

    /// fastutil iteration order: the null key (slot `n`) first, then slots `n-1` down to `0`.
    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.key
            .iter()
            .zip(&self.value)
            .rev()
            .filter_map(|(k, v)| Some((k.as_ref()?, v.as_ref()?)))
    }

    /// Same order as [`Self::iter`].
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut V)> {
        self.key
            .iter()
            .zip(&mut self.value)
            .rev()
            .filter_map(|(k, v)| Some((k.as_ref()?, v.as_mut()?)))
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, v)| v)
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.iter_mut().map(|(_, v)| v)
    }

    fn real_size(&self) -> usize {
        if self.contains_null_key {
            self.size - 1
        } else {
            self.size
        }
    }
}

impl<K: Eq, V, S: KeyStrategy<K>> OpenHashMap<K, V, S> {
    fn slot<Q: ?Sized>(&self, k: &Q) -> usize
    where
        S: KeyStrategy<Q>,
    {
        (S::mixed(k) as u32 as usize) & self.mask
    }

    // port: it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap#find
    /// `Ok(pos)` if present, `Err(pos)` = where it would be inserted.
    fn find<Q>(&self, k: &Q) -> Result<usize, usize>
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
        S: KeyStrategy<Q>,
    {
        if S::is_null(k) {
            return if self.contains_null_key {
                Ok(self.n)
            } else {
                Err(self.n)
            };
        }
        let mut pos = self.slot(k);
        loop {
            match &self.key[pos] {
                None => return Err(pos),
                Some(c) if c.borrow() == k => return Ok(pos),
                Some(_) => pos = (pos + 1) & self.mask,
            }
        }
    }

    // port: it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap#insert
    /// Returns the entry's slot after a possible rehash.
    fn insert_at(&mut self, pos: usize, k: K, v: V) -> usize {
        if pos == self.n {
            self.contains_null_key = true;
        }
        self.key[pos] = Some(k);
        self.value[pos] = Some(v);
        let old = self.size;
        self.size += 1;
        if old >= self.max_fill {
            return self.rehash(n_for(self.size + 1), pos);
        }
        pos
    }

    // port: it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap#put
    pub fn insert(&mut self, k: K, v: V) -> Option<V> {
        match self.find(&k) {
            Ok(pos) => self.value[pos].replace(v),
            Err(pos) => {
                self.insert_at(pos, k, v);
                None
            }
        }
    }

    // port: it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap#computeIfAbsent
    pub fn get_or_insert_with(&mut self, k: K, f: impl FnOnce(&K) -> V) -> &mut V {
        let pos = match self.find(&k) {
            Ok(pos) => pos,
            Err(pos) => {
                let v = f(&k);
                self.insert_at(pos, k, v)
            }
        };
        self.value[pos].as_mut().expect("occupied slot")
    }

    pub fn get<Q>(&self, k: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
        S: KeyStrategy<Q>,
    {
        self.find(k).ok().and_then(|p| self.value[p].as_ref())
    }

    pub fn get_mut<Q>(&mut self, k: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
        S: KeyStrategy<Q>,
    {
        self.find(k).ok().and_then(|p| self.value[p].as_mut())
    }

    pub fn contains_key<Q>(&self, k: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
        S: KeyStrategy<Q>,
    {
        self.find(k).is_ok()
    }

    // port: it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap#remove(int)
    pub fn remove<Q>(&mut self, k: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
        S: KeyStrategy<Q>,
    {
        let pos = self.find(k).ok()?;
        let old = self.value[pos].take();
        self.size -= 1;
        if pos == self.n {
            // port: it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap#removeNullEntry
            self.contains_null_key = false;
            self.key[pos] = None;
        } else {
            // port: it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap#removeEntry
            self.shift_keys(pos);
        }
        if self.n > self.min_n && self.size < self.max_fill / 4 && self.n > 16 {
            self.rehash(self.n / 2, self.n);
        }
        old
    }

    // port: it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap#shiftKeys
    fn shift_keys(&mut self, mut pos: usize) {
        loop {
            let last = pos;
            pos = (pos + 1) & self.mask;
            loop {
                let Some(curr) = &self.key[pos] else {
                    self.key[last] = None;
                    self.value[last] = None;
                    return;
                };
                let slot = self.slot(curr);
                let moves = if last <= pos {
                    last >= slot || slot > pos
                } else {
                    last >= slot && slot > pos
                };
                if moves {
                    break;
                }
                pos = (pos + 1) & self.mask;
            }
            self.key[last] = self.key[pos].take();
            self.value[last] = self.value[pos].take();
        }
    }

    // port: it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap#rehash
    /// `track` is an old slot whose new position is returned.
    fn rehash(&mut self, new_n: usize, track: usize) -> usize {
        let mut tracked = new_n;
        let mask = new_n - 1;
        let mut new_key: Vec<Option<K>> = std::iter::repeat_with(|| None).take(new_n + 1).collect();
        let mut new_value: Vec<Option<V>> =
            std::iter::repeat_with(|| None).take(new_n + 1).collect();
        let mut i = self.n;
        for _ in 0..self.real_size() {
            i -= 1;
            while self.key[i].is_none() {
                i -= 1;
            }
            let k = self.key[i].take().expect("occupied slot");
            let mut pos = (S::mixed(&k) as u32 as usize) & mask;
            while new_key[pos].is_some() {
                pos = (pos + 1) & mask;
            }
            if i == track {
                tracked = pos;
            }
            new_key[pos] = Some(k);
            new_value[pos] = self.value[i].take();
        }
        new_key[new_n] = self.key[self.n].take();
        new_value[new_n] = self.value[self.n].take();
        self.n = new_n;
        self.mask = mask;
        self.max_fill = fill_for(new_n);
        self.key = new_key;
        self.value = new_value;
        tracked
    }
}

impl<K, V, S> Default for OpenHashMap<K, V, S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Clone, V: Clone, S> Clone for OpenHashMap<K, V, S> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            value: self.value.clone(),
            contains_null_key: self.contains_null_key,
            n: self.n,
            mask: self.mask,
            max_fill: self.max_fill,
            min_n: self.min_n,
            size: self.size,
            _strategy: PhantomData,
        }
    }
}

impl<K: fmt::Debug, V: fmt::Debug, S> fmt::Debug for OpenHashMap<K, V, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K: Eq, V, S: KeyStrategy<K>> FromIterator<(K, V)> for OpenHashMap<K, V, S> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let mut m = Self::new();
        for (k, v) in iter {
            m.insert(k, v);
        }
        m
    }
}

/// fastutil `*OpenHashSet`: same table, slot layout and order as the map.
pub struct OpenHashSet<K, S> {
    map: OpenHashMap<K, (), S>,
}

pub type IntOpenHashSet = OpenHashSet<i32, Prim>;
pub type LongOpenHashSet = OpenHashSet<i64, Prim>;
pub type ObjOpenHashSet<K> = OpenHashSet<K, Obj>;

impl<K, S> OpenHashSet<K, S> {
    pub fn new() -> Self {
        Self {
            map: OpenHashMap::new(),
        }
    }
    pub fn with_expected(expected: usize) -> Self {
        Self {
            map: OpenHashMap::with_expected(expected),
        }
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    pub fn capacity(&self) -> usize {
        self.map.capacity()
    }
    pub fn clear(&mut self) {
        self.map.clear();
    }
    pub fn iter(&self) -> impl Iterator<Item = &K> {
        self.map.keys()
    }
}

impl<K: Eq, S: KeyStrategy<K>> OpenHashSet<K, S> {
    /// `add`: `true` if the key was not present.
    pub fn insert(&mut self, k: K) -> bool {
        self.map.insert(k, ()).is_none()
    }
    pub fn contains<Q>(&self, k: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
        S: KeyStrategy<Q>,
    {
        self.map.contains_key(k)
    }
    pub fn remove<Q>(&mut self, k: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
        S: KeyStrategy<Q>,
    {
        self.map.remove(k).is_some()
    }
}

impl<K, S> Default for OpenHashSet<K, S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Clone, S> Clone for OpenHashSet<K, S> {
    fn clone(&self) -> Self {
        Self {
            map: self.map.clone(),
        }
    }
}

impl<K: fmt::Debug, S> fmt::Debug for OpenHashSet<K, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl<K: Eq, S: KeyStrategy<K>> FromIterator<K> for OpenHashSet<K, S> {
    fn from_iter<I: IntoIterator<Item = K>>(iter: I) -> Self {
        let mut s = Self::new();
        for k in iter {
            s.insert(k);
        }
        s
    }
}
