# Screen-off capture investigation, 2026-11-29

## Evidence before the change

Device: Infinix X6886, MT6789, HyperOS port. Baseline binary SHA-256:
`8206efa12ece21055b56f784f7632aea825f5f9d03853632676bc92b4a5c8bc7`.

The user reproduced failed first presses from screen-off followed by a
successful retry after the screen woke. Captures were recorded together:

- `/data/local/tmp/fod_diag2_20261129.txt`: wrapper logcat.
- `/data/local/tmp/fod_diag2_events_20261129.txt`: touchscreen evdev events.
- `/data/local/tmp/fod_diag2_panel_20261129.txt`: DPMS and gesture-register samples.

At `22:21:12.428`, KEY 195 reached the monitor with `active=true`.
`on_pointer_down` ran with `screen_state=0`; the wrapper reported HBM enabled
at `22:21:12.495`.
At `22:21:12.502`, the wrapper logged its synthetic KEY DOWN, but no new
KEY DOWN appeared in the input trace. The physical KEY DOWN at monotonic
`99191.703682` was followed by the synthetic touch frame at `99191.778209`,
then release at `99191.787988`. There was no authentication result for that
press. The subsequent awake press succeeded at `22:21:13.367`.

This failure was after authentication startup and software HBM enable, not a
DPMS-gate rejection or a failed `begin_session`. DPMS often remained `On`
while `Reg(0xD0)=1`; that separate gate limitation is not changed here.

## Experiment 1: restore the capture key edge

`refire_sofod_touch()` sent DOWN while the physical gesture could still
hold KEY 195 DOWN. Linux input core filters unchanged key state for values
0/1 (`drivers/input/input.c`, `input_get_disposition`, EV_KEY case), so a
successful write and its log message did not imply a new capture trigger.

The existing refire now sends UP, SYN_REPORT, DOWN, SYN_REPORT after HBM.
It uses the existing injection-feedback suppression and hold/release path.
The edge appeared in the subsequent input trace, but screen-off failures
persisted. This was not the root cause of the reported reliability bug.

## Root cause found in the kernel trace

During the user-controlled recording, three screen-off presses at
`22:36:59`, `22:37:06`, and `22:37:15` reached authentication and software HBM
state but produced no authentication result. A fourth press succeeded at
`22:37:21.787`.

The kernel explains the difference. For the first failed press:

```
[100138.501990] tran_lcm_hbm_store ... value= 1
[100138.502007] ... display state is slept or idle, skip set hbm node.
[100138.512152] tran_lcm_hbm_store ... value= 1
[100138.512169] ... display state is slept or idle, skip set hbm node.
[100138.755745] ... fts_ts_resume: Exit(2417)
```

Both HBM writes preceded completed resume by about 244-254 ms. The sysfs
write returned success even though the driver skipped the operation.
The wrapper therefore reported HBM enabled without lighting the panel.
In the successful press, resume completed at `100160.504208`, before the
accepted HBM write at `100160.610905`; the panel reported `FPS=120Hz en=1`.

Raw files are in `/data/local/tmp/fod_diag_live_20261129_keyedge/`:
`wrapper.txt`, `events.txt`, `panel.txt`, and the preserved `kernel.txt`.
Capture processes were stopped on the user's request.

## Experiment 2: wake and gate hardware HBM (rejected, rolled back)

The experimental `HardwareDisplay::hbm(true)` prepared the display, waited
for its resume signal, then called the strict `wait_active_120hz()` before
writing the HBM node. Only screen-off preparation injected a wake key. The
awake path skipped waking; HBM-off and cleanup did not wake the panel.

The experimental resume wait polled the read-only HAL screen-state signal
every 10 ms, with a 1200 ms failure deadline. The old 20 ms monitor settle
could not cover the measured 244-254 ms gap. The strict mode check had no
doze bypass and rejected unknown or non-120 Hz modes. Errors used the
existing rollback path.
No gesture-register write or capture-retry loop was added. Rust source locations
and the screen-on capture gates are unchanged.

## Checks

- Before the fix: 21 wrapper tests passed.
- Added `sofod_refire_creates_a_new_key_edge_after_hbm` to
  `gf-fingerprint-wrapper/tests/screen_off.rs`. It failed on the DOWN-only
  sequence before production code changed, then passed with UP/DOWN.
- After the key-edge change: `cargo test --locked --offline` passed all 22 wrapper tests;
  `cargo build --locked --offline` succeeded. Existing warnings remain.
- The regression is a source-order assertion, not a replacement for an
  evdev trace or physical-device testing.
- Shim tests could not resolve cached `ar_archive_writer` in offline mode.
  No shim binary was built or deployed for this change.

Key-edge-only candidate SHA-256:
`72265984625110f535c305f3556779c53d2c49c2acbff7233394f25b1b7ec85f`.
Installed at `/data/local/tmp/fp_bridge` with the required system/vendor
`LD_LIBRARY_PATH`. Previous binary retained as
`/data/local/tmp/fp_bridge.before-key-edge-20261129`.

For the resume guard, two new regressions failed before production changes:
hardware readiness and strict mode verification must precede the HBM write;
screen-off preparation must be conditional and have a failure deadline.
All 24 wrapper tests then passed and the offline build succeeded.
The old monitor-level no-wake assertion was temporarily updated to permit
display preparation at the hardware boundary. That change was reverted
after the user's screen-off correction. No test was deleted.

Resume-guard candidate SHA-256:
`23cd1c1ca5ea0faf347d3119e06a47f3f6674697dc3ffd843f88f93afc6b2e19`.
This candidate was tested, then rejected by the user because it lit the
full display before authentication. The log confirms injected KEY 143
(KEY_WAKEUP), including `22:43:25.396`, followed by completed resume after
236 ms. Authentication success does not satisfy screen-off capture when
the workaround has first woken the display.

