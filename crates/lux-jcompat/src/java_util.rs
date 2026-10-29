//! `java.util.HashMap` / `HashSet` with the JDK 25 bucket layout, resize, treeify and therefore
//! the same iteration order.
//!
//! Nodes live in an arena (`Vec` + free list) and link by index; the algorithms are a
//! line-by-line port of the JDK, including the red-black `TreeNode` bins, because a tree
//! bin's iteration order is its `next` chain, which tree inserts and removals reorder.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::fmt;

use crate::java_hash::JavaHash;

/// A lookup key for maps keyed by `K`: hashes like `K` (Java `hashCode`) and compares
/// equal to the matching `K`. Blanket-implemented for everything `K` borrows as.
pub trait Equivalent<K: ?Sized>: JavaHash {
    fn equivalent(&self, key: &K) -> bool;
    /// `compareTo` against the key, if both are `Comparable` (tree-bin descent).
    fn compare_key(&self, key: &K) -> Option<Ordering>;
}

impl<Q: JavaHash + Eq + ?Sized, K: Borrow<Q> + ?Sized> Equivalent<K> for Q {
    fn equivalent(&self, key: &K) -> bool {
        self == key.borrow()
    }
    fn compare_key(&self, key: &K) -> Option<Ordering> {
        self.java_compare(key.borrow())
    }
}

const DEFAULT_INITIAL_CAPACITY: usize = 16;
const MAXIMUM_CAPACITY: usize = 1 << 30;
const TREEIFY_THRESHOLD: i32 = 8;
const UNTREEIFY_THRESHOLD: i32 = 6;
const MIN_TREEIFY_CAPACITY: usize = 64;

type Link = Option<usize>;

struct Node<K, V> {
    hash: i32,
    key: K,
    value: V,
    next: Link,
    // `TreeNode` fields, meaningful only while `tree`.
    tree: bool,
    red: bool,
    parent: Link,
    left: Link,
    right: Link,
    prev: Link,
}

impl<K, V> Node<K, V> {
    fn new(hash: i32, key: K, value: V, next: Link, tree: bool) -> Self {
        Node {
            hash,
            key,
            value,
            next,
            tree,
            red: false,
            parent: None,
            left: None,
            right: None,
            prev: None,
        }
    }
}

// port: java.util.HashMap#hash
fn spread(h: i32) -> i32 {
    h ^ ((h as u32) >> 16) as i32
}

// port: java.util.HashMap#tableSizeFor
fn table_size_for(cap: i32) -> i32 {
    // Java's `>>>` masks the shift count to 5 bits, hence `wrapping_shr`.
    let n = u32::MAX.wrapping_shr((cap.wrapping_sub(1)).leading_zeros()) as i32;
    if n < 0 {
        1
    } else if n as usize >= MAXIMUM_CAPACITY {
        MAXIMUM_CAPACITY as i32
    } else {
        n + 1
    }
}

/// `java.util.HashMap` with default load factor 0.75.
pub struct JavaHashMap<K, V> {
    nodes: Vec<Option<Node<K, V>>>,
    free: Vec<usize>,
    /// Bucket heads; empty means Java's `table == null`.
    table: Vec<Link>,
    size: i32,
    threshold: i32,
}

impl<K, V> Default for JavaHashMap<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V> JavaHashMap<K, V> {
    /// `new HashMap<>()`.
    pub fn new() -> Self {
        JavaHashMap {
            nodes: Vec::new(),
            free: Vec::new(),
            table: Vec::new(),
            size: 0,
            threshold: 0,
        }
    }

    /// `new HashMap<>(initialCapacity)`.
    pub fn with_capacity(initial_capacity: usize) -> Self {
        let cap = initial_capacity.min(MAXIMUM_CAPACITY) as i32;
        JavaHashMap {
            threshold: table_size_for(cap),
            ..Self::new()
        }
    }

