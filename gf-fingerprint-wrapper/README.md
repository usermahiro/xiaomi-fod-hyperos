# gf-fingerprint-wrapper

AIDL fingerprint service for the XOS16 FOD package. It loads the Goodix library and owns HBM, refresh control, FOD key injection, and touch monitoring.

Read the [root README](../README.md) for device scope, build commands, package layout, and safety rules.

## Files

- `src/hal.rs`: Goodix ABI fixes, vendor callbacks, session state.
- `src/input.rs`: FOD touch monitor, gesture readiness wait, one KEY 0xC3 capture.
- `src/hbm.rs`: HBM writes, watchdog, session cleanup.
- `src/display.rs`: refresh snapshot, 120 Hz verification, restore on cleanup.
- `src/service.rs`: `IFingerprint` and `ISession` AIDL implementation.
- `tests/`: regression tests. They check source order and state transitions.

## Local test

```sh
cargo test --locked --offline
```

The service binary is named `android-hardware-biometrics-fingerprint-service`. The rc and VINTF manifest live in `packaging/` at the repo root.
