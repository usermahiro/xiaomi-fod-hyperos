//! MIUI FOD session refresh policy. Settings calls never run on HAL callbacks.
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{mpsc, OnceLock};

const JOURNAL: &str = "/data/vendor/goodix/fod-refresh-rate.state";
const HELPER: &str = "/data/vendor/goodix/fod-refresh-settings.dex";
const HELPER_DEX: &[u8] = include_bytes!("../prebuilt/fod-refresh-settings.dex");
// Order matters: set the requested rates before disabling MIUI's max-panel boost.
const SETTINGS: [(&str, &str, &str); 6] = [
    ("system", "user_refresh_rate", "120"),
    ("secure", "miui_refresh_rate", "120"),
    ("secure", "user_refresh_rate", "120"),
    ("system", "is_smart_fps", "0"),
    ("system", "peak_refresh_rate", "120.0"),
    ("system", "min_refresh_rate", "120.0"),
];

trait Settings {
    fn get(&mut self, user: i32, index: usize) -> io::Result<String>;
    fn put(&mut self, user: i32, index: usize, value: &str) -> io::Result<()>;
}

struct Helper {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Helper {
    fn start() -> io::Result<Self> {
        let mut child = Command::new("/system/bin/app_process")
            .env("CLASSPATH", HELPER)
            .args(["/system/bin", "com.mahiro.fod.FodRefreshSettings"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut helper = Self {
            child,
            input,
            output,
        };
        helper.request("PING")?;
        Ok(helper)
    }

    fn request(&mut self, request: &str) -> io::Result<String> {
        writeln!(self.input, "{request}")?;
        self.input.flush()?;
        let mut fd = libc::pollfd {
            fd: self.output.get_ref().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            let result = unsafe { libc::poll(&mut fd, 1, 5000) };
            if result < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if result <= 0 {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "FOD settings helper unavailable",
                ));
            }
            break;
        }
        let mut line = String::new();
        if self.output.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "FOD settings helper exited",
            ));
        }
        let line = line.trim_end_matches(['\n', '\r']);
        line.strip_prefix("OK\t")
            .map(str::to_owned)
            .ok_or_else(|| io::Error::other(format!("FOD settings helper: {line}")))
    }
}

#[derive(Default)]
struct AndroidSettings {
    helper: Option<Helper>,
}

impl AndroidSettings {
    fn request(&mut self, request: &str) -> io::Result<String> {
        if self.helper.is_none() {
            self.helper = Some(Helper::start()?);
        }
        let result = self.helper.as_mut().unwrap().request(request);
        if result.is_err() {
            self.helper = None;
        }
        result
    }
}

impl Settings for AndroidSettings {
    fn get(&mut self, user: i32, index: usize) -> io::Result<String> {
        let (namespace, key, _) = SETTINGS[index];
        self.request(&format!("GET\t{user}\t{namespace}\t{key}"))
    }

    fn put(&mut self, user: i32, index: usize, value: &str) -> io::Result<()> {
        if value.contains(['\t', '\n', '\r']) {
            return Err(io::Error::other("invalid setting value"));
        }
        let (namespace, key, _) = SETTINGS[index];
        self.request(&format!("PUT\t{user}\t{namespace}\t{key}\t{value}"))?;
        if self.get(user, index)? != value {
            return Err(io::Error::other("refresh setting did not take effect"));
        }
        Ok(())
    }
}

#[derive(Clone)]
struct Snapshot {
    user: i32,
    values: Vec<String>,
}

struct Policy<S> {
    settings: S,
    journal: PathBuf,
    saved: Option<Snapshot>,
    active_user: Option<i32>,
}

