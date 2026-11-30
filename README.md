# Xiaomi FOD / UDFPS Bridge for HyperOS (MIUI) on MTK Transsion

Unified single-binary fingerprint & FOD HAL for **Infinix X6886 (MT6789, `nt37706a` panel)** running HyperOS/MIUI ports, with no framework or SystemUI patching required.

## Services Provided (Single Binary)

One daemon (`/vendor/bin/hw/android.hardware.biometrics.fingerprint-service`) registers all three AIDL services:

| Service | Role |
|---|---|
| `android.hardware.biometrics.fingerprint.IFingerprint/default` | AIDL v3 wrapper around `libgf_hal.so` / `gf_fingerprint.default.so`. Fixes Goodix ABI (notify payload without `gid`, batch `remove`, `0x130` device struct), owns HBM & FOD key (`0xC3`) injection, and emits vendor acquired events (`22`/`23`) for MIUI press animations. |
| `vendor.xiaomi.hardware.fingerprintextension.IXiaomiFingerprint/default` | MIUI fingerprint extension service (`src/xiaomi_fod.rs`). |
| `vendor.xiaomi.hw.touchfeature.ITouchFeature/default` | MIUI touch feature service (`src/xiaomi_fod.rs`) driving FOD gesture nodes. |

## Repository Structure

```text
.
├── Cargo.toml                  # Unified Rust crate
├── build.rs                    # Generates Android & Xiaomi AIDL bindings
├── build.sh                    # Cross-compiles aarch64 binary & builds vendor/odm package
├── src/
│   ├── main.rs                 # Entry point: registers IFingerprint + Xiaomi vendor services
│   ├── lib.rs                  # Crate root & generated AIDL includes
│   ├── hal.rs                  # Goodix libgf_hal / gf_fingerprint.default.so wrapper
│   ├── service.rs              # IFingerprint / ISession AIDL implementation
│   ├── hbm.rs                  # HBM state & panel boost control
│   ├── input.rs                # Touch / FOD key 0xC3 watcher & injector
│   ├── props.rs                # Enforces MIUI/Transsion FOD system properties
│   ├── xiaomi_fod.rs           # IXiaomiFingerprint & ITouchFeature implementations
│   └── log.rs                  # Android logcat macros
├── aidl/                       # Android biometrics fingerprint AIDL
├── aidl_xiaomi/                # Xiaomi vendor AIDL (IXiaomiFingerprint, ITouchFeature)
├── config/
│   ├── fingerprint-default.rc            # Init service -> /odm/etc/init/fingerprint-default.rc
│   └── manifest_fingerprint_transsion.xml # VINTF -> /odm/etc/vintf/manifest/
├── prebuilt/                   # Stock libgf_hal.so & gf_fingerprint.default.so
├── scripts/
│   ├── patch_libgf_hal.py      # Patches libgf_hal.so uevent/HBM/ioctl gates
│   └── make-patched-libgf.sh   # Helper to patch & push libgf_hal.so via adb
└── .github/workflows/build.yml # CI build & GitHub Release workflow
```

## Build

Requires Android NDK r27c and Rust target `aarch64-linux-android`:

```bash
export ANDROID_NDK_HOME=/path/to/android-ndk-r27c
bash build.sh release
```

### Package Layout (`out/transsion-vendor-fod-package.zip`)

- `vendor/bin/hw/android.hardware.biometrics.fingerprint-service`
- `odm/etc/init/fingerprint-default.rc`
- `odm/etc/vintf/manifest/manifest_fingerprint_transsion.xml`
- `odm/lib64/libgf_hal.so` (patched)
- `odm/lib64/hw/gf_fingerprint.default.so`

## Key Technical Notes

- **MIUI Props (`src/props.rs`)**: Automatically sets `persist.vendor.sys.fp.vendor=goodix`, `ro.hardware.fp.fod=1`, `ro.vendor.localhbm.enable=1`, `persist.vendor.sys.fp.fod.location.X_Y=540,2178`, `persist.vendor.sys.fp.fod.size.width_height=220,220`, and `persist.vendor.fingerprint.sensor_type=optical`.
- **HBM & Screen-Off (SOFOD)**: Screen state is derived from `Reg(0xD0)` in `/sys/class/input/event4/device/device/fts_gesture_mode` (`0` = screen on, `1` = doze). HBM node `/sys/kernel/tran_display/lcm_hbm_state` is only lit on real finger-down during an active session.
- **Press Animation**: Emits `onAcquired(AcquiredInfo::VENDOR, 22)` on finger down and `23` on finger up, triggering `MiuiGxzwViewIcon.onTouchDown()` / `onTouchUp()` without smali edits.
- **Enrolment Fix**: `scripts/patch_libgf_hal.py` patches `goodix::tran_uevent_handle()`, `gfHbmEventDetectingThread()`, and `Device::enable()` in `libgf_hal.so` to prevent `notifyErrorInfo err code : 5`.

## Credits

Adapted from [usermahiro/Oplus-UDFPS-Bridge-Transsion](https://github.com/usermahiro/Oplus-UDFPS-Bridge-Transsion) under Apache-2.0.
