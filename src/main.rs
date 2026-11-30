#![allow(non_snake_case)]

use oplus_udfps_bridge_transsion::android::hardware::biometrics::fingerprint::IFingerprint::BnFingerprint;
use oplus_udfps_bridge_transsion::service::FingerprintService;
use oplus_udfps_bridge_transsion::{log_error, log_info};
use oplus_udfps_bridge_transsion::SERVICE_NAME;

#[cfg(target_os = "android")]
extern "C" {
    fn __system_property_get(name: *const libc::c_char, value: *mut libc::c_char) -> libc::c_int;
}

#[cfg(not(target_os = "android"))]
unsafe fn __system_property_get(_name: *const libc::c_char, _value: *mut libc::c_char) -> libc::c_int {
    0
}

fn get_system_prop(key: &[u8], default: &str) -> String {
    let mut val = [0u8; 92];
    let len = unsafe {
        __system_property_get(key.as_ptr() as *const libc::c_char, val.as_mut_ptr() as *mut libc::c_char)
    };
    if len > 0 {
        String::from_utf8_lossy(&val[..len as usize]).into_owned()
    } else {
        default.to_string()
    }
}

fn main() -> anyhow::Result<()> {
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }

    oplus_udfps_bridge_transsion::props::enforce();
    oplus_udfps_bridge_transsion::props::spawn_guard();

    oplus_udfps_bridge_transsion::input::ensure_gesture_fod_enabled();

    let brand = get_system_prop(b"ro.product.brand\0", "Transsion");
    let model = get_system_prop(b"ro.product.model\0", "Device");
    let platform = get_system_prop(b"ro.board.platform\0", "Universal");

    log_info!(
        "Starting android.hardware.biometrics.fingerprint-service for Transsion ({} {}, SoC: {})...",
        brand, model, platform
    );

    rsbinder::ProcessState::init_default().map_err(|error| {
        anyhow::anyhow!("failed to initialize Binder process state: {error}")
    })?;
    rsbinder::ProcessState::start_thread_pool();

    let service = FingerprintService::new();
    let binder = BnFingerprint::new_binder(service);
    rsbinder::hub::add_service(SERVICE_NAME, binder.as_binder())?;

    log_info!(
        "Successfully registered {} with ServiceManager! Waiting for transactions...",
        SERVICE_NAME
    );

    if let Err(e) = oplus_udfps_bridge_transsion::xiaomi_fod::register_services() {
        log_error!("Failed to register Xiaomi FOD vendor services: {e}");
    }

    std::thread::spawn(|| {
        log_info!("Initializing FingerprintHal and background listeners...");
        match oplus_udfps_bridge_transsion::hal::FingerprintHal::get_instance() {
            Ok(_) => log_info!("FingerprintHal successfully initialized in background!"),
            Err(e) => log_error!("Failed to initialize FingerprintHal in background: {e}"),
        }
    });

    rsbinder::ProcessState::join_thread_pool()?;
    Ok(())
}
