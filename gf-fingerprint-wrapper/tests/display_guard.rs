#[path = "../src/display.rs"]
mod display;

use display::{DisplayBackend, DisplayGuard, SETTINGS};

#[derive(Default)]
struct FakeDisplay {
    values: Vec<Option<String>>,
    hz: Option<f32>,
    reject_write: Option<usize>,
    fail_snapshot_write: bool,
    fail_hbm_off: bool,
    hbm: bool,
    history: Vec<String>,
    journal: Option<Vec<Option<String>>>,
    checks: u32,
}

impl FakeDisplay {
    fn original() -> Self {
        Self {
            values: vec![Some("1".into()), Some("144".into()), None,
                         Some("144.0".into()), Some("60.0".into())],
            hz: Some(120.0),
            ..Self::default()
        }
    }
}

impl DisplayBackend for FakeDisplay {
    fn load_snapshot(&mut self) -> Result<Option<Vec<Option<String>>>, String> { Ok(self.journal.clone()) }
    fn save_snapshot(&mut self, values: &[Option<String>]) -> Result<(), String> {
        if self.fail_snapshot_write { return Err("snapshot write: Permission denied".into()); }
        self.journal = Some(values.to_vec());
        Ok(())
    }
    fn clear_snapshot(&mut self) -> Result<(), String> { self.journal = None; Ok(()) }
    fn get(&mut self, index: usize) -> Result<Option<String>, String> {
        Ok(self.values[index].clone())
    }
    fn put(&mut self, index: usize, value: Option<&str>) -> Result<(), String> {
        if self.reject_write == Some(index) && value == Some(SETTINGS[index].2) {
            return Err("write rejected".into());
        }
        self.history.push(format!("setting:{index}:{value:?}"));
        self.values[index] = value.map(str::to_owned);
        Ok(())
    }
    fn wait_120hz(&mut self) -> Result<(), String> {
        if self.hz.is_some_and(display::is_120hz) {
            Ok(())
        } else {
            Err("panel is not 120 Hz".into())
        }
    }
    fn check_120hz(&mut self) -> Result<(), String> {
        self.checks += 1;
        self.wait_120hz()
    }
    fn hbm(&mut self, enabled: bool) -> Result<(), String> {
        if !enabled && self.fail_hbm_off {
            return Err("HBM off rejected".into());
        }
        if enabled {
            assert!(self.hz.is_some_and(display::is_120hz));
            assert_eq!(self.values, SETTINGS.iter().map(|s| Some(s.2.into())).collect::<Vec<_>>());
        }
        self.hbm = enabled;
        self.history.push(format!("hbm:{enabled}"));
        Ok(())
    }
}

#[test]
fn cap_before_hbm_and_restore_after_off_including_absent_keys() {
    let backend = FakeDisplay::original();
    let original = backend.values.clone();
    let mut guard = DisplayGuard::new(backend);
    guard.set_hbm(true).unwrap();
    assert!(guard.backend().hbm);
    guard.set_hbm(false).unwrap();
    assert_eq!(guard.backend().values, original);
    let events = &guard.backend().history;
    let off = events.iter().position(|e| e == "hbm:false").unwrap();
    assert!(events[off + 1..].iter().any(|e| e == "setting:0:Some(\"1\")"));
}

#[test]
fn enrollment_keeps_cap_between_samples_and_restores_on_finish() {
    let backend = FakeDisplay::original();
    let original = backend.values.clone();
    let mut guard = DisplayGuard::new(backend);
    guard.begin_enrollment().unwrap();
    guard.begin_enrollment().unwrap();
    guard.set_hbm(true).unwrap();
    guard.set_hbm(false).unwrap();
    assert_eq!(guard.backend().values[0].as_deref(), Some("0"));
    assert!(!guard.backend().hbm);
    guard.finish().unwrap();
    guard.finish().unwrap();
    assert_eq!(guard.backend().values, original);
}

#[test]
fn never_enable_hbm_on_144_or_unknown_panel_mode() {
    for hz in [Some(144.0), Some(60.0), None] {
        let mut backend = FakeDisplay::original();
        let original = backend.values.clone();
        backend.hz = hz;
        let mut guard = DisplayGuard::new(backend);
        assert!(guard.set_hbm(true).is_err());
        assert!(!guard.backend().hbm);
        assert_eq!(guard.backend().values, original);
    }
}

