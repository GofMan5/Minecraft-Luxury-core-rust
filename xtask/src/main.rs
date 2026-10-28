//! Dev tooling: `cargo xtask <fetch|extract|codegen|port-check|diff>` (ARCHITECTURE §8.3).
//!
//! Everything vanilla lives outside the repo, under `$LUX_VANILLA_DIR`
//! (default `D:\Projects\mc-reference\vanilla`): the server jar, `generated/`, `src/`.

mod codegen;
mod java_norm;
mod port_check;

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const VERSION: &str = "26.3";
const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Download the server jar from Mojang's manifest and verify its SHA-1.
    Fetch,
    /// Run the data generator (`--reports --server`) and tools/extractor into `generated/`.
    Extract {
        /// java executable (JDK 25); default `$LUX_JAVA` or the reference JDK.
        #[arg(long)]
        java: Option<PathBuf>,
    },
    /// Regenerate crates/lux-data/src/gen from `generated/`.
    Codegen {
        /// Only report stale files, exit 1 if any.
        #[arg(long)]
        check: bool,
    },
    /// Check `// port:` anchors against the decompiled source.
    PortCheck {
        /// Fill `h=????????` and stale hashes.
        #[arg(long, conflicts_with = "deviations")]
        update: bool,
        /// List `// deviation:` comments.
        #[arg(long)]
        deviations: bool,
        /// Decompiled source root; default `$LUX_VANILLA_DIR/src`.
        #[arg(long)]
        src: Option<PathBuf>,
        /// Source of the previous version, for diffs of drifted methods.
        #[arg(long)]
        old_src: Option<PathBuf>,
    },
    /// Behaviour diff against a vanilla server (not implemented yet).
    Diff,
}

fn vanilla_dir() -> PathBuf {
    std::env::var_os("LUX_VANILLA_DIR").map_or_else(
        || PathBuf::from(r"D:\Projects\mc-reference\vanilla"),
        PathBuf::from,
    )
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask is in the workspace")
        .to_path_buf()
}

fn sha1_hex(bytes: &[u8]) -> String {
    Sha1::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn fetch() -> Result<()> {
    let out = vanilla_dir().join(format!("server-{VERSION}.jar"));
    tokio::runtime::Runtime::new()?.block_on(async {
        let get = |url: String| async move {
            reqwest::get(&url)
                .await?
                .error_for_status()
                .with_context(|| url.clone())
        };
        let manifest: serde_json::Value = get(MANIFEST.into()).await?.json().await?;
        let entry = manifest["versions"]
            .as_array()
            .and_then(|v| v.iter().find(|e| e["id"] == VERSION))
            .with_context(|| format!("{VERSION} not in manifest"))?;
        let version: serde_json::Value = get(entry["url"].as_str().context("version url")?.into())
            .await?
            .json()
            .await?;
        let server = &version["downloads"]["server"];
        let want = server["sha1"].as_str().context("server sha1")?;
        if std::fs::read(&out).is_ok_and(|b| sha1_hex(&b) == want) {
            println!("{} already present", out.display());
            return Ok(());
        }
        let bytes = get(server["url"].as_str().context("server url")?.into())
            .await?
            .bytes()
            .await?;
        let got = sha1_hex(&bytes);
        ensure!(
            got == want,
            "SHA-1 mismatch: got {got}, manifest says {want}"
        );
        std::fs::create_dir_all(vanilla_dir())?;
        std::fs::write(&out, &bytes)?;
        println!("{} ({got})", out.display());
        Ok(())
    })
}

fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd.status().with_context(|| format!("{cmd:?}"))?;
    ensure!(status.success(), "{cmd:?} failed: {status}");
    Ok(())
}

fn jars(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| dir.display().to_string())?
        .collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if e.file_type()?.is_dir() {
            jars(&e.path(), out)?;
        } else if e.path().extension().is_some_and(|x| x == "jar") {
            out.push(e.path());
        }
    }
    Ok(())
}

fn extract(java: Option<PathBuf>) -> Result<()> {
    let java = java
        .or_else(|| std::env::var_os("LUX_JAVA").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(r"D:\Projects\mc-reference\jdk25\bin\java.exe"));
    let dir = vanilla_dir();
    let jar = format!("server-{VERSION}.jar");
    ensure!(
        dir.join(&jar).exists(),
        "{} missing, run `cargo xtask fetch`",
        dir.join(&jar).display()
    );
    // The bundler unpacks versions/ and libraries/ into the working directory.
    run(Command::new(&java).current_dir(&dir).args([
        "-DbundlerMainClass=net.minecraft.data.Main",
        "-jar",
        &jar,
        "--reports",
        "--server",
        "--output",
        "generated",
    ]))?;

    let mut cp = vec![dir.join(format!("versions/{VERSION}/{jar}"))];
    jars(&dir.join("libraries"), &mut cp)?;
    let cp = std::env::join_paths(&cp)?;
    let out = dir.join("generated/extractor.json");
    run(Command::new(&java)
        .current_dir(&dir)
        .arg("-cp")
        .arg(cp)
        .arg(repo().join("tools/extractor/Extractor.java"))
        .arg(&out)
        .arg(dir.join(&jar)))?;
    println!(
        "wrote {} and {}",
        dir.join("generated/reports").display(),
        out.display()
    );
    Ok(())
}

fn main() -> Result<ExitCode> {
    match Cli::parse().cmd {
        Cmd::Fetch => fetch()?,
        Cmd::Extract { java } => extract(java)?,
        Cmd::Codegen { check } => {
            let files = codegen::generate(&vanilla_dir().join("generated"))?;
            let stale = codegen::write(&files, &repo().join("crates/lux-data/src/gen"), check)?;
            match (check, stale.is_empty()) {
                (_, true) => println!("lux-data up to date"),
                (true, false) => {
                    eprintln!("stale: {}", stale.join(", "));
                    return Ok(ExitCode::FAILURE);
                }
                (false, false) => println!("wrote {}", stale.join(", ")),
            }
        }
        Cmd::PortCheck {
            update,
            deviations,
            src,
            old_src,
        } => {
            let mode = if update {
                port_check::Mode::Update
            } else if deviations {
                port_check::Mode::Deviations
            } else {
                port_check::Mode::Check
            };
            let src = match src {
                Some(s) => vec![s],
                None => reference_roots(&vanilla_dir()),
            };
            let old_src = old_src.map(|o| vec![o]);
            let r = port_check::run(&repo().join("crates"), &src, old_src.as_deref(), mode)?;
            print!("{}", r.log);
            println!(
                "{:<48} {:>7} {:>5} {:>10}",
                "package", "ported", "todo", "unanchored"
            );
            for (pkg, c) in &r.per_package {
                println!(
                    "{pkg:<48} {:>7} {:>5} {:>10}",
                    c.ported, c.todo, c.unanchored
                );
            }
            if !r.ok {
                return Ok(ExitCode::FAILURE);
            }
        }
        Cmd::Diff => bail!(
            "`diff` is not implemented yet: it needs the M2 golden/difftest harness (ARCHITECTURE §8.3)"
        ),
    }
    Ok(ExitCode::SUCCESS)
}

/// `vanilla/src` first, then every unpacked library source (`vanilla/libs/*-src`).
fn reference_roots(vanilla: &Path) -> Vec<PathBuf> {
    let mut roots = vec![vanilla.join("src")];
    if let Ok(dir) = std::fs::read_dir(vanilla.join("libs")) {
        let mut libs: Vec<_> = dir
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir() && p.to_string_lossy().ends_with("-src"))
            .collect();
        libs.sort();
        roots.extend(libs);
    }
    roots
}