    pub fn len(&self) -> usize {
        self.size as usize
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    /// Current table length (`HashMap.capacity()` once allocated); 0 before the first insert.
    pub fn capacity(&self) -> usize {
        self.table.len()
    }

    /// Entries in Java iteration order.
    pub fn iter(&self) -> Iter<'_, K, V> {
        Iter {
            map: self,
            bucket: 0,
            cur: None,
            remaining: self.size as usize,
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, v)| v)
    }

    // port: java.util.HashMap#clear (keeps the table length)
    pub fn clear(&mut self) {
        if !self.table.is_empty() && self.size > 0 {
            self.size = 0;
            self.table.fill(None);
        }
        self.nodes.clear();
        self.free.clear();
    }

    fn nd(&self, i: usize) -> &Node<K, V> {
        self.nodes[i].as_ref().expect("live node")
    }

    fn nm(&mut self, i: usize) -> &mut Node<K, V> {
        self.nodes[i].as_mut().expect("live node")
    }

    fn alloc(&mut self, node: Node<K, V>) -> usize {
        if let Some(i) = self.free.pop() {
            self.nodes[i] = Some(node);
            i
        } else {
            self.nodes.push(Some(node));
            self.nodes.len() - 1
        }
    }

    fn dealloc(&mut self, i: usize) -> Node<K, V> {
        self.free.push(i);
        self.nodes[i].take().expect("live node")
    }

    fn index_in(&self, hash: i32) -> usize {
        (hash as u32 as usize) & (self.table.len() - 1)
    }

    fn is_red(&self, l: Link) -> bool {
        l.is_some_and(|i| self.nd(i).red)
    }
}

impl<K: JavaHash + Eq, V> JavaHashMap<K, V> {
    // port: java.util.HashMap#resize
    fn resize(&mut self) {
        let old_cap = self.table.len();
        let old_thr = self.threshold;
        let mut new_thr = 0i32;
        let new_cap;
        if old_cap > 0 {
            if old_cap >= MAXIMUM_CAPACITY {
                self.threshold = i32::MAX;
                return;
            }
            new_cap = old_cap << 1;
            if new_cap < MAXIMUM_CAPACITY && old_cap >= DEFAULT_INITIAL_CAPACITY {
                new_thr = old_thr << 1;
            }
        } else if old_thr > 0 {
            new_cap = old_thr as usize;
        } else {
            new_cap = DEFAULT_INITIAL_CAPACITY;
            new_thr = 12;
        }
        if new_thr == 0 {
            let ft = new_cap as f32 * 0.75;
            new_thr = if new_cap < MAXIMUM_CAPACITY && ft < MAXIMUM_CAPACITY as f32 {
                ft as i32
            } else {
                i32::MAX
            };
        }
        self.threshold = new_thr;
        let old = std::mem::replace(&mut self.table, vec![None; new_cap]);
        for (j, head) in old.into_iter().enumerate() {
            let Some(e) = head else { continue };
            if self.nd(e).next.is_none() {
                let i = self.index_in(self.nd(e).hash);
                self.table[i] = Some(e);
            } else if self.nd(e).tree {
                self.split(e, j, old_cap);
            } else {
                // Order-preserving split into `j` and `j + old_cap`.
                let (mut lo_head, mut lo_tail, mut hi_head, mut hi_tail): (Link, Link, Link, Link) =
                    (None, None, None, None);
                let mut cur = Some(e);
                while let Some(c) = cur {
                    let next = self.nd(c).next;
                    if (self.nd(c).hash as u32 as usize) & old_cap == 0 {
                        match lo_tail {
                            None => lo_head = Some(c),
                            Some(t) => self.nm(t).next = Some(c),
                        }
                        lo_tail = Some(c);
                    } else {
                        match hi_tail {
                            None => hi_head = Some(c),
                            Some(t) => self.nm(t).next = Some(c),
                        }
                        hi_tail = Some(c);
                    }
                    cur = next;
                }
                if let Some(t) = lo_tail {
                    self.nm(t).next = None;
                    self.table[j] = lo_head;
                }
                if let Some(t) = hi_tail {
                    self.nm(t).next = None;
                    self.table[j + old_cap] = hi_head;
                }
            }
        }
    }

    // port: java.util.HashMap#treeifyBin
    fn treeify_bin(&mut self, hash: i32) {
        if self.table.len() < MIN_TREEIFY_CAPACITY {
            self.resize();
            return;
        }
        let i = self.index_in(hash);
        let Some(hd) = self.table[i] else { return };
        let mut tl = None;
        let mut e = Some(hd);
        while let Some(c) = e {
            let n = self.nm(c);
            n.tree = true;
            n.prev = tl;
            tl = Some(c);
            e = n.next;
        }
        self.treeify(hd);
    }

    // port: java.util.HashMap.TreeNode#root
    fn root_of(&self, mut r: usize) -> usize {
        while let Some(p) = self.nd(r).parent {
            r = p;
        }
        r
    }

