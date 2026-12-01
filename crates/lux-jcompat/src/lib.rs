//! Java semantics the port depends on bit-for-bit (docs/ARCHITECTURE.md §7.3).
//!
//! Everything here is checked against vectors produced by the JVM running the vanilla
//! jar (see `tests` modules); the numbers are embedded, never Java source.

pub mod fastutil;
pub mod java_hash;
pub mod java_util;
mod md5;
pub mod mth;
mod mth_atan_tab;
pub mod number;
pub mod random;
pub mod strict_math;
pub mod string;

pub use fastutil::{
    IntOpenHashMap, IntOpenHashSet, LongOpenHashMap, LongOpenHashSet, ObjOpenHashMap,
    ObjOpenHashSet,
};
pub use java_hash::JavaHash;
pub use java_util::{Equivalent, JavaHashMap, JavaHashSet};
pub use string::JavaString;
