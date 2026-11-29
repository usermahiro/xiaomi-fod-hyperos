use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use parking_lot::Mutex;
use crate::display::{AndroidDisplay, DisplayBackend, DisplayGuard};
use crate::{log_info, log_warn};

const TRAN_LCM_HBM_STATE: &str = "/sys/kernel/tran_display/lcm_hbm_state";
const OPLUS_DISPLAY_DIR: &str = "/data/addon/oplus_display";
const OPLUS_DISPLAY_HBM: &str = "/data/addon/oplus_display/hbm";
const OPLUS_DISPLAY_FPPRESS: &str = "/data/addon/oplus_display/notify_fppress";
const HBM_SAFETY_TIMEOUT_MS: u64 = 3_000;

#[derive(Default)]
struct HardwareDisplay { display: AndroidDisplay }

impl DisplayBackend for HardwareDisplay {
    fn get(&mut self, index: usize) -> Result<Option<String>, String> {
        self.display.get(index)
    }
    fn put(&mut self, index: usize, value: Option<&str>) -> Result<(), String> {
        self.display.put(index, value)
    }
    fn wait_120hz(&mut self) -> Result<(), String> {
        self.display.wait_120hz()
    }
    fn check_120hz(&mut self) -> Result<(), String> {
        DisplayBackend::check_120hz(&mut self.display)
    }
    fn load_snapshot(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        self.display.load_snapshot()
    }
    fn save_snapshot(&mut self, values: &[Option<String>]) -> Result<(), String> {
        self.display.save_snapshot(values)
    }
    fn clear_snapshot(&mut self) -> Result<(), String> {
        self.display.clear_snapshot()
    }
    fn hbm(&mut self, enabled: bool) -> Result<(), String> {
        if enabled {
            crate::input::wait_for_fod_panel_ready()?;
            self.display.wait_active_120hz()?;
        }
        let value = if enabled { b"1\n" } else { b"0\n" };
        fs::write(TRAN_LCM_HBM_STATE, value).map_err(|e| format!("HBM write: {e}"))?;
        if enabled {
            std::thread::sleep(Duration::from_millis(10));
            fs::write(TRAN_LCM_HBM_STATE, value).map_err(|e| format!("HBM retry: {e}"))?;
        }
        let _ = fs::create_dir_all(OPLUS_DISPLAY_DIR);
        let _ = fs::write(OPLUS_DISPLAY_HBM, value);
        let _ = fs::write(OPLUS_DISPLAY_FPPRESS, value);
        Ok(())
    }
}

struct HbmController {
    guard: DisplayGuard<HardwareDisplay>,
}

static GLOBAL_HBM: Mutex<Option<HbmController>> = Mutex::new(None);
static HBM_GENERATION: AtomicU64 = AtomicU64::new(0);
static ENROLL_GENERATION: AtomicU64 = AtomicU64::new(0);

fn controller(lock: &mut Option<HbmController>) -> &mut HbmController {
    lock.get_or_insert_with(|| HbmController {
        guard: DisplayGuard::new(HardwareDisplay::default()),
    })
}

pub fn begin_session(timeout_sec: u32) -> bool {
    begin_enrollment(timeout_sec)
}

pub fn begin_enrollment(timeout_sec: u32) -> bool {
    let mut lock = GLOBAL_HBM.lock();
    if let Err(e) = controller(&mut lock).guard.begin_enrollment() {
        log_warn!("Enrollment blocked: 120 Hz guard failed: {e}");
        return false;
    }
    let generation = ENROLL_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(u64::from(timeout_sec) + 5));
        let mut lock = GLOBAL_HBM.lock();
        if ENROLL_GENERATION.load(Ordering::SeqCst) == generation {
            ENROLL_GENERATION.fetch_add(1, Ordering::SeqCst);
            HBM_GENERATION.fetch_add(1, Ordering::SeqCst);
            if let Err(e) = controller(&mut lock).guard.finish() {
                log_warn!("Enrollment timeout refresh restore failed: {e}");
            }
        }
    });
    log_info!("Enrollment refresh guard: 120 Hz verified");
    true
}

pub fn recover_startup() {
    let mut lock = GLOBAL_HBM.lock();
    if let Err(e) = controller(&mut lock).guard.recover() {
        log_warn!("Startup refresh recovery failed: {e}");
    }
}

fn verify_if_generation(expected: u64) {
    let mut lock = GLOBAL_HBM.lock();
    if HBM_GENERATION.load(Ordering::SeqCst) != expected { return; }
    if let Some(ctrl) = lock.as_mut() {
        if let Err(e) = ctrl.guard.verify_hbm() {
            log_warn!("{e}");
            HBM_GENERATION.fetch_add(1, Ordering::SeqCst);
            ENROLL_GENERATION.fetch_add(1, Ordering::SeqCst);
        }
    }
}

pub fn finish_session() -> bool {
    let mut lock = GLOBAL_HBM.lock();
    ENROLL_GENERATION.fetch_add(1, Ordering::SeqCst);
    HBM_GENERATION.fetch_add(1, Ordering::SeqCst);
    match controller(&mut lock).guard.finish() {
        Ok(()) => true,
        Err(e) => { log_warn!("FOD session refresh restore failed: {e}"); false }
    }
}

fn force_off_if_generation(expected: u64) {
    let mut lock = GLOBAL_HBM.lock();
    if HBM_GENERATION.load(Ordering::SeqCst) != expected { return; }
    HBM_GENERATION.fetch_add(1, Ordering::SeqCst);
    ENROLL_GENERATION.fetch_add(1, Ordering::SeqCst);
    log_warn!("HBM safety watchdog: forced off after {}ms", HBM_SAFETY_TIMEOUT_MS);
    if let Err(e) = controller(&mut lock).guard.finish() {
        log_warn!("HBM watchdog refresh restore failed: {e}");
    }
}

pub fn is_enabled() -> bool {
    GLOBAL_HBM.lock().as_ref().is_some_and(|c| c.guard.is_enabled())
}

pub fn set_hbm(enabled: bool) -> bool {
    let mut lock = GLOBAL_HBM.lock();
    let ctrl = controller(&mut lock);
    let changed = ctrl.guard.is_enabled() != enabled;
    if let Err(e) = ctrl.guard.set_hbm(enabled) {
        log_warn!("FOD HBM transition rejected: {e}");
        return false;
    }
    let generation = HBM_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    if enabled {
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_millis(HBM_SAFETY_TIMEOUT_MS);
            while std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(200));
                verify_if_generation(generation);
                if HBM_GENERATION.load(Ordering::SeqCst) != generation { return; }
            }
            force_off_if_generation(generation);
        });
    }
    if changed {
        log_info!("Hardware LCM HBM {} (120 Hz guard)", if enabled { "enabled" } else { "disabled" });
    }
    true
}

pub fn set_hbm_sync(enabled: bool, _max_wait_ms: u64) -> bool {
    // The node reads a hex register, not a boolean acknowledgement.
    set_hbm(enabled)
}
