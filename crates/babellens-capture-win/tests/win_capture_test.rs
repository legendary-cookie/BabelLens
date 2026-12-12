#[cfg(windows)]
mod win_tests {
    use babellens_capture_win::screen_capture::frame_diff_score;
    use babellens_capture_win::targets::{list_monitors, list_windows};
    use babellens_capture_win::win_ocr::installed_ocr_languages;

    #[test]
    fn enumerates_monitors_and_windows() {
        let monitors = list_monitors().expect("list_monitors should succeed");
        assert!(!monitors.is_empty(), "expected at least one display monitor");
        let _windows = list_windows().expect("list_windows should succeed");
    }

    #[test]
    fn lists_installed_windows_ocr_languages() {
        let langs = installed_ocr_languages();
        assert!(
            !langs.is_empty(),
            "expected at least one Windows.Media.Ocr language pack"
        );
    }

    #[test]
    fn frame_diff_detects_identical_and_changed_frames() {
        let a = vec![100u8; 64 * 64 * 4];
        let b = vec![100u8; 64 * 64 * 4];
        let c = vec![200u8; 64 * 64 * 4];
        assert_eq!(frame_diff_score(&a, &b), 0.0);
        assert!(frame_diff_score(&a, &c) > 0.3);
    }
}