    // port: java.util.HashMap.TreeNode#moveRootToFront
    fn move_root_to_front(&mut self, root: usize) {
        let index = self.index_in(self.nd(root).hash);
        let first = self.table[index];
        if first != Some(root) {
            self.table[index] = Some(root);
            let rp = self.nd(root).prev;
            let rn = self.nd(root).next;
            if let Some(rn) = rn {
                self.nm(rn).prev = rp;
            }
            if let Some(rp) = rp {
                self.nm(rp).next = rn;
            }
            if let Some(f) = first {
                self.nm(f).prev = Some(root);
            }
            let r = self.nm(root);
            r.next = first;
            r.prev = None;
        }
    }

    // port: java.util.HashMap.TreeNode#untreeify
    fn untreeify(&mut self, first: usize) -> usize {
        let mut q = Some(first);
        while let Some(c) = q {
            let n = self.nm(c);
            n.tree = false;
            q = n.next;
        }
        first
    }

    // port: java.util.HashMap.TreeNode#rotateLeft
    fn rotate_left(&mut self, mut root: usize, p: usize) -> usize {
        if let Some(r) = self.nd(p).right {
            let rl = self.nd(r).left;
            self.nm(p).right = rl;
            if let Some(rl) = rl {
                self.nm(rl).parent = Some(p);
            }
            let pp = self.nd(p).parent;
            self.nm(r).parent = pp;
            match pp {
                None => {
                    root = r;
                    self.nm(r).red = false;
                }
                Some(pp) if self.nd(pp).left == Some(p) => self.nm(pp).left = Some(r),
                Some(pp) => self.nm(pp).right = Some(r),
            }
            self.nm(r).left = Some(p);
            self.nm(p).parent = Some(r);
        }
        root
    }

    // port: java.util.HashMap.TreeNode#rotateRight
    fn rotate_right(&mut self, mut root: usize, p: usize) -> usize {
        if let Some(l) = self.nd(p).left {
            let lr = self.nd(l).right;
            self.nm(p).left = lr;
            if let Some(lr) = lr {
                self.nm(lr).parent = Some(p);
            }
            let pp = self.nd(p).parent;
            self.nm(l).parent = pp;
            match pp {
                None => {
                    root = l;
                    self.nm(l).red = false;
                }
                Some(pp) if self.nd(pp).right == Some(p) => self.nm(pp).right = Some(l),
                Some(pp) => self.nm(pp).left = Some(l),
            }
            self.nm(l).right = Some(p);
            self.nm(p).parent = Some(l);
        }
        root
    }

    // port: java.util.HashMap.TreeNode#balanceInsertion
    fn balance_insertion(&mut self, mut root: usize, mut x: usize) -> usize {
        self.nm(x).red = true;
        loop {
            let Some(xp) = self.nd(x).parent else {
                self.nm(x).red = false;
                return x;
            };
            if !self.nd(xp).red {
                return root;
            }
            let Some(xpp) = self.nd(xp).parent else {
                return root;
            };
            let xppl = self.nd(xpp).left;
            let xppr = self.nd(xpp).right;
            if Some(xp) == xppl {
                if let Some(u) = xppr.filter(|&u| self.nd(u).red) {
                    self.nm(u).red = false;
                    self.nm(xp).red = false;
                    self.nm(xpp).red = true;
                    x = xpp;
                } else {
                    let (mut xp, mut xpp) = (Some(xp), Some(xpp));
                    if self.nd(xp.unwrap()).right == Some(x) {
                        x = xp.unwrap();
                        root = self.rotate_left(root, x);
                        xp = self.nd(x).parent;
                        xpp = xp.and_then(|p| self.nd(p).parent);
                    }
                    if let Some(xp) = xp {
                        self.nm(xp).red = false;
                        if let Some(xpp) = xpp {
                            self.nm(xpp).red = true;
                            root = self.rotate_right(root, xpp);
                        }
                    }
                }
            } else if let Some(u) = xppl.filter(|&u| self.nd(u).red) {
                self.nm(u).red = false;
                self.nm(xp).red = false;
                self.nm(xpp).red = true;
                x = xpp;
            } else {
                let (mut xp, mut xpp) = (Some(xp), Some(xpp));
                if self.nd(xp.unwrap()).left == Some(x) {
                    x = xp.unwrap();
                    root = self.rotate_right(root, x);
                    xp = self.nd(x).parent;
                    xpp = xp.and_then(|p| self.nd(p).parent);
                }
                if let Some(xp) = xp {
                    self.nm(xp).red = false;
                    if let Some(xpp) = xpp {
                        self.nm(xpp).red = true;
                        root = self.rotate_left(root, xpp);
                    }
                }
            }
        }
    }

