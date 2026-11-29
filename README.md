# XOS16 FOD bridge

For a **Transsion Device with Goodix Sensor Based XOS16 Firmware**. Tested on Infinix X6886 (MT6789, BOE NT37706A 144 Hz panel, Goodix optical sensor). The ported Xiaomi fingerprint UI expects vendor services that the stock Transsion firmware does not provide. This repo supplies those services from `/vendor`. No framework or SystemUI patch is needed.

Two Rust daemons do the work:

- `android.hardware.biometrics.fingerprint-service` implements `android.hardware.biometrics.fingerprint.IFingerprint/default`. It owns the Goodix library, HBM, refresh-rate guard, and touch monitoring.
- `xiaomi_fod_hal` exposes `vendor.xiaomi.hardware.fingerprintextension.IXiaomiFingerprint/default` and `vendor.xiaomi.hw.touchfeature.ITouchFeature/default`. It carries the Xiaomi vendor calls. It never writes HBM.

HBM and the fingerprint gesture register belong to the wrapper only.

## Repository layout

```text
gf-fingerprint-wrapper/       AIDL fingerprint service, display guard, input monitor
  src/display.rs              refresh snapshot, 120 Hz verification, settings restore
  src/hbm.rs                  hardware HBM state, watchdog, session cleanup
  src/input.rs                FOD touch monitor, wake helper, KEY 0xC3 injection
  src/hal.rs                  libgf_hal loading, Goodix ABI fixes, callbacks
  src/service.rs              IFingerprint and ISession AIDL implementation
  tests/                      source and unit regression tests

xiaomi-fod-hal/               Xiaomi vendor AIDL shim

packaging/                    one init rc and one VINTF manifest for both daemons
  android.hardware.biometrics.fingerprint-service.rc
  manifest_fingerprint.xml

scripts/                      optional adb helper for patching libgf_hal.so
docs/notes/                   measured field notes
docs/superpowers/             design and earlier implementation records
.github/workflows/build.yml   single package build and release workflow
build.sh                      builds both crates and assembles one vendor + odm package
```

## How it works

1. Framework opens an `ISession`. The wrapper starts the refresh guard: it saves the current settings, turns Auto FPS off, requests 120 Hz, and verifies the active panel mode while the screen is on.
2. A finger reaches the FOD area. The input monitor reads KEY 195 from the touch driver and waits for the panel to leave FOD doze. It does not inject a wake key and does not write `fts_gesture_mode`.
3. After the panel is ready, the wrapper verifies 120 Hz again and writes HBM. The HBM node can accept a write while ignoring it, so the second check matters.
4. After HBM, the wrapper sends one KEY 0xC3 DOWN through `mtk-tpd` and releases it after 350 ms. The physical key arrives before HBM, so this one synthetic key is the capture trigger. No touch frame or extra DOWN is injected.
5. Finger-up turns HBM off first. The refresh snapshot is restored only after HBM is off. If that write fails, the 120 Hz cap stays.
6. `xiaomi_fod_hal` answers Xiaomi vendor calls. The wrapper and shim share one rc and one VINTF manifest.

## Safety rules

- HBM never runs at 144 Hz. Unknown or unstable panel mode rejects capture.
- Do not write `fts_gesture_mode` or `Reg(0xD0)` from userspace. The kernel owns that register through suspend and resume. Forcing it caused duplicate taps.
- Keep capture screen-off. Do not inject KEY_WAKEUP or KEY_POWER before authentication succeeds.
- Inject exactly one KEY 0xC3 DOWN after HBM, then one UP. No touch frame and no extra DOWN edge. Drop Goodix acquired vendor codes 22 and 23 so the wrapper stays the single source of the press animation.
- Turn HBM off before restoring refresh settings. Keep the cap if HBM-off fails.
- Restore saved settings exactly, including keys that did not exist. Delete `/data/vendor_de/0/fod/fod_refresh_snapshot` only after restore succeeds.
- Keep the regression tests. A passing build does not prove field behavior.

The measured reason for the screen-off fix is in [docs/notes/screen-off-key-edge.md](docs/notes/screen-off-key-edge.md). The earlier ghost-touch finding is in [docs/notes/ghost-touch.md](docs/notes/ghost-touch.md).

## Build on this phone

The wrapper tests run with the local Rust toolchain:

```sh
cd gf-fingerprint-wrapper
cargo test --locked --offline
```

A full package needs Android NDK r27c and the `aarch64-linux-android` target. Run from the repo root:

```sh
export ANDROID_NDK_HOME=/path/to/android-ndk-r27c
bash build.sh release
```

Output:

```text
out/xos16-fod-package.tar.gz
out/xos16-fod-package.zip
out/vendor/
out/odm/
```

The package contains exactly six files:

```text
vendor/bin/hw/android-hardware-biometrics-fingerprint-service
vendor/bin/hw/xiaomi_fod_hal
vendor/etc/init/android.hardware.biometrics.fingerprint-service.rc
vendor/etc/vintf/manifest/manifest_fingerprint.xml
odm/lib64/libgf_hal.so
odm/lib64/hw/gf_fingerprint.default.so
```

`xos16-fod-package.zip` can be flashed or unpacked into a vendor/odm overlay. Remove the stock HIDL fingerprint rc and manifest entries in the target ROM to avoid a VINTF conflict. Keep one HAL owner for `IFingerprint/default`.

## Deploy on this phone for testing

Install the updated init rc with the new binary, then reboot. Its `post-fs-data`
section creates `/data/vendor_de/0/fod` as `0700 system:system`, so the service can
save the refresh snapshot while running as `system`. Do not make
`/data/vendor_de/0` writable by the service. If the old
`/data/vendor_de/0/fod_refresh_snapshot` exists, let the old build recover the saved
settings before upgrading; do not delete it blindly.

Build the wrapper locally, then install it as `fp_bridge`:

```sh
cd gf-fingerprint-wrapper
cargo build --locked --offline
su -c 'setprop ctl.stop vendor.fingerprint-default'
su -c 'pkill -x fp_bridge; sleep 1; cp target/debug/android-hardware-biometrics-fingerprint-service /data/local/tmp/fp_bridge; env LD_LIBRARY_PATH=/system/lib64:/odm/lib64:/vendor/lib64 nohup /data/local/tmp/fp_bridge > /data/local/tmp/fp_bridge.out 2>&1 < /dev/null &'
```

`LD_LIBRARY_PATH=/system/lib64:/odm/lib64:/vendor/lib64` is required. Without it, `libgf_hal.so` can resolve against Termux libraries and fail to open.

Check state after restart:

```sh
su -c 'ps -A | grep -E "fp_bridge|xiaomi_fod_hal"; cat /sys/class/input/event4/device/device/fts_gesture_mode; settings get system is_smart_fps; settings get system min_refresh_rate; ls -l /data/vendor_de/0/fod/fod_refresh_snapshot'
```

Awake state on this phone: `Reg(0xD0)=0`, Auto FPS `1`, minimum `60.0`, snapshot absent.

Wrapper logs use tag `oplus_udfps_transsion`. Logging needs `persist.sys.xiaomifingerlog.mahiro=true` before the daemon starts.

```sh
su -c 'logcat -v threadtime -s oplus_udfps_transsion'
```

## Field checks

- Five consecutive one-press authentications from screen-off.
- No duplicate FOD press animation during enrollment.
- No duplicate tap while typing near the sensor.
- `Reg(0xD0)=0` while the screen is awake.
- Refresh settings and snapshot restored after the session ends.

The current build passed these checks on Infinix X6886 on 2026-11-29. Do not claim them for another device without running them there.
