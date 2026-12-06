# Xiaomi FOD / UDFPS bridge for HyperOS (MIUI) ports on MTK Transsion

Under-display fingerprint support for **Infinix X6886 (MT6789, `nt37706a` panel)**
running a HyperOS/MIUI port via DSU. The stock Transsion fingerprint HAL works,
but the ported MIUI framework cannot talk to it: it expects Xiaomi vendor
extension services and a different HBM/touch sequence.

Two small components, no framework / SystemUI patching:

| Component | Service | Role |
|---|---|---|
| `xiaomi-fod-hal/` | `vendor.xiaomi.hardware.fingerprintextension.IXiaomiFingerprint/default` + `vendor.xiaomi.hw.touchfeature.ITouchFeature/default` | Provides the vendor services MIUI expects, tracks FOD sessions, gates HBM to real finger-down, drives FOD gesture nodes. |
| `gf-fingerprint-wrapper/` | `android.hardware.biometrics.fingerprint.IFingerprint/default` | AIDL v3 wrapper around `libgf_hal.so` / `gf_fingerprint.default.so`. Fixes the Goodix ABI (notify payload without `gid`, batch `remove`, 0x130 device struct) and patches the library so enrolment does not wait forever for a kernel uevent. Adapted from [`Oplus-UDFPS-Bridge-Transsion`](https://github.com/usermahiro/Oplus-UDFPS-Bridge-Transsion). |

Both daemons are independent and can be tested from `/data/local/tmp` on a
rooted device. `/vendor` is erofs (read-only), so a permanent install needs an
image rebuild — rc/VINTF snippets are included in each component.

---

## Why MIUI showed no enrolment / no icon

`FingerprintServiceStubImpl.isFingerprintDetected()` returns `false` when
`persist.vendor.sys.fp.vendor` is empty. MIUI then hides the enrolment entry and
SystemUI never starts fingerprint detection, so the Gxzw (FOD) icon is never
shown. The shim sets the props below before SystemUI reads them:

```
ro.hardware.fp.fod=1
ro.hardware.fp.fod.c=1                         # CFOD
ro.hardware.fp.fod.location=low
ro.vendor.localhbm.enable=1                    # LHBM path
persist.vendor.sys.fp.vendor=goodix            # <-- the critical one
persist.vendor.fingerprint.sensor_type=optical
vendor.fingerprint.aidl.support=1
persist.vendor.sys.fp.fod.location.X_Y=430,2068  # top-left of 220x220 icon
persist.vendor.sys.fp.fod.size.width_height=220,220
```

Geometry follows the panel: mtk-tpd reports 16x panel coordinates
(`0..17279` / `0..38399` for 1080x2400), so the watcher divides by 16 before
testing the FOD circle centred at `(540, 2178)`.

## HBM policy (the "stuck HBM" fix)

HBM is **not** turned on by `extCmd(4,3)` or `setModeValue(10,1)` — MIUI sends
those as session bookkeeping and they can outlive the actual touch. Instead:

* HBM turns on only when `SESSION_ACTIVE` **and** a real finger is down on the
  FOD area (EV_KEY `0xC3` / `BTN_TOUCH` / MT coordinates inside the circle).
* Finger-up writes `0` **once**. No OPlus-style retry loop — the node has no
  boolean read-back, so retries only spam logs.
* `extCmd(4,0|4)`, `setModeValue(10,0)` and session end force it off.
* A 500 ms idle guard clears a stale `1` when no finger is down and no fresh
  press came in within the hold window.
* One press = one capture attempt. No hold-re-arm / duplicate auth.
* Screen state is derived from DRM DPMS, not ColorOS custom cmd 1011 (MIUI never sends it). SOFOD works after the panel enters deep sleep.
* Re-issue one KEY 0xC3 DOWN after HBM is lit: Goodix only captures on that key, and in deep sleep the kernel FOD key fires before a session exists. Single refire, 350 ms hold — no repeated re-arm.
* `authenticate()` no longer clears HBM (MIUI may call it after the touch already lit the panel).
* Startup always clears HBM.

Node: `/sys/kernel/tran_display/lcm_hbm_state`. Reading it returns a hex
register value (e.g. `0xFA`), **not** `"1"`/`"0xOK"` — do not poll it as a
boolean.

## Enrolment fix (the wrapper)

`[GF_HAL][FingerprintCore] notifyErrorInfo err code : 5` came from libgf_hal
waiting on a netlink uevent that never arrives on this ROM. `patch_libgf_hal.py`
replaces `goodix::tran_uevent_handle()` with a fixed `usleep()` + `return 1`,
NOPs the `uiReadyStatus` gate in `gfHbmEventDetectingThread()`, and relaxes the
`Device::enable()` ioctl-init check. It verifies the original instructions
before writing and is idempotent.

The patched library keeps SONAME `libgf_hal.so`, so preloading it with
`RTLD_GLOBAL` makes `gf_fingerprint.default.so` (DT_NEEDED `libgf_hal.so`)
resolve to the patched copy without touching read-only `/odm`.

---

## Build

NDK r27c, Rust target `aarch64-linux-android`:

```bash
export ANDROID_NDK_HOME=/path/to/android-ndk-r27c
export CARGO_TARGET_DIR=/tmp/fod-build

(cd xiaomi-fod-hal && cargo build --target aarch64-linux-android --release)
(cd gf-fingerprint-wrapper && cargo build --target aarch64-linux-android --release)
```

## Runtime test (adb root)

```bash
# 1. patched Goodix library
./scripts/make-patched-libgf.sh

# 2. Xiaomi vendor-service shim
adb push xiaomi-fod-hal/target/aarch64-linux-android/release/xiaomi_fod_hal \
         /data/local/tmp/xiaomi_fod_hal
adb shell 'nohup /data/local/tmp/xiaomi_fod_hal > /data/local/tmp/fod_hal.log 2>&1 < /dev/null &'
adb shell /data/local/tmp/xiaomi_fod_hal --status

# 3. fingerprint HAL wrapper (stops the stock HAL first)
adb push gf-fingerprint-wrapper/target/aarch64-linux-android/release/\
android-hardware-biometrics-fingerprint-service-transsion /data/local/tmp/fp_bridge
adb shell setprop ctl.stop vendor.fingerprint-default
adb shell 'nohup /data/local/tmp/fp_bridge > /data/local/tmp/fp_bridge.out 2>&1 < /dev/null &'
adb shell 'service list | grep biometrics.fingerprint.IFingerprint'
```

Logs: `fod_hal.log` (file) and `adb logcat -s oplus_udfps_transsion` (wrapper).

To restore the stock HAL: `adb shell setprop ctl.start vendor.fingerprint-default`.

## Permanent install

Needs `/vendor` rebuilt/reflashed. Use each component's `.rc` and VINTF manifest:

* `xiaomi-fod-hal/init/xiaomi-fod-hal.rc`
* `xiaomi-fod-hal/manifest_xiaomi_fod.xml`
* `gf-fingerprint-wrapper/android.hardware.biometrics.fingerprint-service.transsion.rc`
* `gf-fingerprint-wrapper/manifest_fingerprint_transsion.xml`

and disable the stock `fingerprint-default.rc` / `android.hardware.biometrics.fingerprint-service.rc`.
The patched `libgf_hal.so` must then live in `odm/lib64/` (or be patched at build
time by the wrapper's build script) — `/data/local/tmp` is only for testing.

## Known gaps

* FOD icon geometry / press animation on MIUI is driven by
  `MiuiGxzwUtils.caculateGxzwIconSize()` reading
  `persist.vendor.sys.fp.fod.location.X_Y` and `...size.width_height`; the
  press animation itself is SystemUI-side and still needs tuning on this port.
* Auto-brightness needs an ALS driver (`mn79911`) in the kernel — unrelated to FOD.

## Credits

`gf-fingerprint-wrapper/` is adapted from
[usermahiro/Oplus-UDFPS-Bridge-Transsion](https://github.com/usermahiro/Oplus-UDFPS-Bridge-Transsion)
under Apache-2.0.


## Screen-off state (verified)
`Reg(0xD0)` in `/sys/class/input/event4/device/device/fts_gesture_mode` is the
authoritative signal on this MTK/Transsion port (`0` = screen on, `1` = doze).
DRM DPMS stays "On" during doze, so it cannot be used. The wrapper derives
screen state from this node, so SOFOD responds immediately with no ColorOS
cmd 1011 and HBM never lights while the screen is on / while scrolling.

## Division of responsibility
- `fp_bridge` (AIDL IFingerprint wrapper) owns HBM and FOD key injection.
  One touch = one KEY 0xC3 capture, no OPlus hold-rearm / retry spam.
- `xiaomi_fod_hal` only exposes the MIUI vendor binder services
  (`IXiaomiFingerprint`, `ITouchFeature`). It does not drive HBM or inject keys;
  doing so caused HBM to light while scrolling with a stale session.

Verified: screen-off tap produces `Authentication SUCCEEDED`; screen-on tap
produces no HBM activity.

### SOFOD capture without waking the lockscreen

The touch monitor requests optical display readiness through the existing MIUI
vendor acquired event, without injecting a wake/power key. It waits
asynchronously for the optical panel before enabling HBM and sending capture.
Waiting stops after 500 ms, and stale work is rejected after release or another
press. Optical capture needs HBM
illumination; this does not require waking the full lockscreen.

The SOFOD key refire waits for HBM readiness, then creates a fresh vendor-key
edge after the short hardware gesture pulse. It does not synthesize touchscreen
DOWN/UP events. Pending work is generation-checked; key release follows capture
completion or physical release, bounded to 1–2.5 seconds. This avoids overlapping
the initial gesture pulse and an unconditional 350 ms release during capture.
The wake-key fallback runs only after a successful match.

This timing revision is a hardware-test candidate. It passes the offline build
and existing unit tests, but has not yet been deployed for a device trial. The
currently running device HAL remains the previously confirmed build; compare its
SHA-256 with the commit/deployment notes before installing this candidate.

The offline build and all 12 existing library tests pass. These tests cover
enumeration and refresh-rate restoration; they do not validate screen-off
capture. A temporary hardware test build starts and initializes the Goodix HAL
and touch monitor, with both saved fingerprint records preserved. Two device
trials with the revised timing unlocked on the first press; the user confirmed
it works. The optical panel became ready after 42 and 55 ms, and PowerManager
woke the device after authentication succeeded. Failed-match behavior and
ordinary enrollment/cancellation still need separate device validation.

## FOD press animation (no SystemUI smali edits)
MIUI only starts the pressed-icon animation when the HAL reports a vendor
acquired event. The wrapper emits, from the bridge itself:

- `onAcquired(AcquiredInfo::VENDOR, 22)` on finger down
- `onAcquired(AcquiredInfo::VENDOR, 23)` on finger up

`FingerprintServiceStubImpl` maps these to `onAcquired(100,0)` / `(101,0)`,
which KeyguardUpdateMonitor forwards to `onFpsPointerDown()` /
`onFpsPointerUp()` -> `MiuiGxzwViewIcon.onTouchDown()` / `onTouchUp()`.
Sending only `AcquiredInfo::START` never triggered the animation.
No framework/SystemUI smali patching is required.

## FOD refresh rate: 120 Hz (in the HAL)

`src/refresh_rate.rs` handles the MIUI refresh policy inside the fingerprint
HAL. Authentication and enrollment request 120 Hz; successful authentication,
completed enrollment, errors, cancellation, and session close restore the
previous settings. Failed fingerprint matches and intermediate enrollment
samples keep the override for the next attempt. The scope is the active HAL
operation, including its waiting time, rather than individual finger presses.

MIRIM selects the panel maximum (144 Hz on X6886) for interaction boosts when
`is_smart_fps=1`. To override that behavior, the HAL temporarily disables Smart
FPS and sets the system/secure user rate, MIUI rate, minimum rate, and peak rate
to 120. A worker runs the settings operations outside Binder callbacks and vendor
capture callbacks. Repeated requests do not replace the original snapshot.

The override is enabled only when MiuiSystemUI is present. It runs as the HAL's
`system` user and requires permission to access Android Settings; no `su` or
logcat monitor is launched. A persistent embedded Java helper reads and writes
settings through `app_process`, using the settings provider as an external
client with the `android` package attribution. The worker starts the helper
ahead of authentication and uses a pipe protocol for subsequent Binder calls;
it does not start ART or a settings command for every value. This also avoids
the null caller package error from `settings put` on this ROM. Helper responses
have a five-second readiness timeout; errors discard the helper so the next
operation can restart it.
SELinux must permit these child processes and settings provider access.
Permission failures roll back applied values and leave fingerprint operation
running. This was developed on the permissive
HyperOS port; an enforcing ROM may need a corresponding SELinux policy.

Saved values, including the Android user ID, are journaled before writes in
`/data/vendor/goodix/fod-refresh-rate.state`. On HAL restart the worker attempts
to restore an interrupted override. It restores only values that still match
its override, preserving settings changed independently in the meantime.

Build normally with `build.sh`; the feature and helper dex are embedded in the
resulting HAL binary. The worker extracts the helper read-only under
`/data/vendor/goodix/`. Its source is `scripts/java/FodRefreshSettings.java`.
To regenerate `prebuilt/fod-refresh-settings.dex`, use JDK 17+ and Google's
[R8 8.3.37](https://dl.google.com/dl/android/maven2/com/android/tools/r8/8.3.37/r8-8.3.37.jar):

```sh
R8_JAR=/path/to/r8-8.3.37.jar bash scripts/build-refresh-helper.sh
```
To disable it, set `persist.vendor.fingerprint.fod_120hz=0` before starting the
HAL. To inspect policy messages, enable HAL logging before startup:

```sh
su -c 'setprop persist.sys.xiaomifingerlog.mahiro true'
su -c 'logcat -s mahiro_udfps_transsion'
su -c 'cmd display get-active-mode 0'
```

The helper and settings sequence were verified as UID `system` to select
120 Hz and restore all six original settings (90 Hz) on this device. Five unit
tests cover rollback, recovery, repeated requests, and switching users.
A live HAL authentication session applied the override in 33 ms, and
`cmd display get-active-mode 0` reported 120 Hz. A real fingerprint unlock
succeeded, with settings restoration logged in 57 ms. Applying settings is
asynchronous, so 120 Hz is not guaranteed before the first capture frame. If
the HAL is killed, restoration happens when it next starts.

## Goodix enrollment list and authenticator ID

The X6886 `gf_fingerprint.default.so` module emits enumeration and removal
callbacks as a zero-padded array of five IDs at message offset 8. This differs
from the underlying core's individual ID/remaining-count messages. The bridge
reads the whole module-level array and reports the complete list once. The old
parser read the second enrollment ID as a remaining count, then reported only
the first ID after a 100 ms timeout. Framework cleanup could consequently remove
valid enrollment records.

Enumeration failure or timeout now reports an error without presenting a
partial/empty list as a successful result. A genuine completed empty batch still
reports an empty list. Removal reports only the vendor-confirmed batch, without
fabricating success after a timeout. The Goodix authenticator getter and
invalidation calls use device offsets 0xa0 and 0xa8; using the standard getter
offset 0x98 accidentally invokes Goodix enrollment.

Regression tests cover two/five IDs, zero padding, incomplete/failed enumeration,
standard streaming callbacks, and both authenticator function-table layouts.
Run on this Termux environment with:

```sh
RUSTFLAGS='-C link-arg=-llog' cargo test --lib --offline
```

Live X6886 validation: adding a second enrollment preserved the original ID.
After restarting the HAL and unlocking, enumeration reported both IDs and
framework cleanup completed with the enrollment count still at two. Refresh
settings returned to the original 90 Hz after enrollment and authentication.