    // port: java.util.HashMap.TreeNode#balanceDeletion
    fn balance_deletion(&mut self, mut root: usize, mut x: Link) -> usize {
        loop {
            let Some(xi) = x else { return root };
            if xi == root {
                return root;
            }
            let Some(xp0) = self.nd(xi).parent else {
                self.nm(xi).red = false;
                return xi;
            };
            if self.nd(xi).red {
                self.nm(xi).red = false;
                return root;
            }
            let mut xp = Some(xp0);
            if self.nd(xp0).left == Some(xi) {
                let mut xpr = self.nd(xp0).right;
                if let Some(s) = xpr.filter(|&s| self.nd(s).red) {
                    self.nm(s).red = false;
                    self.nm(xp0).red = true;
                    root = self.rotate_left(root, xp0);
                    xp = self.nd(xi).parent;
                    xpr = xp.and_then(|p| self.nd(p).right);
                }
                match xpr {
                    None => x = xp,
                    Some(s) => {
                        let sl = self.nd(s).left;
                        let sr = self.nd(s).right;
                        if !self.is_red(sr) && !self.is_red(sl) {
                            self.nm(s).red = true;
                            x = xp;
                        } else {
                            let mut xpr = Some(s);
                            if !self.is_red(sr) {
                                if let Some(sl) = sl {
                                    self.nm(sl).red = false;
                                }
                                self.nm(s).red = true;
                                root = self.rotate_right(root, s);
                                xp = self.nd(xi).parent;
                                xpr = xp.and_then(|p| self.nd(p).right);
                            }
                            if let Some(w) = xpr {
                                let c = xp.is_some_and(|p| self.nd(p).red);
                                self.nm(w).red = c;
                                if let Some(sr) = self.nd(w).right {
                                    self.nm(sr).red = false;
                                }
                            }
                            if let Some(p) = xp {
                                self.nm(p).red = false;
                                root = self.rotate_left(root, p);
                            }
                            x = Some(root);
                        }
                    }
                }
            } else {
                let mut xpl = self.nd(xp0).left;
                if let Some(s) = xpl.filter(|&s| self.nd(s).red) {
                    self.nm(s).red = false;
                    self.nm(xp0).red = true;
                    root = self.rotate_right(root, xp0);
                    xp = self.nd(xi).parent;
                    xpl = xp.and_then(|p| self.nd(p).left);
                }
                match xpl {
                    None => x = xp,
                    Some(s) => {
                        let sl = self.nd(s).left;
                        let sr = self.nd(s).right;
                        if !self.is_red(sl) && !self.is_red(sr) {
                            self.nm(s).red = true;
                            x = xp;
                        } else {
                            let mut xpl = Some(s);
                            if !self.is_red(sl) {
                                if let Some(sr) = sr {
                                    self.nm(sr).red = false;
                                }
                                self.nm(s).red = true;
                                root = self.rotate_left(root, s);
                                xp = self.nd(xi).parent;
                                xpl = xp.and_then(|p| self.nd(p).left);
                            }
                            if let Some(w) = xpl {
                                let c = xp.is_some_and(|p| self.nd(p).red);
                                self.nm(w).red = c;
                                if let Some(sl) = self.nd(w).left {
                                    self.nm(sl).red = false;
                                }
                            }
                            if let Some(p) = xp {
                                self.nm(p).red = false;
                                root = self.rotate_right(root, p);
                            }
                            x = Some(root);
                        }
                    }
                }
            }
        }
    }

    // port: java.util.HashMap.TreeNode#split
    fn split(&mut self, b: usize, index: usize, bit: usize) {
        let (mut lo_head, mut lo_tail, mut hi_head, mut hi_tail): (Link, Link, Link, Link) =
            (None, None, None, None);
        let (mut lc, mut hc) = (0, 0);
        let mut e = Some(b);
        while let Some(c) = e {
            let next = self.nd(c).next;
            self.nm(c).next = None;
            if (self.nd(c).hash as u32 as usize) & bit == 0 {
                self.nm(c).prev = lo_tail;
                match lo_tail {
                    None => lo_head = Some(c),
                    Some(t) => self.nm(t).next = Some(c),
                }
                lo_tail = Some(c);
                lc += 1;
            } else {
                self.nm(c).prev = hi_tail;
                match hi_tail {
                    None => hi_head = Some(c),
                    Some(t) => self.nm(t).next = Some(c),
                }
                hi_tail = Some(c);
                hc += 1;
            }
            e = next;
        }
        if let Some(lh) = lo_head {
            if lc <= UNTREEIFY_THRESHOLD {
                self.table[index] = Some(self.untreeify(lh));
            } else {
                self.table[index] = Some(lh);
                if hi_head.is_some() {
                    self.treeify(lh);
                }
            }
        }
        if let Some(hh) = hi_head {
            if hc <= UNTREEIFY_THRESHOLD {
                self.table[index + bit] = Some(self.untreeify(hh));
            } else {
                self.table[index + bit] = Some(hh);
                if lo_head.is_some() {
                    self.treeify(hh);
                }
            }
        }
    }

