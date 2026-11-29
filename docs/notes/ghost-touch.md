# FOD ghost-touch / double-input fix

Historical notes for the ghost-touch changes already present in this tree.
Use the root [README](../../README.md) for the current on-device build,
deployment, safety rules, and validation steps. This note does not establish
that the separate intermittent screen-off capture bug is fixed.

## Root cause

`fts_gesture_mode` `Reg(0xD0)` is the kernel's screen/doze state for this
MTK/Transsion panel: `0` = screen ON, `1` = doze. The kernel already flips it
on real suspend/resume.

The wrapper forced it to `1` while the screen was on:

- `gf-fingerprint-wrapper/src/input.rs` -> `ensure_gesture_fod_enabled()`
- `xiaomi-fod-hal/src/main.rs` -> `set_gesture_mode(true)`

Then `FingerprintHal::is_display_dpms_on()` (`hal.rs`) read `Reg=1` and treated
a normal screen-on tap in the FOD area as a screen-off FOD press. The monitor
called `refire_sofod_touch()` (`input.rs`), which injected a synthetic
DOWN/UP + KEY `0xC3` into `/dev/input/event*`. Result: every tap near the
sensor produced a second tap while typing.

Runtime proof on device: stopping the HAL and restoring `Reg(0xD0)=0`
removed the double input immediately.

## What the patch changes

- Removes the `fts_gesture_mode` write from `ensure_gesture_fod_enabled()`.
- Removes the `fts_gesture_mode` write from `set_gesture_mode()`.
- `/proc/fingerprint_status` and `/proc/gesture_function` writes stay unchanged.
- Kernel keeps ownership of `Reg(0xD0)` via suspend/resume.

## Cross-build on a PC

Prerequisites: Android NDK r27c, Rust with `aarch64-linux-android` target.

```sh
export ANDROID_NDK_HOME=/path/to/android-ndk-r27c
export CARGO_TARGET_DIR=/tmp/fod-build

(cd xiaomi-fod-hal && cargo build --target aarch64-linux-android --release)
(cd gf-fingerprint-wrapper && cargo build --target aarch64-linux-android --release)
```

Binaries:

- `xiaomi-fod-hal/target/aarch64-linux-android/release/xiaomi_fod_hal`
- `gf-fingerprint-wrapper/target/aarch64-linux-android/release/android-hardware-biometrics-fingerprint-service-transsion`

## Test from /data/local/tmp (no reflash)

```sh
./scripts/make-patched-libgf.sh

adb push xiaomi-fod-hal/target/aarch64-linux-android/release/xiaomi_fod_hal /data/local/tmp/xiaomi_fod_hal
adb shell 'env LD_LIBRARY_PATH=/system/lib64:/odm/lib64:/vendor/lib64 nohup /data/local/tmp/xiaomi_fod_hal > /data/local/tmp/fod_hal.log 2>&1 < /dev/null &'

adb push gf-fingerprint-wrapper/target/aarch64-linux-android/release/android-hardware-biometrics-fingerprint-service-transsion /data/local/tmp/fp_bridge
adb shell setprop ctl.stop vendor.fingerprint-default
adb shell 'env LD_LIBRARY_PATH=/system/lib64:/odm/lib64:/vendor/lib64 nohup /data/local/tmp/fp_bridge > /data/local/tmp/fp_bridge.out 2>&1 < /dev/null &'
```

Verify:

```sh
adb shell cat /sys/class/input/event4/device/device/fts_gesture_mode
# screen ON must show Reg(0xD0)=0
```

Then type near the FOD area. No double input means the fix works.

Restore stock HAL:

```sh
adb shell setprop ctl.start vendor.fingerprint-default
```

## Permanent install

`/vendor` is erofs (read-only), so rebuild the vendor image:

- Replace the two binaries above in `/vendor/bin/hw/`.
- Use `xiaomi-fod-hal/init/xiaomi-fod-hal.rc`,
  `xiaomi-fod-hal/manifest_xiaomi_fod.xml`,
  `gf-fingerprint-wrapper/android.hardware.biometrics.fingerprint-service.transsion.rc`,
  `gf-fingerprint-wrapper/manifest_fingerprint_transsion.xml`.
- Disable stock `fingerprint-default.rc` / `android.hardware.biometrics.fingerprint-service.rc`.
- Put patched `libgf_hal.so` in `odm/lib64/` (script: `scripts/make-patched-libgf.sh`).

## Rollback

Do not restore the old userspace writes to `fts_gesture_mode`: they caused
the duplicate-input bug. For runtime rollback, follow the root README and
turn HBM off before releasing the refresh cap.
