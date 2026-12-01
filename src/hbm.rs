use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use parking_lot::Mutex;
use crate::{log_info, log_warn};

const TRAN_LCM_HBM_STATE: &str = "/sys/kernel/tran_display/lcm_hbm_state";
const OPLUS_DISPLAY_DIR: &str = "/data/addon/oplus_display";
const OPLUS_DISPLAY_HBM: &str = "/data/addon/oplus_display/hbm";
const OPLUS_DISPLAY_FPPRESS: &str = "/data/addon/oplus_display/notify_fppress";

const FPS_GATE_SETTLE_MS: u64 = 16;
const HBM_SAFETY_TIMEOUT_MS: u64 = 3_000;

#[derive(Clone)]
struct SavedRefreshRate {
    sys_smart_fps: String,
    sys_min: String,
    sys_peak: String,
    sys_user: String,
    sec_user: String,
    sec_miui: String,
}

struct HbmController {
    is_enabled: bool,
    saved_fps: Option<SavedRefreshRate>,
}

static GLOBAL_HBM: Mutex<Option<HbmController>> = Mutex::new(None);
static HBM_GENERATION: AtomicU64 = AtomicU64::new(0);

fn read_tran() -> Option<i32> {
    let raw = fs::read_to_string(TRAN_LCM_HBM_STATE).ok()?;
    let t = raw.trim();
    match t {
        "0" => Some(0),
        "1" => Some(1),
        _ => None,
    }
}

fn read_setting(ns: &str, key: &str) -> String {
    Command::new("/system/bin/settings")
        .args(["get", ns, key])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn fmt_setting_cmd(ns: &str, key: &str, val: &str) -> String {
    if val.is_empty() || val == "null" {
        format!("/system/bin/settings delete {} {}", ns, key)
    } else {
        format!("/system/bin/settings put {} {} {}", ns, key, val)
    }
}

impl HbmController {
    fn new() -> Self {
        Self {
            is_enabled: false,
            saved_fps: None,
        }
    }

    /// Force 120Hz via Settings (MiRIM / DisplayModeDirector) before HBM turns on.
    /// Avoids SurfaceFlinger transact(1035) which permanently locks refresh rate.
    fn boost_120hz(&mut self) {
        if self.saved_fps.is_none() {
            self.saved_fps = Some(SavedRefreshRate {
                sys_smart_fps: read_setting("system", "is_smart_fps"),
                sys_min: read_setting("system", "min_refresh_rate"),
                sys_peak: read_setting("system", "peak_refresh_rate"),
                sys_user: read_setting("system", "user_refresh_rate"),
                sec_user: read_setting("secure", "user_refresh_rate"),
                sec_miui: read_setting("secure", "miui_refresh_rate"),
            });
        }
        let script = concat!(
            "/system/bin/settings put system is_smart_fps 0; ",
            "/system/bin/settings put system min_refresh_rate 120.0; ",
            "/system/bin/settings put system peak_refresh_rate 120.0; ",
            "/system/bin/settings put system user_refresh_rate 120; ",
            "/system/bin/settings put secure user_refresh_rate 120; ",
            "/system/bin/settings put secure miui_refresh_rate 120"
        );
        let _ = Command::new("/system/bin/sh").args(["-c", script]).status();
        std::thread::sleep(Duration::from_millis(FPS_GATE_SETTLE_MS));
    }

    /// Restore the user's previous refresh rate settings after HBM turns off.
    fn restore_fps(&mut self) {
        let Some(s) = self.saved_fps.take() else {
            return;
        };
        let script = [
            fmt_setting_cmd("system", "min_refresh_rate", &s.sys_min),
            fmt_setting_cmd("system", "peak_refresh_rate", &s.sys_peak),
            fmt_setting_cmd("system", "user_refresh_rate", &s.sys_user),
            fmt_setting_cmd("secure", "user_refresh_rate", &s.sec_user),
            fmt_setting_cmd("secure", "miui_refresh_rate", &s.sec_miui),
            fmt_setting_cmd("system", "is_smart_fps", &s.sys_smart_fps),
        ]
        .join("; ");
        let _ = Command::new("/system/bin/sh").args(["-c", &script]).status();
    }

    fn write_node(&self, enabled: bool) {
        let val = if enabled { b"1\n" } else { b"0\n" };
        if let Err(e) = fs::write(TRAN_LCM_HBM_STATE, val) {
            log_warn!("Failed to write to {}: {}", TRAN_LCM_HBM_STATE, e);
            return;
        }
        if enabled {
            std::thread::sleep(Duration::from_millis(30));
            let _ = fs::write(TRAN_LCM_HBM_STATE, val);
        }
    }

    fn write_addon(&self, enabled: bool) {
        let _ = fs::create_dir_all(OPLUS_DISPLAY_DIR);
        let value = if enabled { b"1\n" } else { b"0\n" };
        if enabled {
            let _ = fs::write(OPLUS_DISPLAY_FPPRESS, value);
            let _ = fs::write(OPLUS_DISPLAY_HBM, value);
        } else {
            let _ = fs::write(OPLUS_DISPLAY_HBM, value);
            let _ = fs::write(OPLUS_DISPLAY_FPPRESS, value);
        }
    }

    fn write(&mut self, enabled: bool) {
        let generation = HBM_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        if enabled {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(HBM_SAFETY_TIMEOUT_MS));
                force_off_if_generation(generation);
            });
            self.boost_120hz();
        }

        self.write_node(enabled);

        self.write_addon(enabled);

        if !enabled {
            self.restore_fps();
        }

        let changed = self.is_enabled != enabled;
        self.is_enabled = enabled;
        if changed {
            if enabled {
                log_info!("Hardware LCM HBM display enabled (120fps gate active via Settings)");
            } else {
                log_info!("Hardware LCM HBM display disabled (120fps gate restored)");
            }
        }
    }
}

fn force_off_if_generation(expected: u64) {
    let mut lock = GLOBAL_HBM.lock();
    if HBM_GENERATION.load(Ordering::SeqCst) != expected {
        return;
    }
    HBM_GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Some(ctrl) = lock.as_mut() {
        log_warn!(
            "HBM safety watchdog: forced off after {}ms without pointer-up",
            HBM_SAFETY_TIMEOUT_MS
        );
        ctrl.write(false);
    }
}

pub fn is_enabled() -> bool {
    GLOBAL_HBM.lock().as_ref().map_or(false, |c| c.is_enabled)
}

pub fn release_fps_gate() {
    let mut lock = GLOBAL_HBM.lock();
    if let Some(ctrl) = lock.as_mut() {
        if ctrl.saved_fps.is_some() {
            ctrl.restore_fps();
            log_info!("120fps gate restored on FOD session end");
        }
    }
}

pub fn set_hbm(enabled: bool) -> bool {
    set_hbm_sync(enabled, 0)
}

pub fn set_hbm_sync(enabled: bool, max_wait_ms: u64) -> bool {
    {
        let mut lock = GLOBAL_HBM.lock();
        if lock.is_none() {
            *lock = Some(HbmController::new());
        }
        match lock.as_mut() {
            Some(ctrl) => ctrl.write(enabled),
            None => return false,
        }
    }

    if !enabled || max_wait_ms == 0 {
        return true;
    }

    let deadline = Instant::now() + Duration::from_millis(max_wait_ms);
    loop {
        match read_tran() {
            Some(1) => return true,
            None => return true,
            _ => {}
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
