use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

#[cfg(windows)]
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
#[cfg(windows)]
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};

use crate::error::{BabelError, Result};
use crate::hardware::recommended_llm_threads;

/// Official prebuilt CPU `llama-server` release archive for Windows x64 standalone installs.
pub const LLAMA_SERVER_WIN_ZIP_URL: &str =
    "https://github.com/ggml-org/llama.cpp/releases/download/b13171/llama-b13171-bin-win-cpu-x64.zip";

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

/// Safely extract `llama-server.exe` and companion `.dll` libraries from a release ZIP archive
/// into `bin_dir`, stripping any nested folder prefixes and blocking zip-slip traversal.
pub fn extract_llama_runtime_zip(zip_path: &Path, bin_dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(bin_dir)?;
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| BabelError::Provider {
        provider: "llama-server".into(),
        message: format!("invalid llama-server archive: {e}"),
    })?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| BabelError::Provider {
            provider: "llama-server".into(),
            message: format!("failed to read archive entry: {e}"),
        })?;
        if entry.is_dir() {
            continue;
        }
        // Reject explicit traversal segments even before taking basename.
        if entry.name().contains("..") {
            continue;
        }
        let Some(fname) = Path::new(entry.name()).file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = fname.to_ascii_lowercase();
        if lower != "llama-server.exe" && !lower.ends_with(".dll") {
            continue;
        }
        let out_path = bin_dir.join(fname);
        let tmp_path = bin_dir.join(format!(".{fname}.tmp"));
        let mut out = std::fs::File::create(&tmp_path)?;
        std::io::copy(&mut entry, &mut out)?;
        drop(out);
        if out_path.exists() {
            let _ = std::fs::remove_file(&out_path);
        }
        std::fs::rename(&tmp_path, &out_path)?;
    }

    let server_exe = bin_dir.join("llama-server.exe");
    if server_exe.is_file() {
        Ok(server_exe)
    } else {
        Err(BabelError::Provider {
            provider: "llama-server".into(),
            message: "archive did not contain llama-server.exe".into(),
        })
    }
}

