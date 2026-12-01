#![allow(non_snake_case)]

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::anyhow;
use rsbinder::Interface;

use crate::{log_info, log_warn};

use crate::vendor::xiaomi::hardware::fingerprintextension::IXiaomiFingerprint::{
    BnXiaomiFingerprint, IXiaomiFingerprint,
};
use crate::vendor::xiaomi::hw::touchfeature::ITouchFeature::{BnTouchFeature, ITouchFeature};
use crate::vendor::xiaomi::hw::touchfeature::ITouchFeatureCallback::ITouchFeatureCallback;

type BinderResult<T> = rsbinder::status::Result<T>;

pub const FP_EXT_SERVICE: &str =
    "vendor.xiaomi.hardware.fingerprintextension.IXiaomiFingerprint/default";
pub const TOUCH_FEATURE_SERVICE: &str = "vendor.xiaomi.hw.touchfeature.ITouchFeature/default";

static GESTURE_ON: AtomicBool = AtomicBool::new(false);

fn write_node(path: &str, val: &[u8]) {
    if let Err(e) = std::fs::write(path, val) {
        log_warn!("[XiaomiFOD] write {}: {}", path, e);
    }
}

fn set_gesture_mode(on: bool) {
    if GESTURE_ON.swap(on, Ordering::SeqCst) == on {
        return;
    }
    if on {
        write_node("/proc/fingerprint_status", b"1");
        write_node("/proc/gesture_function", b"fp1");
        log_info!("[XiaomiFOD] FOD gesture mode enabled");
    } else {
        write_node("/proc/fingerprint_status", b"0");
        crate::hbm::release_fps_gate();
        log_info!("[XiaomiFOD] FOD gesture mode disabled");
    }
}

struct FpExtHal;
impl Interface for FpExtHal {}

impl IXiaomiFingerprint for FpExtHal {
    fn extCmd(&self, cmd: i32, param1: i32) -> BinderResult<i32> {
        log_info!("[XiaomiFOD] extCmd({}, {})", cmd, param1);
        if cmd == 4 {
            let active = param1 == 1 || param1 == 3 || param1 == 5;
            set_gesture_mode(active);
        }
        Ok(0)
    }
}

struct TouchHal;
impl Interface for TouchHal {}

impl ITouchFeature for TouchHal {
    fn getModeCurValue(&self, _type_: i32, _mode: i32) -> BinderResult<i32> {
        Ok(0)
    }
    fn getModeDefaultValue(&self, _type_: i32, _mode: i32) -> BinderResult<i32> {
        Ok(0)
    }
    fn getModeMaxValue(&self, _type_: i32, _mode: i32) -> BinderResult<i32> {
        Ok(1)
    }
    fn getModeMinValue(&self, _type_: i32, _mode: i32) -> BinderResult<i32> {
        Ok(0)
    }
    fn getModeValue(&self, _type_: i32, _mode: i32) -> BinderResult<Vec<i32>> {
        Ok(vec![0])
    }
    fn getTouchEvent(&self) -> BinderResult<String> {
        Ok(String::new())
    }
    fn modeReset(&self, _type_: i32, _mode: i32) -> BinderResult<i32> {
        Ok(0)
    }
    fn setModeLongValue(
        &self,
        _type_: i32,
        _mode: i32,
        _len: i32,
        _values: &[i32],
    ) -> BinderResult<i32> {
        Ok(0)
    }
    fn setModeValue(&self, type_: i32, mode: i32, value: i32) -> BinderResult<i32> {
        log_info!(
            "[XiaomiFOD] setModeValue(type={}, mode={}, value={})",
            type_,
            mode,
            value
        );
        if type_ == 0 && mode == 10 {
            set_gesture_mode(value != 0);
        }
        Ok(0)
    }
    fn getModeCurValueString(&self, _type_: i32, _mode: i32) -> BinderResult<String> {
        Ok(String::new())
    }
    fn getModeWhiteList(&self, _type_: i32, _modes: &[i32]) -> BinderResult<String> {
        Ok(String::new())
    }
    fn registerCallback(
        &self,
        _type_: i32,
        _callback: &rsbinder::Strong<dyn ITouchFeatureCallback>,
        _name: &str,
    ) -> BinderResult<i32> {
        Ok(0)
    }
    fn unregisterCallback(
        &self,
        _type_: i32,
        _callback: &rsbinder::Strong<dyn ITouchFeatureCallback>,
        _name: &str,
    ) -> BinderResult<i32> {
        Ok(0)
    }
    fn setModePackageName(
        &self,
        _type_: i32,
        _mode: i32,
        _packageName: &str,
    ) -> BinderResult<String> {
        Ok(String::new())
    }
    fn setTouchMode(&self, touchId: i32, mode: i32, value: i32) -> BinderResult<()> {
        log_info!(
            "[XiaomiFOD] setTouchMode(id={}, mode={}, value={})",
            touchId,
            mode,
            value
        );
        Ok(())
    }
}

pub fn register_services() -> anyhow::Result<()> {
    let fp = BnXiaomiFingerprint::new_binder(FpExtHal);
    rsbinder::hub::add_service(FP_EXT_SERVICE, fp.as_binder())
        .map_err(|e| anyhow!("register {FP_EXT_SERVICE}: {e}"))?;
    log_info!("[XiaomiFOD] registered {}", FP_EXT_SERVICE);

    let touch = BnTouchFeature::new_binder(TouchHal);
    rsbinder::hub::add_service(TOUCH_FEATURE_SERVICE, touch.as_binder())
        .map_err(|e| anyhow!("register {TOUCH_FEATURE_SERVICE}: {e}"))?;
    log_info!("[XiaomiFOD] registered {}", TOUCH_FEATURE_SERVICE);

    Ok(())
}
