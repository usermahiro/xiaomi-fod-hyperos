const HAL: &str = include_str!("../src/hal.rs");

#[test]
fn snapshot_directory_is_private_and_writable_by_system_service() {
    let display = include_str!("../src/display.rs");
    assert!(display.contains("const SNAPSHOT_PATH: &str = \"/data/vendor_de/0/fod/fod_refresh_snapshot\";"));
    let rc = include_str!("../../packaging/android.hardware.biometrics.fingerprint-service.rc");
    let service = rc.split("service vendor.fingerprint-default ").nth(1).unwrap()
        .split("\nservice ").next().unwrap();
    assert!(service.lines().any(|line| line.trim() == "user system"));
    let post_fs = rc.split("on post-fs-data\n").nth(1).unwrap()
        .split("\non ").next().unwrap();
    for command in [
        "mkdir /data/vendor_de/0/fod 0700 system system",
        "chown system system /data/vendor_de/0/fod",
        "chmod 0700 /data/vendor_de/0/fod",
    ] {
        assert!(post_fs.lines().any(|line| line.trim() == command), "missing {command}");
    }
}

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
fn capture_path_keeps_only_screen_off_settle() {
    let input = include_str!("../src/input.rs");
    assert!(input.contains("pub const SOFOD_SCREEN_OFF_SETTLE_MS: u64 = 20;"));
    assert!(!input.contains("SOFOD_DELAY_MS"));
    assert!(!input.contains("SOFOD_HOLD_MS"));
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

#[test]
fn library_vendor_press_codes_are_not_forwarded_twice() {
    let hal = include_str!("../src/hal.rs");
    let down = hal.split("pub fn on_pointer_down(").nth(1).unwrap()
        .split("pub fn on_pointer_up(").next().unwrap();
    assert!(down.contains("AcquiredInfo::VENDOR, 22"),
        "the wrapper must be the single source of the press animation");
    let notify = hal.split("FINGERPRINT_ACQUIRED => {").nth(1).unwrap()
        .split("FINGERPRINT_TEMPLATE_ENROLLING =>").next().unwrap();
    assert!(notify.contains("22 | 23 =>"),
        "Goodix vendor acquired codes 22 and 23 must be dropped in the library callback");
}

#[test]
fn hardware_hbm_never_injects_wake_keys_for_capture() {
    let hbm = include_str!("../src/hbm.rs");
    let hardware = hbm.split("fn hbm(&mut self, enabled: bool)").nth(1).unwrap()
        .split("struct HbmController").next().unwrap();
    assert!(!hardware.contains("prepare_display_for_hbm"),
        "waking the full display is not a screen-off FOD fix");
    assert!(!hbm.contains("wake_display_pipeline"));
}

#[test]
fn hardware_hbm_waits_for_natural_panel_readiness_then_verifies_120hz() {
    let hbm = include_str!("../src/hbm.rs");
    let hardware = hbm.split("fn hbm(&mut self, enabled: bool)").nth(1).unwrap()
        .split("struct HbmController").next().unwrap();
    let ready = hardware.find("crate::input::wait_for_fod_panel_ready()?")
        .expect("the panel leaves FOD doze on its own; the sysfs write must wait for it");
    let mode = hardware.find("self.display.wait_active_120hz()?")
        .expect("doze/cached mode checks cannot authorize a real HBM write");
    let write = hardware.find("fs::write(TRAN_LCM_HBM_STATE").unwrap();
    assert!(ready < mode && mode < write);

    let input = include_str!("../src/input.rs");
    let wait = input.split("pub fn wait_for_fod_panel_ready(").nth(1).unwrap()
        .split("pub const SOFOD_LOGO_HOLD_MS").next().unwrap();
    assert!(wait.contains("crate::hal::FingerprintHal::is_display_dpms_on()"));
    assert!(wait.contains("return Err("), "readiness must fail closed");
    assert!(!wait.contains("std::fs::write"));
    assert!(!wait.contains("wake_display_pipeline"));
}
