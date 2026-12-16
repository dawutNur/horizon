//! The Wi-Fi multicast lock LAN discovery needs on Android (docs/phone-hotspot-multiplayer.md).

use std::ffi::c_void;

/// Lets this app receive the multicast LAN announcements other games send:
/// without a `WifiManager.MulticastLock`, Android's Wi-Fi drops multicast
/// packets before they reach any socket. Held for the life of the process
/// (the manifest asks for `CHANGE_WIFI_MULTICAST_STATE`). A failure is
/// logged: the game still hears broadcast announcements and joins by address.
pub(crate) fn hold_multicast_lock(vm: *mut c_void, activity: *mut c_void) {
    if let Err(e) = try_hold_multicast_lock(vm, activity) {
        log::warn!("Horizon: no Wi-Fi multicast lock, LAN games may not be listed: {e}");
    }
}

fn try_hold_multicast_lock(vm: *mut c_void, activity: *mut c_void) -> jni::errors::Result<()> {
    use jni::objects::{JObject, JValue};
    // SAFETY: android-activity hands out the process's JavaVM and the activity's
    // global reference, both valid for as long as the activity lives.
    let vm = unsafe { jni::JavaVM::from_raw(vm.cast())? };
    let activity = unsafe { JObject::from_raw(activity.cast()) };
    let mut env = vm.attach_current_thread()?;
    let result = (|| {
        // The application context's WifiManager: an activity's would leak the activity.
        let context = env
            .call_method(
                &activity,
                "getApplicationContext",
                "()Landroid/content/Context;",
                &[],
            )?
            .l()?;
        let service = env.new_string("wifi")?;
        let wifi = env
            .call_method(
                &context,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(&service)],
            )?
            .l()?;
        if wifi.is_null() {
            return Err(jni::errors::Error::NullPtr("WifiManager"));
        }
        let tag = env.new_string("horizon-lan")?;
        let lock = env
            .call_method(
                &wifi,
                "createMulticastLock",
                "(Ljava/lang/String;)Landroid/net/wifi/WifiManager$MulticastLock;",
                &[JValue::Object(&tag)],
            )?
            .l()?;
        env.call_method(&lock, "setReferenceCounted", "(Z)V", &[JValue::Bool(0)])?;
        env.call_method(&lock, "acquire", "()V", &[])?;
        // Kept for the life of the process: releasing it would let Wi-Fi drop multicast again.
        std::mem::forget(env.new_global_ref(lock)?);
        Ok(())
    })();
    if result.is_err() && env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
    result
}