/// Ensure a local `llama-server` executable exists; on Windows standalone installs without a
/// bundled binary, automatically downloads and extracts the official `llama.cpp` runtime into `<models_dir>/bin/`.
pub async fn ensure_llama_server_binary<F>(models_dir: &Path, mut on_progress: F) -> Result<PathBuf>
where
    F: FnMut(u64, Option<u64>),
{
    if let Some(existing) = find_bundled_llama_server(models_dir) {
        return Ok(existing);
    }

    #[cfg(not(windows))]
    {
        let _ = &mut on_progress;
        return Err(BabelError::Provider {
            provider: "llama-server".into(),
            message: "llama-server is not installed on PATH; install llama.cpp or switch Translation Engine to Ollama / DeepSeek / OpenAI.".into(),
        });
    }

    #[cfg(windows)]
    {
        let bin_dir = models_dir.join("bin");
        tokio::fs::create_dir_all(&bin_dir).await?;
        let tmp_zip = bin_dir.join(".llama-server-win.zip.tmp");

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(600))
            .build()?;
        let resp = client
            .get(LLAMA_SERVER_WIN_ZIP_URL)
            .send()
            .await?
            .error_for_status()?;
        let total = resp.content_length();

        let mut file = tokio::fs::File::create(&tmp_zip).await?;
        let mut downloaded = 0u64;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            file.write_all(&bytes).await?;
            downloaded += bytes.len() as u64;
            on_progress(downloaded, total);
        }
        file.flush().await?;
        drop(file);

        let zip_for_extract = tmp_zip.clone();
        let bin_for_extract = bin_dir.clone();
        let extracted = tokio::task::spawn_blocking(move || {
            extract_llama_runtime_zip(&zip_for_extract, &bin_for_extract)
        })
        .await
        .map_err(|e| BabelError::Provider {
            provider: "llama-server".into(),
            message: format!("extract task panicked: {e}"),
        })?;
        let _ = tokio::fs::remove_file(&tmp_zip).await;
        extracted
    }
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

        #[cfg(windows)]
        if let Some(handle) = child.raw_handle() {
            // Tie the engine's lifetime to ours: if BabelLens exits or crashes, Windows kills it.
            win_job::assign_to_kill_on_close_job(handle);
        }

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

    #[test]
    fn extract_llama_runtime_zip_extracts_safe_files_and_blocks_traversal() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("runtime.zip");
        let bin_dir = tmp.path().join("bin");

        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();

            zw.start_file("nested/llama-server.exe", opts).unwrap();
            zw.write_all(b"fake-server-binary").unwrap();

            zw.start_file("nested/ggml-cpu.dll", opts).unwrap();
            zw.write_all(b"fake-dll").unwrap();

            zw.start_file("nested/README.txt", opts).unwrap();
            zw.write_all(b"skip-non-runtime").unwrap();

            zw.start_file("../../evil.dll", opts).unwrap();
            zw.write_all(b"must-be-blocked").unwrap();

            zw.finish().unwrap();
        }

        let exe = extract_llama_runtime_zip(&zip_path, &bin_dir).unwrap();
        assert_eq!(exe, bin_dir.join("llama-server.exe"));
        assert!(bin_dir.join("llama-server.exe").is_file());
        assert!(bin_dir.join("ggml-cpu.dll").is_file());
        assert!(!bin_dir.join("README.txt").exists());
        assert!(!bin_dir.join("evil.dll").exists());
        assert!(!tmp.path().join("evil.dll").exists());
    }

    #[tokio::test]
    #[ignore = "downloads live ~25 MB llama.cpp release archive from GitHub"]
    async fn live_standalone_llama_server_download_extract_and_health() {
        let tmp = tempfile::tempdir().unwrap();
        let mut last_bytes = 0u64;
        let exe = ensure_llama_server_binary(tmp.path(), |dl, _| {
            last_bytes = dl;
        })
        .await
        .expect("ensure_llama_server_binary should download and extract llama-server.exe");

        assert!(exe.is_file(), "expected {}", exe.display());
        assert!(last_bytes > 1_000_000, "downloaded bytes={last_bytes}");

        let gguf = PathBuf::from(
            r"C:\Users\Zhen Li\.gemini\antigravity\scratch\babellens\dist-bundle\BabelLens-v0.10.3-windows-x64-FullOffline\models\qwen3-0.6b-q4_k_m\Qwen3-0.6B-Q4_K_M.gguf",
        );
        if gguf.is_file() {
            let mut srv = LocalLlamaServer::new(18421);
            srv.start(&exe, &gguf)
                .await
                .expect("downloaded llama-server.exe should boot and pass /health");
            let url = format!("{}/models", srv.base_url());
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let resp = client.get(url).send().await.unwrap();
            assert!(resp.status().is_success());
            srv.stop().await;
        }
    }
}

/// Windows Job Object that kills every assigned child when BabelLens exits or crashes.
/// The job handle is intentionally never closed: the OS closes it with our process,
/// and `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` then terminates the engine.
#[cfg(windows)]
mod win_job {
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    /// Stored as `usize` because raw handles are not `Send`/`Sync`.
    static JOB: OnceLock<Option<usize>> = OnceLock::new();

    fn job() -> Option<HANDLE> {
        let raw = JOB.get_or_init(|| unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                tracing::warn!("CreateJobObjectW failed; engine may outlive a crash");
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                tracing::warn!("SetInformationJobObject failed; engine may outlive a crash");
                CloseHandle(job);
                return None;
            }
            Some(job as usize)
        });
        raw.map(|h| h as HANDLE)
    }

    pub fn assign_to_kill_on_close_job(process: std::os::windows::io::RawHandle) {
        if let Some(job) = job() {
            // SAFETY: `process` is a live handle owned by tokio's `Child`; `job` lives forever.
            let ok = unsafe { AssignProcessToJobObject(job, process as HANDLE) };
            if ok == 0 {
                tracing::warn!("AssignProcessToJobObject failed; engine may outlive a crash");
            }
        }
    }
}
