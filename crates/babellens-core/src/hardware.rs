use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::models::{default_model_catalog, list_model_statuses};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareSpecs {
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    pub reserved_headroom_mb: u64,
    pub ai_budget_mb: u64,
    pub cpu_cores: usize,
    pub free_disk_mb: u64,
    pub gpu_name: Option<String>,
    pub gpu_vram_mb: u64,
    pub platform: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationTier {
    Light,
    Balanced,
    High,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareRecommendation {
    pub specs: HardwareSpecs,
    pub tier: RecommendationTier,
    pub tier_label: String,
    pub reason: String,
    pub recommended_model_ids: Vec<String>,
    pub missing_model_ids: Vec<String>,
    pub lightest_model_ids: Vec<String>,
    pub estimated_ram_mb: u64,
    pub estimated_disk_mb: u64,
    pub remaining_headroom_mb: u64,
}

/// Detect host RAM, CPU cores, and free disk space on the target models directory.
pub fn detect_hardware_specs(models_dir: &Path) -> HardwareSpecs {
    let (total_ram_mb, available_ram_mb) = detect_memory_mb();
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let free_disk_mb = detect_free_disk_mb(models_dir);
    let is_mobile = cfg!(any(target_os = "android", target_os = "ios"));

    // Reserve generous headroom so the OS, browser, games, meetings, and other apps stay responsive.
    // Desktop: reserve at least 60% of total RAM (minimum 4 GB).
    // Mobile: reserve at least 65% of total RAM (minimum 2 GB).
    let reserved_headroom_mb = if is_mobile {
        ((total_ram_mb * 65) / 100).max(2048).min(total_ram_mb)
    } else {
        ((total_ram_mb * 60) / 100).max(4096).min(total_ram_mb)
    };

    let by_total = total_ram_mb.saturating_sub(reserved_headroom_mb);
    // Also respect currently available RAM so we don't push an already-busy machine into swap.
    let live_floor = if is_mobile { 1024 } else { 2048 };
    let by_available = available_ram_mb.saturating_sub(live_floor);
    let ai_budget_mb = if available_ram_mb > 0 {
        by_total.min(by_available).max(1200)
    } else {
        by_total.max(1200)
    };

    let platform = if cfg!(target_os = "windows") {
        "windows".to_string()
    } else if cfg!(target_os = "android") {
        "android".to_string()
    } else if cfg!(target_os = "macos") {
        "macos".to_string()
    } else {
        "linux".to_string()
    };

    let (gpu_name, gpu_vram_mb) = detect_gpu();

    HardwareSpecs {
        total_ram_mb,
        available_ram_mb,
        reserved_headroom_mb,
        ai_budget_mb,
        cpu_cores,
        free_disk_mb,
        gpu_name,
        gpu_vram_mb,
        platform,
    }
}

/// RAM budget (MB) each tier's models need while running.
const HIGH_BUDGET_MB: u64 = 4_800;
const BALANCED_BUDGET_MB: u64 = 2_800;

/// Choose a tier from the machine's capability, then step down at most once if the
/// memory free right now can't hold it.
fn pick_tier(specs: &HardwareSpecs, is_mobile: bool) -> RecommendationTier {
    if is_mobile {
        return RecommendationTier::Light;
    }
    let budget_by_total = specs.total_ram_mb.saturating_sub(specs.reserved_headroom_mb);
    let disk_ok = |need_mb: u64| specs.free_disk_mb == 0 || specs.free_disk_mb >= need_mb;
    let capable = if specs.gpu_vram_mb >= 7_500
        && specs.total_ram_mb >= 28_000
        && budget_by_total >= HIGH_BUDGET_MB
        && specs.cpu_cores >= 8
        && disk_ok(6_000)
    {
        RecommendationTier::High
    } else if specs.total_ram_mb >= 12_000
        && budget_by_total >= BALANCED_BUDGET_MB
        && specs.cpu_cores >= 4
        && disk_ok(4_000)
    {
        RecommendationTier::Balanced
    } else {
        RecommendationTier::Light
    };
    let need = match capable {
        RecommendationTier::High => HIGH_BUDGET_MB,
        RecommendationTier::Balanced => BALANCED_BUDGET_MB,
        RecommendationTier::Light => 0,
    };
    if specs.ai_budget_mb >= need {
        capable
    } else {
        match capable {
            RecommendationTier::High => RecommendationTier::Balanced,
            _ => RecommendationTier::Light,
        }
    }
}

/// Recommend a full front-to-back offline stack (STT + VAD + OCR + Translation)
/// while keeping safe RAM & CPU headroom for other apps.
pub fn recommend_models(models_dir: &Path) -> HardwareRecommendation {
    let specs = detect_hardware_specs(models_dir);
    let statuses = list_model_statuses(models_dir);
    let is_mobile = specs.platform == "android" || specs.platform == "ios";

    let lightest_model_ids = vec![
        "qwen3-asr-0.6b".to_string(),
        "silero-vad".to_string(),
        "paddle-ocr-v5-mobile".to_string(),
        "qwen3-0.6b-q4_k_m".to_string(),
    ];

    // The tier comes from what the machine *is* (total RAM, cores, GPU, disk). How much RAM happens
    // to be free right now can lower it by at most one step: a busy 32 GB desktop with a 16 GB GPU
    // used to be offered the lightest stack (E2E 2026-12-15).
    let tier = pick_tier(&specs, is_mobile);
    let (tier_label, recommended_model_ids, estimated_ram_mb, reason) = match tier {
        RecommendationTier::High => (
            "Fast High-Accuracy".to_string(),
            vec![
                "qwen3-asr-1.7b".to_string(),
                "silero-vad".to_string(),
                "paddle-ocr-v5-mobile".to_string(),
                "hy-mt1.5-1.8b-q4_k_m".to_string(),
            ],
            3_780,
            "Dedicated GPU (8 GB+ VRAM) & 32 GB+ RAM detected: fast high-accuracy offline stack while keeping generous headroom for games and apps.".to_string(),
        ),
        RecommendationTier::Balanced => (
            "Fast Balanced".to_string(),
            vec![
                "qwen3-asr-0.6b".to_string(),
                "silero-vad".to_string(),
                "paddle-ocr-v5-mobile".to_string(),
                "hy-mt1.5-1.8b-q4_k_m".to_string(),
            ],
            2_780,
            "Fast & unobtrusive for this device: snappy Qwen3-ASR 0.6B + PaddleOCR v5 + dedicated HY-MT1.5 1.8B translator so normal multitasking stays smooth.".to_string(),
        ),
        RecommendationTier::Light => (
            "Lightest Offline".to_string(),
            lightest_model_ids.clone(),
            1_930,
            "Optimized for speed & headroom: lightest end-to-end offline stack (Qwen3-ASR 0.6B + PaddleOCR v5 + Qwen3 0.6B) so other apps stay fast.".to_string(),
        ),
    };

    let catalog = default_model_catalog();
    let estimated_disk_mb: u64 = recommended_model_ids
        .iter()
        .filter_map(|id| catalog.iter().find(|e| e.id == *id))
        .map(|e| e.approx_size_mb)
        .sum();

    let missing_model_ids: Vec<String> = recommended_model_ids
        .iter()
        .filter(|id| {
            !statuses
                .iter()
                .any(|s| s.entry.id == **id && s.installed)
        })
        .cloned()
        .collect();

    let remaining_headroom_mb = specs.total_ram_mb.saturating_sub(estimated_ram_mb);

    HardwareRecommendation {
        specs,
        tier,
        tier_label,
        reason,
        recommended_model_ids,
        missing_model_ids,
        lightest_model_ids,
        estimated_ram_mb,
        estimated_disk_mb,
        remaining_headroom_mb,
    }
}

/// Recommended CPU thread count for background local LLM inference so other apps stay smooth.
pub fn recommended_llm_threads() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (cores / 2).clamp(2, 6)
}

#[cfg(windows)]
fn detect_memory_mb() -> (u64, u64) {
    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
    }

    let mut status = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };

    // SAFETY: `status` is properly initialized with `dw_length = size_of::<MemoryStatusEx>()`.
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok != 0 && status.ull_total_phys > 0 {
        (
            status.ull_total_phys / (1024 * 1024),
            status.ull_avail_phys / (1024 * 1024),
        )
    } else {
        (8192, 4096)
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn detect_memory_mb() -> (u64, u64) {
    let Ok(text) = std::fs::read_to_string("/proc/meminfo") else {
        return (6144, 2560);
    };
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        }
    }
    if total_kb > 0 {
        (total_kb / 1024, avail_kb / 1024)
    } else {
        (6144, 2560)
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
fn detect_memory_mb() -> (u64, u64) {
    (8192, 4096)
}

#[cfg(windows)]
fn detect_free_disk_mb(path: &Path) -> u64 {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    // Walk up until we find an existing directory so GetDiskFreeSpaceExW succeeds even before models_dir is created.
    let mut target = path.to_path_buf();
    while !target.exists() {
        if !target.pop() {
            break;
        }
    }
    let query_path = if target.exists() {
        target
    } else {
        std::env::current_dir().unwrap_or_else(|_| Path::new("C:\\").to_path_buf())
    };
    let wide: Vec<u16> = query_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut avail = 0u64;
    let mut total = 0u64;
    let mut free = 0u64;
    // SAFETY: `wide` is null-terminated UTF-16 and output pointers are valid stack locals.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    if ok != 0 {
        avail / (1024 * 1024)
    } else {
        0
    }
}

