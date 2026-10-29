//! port: net.minecraft.server.packs.VanillaPackResources @26.3

use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("vanilla pack not installed at {0} (run `luxd install --jar <server.jar>`)")]
    NotInstalled(String),
    #[error("{path}: {msg}")]
    Invalid { path: String, msg: String },
}

/// Installed vanilla data (`<server>/vanilla/26.3/data/minecraft`), loaded once at startup.
#[derive(Debug, Default)]
pub struct VanillaPack {}

impl VanillaPack {
    pub fn load(_dir: &Path) -> Result<VanillaPack, PackError> {
        crate::todo_port!("VanillaPackResources#<init>")
    }

    /// Network id of `name` in a synced registry, in the order the client is sent.
    pub fn registry_id(&self, _registry: &str, _name: &str) -> Option<i32> {
        crate::todo_port!("RegistryDataCollector")
    }
}
