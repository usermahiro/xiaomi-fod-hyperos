use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// Auto must be disabled too: MiRIM can otherwise boost above peak_refresh_rate.
pub const SETTINGS: [(&str, &str, &str); 5] = [
    ("system", "is_smart_fps", "0"),
    ("secure", "user_refresh_rate", "120"),
    ("system", "user_refresh_rate", "120"),
    ("system", "peak_refresh_rate", "120.0"),
    ("system", "min_refresh_rate", "120.0"),
];

pub trait DisplayBackend {
    fn get(&mut self, index: usize) -> Result<Option<String>, String>;
    fn put(&mut self, index: usize, value: Option<&str>) -> Result<(), String>;
    fn wait_120hz(&mut self) -> Result<(), String>;
    fn check_120hz(&mut self) -> Result<(), String>;
    fn hbm(&mut self, enabled: bool) -> Result<(), String>;
    fn load_snapshot(&mut self) -> Result<Option<Vec<Option<String>>>, String>;
    fn save_snapshot(&mut self, values: &[Option<String>]) -> Result<(), String>;
    fn clear_snapshot(&mut self) -> Result<(), String>;
}

pub struct DisplayGuard<B> {
    backend: B,
    saved: Option<Vec<Option<String>>>,
    enrolling: bool,
    enabled: bool,
    last_check: Option<Instant>,
}

impl<B: DisplayBackend> DisplayGuard<B> {
    pub fn new(backend: B) -> Self {
        Self { backend, saved: None, enrolling: false, enabled: false, last_check: None }
    }

    pub fn is_enabled(&self) -> bool { self.enabled }

    fn cap(&mut self) -> Result<(), String> {
        if self.saved.is_some() {
            // Lock already held: avoid a fresh `cmd display` process per press.
            // The 200 ms watcher still catches external 144 Hz changes.
            let fresh = self.last_check.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
            if fresh { return Ok(()); }
            self.backend.check_120hz()?;
            self.last_check = Some(Instant::now());
            return Ok(());
        }
        {
            let snapshot = (0..SETTINGS.len())
                .map(|i| self.backend.get(i)).collect::<Result<Vec<_>, _>>()?;
            // The on-disk snapshot only enables crash recovery. Never let a
            // failed write block enrollment/auth: keep the in-memory copy.
            if let Err(e) = self.backend.save_snapshot(&snapshot) {
                crate::log_warn!("refresh snapshot not persisted (no crash recovery): {e}");
            }
            self.saved = Some(snapshot);
        }
        for (index, setting) in SETTINGS.iter().enumerate() {
            self.backend.put(index, Some(setting.2))?;
        }
        // Skip 5 extra `settings get` subprocesses. The active-mode check
        // below is authoritative, and verify_hbm() rechecks every 200 ms.
        self.backend.wait_120hz()?;
        self.last_check = Some(Instant::now());
        Ok(())
    }

    fn restore(&mut self) -> Result<(), String> {
        if let Some(saved) = self.saved.as_ref() {
            let mut failures = Vec::new();
            // Restore Auto last, after its original manual settings are back.
            for index in (0..SETTINGS.len()).rev() {
                if let Err(e) = self.backend.put(index, saved[index].as_deref()) {
                    failures.push(e);
                }
            }
            if !failures.is_empty() { return Err(failures.join("; ")); }
            self.saved = None;
            self.backend.clear_snapshot()?;
            self.last_check = None;
        }
        Ok(())
    }

    pub fn recover(&mut self) -> Result<(), String> {
        if let Some(saved) = self.backend.load_snapshot()? {
            self.saved = Some(saved);
            self.backend.hbm(false)?;
            self.restore()?;
        }
        self.enabled = false;
        self.enrolling = false;
        self.last_check = None;
        Ok(())
    }

    pub fn verify_hbm(&mut self) -> Result<(), String> {
        if !self.enabled { return Ok(()); }
        if let Err(error) = self.backend.check_120hz() {
            let cleanup = self.finish();
            return Err(format!("HBM rejected after external refresh change: {error}; cleanup: {cleanup:?}"));
        }
        Ok(())
    }

    pub fn begin_enrollment(&mut self) -> Result<(), String> {
        if let Err(error) = self.cap() {
            return Err(self.rollback(error));
        }
        self.enrolling = true;
        Ok(())
    }

    fn rollback(&mut self, error: String) -> String {
        match self.finish() {
            Ok(()) => error,
            Err(cleanup) => format!("{error}; cleanup failed: {cleanup}"),
        }
    }

    pub fn set_hbm(&mut self, enabled: bool) -> Result<(), String> {
        if enabled {
            if let Err(error) = self.cap() { return Err(self.rollback(error)); }
            if let Err(error) = self.backend.hbm(true) {
                return Err(self.rollback(error));
            }
            self.enabled = true;
        } else {
            self.backend.hbm(false)?;
            self.enabled = false;
            if !self.enrolling { self.restore()?; }
        }
        Ok(())
    }

    pub fn finish(&mut self) -> Result<(), String> {
        self.enrolling = false;
        // Do not release the cap if the hardware-off write failed.
        self.backend.hbm(false)?;
        self.enabled = false;
        self.restore()
    }

    #[cfg(test)]
    pub fn backend(&self) -> &B { &self.backend }
    #[cfg(test)]
    pub fn backend_mut(&mut self) -> &mut B { &mut self.backend }
}

fn panel_dpms_off() -> bool {
    std::fs::read_to_string("/sys/class/drm/card0-DSI-1/dpms")
        .map(|s| s.trim().eq_ignore_ascii_case("off"))
        .unwrap_or(false)
}

