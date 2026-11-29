# xiaomi_fod_hal

Xiaomi vendor AIDL shim for the XOS16 FOD package. It registers:

- `vendor.xiaomi.hardware.fingerprintextension.IXiaomiFingerprint/default`
- `vendor.xiaomi.hw.touchfeature.ITouchFeature/default`

It answers vendor calls from the ported Xiaomi framework. It does not write HBM and does not inject touches. The wrapper owns those paths.

Read the [root README](../README.md) for device scope, build commands, package layout, and safety rules.

The binary is named `xiaomi_fod_hal`. One rc file and one VINTF manifest at the repo root start and declare both daemons.
