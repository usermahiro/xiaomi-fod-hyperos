const INPUT: &str = include_str!("../src/input.rs");

#[test]
fn screen_off_fod_does_not_wake_display_before_capture() {
    let calls = INPUT.matches("wake_display_pipeline()").count();
    assert_eq!(calls, 1, "only the helper definition may remain");
    assert_eq!(INPUT.matches("crate::hal::FingerprintHal::is_display_dpms_on()").count(), 3,
        "two readiness reads plus the pending-capture branch; none may inject a wake key");
}

#[test]
fn screen_on_taps_near_sensor_never_fire_fod_capture() {
    assert!(INPUT.contains("fn panel_dpms_off() -> bool"));
    assert_eq!(INPUT.matches("if !panel_dpms_off() && !hal.is_active()").count(), 2);
    assert!(!INPUT.contains("refire_sofod_touch"), "monitor must not inject another FOD key");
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

#[test]
fn input_monitor_never_injects_a_second_fod_key() {
    for token in [
        "refire_sofod_touch",
        "SOFOD_REFIRE_BUSY",
        "SOFOD_REFIRE_CANCEL",
        "mark_fod_key_injection",
        "fod_key_injection_quiet",
        "write_input_events",
        "InputEvent::new(EV_KEY, FOD_KEYCODE",
    ] {
        assert!(!INPUT.contains(token), "removed token returned: {token}");
    }
    assert!(!INPUT.contains("SOFOD_HOLD_MS"));
    assert!(!INPUT.contains("SOFOD_DELAY_MS"));
}

#[test]
fn hal_does_not_wake_display_until_authentication_succeeds() {
    let hal = include_str!("../src/hal.rs");
    let (before_success, after_success) = hal.split_once("Authentication SUCCEEDED").unwrap();
    assert!(!before_success.contains("crate::input::wake_display_pipeline()"));
    let success = after_success.split("FINGERPRINT_ACQUIRED =>").next().unwrap();
    assert_eq!(success.matches("crate::input::wake_display_pipeline()").count(), 1,
        "the existing post-success wake must not move into the capture path");
}
