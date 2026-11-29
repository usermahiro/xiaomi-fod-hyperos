#!/bin/bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WRAPPER_DIR="$ROOT_DIR/gf-fingerprint-wrapper"
SHIM_DIR="$ROOT_DIR/xiaomi-fod-hal"
OUT_DIR="${OUT_DIR:-$ROOT_DIR/out}"
API_LEVEL="${API_LEVEL:-31}"
SHIM_API_LEVEL="${SHIM_API_LEVEL:-33}"
FOD_DELAY_US="${FOD_DELAY_US:-30000}"
PATCH_STRICT="${PATCH_STRICT:-0}"
SKIP_LIB_PATCH="${SKIP_LIB_PATCH:-0}"
SKIP_ARCHIVES="${SKIP_ARCHIVES:-0}"
PREBUILT_WRAPPER="${PREBUILT_WRAPPER:-}"
PREBUILT_SHIM="${PREBUILT_SHIM:-}"
CARGO_BIN="${CARGO:-cargo}"
PYTHON_BIN="${PYTHON:-python3}"

if ! command -v "$PYTHON_BIN" >/dev/null 2>&1; then
    PYTHON_BIN="/data/user/0/com.celoext/files/native/termux/data/data/com.termux/files/usr/bin/python3"
fi

log() { printf '[build] %s\n' "$*"; }
die() { printf '[build] %s\n' "$*" >&2; exit 1; }

if [ -n "$PREBUILT_WRAPPER" ] || [ -n "$PREBUILT_SHIM" ]; then
    [ -n "$PREBUILT_WRAPPER" ] && [ -n "$PREBUILT_SHIM" ] \
        || die "Set both PREBUILT_WRAPPER and PREBUILT_SHIM, or neither"
    [ -x "$PREBUILT_WRAPPER" ] && [ -x "$PREBUILT_SHIM" ] \
        || die "Prebuilt binaries must be executable"
    log "Using prebuilt binaries; skipping cargo and NDK"
    WRAPPER_BIN="$PREBUILT_WRAPPER"
    SHIM_BIN="$PREBUILT_SHIM"
else
    NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-${ANDROID_NDK_LATEST_HOME:-}}}"
    [ -n "$NDK" ] && [ -d "$NDK" ] \
        || die "Android NDK not found. Export ANDROID_NDK_HOME=/path/to/ndk"

    NDK_BIN="$(find "$NDK/toolchains/llvm/prebuilt" -maxdepth 2 -type d -name bin 2>/dev/null | head -n1)"
    [ -n "$NDK_BIN" ] || die "LLVM prebuilt bin/ not found under $NDK"

    command -v "$CARGO_BIN" >/dev/null 2>&1 || die "Cargo not found. Set CARGO=/path/to/cargo"
    RUSTUP_BIN="$(command -v rustup 2>/dev/null || true)"
    if [ -n "$RUSTUP_BIN" ]; then
        "$RUSTUP_BIN" target list --installed 2>/dev/null | grep -qx aarch64-linux-android \
            || "$RUSTUP_BIN" target add aarch64-linux-android
    fi

    log "Building wrapper for aarch64-linux-android API $API_LEVEL"
    CC_aarch64_linux_android="$NDK_BIN/aarch64-linux-android${API_LEVEL}-clang" \
    CXX_aarch64_linux_android="$NDK_BIN/aarch64-linux-android${API_LEVEL}-clang++" \
    AR_aarch64_linux_android="$NDK_BIN/llvm-ar" \
    CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_BIN/aarch64-linux-android${API_LEVEL}-clang" \
    RUSTFLAGS="-C link-arg=-llog" \
        "$CARGO_BIN" build --manifest-path "$WRAPPER_DIR/Cargo.toml" \
            --target aarch64-linux-android --release --locked

    log "Building Xiaomi vendor shim for aarch64-linux-android API $SHIM_API_LEVEL"
    CC_aarch64_linux_android="$NDK_BIN/aarch64-linux-android${SHIM_API_LEVEL}-clang" \
    CXX_aarch64_linux_android="$NDK_BIN/aarch64-linux-android${SHIM_API_LEVEL}-clang++" \
    AR_aarch64_linux_android="$NDK_BIN/llvm-ar" \
    CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_BIN/aarch64-linux-android${SHIM_API_LEVEL}-clang" \
    RUSTFLAGS="-C link-arg=-Wl,--gc-sections" \
        "$CARGO_BIN" build --manifest-path "$SHIM_DIR/Cargo.toml" \
            --target aarch64-linux-android --release --locked

    WRAPPER_TARGET_DIR="${CARGO_TARGET_DIR:-$WRAPPER_DIR/target}"
    SHIM_TARGET_DIR="${CARGO_TARGET_DIR:-$SHIM_DIR/target}"
    WRAPPER_BIN="$WRAPPER_TARGET_DIR/aarch64-linux-android/release/android-hardware-biometrics-fingerprint-service"
    SHIM_BIN="$SHIM_TARGET_DIR/aarch64-linux-android/release/xiaomi_fod_hal"
    [ -x "$WRAPPER_BIN" ] || die "Wrapper binary missing: $WRAPPER_BIN"
    [ -x "$SHIM_BIN" ] || die "Shim binary missing: $SHIM_BIN"

    if [ -x "$NDK_BIN/llvm-strip" ]; then
        "$NDK_BIN/llvm-strip" "$WRAPPER_BIN"
        "$NDK_BIN/llvm-strip" "$SHIM_BIN"
    fi
