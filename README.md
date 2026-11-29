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

## Repository layout

- `gf-fingerprint-wrapper/`: active Rust fingerprint HAL (`fp_bridge`),
  display/HBM guard, input monitor, and regression tests in `tests/`.
- `xiaomi-fod-hal/`: Xiaomi vendor-service shim, not a second HBM owner.
- `scripts/make-patched-libgf.sh`: optional PC/ADB helper for patching the
  Goodix library. It still calls the existing `patch_libgf_hal.py`; keep it
  for PC deployment. It is not required for every on-device rebuild.
- `docs/notes/`: operational notes, including [ghost-touch history](docs/notes/ghost-touch.md).
- `docs/superpowers/specs/` and `docs/superpowers/plans/`: design and earlier
  implementation records. Older plans describe their original scope, not
  permission to bypass the safety rules below.
- `.github/workflows/`: cross-build and packaging workflow.

Keep `target/`, runtime logs, and local diagnostic captures out of commits.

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

## HBM and touch safety rules

- Never enable HBM at 144 Hz. Request 120 Hz with Auto temporarily disabled.
  While the screen is on, verify the active panel mode is 120 Hz before HBM;
  unknown mode or a failed command must reject capture.
- Keep capture screen-off: do not inject KEY_WAKEUP or power-key events to
  light the full display before authentication succeeds. A wake-and-capture
  workaround is not an acceptable screen-off fix.
- The HBM node can ignore writes while the display is asleep without
  returning a write error. Wait for the FOD gesture's natural gesture-mode
  exit (read-only), then strictly verify 120 Hz before writing HBM. A failed
  readiness or mode check must reject capture. See the [measured investigation](docs/notes/screen-off-key-edge.md).
- Never write `fts_gesture_mode` / `Reg(0xD0)` from either daemon. The kernel
  owns it through suspend/resume. Forcing it caused duplicate injected taps.
- Turn HBM off before restoring refresh settings. If the HBM-off write fails,
  retain the 120 Hz cap.
- Restore the exact saved settings, including absent keys, after the FOD
  session ends. Delete the snapshot only after restoration succeeds. The
  snapshot is `/data/vendor_de/0/fod_refresh_snapshot`.
- Preserve regression tests. A passing build does not prove on-device capture
  reliability or safe refresh transitions.

### Capture ownership

HBM is **not** turned on by `extCmd(4,3)` or `setModeValue(10,1)` — MIUI sends
those as session bookkeeping and they can outlive the actual touch. Instead:

* HBM turns on only when `SESSION_ACTIVE` **and** a real finger is down on the
  FOD area (EV_KEY `0xC3` / `BTN_TOUCH` / MT coordinates inside the circle).
* Finger-up writes `0` **once**. No OPlus-style retry loop — the node has no
  boolean read-back, so retries only spam logs.
* `extCmd(4,0|4)`, `setModeValue(10,0)` and session end force it off.
* The wrapper has a 3-second HBM watchdog and rechecks refresh while HBM is on.
* One press = one capture attempt. No hold-re-arm / duplicate auth.
* Do not equate DRM DPMS `On` with an awake display: it can stay `On` in doze.
  Screen-off capture now waits for the gesture's own mode exit. See the
  [measured investigation](docs/notes/screen-off-key-edge.md).
* Re-issue exactly one KEY 0xC3 DOWN after HBM is lit. The earlier UP/DOWN
  pair made SystemUI play the FOD animation twice; with readiness-gated HBM
  the physical key is already released, so one DOWN is enough. Single refire,
  350 ms hold, no repeated re-arm.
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

### On this rooted Android phone

Run from the repository root, using the installed Rust toolchain and cached
dependencies. No source move or PC is needed:

```sh
cd gf-fingerprint-wrapper
cargo test --locked --offline
cargo build --locked --offline
```

Binary: `gf-fingerprint-wrapper/target/debug/android-hardware-biometrics-fingerprint-service-transsion`.
The shim can be built separately from `xiaomi-fod-hal/` with the same commands.

### Cross-build on a PC

Use NDK r27c and Rust target `aarch64-linux-android`:

```bash
export ANDROID_NDK_HOME=/path/to/android-ndk-r27c
export CARGO_TARGET_DIR=/tmp/fod-build

(cd xiaomi-fod-hal && cargo build --target aarch64-linux-android --release)
(cd gf-fingerprint-wrapper && cargo build --target aarch64-linux-android --release)
```

## Deploy on this phone

Run from `gf-fingerprint-wrapper/`. Stop the stock HAL if it is running;
never run two IFingerprint owners. Restarting the wrapper interrupts any
current fingerprint operation.

