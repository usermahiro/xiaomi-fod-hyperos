# FOD snapshot permissions fix

> Execute inline with the existing test suite. The user approved the system-user approach and requested a commit and push.

**Goal:** Let the fingerprint service save its refresh snapshot without running as root.

**Design:** Keep both services as `system`. Init creates `/data/vendor_de/0/fod` with mode `0700` and owner `system:system`. Store the snapshot at `/data/vendor_de/0/fod/fod_refresh_snapshot`.

**Scope:** `src/display.rs`, the packaged init rc, regression tests, and README paths. Do not change the parent directory permissions, HBM logic, gesture handling, or Goodix challenge handling. Do not deploy or restart services on the phone.

## Tasks

- [x] Add a regression test tying the snapshot path to a private directory provisioned for the system service.
- [x] Add a guard test showing that a snapshot write failure leaves refresh settings unchanged and HBM off.
- [x] Run the focused tests before the fix and confirm the path/provisioning test fails.
- [x] Change the path and add mkdir, chown, and chmod to post-fs-data.
- [x] Update README paths and explain that the new binary needs the updated init rc and a reboot.
- [x] Run the wrapper suite and review the diff for permission or HBM regressions.
- [ ] Commit the fix and push to origin/master without force.

## Local results

The wrapper suite passed all 28 tests. Both Rust binaries built successfully with
the phone's native toolchain in release mode and locked dependencies. Package
assembly stopped at the existing Goodix patch step because Python is not installed.
No lockfiles were changed. NDK packaging and device enrollment were not verified.

## Verification limits

Tests cover path/provisioning consistency and the display guard. They do not prove enrollment, SELinux enforcing compatibility, or screen-off unlock on a deployed build. An old snapshot must not be deleted blindly; recover its settings with the old build before replacing it.
