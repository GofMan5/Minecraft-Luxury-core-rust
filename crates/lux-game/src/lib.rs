//! Game engine (`lux-game`): multi-core regionized world simulation, vanilla parity logic,
//! commands, and IO/game seam (`server::network::connection`).
//!
//! Zero tokio, zero raw sockets, zero `unsafe`.
// One Java class per module mirrors packages like `commands.Commands`.
#![allow(clippy::module_inception)]

pub mod advancements;
pub mod commands;
pub mod gametest;
pub mod runtime;
pub mod server;
pub mod stats;
pub mod world;