impl<S: Settings> Policy<S> {
    fn new(settings: S, journal: &Path) -> io::Result<Self> {
        let saved = match fs::read_to_string(journal) {
            Ok(text) => {
                let mut lines = text.lines();
                let user = lines
                    .next()
                    .and_then(|s| s.parse::<i32>().ok())
                    .filter(|user| *user >= 0)
                    .ok_or_else(|| io::Error::other("invalid refresh journal user"))?;
                let values: Vec<_> = lines.map(str::to_owned).collect();
                if values.len() != SETTINGS.len() {
                    return Err(io::Error::other("invalid refresh journal values"));
                }
                Some(Snapshot { user, values })
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        Ok(Self {
            settings,
            journal: journal.to_owned(),
            saved,
            active_user: None,
        })
    }

    fn save(&mut self, snapshot: Snapshot) -> io::Result<()> {
        if let Some(parent) = self.journal.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = self.journal.with_extension("tmp");
        let mut file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&temp)?;
        writeln!(file, "{}", snapshot.user)?;
        for value in &snapshot.values {
            if value.contains(['\n', '\r']) {
                return Err(io::Error::other("invalid setting value"));
            }
            writeln!(file, "{value}")?;
        }
        file.sync_all()?;
        fs::rename(temp, &self.journal)?;
        self.saved = Some(snapshot);
        Ok(())
    }

    fn restore(&mut self) -> io::Result<()> {
        self.active_user = None;
        let Some(snapshot) = self.saved.clone() else {
            return Ok(());
        };
        let mut error = None;
        // Restore the user/MIUI rates before re-enabling Smart FPS.
        for (i, &(_, _, forced)) in SETTINGS.iter().enumerate() {
            let result = (|| {
                if self.settings.get(snapshot.user, i)? == forced {
                    self.settings.put(snapshot.user, i, &snapshot.values[i])?;
                }
                Ok::<_, io::Error>(())
            })();
            if let Err(e) = result {
                error = Some(e);
            }
        }
        if let Some(e) = error {
            return Err(e);
        }
        fs::remove_file(&self.journal)?;
        self.saved = None;
        Ok(())
    }

    fn begin(&mut self, user: i32) -> io::Result<()> {
        if self.active_user == Some(user) {
            return Ok(());
        }
        self.restore()?;
        let values = (0..SETTINGS.len())
            .map(|i| self.settings.get(user, i))
            .collect::<io::Result<Vec<_>>>()?;
        // Journal before writing any settings, so service restarts can recover.
        self.save(Snapshot { user, values })?;
        for (i, &(_, _, value)) in SETTINGS.iter().enumerate() {
            if let Err(e) = self.settings.put(user, i, value) {
                let _ = self.restore();
                return Err(e);
            }
        }
        self.active_user = Some(user);
        Ok(())
    }
}

fn sender() -> Option<&'static mpsc::Sender<Option<i32>>> {
    static WORKER: OnceLock<Option<mpsc::Sender<Option<i32>>>> = OnceLock::new();
    WORKER
        .get_or_init(|| {
            let enabled = Path::new("/system_ext/priv-app/MiuiSystemUI/MiuiSystemUI.apk").exists()
                && crate::props::get("persist.vendor.fingerprint.fod_120hz") != "0";
            // Even when disabled, recover an override left by the previous process.
            if !enabled && !Path::new(JOURNAL).exists() {
                return None;
            }
            let (tx, rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("fod_refresh_rate".into())
                .spawn(move || {
                    let prepare_helper = || -> io::Result<()> {
                        fs::create_dir_all("/data/vendor/goodix")?;
                        let temp = Path::new(HELPER).with_extension("tmp");
                        if temp.exists() {
                            fs::remove_file(&temp)?;
                        }
                        fs::write(&temp, HELPER_DEX)?;
                        // Modern ART rejects writable dynamically loaded dex files.
                        fs::set_permissions(&temp, fs::Permissions::from_mode(0o444))?;
                        fs::rename(temp, HELPER)?;
                        Ok(())
                    };
                    if let Err(e) = prepare_helper() {
                        crate::log_warn!("FOD refresh helper init: {e}");
                        return;
                    }
                    let mut policy =
                        match Policy::new(AndroidSettings::default(), Path::new(JOURNAL)) {
                            Ok(policy) => policy,
                            Err(e) => {
                                crate::log_warn!("FOD refresh init: {e}");
                                return;
                            }
                        };
                    // Start ART before any FOD request; later operations use Binder directly.
                    if let Err(e) = policy.settings.request("PING") {
                        crate::log_warn!("FOD refresh helper warmup: {e}");
                    }
                    if let Err(e) = policy.restore() {
                        crate::log_warn!("FOD refresh recovery: {e}");
                    }
                    while let Ok(mut target) = rx.recv() {
                        // Keep only the latest session state if callbacks arrive faster than settings.
                        for next in rx.try_iter() {
                            target = next;
                        }
                        let started = std::time::Instant::now();
                        let result = match target {
                            Some(user) if enabled => policy.begin(user),
                            _ => policy.restore(),
                        };
                        match result {
                            Ok(()) => crate::log_info!(
                                "FOD refresh: user={target:?}, override={}, elapsed={}ms",
                                enabled && target.is_some(),
                                started.elapsed().as_millis()
                            ),
                            Err(e) => crate::log_warn!("FOD refresh policy failed: {e}"),
                        }
                    }
                    let _ = policy.restore();
                })
                .ok()?;
            Some(tx)
        })
        .as_ref()
}

pub fn init() {
    let _ = sender();
}

pub fn begin(user: i32) {
    if user >= 0 {
        if let Some(tx) = sender() {
            let _ = tx.send(Some(user));
        }
    }
}

pub fn end() {
    if let Some(tx) = sender() {
        let _ = tx.send(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct FakeSettings {
        values: HashMap<(i32, usize), String>,
        fail_once: Option<usize>,
    }
    impl Settings for FakeSettings {
        fn get(&mut self, user: i32, index: usize) -> io::Result<String> {
            Ok(self
                .values
                .get(&(user, index))
                .cloned()
                .unwrap_or_else(|| "null".into()))
        }
        fn put(&mut self, user: i32, index: usize, value: &str) -> io::Result<()> {
            if self.fail_once == Some(index) {
                self.fail_once = None;
                return Err(io::Error::other("denied"));
            }
            self.values.insert((user, index), value.into());
            Ok(())
        }
    }
    fn policy(name: &str) -> Policy<FakeSettings> {
        let path = std::env::temp_dir().join(format!("fod-refresh-{}-{name}", std::process::id()));
        let mut settings = FakeSettings::default();
        settings.values.insert((0, 0), "90".into());
        settings.values.insert((0, 3), "1".into());
        Policy::new(settings, &path).unwrap()
    }

    #[test]
    fn repeated_begin_preserves_original_settings_and_user_changes() {
        let mut p = policy("repeat");
        p.begin(0).unwrap();
        p.begin(0).unwrap();
        p.settings.values.insert((0, 0), "60".into());
        p.restore().unwrap();
        assert_eq!(p.settings.get(0, 0).unwrap(), "60");
        assert_eq!(p.settings.get(0, 3).unwrap(), "1");
        assert_eq!(p.settings.get(0, 5).unwrap(), "null");
        assert!(!p.journal.exists());
    }

    #[test]
    fn partial_apply_failure_rolls_back() {
        let mut p = policy("rollback");
        p.settings.fail_once = Some(3);
        assert!(p.begin(0).is_err());
        assert_eq!(p.settings.get(0, 0).unwrap(), "90");
        assert_eq!(p.settings.get(0, 1).unwrap(), "null");
        assert!(p.saved.is_none());
    }

    #[test]
    fn service_restart_recovers_journal_for_original_user() {
        let mut p = policy("restart");
        p.begin(0).unwrap();
        let mut recovered = Policy::new(p.settings, &p.journal).unwrap();
        recovered.restore().unwrap();
        assert_eq!(recovered.settings.get(0, 0).unwrap(), "90");
        assert_eq!(recovered.settings.get(0, 3).unwrap(), "1");
    }

    #[test]
    fn switching_users_restores_previous_user_first() {
        let mut p = policy("users");
        p.begin(0).unwrap();
        p.begin(10).unwrap();
        assert_eq!(p.settings.get(0, 0).unwrap(), "90");
        assert_eq!(p.settings.get(10, 0).unwrap(), "120");
        p.restore().unwrap();
        assert_eq!(p.settings.get(10, 0).unwrap(), "null");
    }

    #[test]
    fn failed_restore_keeps_journal_and_can_be_retried() {
        let mut p = policy("retry-restore");
        p.begin(0).unwrap();
        p.settings.fail_once = Some(0);
        assert!(p.restore().is_err());
        assert!(p.journal.exists());
        assert!(p.active_user.is_none());
        p.restore().unwrap();
        assert_eq!(p.settings.get(0, 0).unwrap(), "90");
        assert!(!p.journal.exists());
    }
}