    // port: java.util.HashMap.TreeNode#removeTreeNode
    fn remove_tree_node(&mut self, this: usize, movable: bool) {
        let index = self.index_in(self.nd(this).hash);
        let mut root = self.table[index].expect("bin of a live node");
        let succ = self.nd(this).next;
        let pred = self.nd(this).prev;
        let first = match pred {
            None => {
                self.table[index] = succ;
                succ
            }
            Some(pr) => {
                self.nm(pr).next = succ;
                self.table[index]
            }
        };
        if let Some(s) = succ {
            self.nm(s).prev = pred;
        }
        let Some(first) = first else { return };
        if self.nd(root).parent.is_some() {
            root = self.root_of(root);
        }
        if movable
            && (self.nd(root).right.is_none()
                || self
                    .nd(root)
                    .left
                    .is_none_or(|rl| self.nd(rl).left.is_none()))
        {
            self.table[index] = Some(self.untreeify(first)); // too small
            return;
        }
        let p = this;
        let (pl, pr) = (self.nd(p).left, self.nd(p).right);
        let replacement = match (pl, pr) {
            (Some(pl), Some(pr)) => {
                let mut s = pr;
                while let Some(sl) = self.nd(s).left {
                    s = sl;
                }
                let c = self.nd(s).red;
                self.nm(s).red = self.nd(p).red;
                self.nm(p).red = c;
                let sr = self.nd(s).right;
                let pp = self.nd(p).parent;
                if s == pr {
                    self.nm(p).parent = Some(s);
                    self.nm(s).right = Some(p);
                } else {
                    let sp = self.nd(s).parent;
                    self.nm(p).parent = sp;
                    if let Some(sp) = sp {
                        if self.nd(sp).left == Some(s) {
                            self.nm(sp).left = Some(p);
                        } else {
                            self.nm(sp).right = Some(p);
                        }
                    }
                    self.nm(s).right = Some(pr);
                    self.nm(pr).parent = Some(s);
                }
                self.nm(p).left = None;
                self.nm(p).right = sr;
                if let Some(sr) = sr {
                    self.nm(sr).parent = Some(p);
                }
                self.nm(s).left = Some(pl);
                self.nm(pl).parent = Some(s);
                self.nm(s).parent = pp;
                match pp {
                    None => root = s,
                    Some(pp) if self.nd(pp).left == Some(p) => self.nm(pp).left = Some(s),
                    Some(pp) => self.nm(pp).right = Some(s),
                }
                sr.unwrap_or(p)
            }
            (Some(pl), None) => pl,
            (None, Some(pr)) => pr,
            (None, None) => p,
        };
        if replacement != p {
            let pp = self.nd(p).parent;
            self.nm(replacement).parent = pp;
            match pp {
                None => {
                    root = replacement;
                    self.nm(replacement).red = false;
                }
                Some(pp) if self.nd(pp).left == Some(p) => self.nm(pp).left = Some(replacement),
                Some(pp) => self.nm(pp).right = Some(replacement),
            }
            let n = self.nm(p);
            n.left = None;
            n.right = None;
            n.parent = None;
        }
        let r = if self.nd(p).red {
            root
        } else {
            self.balance_deletion(root, Some(replacement))
        };
        if replacement == p {
            // detach
            if let Some(pp) = self.nm(p).parent.take() {
                if self.nd(pp).left == Some(p) {
                    self.nm(pp).left = None;
                } else if self.nd(pp).right == Some(p) {
                    self.nm(pp).right = None;
                }
            }
        }
        if movable {
            self.move_root_to_front(r);
        }
    }
}

/// `-1` or `1` from a Java `Comparator` result.
fn dir_of(o: Ordering) -> i32 {
    o as i32
}

