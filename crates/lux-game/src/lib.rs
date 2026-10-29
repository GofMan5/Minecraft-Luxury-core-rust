//! The game thread (ARCHITECTURE §5): everything vanilla runs on the server thread.
//! Sockets, tokio and threads live in `lux-server`; the seam is `server::network::connection`.
// One Java class per module mirrors packages like `commands.Commands`.
#![allow(clippy::module_inception)]

/// Code not ported yet: `todo_port!("Class#method")`.
#[macro_export]
macro_rules! todo_port {
    ($s:literal) => {
        todo!($s)
    };
}

pub mod commands;
pub mod server;
pub mod world;
