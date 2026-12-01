//! Differential runner against vanilla 26.3 (`#[cfg(feature = "vanilla-diff")]`).

#[cfg(feature = "vanilla-diff")]
pub mod runner {
    use std::fs;
    use std::io::Write;
    use std::net::{SocketAddr, TcpListener};
    use std::path::Path;
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::time::{Duration, Instant};

    use anyhow::{Context, Result, bail};

    pub struct VanillaProcess {
        child: Child,
        stdin: Option<ChildStdin>,
        pub addr: SocketAddr,
        _dir: std::path::PathBuf,
    }

    impl VanillaProcess {
        pub fn spawn(jar_path: &Path, work_dir: &Path) -> Result<Self> {
            fs::create_dir_all(work_dir)?;
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let port = listener.local_addr()?.port();
            drop(listener);

            fs::write(work_dir.join("eula.txt"), "eula=true\n")?;
            fs::write(
                work_dir.join("server.properties"),
                format!(
                    "server-ip=127.0.0.1\n\
                     server-port={port}\n\
                     online-mode=false\n\
                     white-list=false\n\
                     enforce-whitelist=false\n\
                     level-type=minecraft\\:flat\n\
                     spawn-protection=0\n\
                     view-distance=10\n"
                ),
            )?;

            let mut child = Command::new("java")
                .arg("-Xmx1G")
                .arg("-jar")
                .arg(jar_path)
                .arg("nogui")
                .current_dir(work_dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .context("spawn vanilla java server")?;
            let stdin = child.stdin.take();

            let addr: SocketAddr = format!("127.0.0.1:{port}").parse()?;
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(45) {
                if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok() {
                    return Ok(Self {
                        child,
                        stdin,
                        addr,
                        _dir: work_dir.to_path_buf(),
                    });
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            bail!("Vanilla server did not open port {port} within 45s");
        }

        pub fn send_command(&mut self, cmd: &str) -> Result<()> {
            let stdin = self
                .stdin
                .as_mut()
                .context("vanilla stdin already closed")?;
            writeln!(stdin, "{cmd}")?;
            stdin.flush()?;
            Ok(())
        }
    }

    impl Drop for VanillaProcess {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