Recording was stopped on request. Raw files remain in
`/data/local/tmp/fod_diag_live_20261129_resume_guard/`. The runtime binary
was rolled back to the key-edge-only candidate from
`/data/local/tmp/fp_bridge.before-resume-guard-20261129`. The experimental
wake helper, hardware call, and strict-after-wake method were removed from
source; the original monitor no-wake tests were restored. The two added
readiness tests were explicitly changed to enforce the corrected contract:
hardware HBM must not inject wake keys, and the HAL's existing wake helper
may only run after authentication succeeds.

After rollback, all 24 wrapper tests passed and the offline build succeeded.
The rebuilt binary and installed binary both matched the key-edge-only
SHA-256 above. Awake `Reg(0xD0)=0`, Auto `1`, minimum `60.0`, snapshot absent.
All four capture processes were confirmed stopped. These checks confirm
rollback, not a fix for screen-off reliability.

## Fix candidate: wait for natural readiness, no wake injection

A final probe recorded `dmesg`, wrapper logs, input events, and read-only
touch nodes during a user press. Raw files are in
`/data/local/tmp/fod_readiness_probe_20261129/`. The sample at uptime
`118264.01` showed `Reg(0xD0)=1` and `Gesture Mode:0x01`; at `118264.12`
both became `0` without any KEY_WAKEUP from the wrapper. The kernel trace
for the rejected press shows HBM writes at `101234.957` and `101234.967`
and resume completing at `101235.240`, about 273 ms later.

So the FOD gesture itself eventually makes the touch panel leave doze.
The old code wrote HBM immediately and lost the race. The fix waits for
that natural, read-only signal with a 600 ms deadline (observations were
110-270 ms), then runs the strict active-mode check, then writes HBM.
If the panel stays in doze or the active mode is not 120 Hz, capture is
rejected and the refresh guard rolls back. No wake key, gesture-register
write, capture retry loop, or fixed primary sleep was added.

Regression `hardware_hbm_waits_for_natural_panel_readiness_then_verifies_120hz`
failed before the production change. The explicit DPMS-read count in
`screen_off_fod_does_not_wake_display_before_capture` was raised from one
to three: two reads in the new readiness helper plus the existing pending
branch. No test was deleted. `cargo test --locked --offline` now passes
all 25 wrapper tests, and the offline build succeeds.

Fix candidate SHA-256:
`e1dcb98879c203e6a4f79b75754453f7419cdc03d5627ec48341e6cbb33fef66`.

Physical validation passed on the device: five consecutive screen-off
unlocks worked, and the duplicate FOD animation during enrolment was gone.
The full ghost-touch acceptance check was not repeated in this final step;
the earlier `Reg(0xD0)=0` awake check and kernel-owned gesture mode remain
unchanged.

## Follow-up: single KEY DOWN

The readiness wait changed refire timing. The earlier UP/DOWN edge was
added when HBM was written ~25 ms after finger down, while the physical key
was still held. With the readiness gate, the record shows the physical KEY
0xC3 released before the synthetic capture. The extra UP/DOWN was visible
to SystemUI as a second touch and played the FOD press animation twice.

The refire now writes one KEY 0xC3 DOWN. The test
`sofod_refire_sends_one_key_down_after_hbm` failed on the two-event sequence
before the production change. All 25 wrapper tests then passed and the
offline build succeeded. The installed binary SHA-256 is
`67e889ff8f1d1cdbf07794ee82d83f92c3a2eb1973b25d4505819d4d0635a6e8`;
the previous candidate is kept at
`/data/local/tmp/fp_bridge.before-single-keydown-20261129`. The user
confirmed five screen-off unlocks and no duplicate enrolment animation.

## Refire removed

After that check, the user asked to drop synthetic KEY 0xC3 injection. The
whole refire path is gone from `src/input.rs`: the busy and cancel flags,
config loader, key suppression window, touch writer, and all call sites.
Tests were changed explicitly to assert that no userspace code writes another
FOD key. `cargo test --locked --offline` passes all 25 wrapper tests and the
offline build succeeds.

The user ran a fresh field check after this change: five one-press attempts
from screen-off worked, and the duplicate FOD animation during enrollment was
gone. Installed binary SHA-256:
`d9c356a123dadcffb6cfcee1b47edeb5bea94109abed9c2bf046b97d83e7ccc4`.
The previous candidate is kept at
`/data/local/tmp/fp_bridge.before-no-refire-20261129`. Awake state stayed
`Reg(0xD0)=0`, Auto `1`, minimum `60.0`, snapshot absent.

That build failed enrollment: HBM and the animation started, but no sample
registered. The physical KEY 0xC3 arrives before HBM and before the capture
session, so Goodix had no valid capture. The wrapper now sends one KEY 0xC3
DOWN after HBM, holds it 350 ms, then sends one UP. It writes no touch frame
and no extra DOWN edge.

The first build with that key still played the FOD animation twice during
enrollment. Removing the wrapper's `VENDOR 22` callback removed animation
entirely, so that callback is required. Goodix also reports vendor acquired
codes 22 and 23. The wrapper now drops those two codes from library
notifications and stays the single source of the press animation. Source
tests assert the one-DOWN-one-UP sequence, no `ABS_MT_TRACKING_ID` in the
capture helper, and suppression of library press codes. All 26 wrapper
tests pass and the offline build succeeds.

Field check passed: enrollment registers, the animation plays once, the
lockscreen animation is present, and screen-off authentication stays
reliable. Installed binary SHA-256:
`e51e60c723f2012aad3717cee8ed023c99e98e76394db98cd90d94b7b495078e`.
Earlier candidates are kept under `/data/local/tmp/fp_bridge.before-*`.
