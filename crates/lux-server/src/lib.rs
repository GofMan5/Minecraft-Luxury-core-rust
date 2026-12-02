//! Dedicated server: IO side of the seam (ARCHITECTURE §5, §10.3).

pub mod authlib;
pub mod console;
pub mod dedicated;
pub mod install;
pub mod jsonrpc;
pub mod main_loop;
pub mod network;
pub mod query;
pub mod rcon;
pub mod ui_bridge;

pub use lux_game::runtime::region::ThreadingMode;
