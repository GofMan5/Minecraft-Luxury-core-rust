//! port: net.minecraft.CrashReport @26.3

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::server::players::admin_lists::{format_iso_filename_timestamp, format_utc_mc_timestamp};

#[derive(Debug, Clone)]
pub struct CrashReport {
    pub title: String,
    pub detail: String,
    pub extra_sections: Vec<(String, String)>,
}

impl CrashReport {
    pub fn new(title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            detail: detail.into(),
            extra_sections: Vec::new(),
        }
    }

    pub fn add_section(&mut self, name: impl Into<String>, body: impl Into<String>) {
        self.extra_sections.push((name.into(), body.into()));
    }

    pub fn friendly_report(&self) -> String {
        let ts = format_utc_mc_timestamp(SystemTime::now());
        let mut out = format!(
            "---- Minecraft Crash Report ----\n\
             // Luxury Core (Rust 26.3)\n\n\
             Time: {ts}\n\
             Description: {}\n\n\
             {}\n\n\
             -- System Details --\n\
             Details:\n\
             \tMinecraft Version: {}\n\
             \tMinecraft Version ID: {}\n\
             \tOperating System: {} ({})\n\
             \tDataVersion: {}\n",
            self.title,
            self.detail,
            lux_data::version::NAME,
            lux_data::version::ID,
            std::env::consts::OS,
            std::env::consts::ARCH,
            lux_data::version::DATA_VERSION,
        );
        for (name, body) in &self.extra_sections {
            out.push_str(&format!("\n-- {name} --\n{body}\n"));
        }
        out
    }

    pub fn save_to_dir(&self, base_dir: &Path) -> std::io::Result<PathBuf> {
        let dir = base_dir.join("crash-reports");
        fs::create_dir_all(&dir)?;
        let ts = format_iso_filename_timestamp(SystemTime::now());
        let path = dir.join(format!("crash-{ts}-server.txt"));
        fs::write(&path, self.friendly_report())?;
        Ok(path)
    }
}
