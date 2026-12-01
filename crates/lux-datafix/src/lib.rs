//! port: net.minecraft.util.datafix.DataFixers @26.3

pub mod data_fixers;
pub mod fixes;
pub mod types;
pub mod world_upgrader;

pub use data_fixers::DataFixer;
pub use types::{DataFix, DataFixType, Schema};
pub use world_upgrader::{WorldUpgradeReport, upgrade_world};
