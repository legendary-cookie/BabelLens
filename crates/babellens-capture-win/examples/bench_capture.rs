//! Real-hardware benchmark for Windows capture, frame-diff, PNG encoding, Windows.Media.Ocr,
//! and multi-block OCR translation pipeline latency.

#[cfg(windows)]
fn main() {
    use std::time::Instant;
    use babellens_capture_win::screen_capture::{capture_screen_rect, frame_diff_score};
    use babellens_capture_win::targets::{list_monitors, list_windows};
    use babellens_capture_win::win_ocr::recognize_frame;

    let t0 = Instant::now();
    let monitors = list_monitors().expect("monitors");
    let windows = list_windows().expect("windows");
    let enum_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "[targets] {} monitors, {} windows enumerated in {:.2} ms",
        monitors.len(),
        windows.len(),
        enum_ms
    );

    let primary = monitors.iter().find(|m| m.is_primary).unwrap_or(&monitors[0]);
    println!(
        "[primary] {} ({}x{} @ {:.0}% DPI)",
        primary.name,
        primary.rect.width,
        primary.rect.height,
        primary.scale_factor * 100.0
    );

    // Benchmark 10x full primary monitor capture
    let mut cap_times = Vec::new();
    let mut last_frame = None;
    for _ in 0..10 {
        let t = Instant::now();
        let f = capture_screen_rect(primary.rect).expect("capture");
        cap_times.push(t.elapsed().as_secs_f64() * 1000.0);
        last_frame = Some(f);
    }
    let avg_cap = cap_times.iter().sum::<f64>() / cap_times.len() as f64;
    let frame = last_frame.unwrap();
    println!(
        "[capture] full screen {}x{}: avg {:.2} ms (min {:.2} ms, max {:.2} ms)",
        frame.width,
        frame.height,
        avg_cap,
        cap_times.iter().cloned().fold(f64::INFINITY, f64::min),
        cap_times.iter().cloned().fold(0.0, f64::max),
    );

    // Benchmark frame diff
    let t_diff = Instant::now();
    let mut diff_val = 0.0;
    for _ in 0..100 {
        diff_val = frame_diff_score(&frame.bgra, &frame.bgra);
    }
    println!(
        "[diff] 100x full-screen frame_diff_score: {:.3} ms/frame (diff={})",
        t_diff.elapsed().as_secs_f64() * 1000.0 / 100.0,
        diff_val
    );

    // Benchmark Windows.Media.Ocr (1 cold + 5 warm runs)
    let t_cold = Instant::now();
    let _ = recognize_frame(&frame, None).expect("ocr cold");
    let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;

    let mut ocr_times = Vec::new();
    let mut block_count = 0;
    for _ in 0..5 {
        let t = Instant::now();
        let blocks = recognize_frame(&frame, None).expect("ocr warm");
        ocr_times.push(t.elapsed().as_secs_f64() * 1000.0);
        block_count = blocks.len();
    }
    let avg_ocr = ocr_times.iter().sum::<f64>() / ocr_times.len() as f64;
    println!(
        "[win_ocr] {}x{} -> {} text lines: cold {:.2} ms, warm avg {:.2} ms (min {:.2} ms)",
        frame.width,
        frame.height,
        block_count,
        cold_ms,
        avg_ocr,
        ocr_times.iter().cloned().fold(f64::INFINITY, f64::min),
    );

    // Benchmark full-res PNG vs fast 1280px VLM PNG
    let t_png = Instant::now();
    let png_bytes = frame.encode_png().expect("png");
    println!(
        "[png full] {}x{} -> {:.1} KB in {:.2} ms",
        frame.width,
        frame.height,
        png_bytes.len() as f64 / 1024.0,
        t_png.elapsed().as_secs_f64() * 1000.0
    );

    let t_png_vlm = Instant::now();
    let png_vlm = frame.encode_png_max_width(1280).expect("png 1280");
    println!(
        "[png 1280 VLM] -> {:.1} KB in {:.2} ms ({:.0}% smaller)",
        png_vlm.len() as f64 / 1024.0,
        t_png_vlm.elapsed().as_secs_f64() * 1000.0,
        (1.0 - (png_vlm.len() as f64 / png_bytes.len().max(1) as f64)) * 100.0
    );
}

#[cfg(not(windows))]
fn main() {
    println!("Windows-only benchmark");
}