```sh
su -c 'setprop ctl.stop vendor.fingerprint-default'
su -c 'pkill -x fp_bridge; sleep 1; cp target/debug/android-hardware-biometrics-fingerprint-service-transsion /data/local/tmp/fp_bridge; env LD_LIBRARY_PATH=/system/lib64:/odm/lib64:/vendor/lib64 nohup /data/local/tmp/fp_bridge > /data/local/tmp/fp_bridge.out 2>&1 < /dev/null &'
```

`LD_LIBRARY_PATH=/system/lib64:/odm/lib64:/vendor/lib64` is required on this
phone. Inheriting Termux libraries can make `dlopen(libgf_hal.so)` fail.
Startup attempts recovery of a saved refresh snapshot; check the logs if
recovery fails rather than deleting the snapshot by hand.

```sh
su -c 'ps -A | grep fp_bridge; cat /sys/class/input/event4/device/device/fts_gesture_mode; settings get system is_smart_fps; settings get system min_refresh_rate; ls -l /data/vendor_de/0/fod_refresh_snapshot'
```

With the screen awake and the usual Auto profile restored, the expected
values on this phone are `Reg(0xD0)=0`, Auto `1`, and minimum `60.0`.
During an active FOD session the temporary cap can still be held.
The snapshot should be absent after the session has ended successfully.

### Optional PC/ADB deployment

```bash
# 1. patched Goodix library
./scripts/make-patched-libgf.sh

# 2. Xiaomi vendor-service shim
adb push xiaomi-fod-hal/target/aarch64-linux-android/release/xiaomi_fod_hal \
         /data/local/tmp/xiaomi_fod_hal
adb shell 'env LD_LIBRARY_PATH=/system/lib64:/odm/lib64:/vendor/lib64 nohup /data/local/tmp/xiaomi_fod_hal > /data/local/tmp/fod_hal.log 2>&1 < /dev/null &'
adb shell /data/local/tmp/xiaomi_fod_hal --status

# 3. fingerprint HAL wrapper (stops the stock HAL first)
adb push gf-fingerprint-wrapper/target/aarch64-linux-android/release/\
android-hardware-biometrics-fingerprint-service-transsion /data/local/tmp/fp_bridge
adb shell setprop ctl.stop vendor.fingerprint-default
adb shell 'env LD_LIBRARY_PATH=/system/lib64:/odm/lib64:/vendor/lib64 nohup /data/local/tmp/fp_bridge > /data/local/tmp/fp_bridge.out 2>&1 < /dev/null &'
adb shell 'service list | grep biometrics.fingerprint.IFingerprint'
```

### Diagnostics and acceptance checks

Wrapper messages use logcat tag `oplus_udfps_transsion`, not necessarily
`fp_bridge.out`. Logging is gated by
`persist.sys.xiaomifingerlog.mahiro`; set it to `true` before restarting the
wrapper because the process caches this property.

```sh
su -c 'logcat -v threadtime -s oplus_udfps_transsion'
```

Record three deliberate, separate screen-off presses before changing capture
logic. Record input events and panel/gesture state too: a gate may reject a
press before any capture message is logged. After a fix, require at least
five consecutive one-press screen-off successes. Also test ordinary awake
taps near the sensor for duplicate input, verify `Reg(0xD0)=0` while awake,
and check refresh restoration and snapshot removal after the session ends.
Do not report a physical-device pass from source assertions alone.

To return to the stock HAL, first end the session and confirm HBM is off and
refresh settings are restored. Then stop `fp_bridge` before starting
`vendor.fingerprint-default`. A forced kill does not run session cleanup;
do not release the refresh cap or delete its snapshot while HBM may be on.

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


## Screen-off state
`Reg(0xD0)` in `/sys/class/input/event4/device/device/fts_gesture_mode` is the
authoritative signal on this MTK/Transsion port (`0` = screen on, `1` = doze).
DRM DPMS can stay "On" during doze, so it is not sufficient by itself.
The HAL reads the gesture register, with DRM DPMS as a fallback. The input
monitor's separate DPMS gate is part of the screen-off investigation.
Read this register only; never force its value from userspace.

## Division of responsibility
- `fp_bridge` (AIDL IFingerprint wrapper) owns HBM and FOD key injection.
  One touch = one KEY 0xC3 capture, no OPlus hold-rearm / retry spam.
- `xiaomi_fod_hal` only exposes the MIUI vendor binder services
  (`IXiaomiFingerprint`, `ITouchFeature`). It does not drive HBM or inject keys;
  doing so caused HBM to light while scrolling with a stale session.

Historical screen-off captures produced `Authentication SUCCEEDED`, but
intermittent first-press failure still needs a measured fix and five-press
hardware validation.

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