#[test]
fn failed_snapshot_write_blocks_enrollment_before_settings_or_hbm() {
    let mut backend = FakeDisplay::original();
    let original = backend.values.clone();
    backend.fail_snapshot_write = true;
    let mut guard = DisplayGuard::new(backend);
    let error = guard.begin_enrollment().unwrap_err();
    assert!(error.contains("snapshot write: Permission denied"));
    assert_eq!(guard.backend().values, original);
    assert!(!guard.backend().hbm);
    assert!(guard.backend().journal.is_none());
    assert!(!guard.backend().history.iter().any(|event| event.starts_with("setting:") || event == "hbm:true"));
}

#[test]
fn failed_partial_cap_rolls_back_without_hbm() {
    for key in 0..SETTINGS.len() {
        let mut backend = FakeDisplay::original();
        let original = backend.values.clone();
        backend.reject_write = Some(key);
        let mut guard = DisplayGuard::new(backend);
        assert!(guard.begin_enrollment().is_err());
        assert!(!guard.backend().hbm);
        assert_eq!(guard.backend().values, original);
    }
}

#[test]
fn repeated_hbm_reuses_recent_mode_check() {
    let mut guard = DisplayGuard::new(FakeDisplay::original());
    guard.begin_enrollment().unwrap();
    let before = guard.backend().checks;
    guard.set_hbm(true).unwrap();
    guard.set_hbm(false).unwrap();
    guard.set_hbm(true).unwrap();
    guard.set_hbm(false).unwrap();
    assert_eq!(guard.backend().checks - before, 0);
    guard.finish().unwrap();
}

#[test]
fn active_lock_does_not_rewrite_settings_on_each_hbm() {
    let mut guard = DisplayGuard::new(FakeDisplay::original());
    guard.begin_enrollment().unwrap();
    let writes_after_cap = guard.backend().history.iter()
        .filter(|e| e.starts_with("setting:")).count();
    guard.set_hbm(true).unwrap();
    guard.set_hbm(false).unwrap();
    guard.set_hbm(true).unwrap();
    guard.set_hbm(false).unwrap();
    let writes_after_samples = guard.backend().history.iter()
        .filter(|e| e.starts_with("setting:")).count();
    assert_eq!(writes_after_samples, writes_after_cap);
    guard.finish().unwrap();
}

#[test]
fn rechecks_panel_before_every_hbm_even_with_an_enrollment_lock() {
    let mut guard = DisplayGuard::new(FakeDisplay::original());
    guard.begin_enrollment().unwrap();
    guard.set_hbm(true).unwrap();
    guard.backend_mut().hz = Some(144.0);
    assert!(guard.verify_hbm().is_err());
    assert!(!guard.backend().hbm);
    guard.finish().unwrap();
}

#[test]
fn failed_hbm_off_never_restores_144hz_and_can_retry() {
    let backend = FakeDisplay::original();
    let original = backend.values.clone();
    let mut guard = DisplayGuard::new(backend);
    guard.set_hbm(true).unwrap();
    guard.backend_mut().fail_hbm_off = true;
    assert!(guard.finish().is_err());
    assert_eq!(guard.backend().values[3].as_deref(), Some("120.0"));
    guard.backend_mut().fail_hbm_off = false;
    guard.finish().unwrap();
    assert_eq!(guard.backend().values, original);
}

#[test]
fn doze_skips_active_mode_verification() {
    let src = include_str!("../src/display.rs");
    assert!(src.contains("fn panel_dpms_off() -> bool"));
    assert_eq!(src.matches("if panel_dpms_off()").count(), 2);
}

#[test]
fn parse_active_mode_only_accepts_reported_finite_120hz() {
    assert_eq!(display::parse_active_hz("Mode ID: 1, Resolution: 1080x2400, Refresh Rate: 120.00 Hz"), Some(120.0));
    assert_eq!(display::parse_active_hz("permission denied"), None);
    assert!(!display::is_120hz(144.0));
    assert!(!display::is_120hz(f32::NAN));
    assert!(!display::is_120hz(f32::INFINITY));
}

#[test]
fn restart_recovers_original_settings_after_hbm_off() {
    let backend = FakeDisplay::original();
    let original = backend.values.clone();
    let mut first = DisplayGuard::new(backend);
    first.set_hbm(true).unwrap();
    let crashed = std::mem::take(first.backend_mut());
    let mut restarted = DisplayGuard::new(crashed);
    restarted.recover().unwrap();
    assert!(!restarted.backend().hbm);
    assert_eq!(restarted.backend().values, original);
    assert!(restarted.backend().journal.is_none());
}

#[test]
fn external_mode_change_extinguishes_hbm() {
    let mut guard = DisplayGuard::new(FakeDisplay::original());
    guard.set_hbm(true).unwrap();
    guard.backend_mut().hz = Some(144.0);
    assert!(guard.verify_hbm().is_err());
    assert!(!guard.backend().hbm);
}
