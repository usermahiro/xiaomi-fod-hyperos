const INPUT: &str = include_str!("../src/input.rs");

#[test]
fn screen_off_fod_does_not_wake_display_before_capture() {
    let calls = INPUT.matches("wake_display_pipeline()").count();
    assert_eq!(calls, 1, "only the helper definition may remain");
    assert_eq!(INPUT.matches("crate::hal::FingerprintHal::is_display_dpms_on()").count(), 1,
        "only the pending-capture branch may read DPMS");
}

#[test]
fn screen_on_taps_near_sensor_never_fire_fod_capture() {
    assert!(INPUT.contains("fn panel_dpms_off() -> bool"));
    assert_eq!(INPUT.matches("if !panel_dpms_off() && !hal.is_active()").count(), 2);
    assert_eq!(INPUT.matches("if crate::hbm::is_enabled() { refire_sofod_touch").count(), 2);
    assert_eq!(INPUT.matches("let ret = hal.start_auto_authenticate();").count(), 1);
    assert_eq!(INPUT.matches("hal.start_auto_authenticate();").count(), 4);
}

#[test]
fn screen_off_capture_has_small_settle_without_wake() {
    assert!(INPUT.contains("pub const SOFOD_SCREEN_OFF_SETTLE_MS: u64 = 20;"));
    assert_eq!(INPUT.matches("sleep(Duration::from_millis(SOFOD_SCREEN_OFF_SETTLE_MS))").count(), 3);
    let calls = INPUT.matches("wake_display_pipeline()").count();
    assert_eq!(calls, 1, "wake must stay out of the capture path");
}

#[test]
fn wake_key_helper_still_exists_for_other_callers() {
    assert!(INPUT.contains("pub fn wake_display_pipeline()"));
}
