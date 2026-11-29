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

#[test]
fn sofod_refire_creates_a_new_key_edge_after_hbm() {
    let refire = INPUT.split("pub fn refire_sofod_touch(").nth(1).unwrap()
        .split("pub fn start_screen_off_touch_monitor(").next().unwrap();
    let batch = refire.split("let key_down = [").nth(1).unwrap()
        .split("];").next().unwrap();
    let events: Vec<_> = batch.lines().map(str::trim)
        .filter(|line| line.starts_with("InputEvent::new(")).collect();
    assert_eq!(events, vec![
        "InputEvent::new(EV_KEY, FOD_KEYCODE, 0),",
        "InputEvent::new(EV_SYN, SYN_REPORT, 0),",
        "InputEvent::new(EV_KEY, FOD_KEYCODE, 1),",
        "InputEvent::new(EV_SYN, SYN_REPORT, 0),",
    ], "a DOWN-only refire is filtered when the physical gesture still holds KEY 195 down");
    assert!(refire.find("mark_fod_key_injection();").unwrap()
        < refire.find("let key_down = [").unwrap(), "suppress feedback before either key edge");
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
