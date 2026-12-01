//! Multi-core runtime infrastructure: off-tick CPU compute pool, sharded concurrent chunk and
//! entity directories, spatial regions, and the multi-worker region scheduler.

pub mod chunk_store;
pub mod compute_pool;
pub mod entity_dir;
pub mod region;
pub mod scheduler;

pub use chunk_store::{PreparedChunk, ShardedChunkStore};
pub use compute_pool::ComputePool;
pub use entity_dir::{EntitySnapshot, ShardedEntityDirectory};
pub use region::{
    GlobalEvent, RegionConfig, RegionCoord, RegionInbox, RegionMsg, ServerMetrics, ThreadingMode,
};
pub use scheduler::RegionScheduler;