#[cfg(not(windows))]
fn detect_free_disk_mb(_path: &Path) -> u64 {
    0
}

#[cfg(windows)]
fn detect_gpu() -> (Option<String>, u64) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // 1. Fast NVIDIA probe (exact VRAM in MB).
    if let Ok(out) = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(first_line) = text.lines().next() {
            let parts: Vec<&str> = first_line.split(',').map(str::trim).collect();
            if parts.len() >= 2 {
                let vram = parts[1].parse::<u64>().unwrap_or(0);
                if !parts[0].is_empty() && vram > 0 {
                    return (Some(parts[0].to_string()), vram);
                }
            }
        }
    }

    // 2. Universal Windows GPU probe (AMD Radeon, NVIDIA, Intel Arc/iGPU) via 64-bit display adapter registry.
    let ps = r#"Get-ItemProperty 'HKLM:\SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*' -ErrorAction SilentlyContinue | ForEach-Object { $n = $_.DriverDesc; $m = $_.'HardwareInformation.qwMemorySize'; if ($n -and $m -gt 0) { "$n|$m" } }"#;
    if let Ok(out) = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        let mut best: Option<(String, u64)> = None;
        for line in text.lines() {
            let parts: Vec<&str> = line.split('|').map(str::trim).collect();
            if parts.len() >= 2
                && let Ok(bytes) = parts[1].parse::<u64>()
            {
                let mb = bytes / (1024 * 1024);
                let name = parts[0].to_string();
                let lower = name.to_lowercase();
                // Skip virtual/software display adapters
                if lower.contains("basic display") || lower.contains("virtual") {
                    continue;
                }
                if best.as_ref().is_none_or(|(_, prev)| mb > *prev) {
                    best = Some((name, mb));
                }
            }
        }
        if let Some((name, mb)) = best {
            return (Some(name), mb);
        }
    }

    (None, 0)
}