// port: java.util.HashMap.TreeNode#tieBreakOrder
// deviation: Java orders by class name, then `System.identityHashCode` (random per run), so
// its tree layout for equal-hash, non-`Comparable` keys is itself nondeterministic. We always
// go left. Equal-hash `String` keys never reach this (`compareTo` decides).
fn tie_break_order() -> i32 {
    -1
}

impl<K: JavaHash + Eq, V> JavaHashMap<K, V> {
    /// `put`: returns the previous value; an existing key keeps its original `K`.
    // port: java.util.HashMap#putVal
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let h = spread(key.java_hash());
        if self.table.is_empty() {
            self.resize();
        }
        let i = self.index_in(h);
        let existing = match self.table[i] {
            None => {
                let x = self.alloc(Node::new(h, key, value, None, false));
                self.table[i] = Some(x);
                None
            }
            Some(p) if self.nd(p).hash == h && self.nd(p).key == key => Some((p, value)),
            Some(p) if self.nd(p).tree => self.put_tree_val(p, h, key, value).err(),
            Some(mut p) => {
                let mut bin_count = 0;
                loop {
                    match self.nd(p).next {
                        None => {
                            let x = self.alloc(Node::new(h, key, value, None, false));
                            self.nm(p).next = Some(x);
                            if bin_count >= TREEIFY_THRESHOLD - 1 {
                                self.treeify_bin(h);
                            }
                            break None;
                        }
                        Some(e) if self.nd(e).hash == h && self.nd(e).key == key => {
                            break Some((e, value));
                        }
                        Some(e) => p = e,
                    }
                    bin_count += 1;
                }
            }
        };
        if let Some((e, v)) = existing {
            return Some(std::mem::replace(&mut self.nm(e).value, v));
        }
        self.size += 1;
        if self.size > self.threshold {
            self.resize();
        }
        None
    }

    pub fn get<Q: Equivalent<K> + ?Sized>(&self, key: &Q) -> Option<&V> {
        self.get_node(key).map(|i| &self.nd(i).value)
    }

    pub fn get_mut<Q: Equivalent<K> + ?Sized>(&mut self, key: &Q) -> Option<&mut V> {
        self.get_node(key).map(|i| &mut self.nm(i).value)
    }

    pub fn contains_key<Q: Equivalent<K> + ?Sized>(&self, key: &Q) -> bool {
        self.get_node(key).is_some()
    }

    // port: java.util.HashMap#getNode
    fn get_node<Q: Equivalent<K> + ?Sized>(&self, key: &Q) -> Link {
        if self.table.is_empty() {
            return None;
        }
        let h = spread(key.java_hash());
        let first = self.table[self.index_in(h)]?;
        let f = self.nd(first);
        if f.hash == h && key.equivalent(&f.key) {
            return Some(first);
        }
        let mut e = f.next?;
        if f.tree {
            return self.find(self.root_of(first), h, key);
        }
        loop {
            let n = self.nd(e);
            if n.hash == h && key.equivalent(&n.key) {
                return Some(e);
            }
            e = n.next?;
        }
    }

    // port: java.util.HashMap.TreeNode#find
    fn find<Q: Equivalent<K> + ?Sized>(&self, p: usize, h: i32, key: &Q) -> Link {
        let mut p = Some(p);
        while let Some(pi) = p {
            let n = self.nd(pi);
            let (pl, pr) = (n.left, n.right);
            if n.hash > h {
                p = pl;
            } else if n.hash < h {
                p = pr;
            } else if key.equivalent(&n.key) {
                return Some(pi);
            } else if pl.is_none() {
                p = pr;
            } else if pr.is_none() {
                p = pl;
            } else if let Some(o) = key.compare_key(&n.key).filter(|o| o.is_ne()) {
                p = if o.is_lt() { pl } else { pr };
            } else if let Some(q) = pr.and_then(|r| self.find(r, h, key)) {
                return Some(q);
            } else {
                p = pl;
            }
        }
        None
    }

    // port: java.util.HashMap.TreeNode#treeify
    fn treeify(&mut self, this: usize) {
        let mut root: Link = None;
        let mut x = Some(this);
        while let Some(xi) = x {
            let next = self.nd(xi).next;
            self.nm(xi).left = None;
            self.nm(xi).right = None;
            match root {
                None => {
                    self.nm(xi).parent = None;
                    self.nm(xi).red = false;
                    root = Some(xi);
                }
                Some(r) => {
                    let h = self.nd(xi).hash;
                    let mut p = r;
                    loop {
                        let ph = self.nd(p).hash;
                        let dir = if ph > h {
                            -1
                        } else if ph < h {
                            1
                        } else {
                            match self.nd(xi).key.java_compare(&self.nd(p).key) {
                                Some(o) if o.is_ne() => dir_of(o),
                                _ => tie_break_order(),
                            }
                        };
                        let xp = p;
                        let child = if dir <= 0 {
                            self.nd(p).left
                        } else {
                            self.nd(p).right
                        };
                        match child {
                            Some(c) => p = c,
                            None => {
                                self.nm(xi).parent = Some(xp);
                                if dir <= 0 {
                                    self.nm(xp).left = Some(xi);
                                } else {
                                    self.nm(xp).right = Some(xi);
                                }
                                root = Some(self.balance_insertion(r, xi));
                                break;
                            }
                        }
                    }
                }
            }
            x = next;
        }
        self.move_root_to_front(root.expect("non-empty bin"));
    }

    /// `Ok` = inserted; `Err` = key already present (node, value handed back).
    // port: java.util.HashMap.TreeNode#putTreeVal
    fn put_tree_val(&mut self, this: usize, h: i32, key: K, value: V) -> Result<(), (usize, V)> {
        let mut searched = false;
        let root = self.root_of(this);
        let mut p = root;
        loop {
            let ph = self.nd(p).hash;
            let dir = if ph > h {
                -1
            } else if ph < h {
                1
            } else if self.nd(p).key == key {
                return Err((p, value));
            } else {
                match key.java_compare(&self.nd(p).key) {
                    Some(o) if o.is_ne() => dir_of(o),
                    _ => {
                        if !searched {
                            searched = true;
                            let (l, r) = (self.nd(p).left, self.nd(p).right);
                            if let Some(q) = l.and_then(|ch| self.find(ch, h, &key)) {
                                return Err((q, value));
                            }
                            if let Some(q) = r.and_then(|ch| self.find(ch, h, &key)) {
                                return Err((q, value));
                            }
                        }
                        tie_break_order()
                    }
                }
            };
            let xp = p;
            let child = if dir <= 0 {
                self.nd(p).left
            } else {
                self.nd(p).right
            };
            if let Some(c) = child {
                p = c;
                continue;
            }
            let xpn = self.nd(xp).next;
            let x = self.alloc(Node::new(h, key, value, xpn, true));
            if dir <= 0 {
                self.nm(xp).left = Some(x);
            } else {
                self.nm(xp).right = Some(x);
            }
            self.nm(xp).next = Some(x);
            self.nm(x).parent = Some(xp);
            self.nm(x).prev = Some(xp);
            if let Some(xpn) = xpn {
                self.nm(xpn).prev = Some(x);
            }
            let r = self.balance_insertion(root, x);
            self.move_root_to_front(r);
            return Ok(());
        }
    }

    // port: java.util.HashMap#removeNode
    pub fn remove<Q: Equivalent<K> + ?Sized>(&mut self, key: &Q) -> Option<V> {
        if self.table.is_empty() {
            return None;
        }
        let h = spread(key.java_hash());
        let index = self.index_in(h);
        let mut p = self.table[index]?;
        let node = if self.nd(p).hash == h && key.equivalent(&self.nd(p).key) {
            p
        } else {
            let mut e = self.nd(p).next?;
            if self.nd(p).tree {
                self.find(self.root_of(p), h, key)?
            } else {
                loop {
                    let n = self.nd(e);
                    if n.hash == h && key.equivalent(&n.key) {
                        break e;
                    }
                    p = e;
                    e = n.next?;
                }
            }
        };
        if self.nd(node).tree {
            self.remove_tree_node(node, true);
        } else if node == p {
            self.table[index] = self.nd(node).next;
        } else {
            self.nm(p).next = self.nd(node).next;
        }
        self.size -= 1;
        Some(self.dealloc(node).value)
    }
}