fi

log "Assembling output in $OUT_DIR"
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR/vendor/bin/hw" \
         "$OUT_DIR/vendor/etc/init" \
         "$OUT_DIR/vendor/etc/vintf/manifest"

cp -f "$WRAPPER_BIN" "$OUT_DIR/vendor/bin/hw/android-hardware-biometrics-fingerprint-service"
cp -f "$SHIM_BIN" "$OUT_DIR/vendor/bin/hw/xiaomi_fod_hal"
chmod 0755 "$OUT_DIR/vendor/bin/hw/"*

cp -f "$ROOT_DIR/packaging/android.hardware.biometrics.fingerprint-service.rc" \
    "$OUT_DIR/vendor/etc/init/android.hardware.biometrics.fingerprint-service.rc"
cp -f "$ROOT_DIR/packaging/manifest_fingerprint.xml" \
    "$OUT_DIR/vendor/etc/vintf/manifest/manifest_fingerprint.xml"
chmod 0644 "$OUT_DIR/vendor/etc/init/"* "$OUT_DIR/vendor/etc/vintf/manifest/"*

PREBUILT_DIR="$WRAPPER_DIR/prebuilt"
if [ "$SKIP_LIB_PATCH" = "1" ]; then
    log "Skipping libgf_hal patch (SKIP_LIB_PATCH=1)"
elif [ -d "$PREBUILT_DIR" ]; then
    log "Patching Goodix libraries with delay ${FOD_DELAY_US}us"
    for f in lib64/libgf_hal.so lib64/hw/gf_fingerprint.default.so; do
        [ -f "$PREBUILT_DIR/$f" ] || die "prebuilt/$f missing"
    done
    mkdir -p "$OUT_DIR/odm/lib64/hw"
    PATCH_ARGS=(--delay-us "$FOD_DELAY_US")
    [ "$PATCH_STRICT" = "1" ] && PATCH_ARGS+=(--strict)
    "$PYTHON_BIN" -I "$WRAPPER_DIR/patch_libgf_hal.py" \
        "$PREBUILT_DIR/lib64/libgf_hal.so" \
        -o "$OUT_DIR/odm/lib64/libgf_hal.so" "${PATCH_ARGS[@]}"
    "$PYTHON_BIN" -I "$WRAPPER_DIR/patch_libgf_hal.py" \
        "$OUT_DIR/odm/lib64/libgf_hal.so" --delay-us "$FOD_DELAY_US" --check \
        | grep -q "0 instructions to change" || die "libgf_hal patch verification failed"
    cp -f "$PREBUILT_DIR/lib64/hw/gf_fingerprint.default.so" "$OUT_DIR/odm/lib64/hw/"
    if [ -f "$PREBUILT_DIR/etc/init/fingerprint-default.rc" ]; then
        mkdir -p "$OUT_DIR/odm/etc/init"
        cp -f "$PREBUILT_DIR/etc/init/fingerprint-default.rc" "$OUT_DIR/odm/etc/init/"
    fi
    find "$OUT_DIR/odm" -type f -exec chmod 0644 {} +
fi

PKG_DIRS=(vendor)
[ -d "$OUT_DIR/odm" ] && PKG_DIRS+=(odm)

if [ "$SKIP_ARCHIVES" = "1" ]; then
    log "Skipping archives (SKIP_ARCHIVES=1)"
else
    tar -czf "$OUT_DIR/xos16-fod-package.tar.gz" -C "$OUT_DIR" "${PKG_DIRS[@]}"
    if command -v zip >/dev/null 2>&1; then
        (cd "$OUT_DIR" && zip -rq xos16-fod-package.zip "${PKG_DIRS[@]}")
    else
        OUT_DIR="$OUT_DIR" PKG_DIRS_CSV="${PKG_DIRS[*]}" "$PYTHON_BIN" -c '
import os
import zipfile
os.chdir(os.environ["OUT_DIR"])
with zipfile.ZipFile("xos16-fod-package.zip", "w", zipfile.ZIP_DEFLATED) as z:
    for d in os.environ["PKG_DIRS_CSV"].split():
        for root, _, files in os.walk(d):
            for name in files:
                path = os.path.join(root, name)
                z.write(path)
'
    fi
fi

log "Package files:"
find "$OUT_DIR/vendor" -type f | sed "s|$OUT_DIR/||" | sort
[ -d "$OUT_DIR/odm" ] && find "$OUT_DIR/odm" -type f | sed "s|$OUT_DIR/||" | sort
if [ "$SKIP_ARCHIVES" != "1" ]; then
    log "Archives:"
    ls -lh "$OUT_DIR"/*.tar.gz "$OUT_DIR"/*.zip
fi