#[cfg(not(windows))]
fn detect_gpu() -> (Option<String>, u64) {
    (None, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn specs(total: u64, live_budget: u64, cores: usize, vram: u64) -> HardwareSpecs {
        HardwareSpecs {
            total_ram_mb: total,
            available_ram_mb: live_budget + 2048,
            reserved_headroom_mb: (total * 60) / 100,
            ai_budget_mb: live_budget,
            cpu_cores: cores,
            free_disk_mb: 500_000,
            gpu_name: None,
            gpu_vram_mb: vram,
            platform: "windows".into(),
        }
    }

    #[test]
    fn busy_strong_desktop_is_not_pushed_to_the_lightest_tier() {
        // E2E 2026-12-15: 31 GB RAM, 16 cores, 16 GB GPU, ~2.5 GB free at that moment.
        let busy = specs(31_800, 1_200, 16, 16_000);
        assert_eq!(pick_tier(&busy, false), RecommendationTier::Balanced);
        let idle = specs(31_800, 12_000, 16, 16_000);
        assert_eq!(pick_tier(&idle, false), RecommendationTier::High);
        let small = specs(8_000, 1_200, 4, 0);
        assert_eq!(pick_tier(&small, false), RecommendationTier::Light);
        assert_eq!(pick_tier(&idle, true), RecommendationTier::Light);
    }

    #[test]
    fn hardware_recommendation_returns_valid_headroom_and_stack() {
        let dir = std::env::temp_dir().join("babellens-hw-test");
        let rec = recommend_models(&dir);
        assert!(rec.specs.total_ram_mb >= 1024);
        assert!(rec.specs.cpu_cores >= 1);
        assert!(rec.specs.reserved_headroom_mb > 0);
        assert_eq!(rec.recommended_model_ids.len(), 4);
        assert_eq!(rec.lightest_model_ids.len(), 4);
        assert!(rec.estimated_ram_mb > 0);
        assert!(rec.estimated_disk_mb > 0);
    }
}
