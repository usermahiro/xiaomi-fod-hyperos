const HAL: &str = include_str!("../src/hal.rs");

#[test]
fn enroll_lifecycle_owns_the_cap_and_handles_immediate_failure() {
    let enroll = HAL.split("pub fn enroll(").nth(1).unwrap().split("pub fn start_auto_authenticate").next().unwrap();
    assert!(enroll.contains("crate::hbm::begin_enrollment(timeout_sec)"));
    assert!(enroll.contains("crate::hbm::finish_session()"));
    for method in ["pub fn cancel(", "pub fn post_enroll("] {
        let body = HAL.split(method).nth(1).unwrap().split("\n    pub fn ").next().unwrap();
        assert!(body.contains("crate::hbm::finish_session()"), "{method}");
    }
    let completed = HAL.split("Enrollment completed successfully").nth(1).unwrap();
    assert!(completed.split("FINGERPRINT_TEMPLATE_REMOVED").next().unwrap().contains("crate::hbm::finish_session()"));
    let error = HAL.split("FINGERPRINT_ERROR =>").nth(1).unwrap();
    assert!(error.contains("crate::hbm::finish_session()"));
}

#[test]
fn capture_does_not_continue_when_hbm_guard_rejects_activation() {
    assert!(HAL.contains("if !crate::hbm::set_hbm(true)"));
}

#[test]
fn auth_session_prelocks_refresh_and_releases_on_success() {
    let service = include_str!("../src/service.rs");
    let auth = service.split("fn r#authenticate(&self").nth(1).unwrap()
        .split("fn r#detectInteraction").next().unwrap();
    assert!(auth.contains("crate::hbm::begin_session(20)"));
    let hal = include_str!("../src/hal.rs");
    let success = hal.split("Authentication SUCCEEDED").nth(1).unwrap()
        .split("FINGERPRINT_ACQUIRED").next().unwrap();
    assert!(success.contains("crate::hbm::finish_session()"));
}

#[test]
fn capture_path_uses_minimal_settling_delays() {
    let input = include_str!("../src/input.rs");
    assert!(input.contains("pub const SOFOD_DELAY_MS: u64 = 0;"));
    let hbm = include_str!("../src/hbm.rs");
    assert!(hbm.contains("Duration::from_millis(10)"));
    assert!(!hbm.contains("Duration::from_millis(30)"));
}

#[test]
fn refresh_code_cannot_inject_touches_or_write_gesture_state() {
    for code in [include_str!("../src/display.rs"), include_str!("../src/hbm.rs")] {
        for forbidden in ["/dev/input", "fts_gesture_mode", "ABS_MT_", "BTN_TOUCH"] {
            assert!(!code.contains(forbidden), "refresh guard must not contain {forbidden}");
        }
    }
    let input = include_str!("../src/input.rs");
    let ensure = input.split("pub fn ensure_gesture_fod_enabled()").nth(1).unwrap()
        .split("pub fn get_fts_gesture_point").next().unwrap();
    assert!(!ensure.contains("std::fs::write(fts_node"));
    let shim = include_str!("../../xiaomi-fod-hal/src/main.rs");
    assert!(!shim.contains("write_node(\"/sys/class/input/event4/device/device/fts_gesture_mode\""));
    assert!(shim.contains("if on {\n        tracing::warn!"), "shim must not bypass the wrapper HBM guard");
}
