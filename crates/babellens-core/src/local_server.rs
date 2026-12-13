use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::{Child, Command};

use crate::error::{BabelError, Result};
use crate::hardware::recommended_llm_threads;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalServerStatus {
    pub running: bool,
    pub base_url: String,
    pub model_path: Option<PathBuf>,
    pub detected_external: Option<String>,
    pub bundled_bin: Option<PathBuf>,
}

/// Locate a bundled or installed `llama-server` executable.
/// Search order: `<exe_dir>/bin/llama-server(.exe)`, `<exe_dir>/llama-server(.exe)`,
/// `<models_dir>/bin/llama-server(.exe)`, then system `PATH`.
pub fn find_bundled_llama_server(models_dir: &Path) -> Option<PathBuf> {
    let bin_name = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for candidate in [dir.join("bin").join(bin_name), dir.join(bin_name)] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let in_models = models_dir.join("bin").join(bin_name);
    if in_models.is_file() {
        return Some(in_models);
    }

    if let Some(paths) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&paths) {
            let candidate = p.join(bin_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

/// Pick an available loopback TCP port on `127.0.0.1`, preferring `preferred` and falling back
/// to an OS-assigned ephemeral port (`127.0.0.1:0`) if `preferred` is busy.
pub fn pick_free_loopback_port(preferred: u16) -> u16 {
    if preferred != 0
        && let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", preferred))
    {
        return listener.local_addr().map(|a| a.port()).unwrap_or(preferred);
    }
    if let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", 0))
        && let Ok(addr) = listener.local_addr()
    {
        return addr.port();
    }
    preferred
}

/// Manages an optional local `llama-server` child process for fully offline GGUF translation/vision,
/// and probes common local OpenAI-compatible runtimes (Ollama, LM Studio, llama-server).
pub struct LocalLlamaServer {
    child: Option<Child>,
    port: u16,
    model_path: Option<PathBuf>,
}

impl LocalLlamaServer {
    pub fn new(port: u16) -> Self {
        Self {
            child: None,
            port,
            model_path: None,
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    pub fn is_running(&mut self) -> bool {
        match &mut self.child {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => false,
        }
    }

    /// Start `llama-server` with the given GGUF model path and wait until `/health` responds OK.
    pub async fn start(&mut self, llama_server_bin: &Path, gguf_path: &Path) -> Result<()> {
        self.stop().await;
        if !gguf_path.exists() {
            return Err(BabelError::ModelNotInstalled(
                gguf_path.to_string_lossy().to_string(),
            ));
        }

        // Re-pick a guaranteed-free port before every spawn so two BabelLens instances
        // or a closing previous instance can never collide on the same loopback port.
        self.port = pick_free_loopback_port(self.port);

        let threads = recommended_llm_threads().to_string();
        let mut cmd = Command::new(llama_server_bin);
        if let Some(bin_dir) = llama_server_bin.parent()
            && !bin_dir.as_os_str().is_empty()
        {
            // Ensure ggml-cpu-*.dll backend plugins next to llama-server.exe are always found.
            cmd.current_dir(bin_dir);
        }
        cmd.arg("-m")
            .arg(gguf_path)
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(self.port.to_string())
            .arg("-c")
            .arg("2048")
            .arg("-t")
            .arg(&threads)
            .arg("-ngl")
            .arg("99")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        #[cfg(windows)]
        {
            // CREATE_NO_WINDOW: keep local translation daemon completely silent with no console flash.
            cmd.creation_flags(0x0800_0000);
        }

        let child = cmd
            .spawn()
            .map_err(|e| {
                BabelError::Provider {
                    provider: "llama-server".into(),
                    message: format!(
                        "failed to spawn '{}' (install llama.cpp or point Translate to Ollama/Custom endpoint): {e}",
                        llama_server_bin.display()
                    ),
                }
            })?;

        self.child = Some(child);
        self.model_path = Some(gguf_path.to_path_buf());

        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()?;
        let health_url = format!("http://127.0.0.1:{}/health", self.port);

        for _ in 0..40 {
            if let Some(c) = self.child.as_mut()
                && let Ok(Some(status)) = c.try_wait()
            {
                self.child = None;
                self.model_path = None;
                return Err(BabelError::Provider {
                    provider: "llama-server".into(),
                    message: format!("local llama-server exited prematurely ({status})"),
                });
            }
            if let Ok(resp) = client.get(&health_url).send().await
                && resp.status().is_success()
            {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        self.stop().await;
        Err(BabelError::Provider {
            provider: "llama-server".into(),
            message: "timed out waiting for local llama-server /health".into(),
        })
    }

    pub async fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill().await;
            let _ = c.wait().await;
        }
        self.model_path = None;
    }

    pub async fn status(&mut self, models_dir: &Path) -> LocalServerStatus {
        let running = self.is_running();
        let detected_external = if running {
            None
        } else {
            probe_local_endpoints().await
        };
        LocalServerStatus {
            running,
            base_url: self.base_url(),
            model_path: self.model_path.clone(),
            detected_external,
            bundled_bin: find_bundled_llama_server(models_dir),
        }
    }
}

/// Probe well-known local OpenAI-compatible servers (Ollama, LM Studio, llama.cpp default port).
pub async fn probe_local_endpoints() -> Option<String> {
    let candidates = [
        ("Ollama", "http://127.0.0.1:11434/v1/models"),
        ("LM Studio", "http://127.0.0.1:1234/v1/models"),
        ("llama-server", "http://127.0.0.1:8080/health"),
    ];
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(450))
        .build()
        .ok()?;
    for (name, url) in candidates {
        if let Ok(resp) = client.get(url).send().await
            && resp.status().is_success()
        {
            return Some(format!("{name} ({url})"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_free_loopback_port_avoids_busy_preferred_port() {
        let occupied = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let busy_port = occupied.local_addr().unwrap().port();

        let picked = pick_free_loopback_port(busy_port);
        assert_ne!(picked, 0);
        assert_ne!(picked, busy_port);

        // Confirm the picked port is actually bindable.
        let check = std::net::TcpListener::bind(("127.0.0.1", picked));
        assert!(check.is_ok(), "picked port {picked} should be free");
    }
}