impl<K: JavaHash + Eq + Clone, V: Clone> JavaHashMap<K, V> {
    // port: java.util.HashMap#putMapEntries
    fn put_map_entries(&mut self, m: &Self) {
        let s = m.size;
        if s > 0 {
            if self.table.is_empty() {
                let dt = (f64::from(s) / 0.75).ceil();
                let t = if dt < MAXIMUM_CAPACITY as f64 {
                    dt as i32
                } else {
                    MAXIMUM_CAPACITY as i32
                };
                if t > self.threshold {
                    self.threshold = table_size_for(t);
                }
            } else {
                while s > self.threshold && self.table.len() < MAXIMUM_CAPACITY {
                    self.resize();
                }
            }
            for (k, v) in m {
                self.insert(k.clone(), v.clone());
            }
        }
    }
}

/// `HashMap.clone()` / `new HashMap<>(m)`: pre-sized from `m.size()`, then re-inserted in `m`'s
/// iteration order, so the copy's capacity (and order) can differ from the original's.
impl<K: JavaHash + Eq + Clone, V: Clone> Clone for JavaHashMap<K, V> {
    fn clone(&self) -> Self {
        let mut m = Self::new();
        m.put_map_entries(self);
        m
    }
}

/// `new HashMap<>()` then `put` in order.
impl<K: JavaHash + Eq, V> FromIterator<(K, V)> for JavaHashMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let mut m = Self::new();
        for (k, v) in iter {
            m.insert(k, v);
        }
        m
    }
}