pub fn is_120hz(hz: f32) -> bool {
    hz.is_finite() && (hz - 120.0).abs() <= 0.5
}

pub fn parse_active_hz(output: &str) -> Option<f32> {
    let value = output.split("Refresh Rate:").nth(1)?.split_whitespace().next()?;
    let hz: f32 = value.parse().ok()?;
    hz.is_finite().then_some(hz)
}

// HAL permission failures must fail closed, not be mistaken for empty settings.
pub fn command(program: &str, args: &[&str]) -> Result<String, String> {
    let mut child = Command::new(program).args(args).stdin(Stdio::null())
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program}: timeout or wait failure: {result:?}"));
            }
        }
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() || !stderr.trim().is_empty() {
        return Err(format!("{program}: {} {stderr}", output.status));
    }
    String::from_utf8(output.stdout).map(|s| s.trim().to_owned()).map_err(|e| e.to_string())
}

#[derive(Default)]
pub struct AndroidDisplay { user: Option<String> }

impl AndroidDisplay {
    fn user(&mut self) -> Result<&str, String> {
        if self.user.is_none() {
            let user = command("/system/bin/cmd", &["activity", "get-current-user"])?;
            user.parse::<u32>().map_err(|_| "cannot resolve current Android user".to_owned())?;
            self.user = Some(user);
        }
        Ok(self.user.as_deref().unwrap())
    }

    pub fn get(&mut self, index: usize) -> Result<Option<String>, String> {
        let (namespace, key, _) = SETTINGS[index];
        let user = self.user()?;
        let value = command("/system/bin/settings", &["--user", user, "get", namespace, key])?;
        if value.is_empty() { return Err(format!("empty response reading {key}")); }
        Ok((value != "null").then_some(value))
    }

    pub fn put(&mut self, index: usize, value: Option<&str>) -> Result<(), String> {
        let (namespace, key, _) = SETTINGS[index];
        let user = self.user()?;
        let args = match value {
            Some(value) => vec!["--user", user, "put", namespace, key, value],
            None => vec!["--user", user, "delete", namespace, key],
        };
        command("/system/bin/settings", &args).map(|_| ())
    }

    pub fn wait_120hz(&mut self) -> Result<(), String> {
        if panel_dpms_off() {
            // Reserve settings in doze, whose reported mode is unstable.
            // The hardware write still waits for readiness and strict verification.
            return Ok(());
        }
        self.wait_active_120hz()
    }

    pub fn wait_active_120hz(&mut self) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_millis(1200);
        loop {
            let mode = command("/system/bin/cmd", &["display", "get-active-mode", "0"])?;
            if parse_active_hz(&mode).is_some_and(is_120hz) { return Ok(()); }
            if Instant::now() >= deadline { return Err(format!("panel did not reach 120 Hz: {mode}")); }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

// Must live inside fpdata (0700 system:system, created by init). The parent
// /data/vendor_de/0 is not writable by uid system -> EACCES (os error 13).
const SNAPSHOT_PATH: &str = "/data/vendor_de/0/fpdata/fod_refresh_snapshot";

fn snapshot_lines(values: &[Option<String>]) -> String {
    values.iter().map(|v| match v {
        Some(value) => format!("set:{value}\n"),
        None => "delete:\n".to_owned(),
    }).collect()
}

fn parse_snapshot(raw: &str) -> Option<Vec<Option<String>>> {
    let lines: Vec<_> = raw.lines().collect();
    if lines.len() != SETTINGS.len() { return None; }
    let values: Option<Vec<Option<String>>> = lines.iter().map(|line| {
        if let Some(value) = line.strip_prefix("set:") { Some(Some(value.to_owned())) }
        else if *line == "delete:" { Some(None) }
        else { None }
    }).collect();
    values.filter(|v| v.len() == SETTINGS.len())
}

impl DisplayBackend for AndroidDisplay {
    fn get(&mut self, index: usize) -> Result<Option<String>, String> { AndroidDisplay::get(self, index) }
    fn put(&mut self, index: usize, value: Option<&str>) -> Result<(), String> { AndroidDisplay::put(self, index, value) }
    fn wait_120hz(&mut self) -> Result<(), String> { AndroidDisplay::wait_120hz(self) }
    fn check_120hz(&mut self) -> Result<(), String> {
        if panel_dpms_off() { return Ok(()); }
        let mode = command("/system/bin/cmd", &["display", "get-active-mode", "0"])?;
        if parse_active_hz(&mode).is_some_and(is_120hz) { Ok(()) }
        else { Err(format!("panel left 120 Hz: {mode}")) }
    }
    fn hbm(&mut self, _enabled: bool) -> Result<(), String> {
        // Hardware HBM writes stay in hbm.rs to keep one hardware controller.
        Ok(())
    }
    fn load_snapshot(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        match fs::read_to_string(SNAPSHOT_PATH) {
            Ok(raw) => Ok(parse_snapshot(&raw)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("snapshot read: {e}")),
        }
    }
    fn save_snapshot(&mut self, values: &[Option<String>]) -> Result<(), String> {
        if let Some(parent) = Path::new(SNAPSHOT_PATH).parent() {
            fs::create_dir_all(parent).map_err(|e| format!("snapshot dir: {e}"))?;
        }
        fs::write(SNAPSHOT_PATH, snapshot_lines(values)).map_err(|e| format!("snapshot write: {e}"))
    }
    fn clear_snapshot(&mut self) -> Result<(), String> {
        match fs::remove_file(SNAPSHOT_PATH) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("snapshot delete: {e}")),
        }
    }
}