/// `AbstractMap.equals`: same mappings, order ignored.
impl<K: JavaHash + Eq, V: PartialEq> PartialEq for JavaHashMap<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.size == other.size && self.iter().all(|(k, v)| other.get(k) == Some(v))
    }
}

impl<K: fmt::Debug, V: fmt::Debug> fmt::Debug for JavaHashMap<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

pub struct Iter<'a, K, V> {
    map: &'a JavaHashMap<K, V>,
    bucket: usize,
    cur: Link,
    remaining: usize,
}

impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(i) = self.cur {
                let n = self.map.nd(i);
                self.cur = n.next;
                self.remaining -= 1;
                return Some((&n.key, &n.value));
            }
            self.cur = *self.map.table.get(self.bucket)?;
            self.bucket += 1;
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl<K, V> ExactSizeIterator for Iter<'_, K, V> {}

impl<'a, K, V> IntoIterator for &'a JavaHashMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// `java.util.HashSet` (a `HashMap<E, PRESENT>`).
pub struct JavaHashSet<K> {
    map: JavaHashMap<K, ()>,
}

impl<K> Default for JavaHashSet<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K> JavaHashSet<K> {
    pub fn new() -> Self {
        JavaHashSet {
            map: JavaHashMap::new(),
        }
    }

    pub fn with_capacity(initial_capacity: usize) -> Self {
        JavaHashSet {
            map: JavaHashMap::with_capacity(initial_capacity),
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Length of the backing table (`HashMap.table.length`, 0 before first insert).
    pub fn capacity(&self) -> usize {
        self.map.capacity()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &K> {
        self.map.iter().map(|(k, ())| k)
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }
}

impl<K: JavaHash + Eq> JavaHashSet<K> {
    /// `new HashSet<>(collection)`: `HashMap.newHashMap(max(size, 12))`, then `add` in order.
    pub fn from_collection<I>(c: I) -> Self
    where
        I: IntoIterator<Item = K>,
        I::IntoIter: ExactSizeIterator,
    {
        let it = c.into_iter();
        let n = it.len().max(12);
        let mut s = Self::with_capacity((n as f64 / 0.75).ceil() as usize);
        for k in it {
            s.insert(k);
        }
        s
    }

    /// `add`: true if newly added.
    pub fn insert(&mut self, k: K) -> bool {
        self.map.insert(k, ()).is_none()
    }

    pub fn contains<Q: Equivalent<K> + ?Sized>(&self, k: &Q) -> bool {
        self.map.contains_key(k)
    }

    pub fn remove<Q: Equivalent<K> + ?Sized>(&mut self, k: &Q) -> bool {
        self.map.remove(k).is_some()
    }
}

impl<K: JavaHash + Eq + Clone> Clone for JavaHashSet<K> {
    fn clone(&self) -> Self {
        JavaHashSet {
            map: self.map.clone(),
        }
    }
}

impl<K: JavaHash + Eq> FromIterator<K> for JavaHashSet<K> {
    fn from_iter<I: IntoIterator<Item = K>>(iter: I) -> Self {
        let mut s = Self::new();
        for k in iter {
            s.insert(k);
        }
        s
    }
}

impl<K: JavaHash + Eq> PartialEq for JavaHashSet<K> {
    fn eq(&self, other: &Self) -> bool {
        self.map == other.map
    }
}

impl<K: fmt::Debug> fmt::Debug for JavaHashSet<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}
