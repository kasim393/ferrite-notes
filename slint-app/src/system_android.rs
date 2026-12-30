//! `system.rs` for Android: what only the phone itself can do, through the few Java methods
//! of `android/MainActivity.java`.

use std::path::Path;
use std::sync::OnceLock;

use jni::objects::{JObject, JString, JValue};
use jni::refs::Global;
use jni::{jni_sig, jni_str, Env, JavaVM};
use rusqlite::Connection;
use slint::android::AndroidApp;

use crate::error::{AppError, AppResult};
use crate::export;

pub const PHONE: bool = true;

static ACTIVITY: OnceLock<(JavaVM, Global<JObject<'static>>)> = OnceLock::new();

/// Call this first.
pub fn start(app: &AndroidApp) {
    // SAFETY: both pointers come from the running activity; the global reference made here
    // keeps the activity's object alive.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let pointer = app.activity_as_ptr().cast();
    let activity = vm.attach_current_thread(|env| {
        let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&pointer)? };
        env.new_global_ref(activity.as_ref())
    });
    match activity {
        Ok(activity) => drop(ACTIVITY.set((vm, activity))),
        Err(e) => eprintln!("Can't reach the activity: {e}"),
    }
}

fn with_activity<T>(f: impl FnOnce(&mut Env, &JObject) -> jni::errors::Result<T>) -> AppResult<T> {
    let (vm, activity) = ACTIVITY.get().ok_or_else(|| AppError::Other("Android isn't ready".into()))?;
    vm.attach_current_thread(|env| {
        let result = f(env, activity.as_ref());
        if result.is_err() {
            env.exception_clear();
        }
        result
    })
    .map_err(|e: jni::errors::Error| AppError::Other(format!("Android refused: {e}")))
}

/// Saves a file in Downloads. `share` then offers it to other apps.
fn save(name: &str, mime: &str, bytes: &[u8], share: bool) -> AppResult<()> {
    let problem = with_activity(|env, activity| {
        let name = JString::from_str(env, name)?;
        let mime = JString::from_str(env, mime)?;
        let bytes = env.byte_array_from_slice(bytes)?;
        let problem = env
            .call_method(
                activity,
                jni_str!("save"),
                jni_sig!((java.lang.String, java.lang.String, [byte], boolean) -> java.lang.String),
                &[JValue::Object(&name), JValue::Object(&mime), JValue::Object(&bytes), JValue::Bool(share)],
            )?
            .l()?;
        if problem.is_null() {
            return Ok(None);
        }
        Ok(Some(JString::cast_local(env, problem)?.to_string()))
    })?;
    problem.map_or(Ok(()), |p| Err(AppError::Other(format!("Could not save the file: {p}"))))
}

/// Returns the name of the folder it was saved in.
pub fn share_pdf(_folder: &Path, stem: &str, bytes: &[u8]) -> AppResult<String> {
    save(&format!("{stem}.pdf"), "application/pdf", bytes, true)?;
    Ok("Downloads".into())
}

/// Returns where the zip was saved.
pub fn export(conn: &Connection, _folder: &Path) -> AppResult<String> {
    let name = format!("{}.zip", export::export_stem());
    save(&name, "application/zip", &export::export_bytes(conn)?, false)?;
    Ok(format!("Downloads/{name}"))
}

/// Slint can't open links on Android itself.
pub fn open_link(url: &str) -> AppResult<()> {
    with_activity(|env, activity| {
        let url = JString::from_str(env, url)?;
        env.call_method(activity, jni_str!("openLink"), jni_sig!((java.lang.String) -> void), &[JValue::Object(&url)])?;
        Ok(())
    })
}

/// Lets Android take its start screen away.
pub fn first_picture() {
    let told = with_activity(|env, activity| {
        env.call_method(activity, jni_str!("firstPicture"), jni_sig!(() -> void), &[])?;
        Ok(())
    });
    if let Err(e) = told {
        eprintln!("{e}");
    }
}

/// With the phone's animations turned off (in the developer options or for accessibility), Slint
/// also stops a list the moment the finger lifts. Other Android apps let it glide on even then.
pub fn keep_gliding() {
    let _ = i_slint_core::with_existing_context(|slint| {
        slint.set_motion_preference(i_slint_core::MotionPreference::NoPreference);
    });
}

/// Leaves the app running, so coming back to it is instant.
pub fn to_background() {
    let left = with_activity(|env, activity| {
        env.call_method(activity, jni_str!("moveTaskToBack"), jni_sig!((boolean) -> boolean), &[JValue::Bool(true)])?;
        Ok(())
    });
    if let Err(e) = left {
        eprintln!("{e}");
    }
}

/// The prebuilt Skia is compiled with a newer NDK than ours, whose C++ library has this one
/// function more (`std::__hash_memory`, the hash of strings in its maps). Any good hash will
/// do, as only Skia's own code calls it. FNV-1a, with the bits mixed at the end.
///
/// # Safety
/// `data` points to `len` readable bytes.
#[unsafe(export_name = "_ZNSt6__ndk113__hash_memoryEPKvm")]
unsafe extern "C" fn hash_memory(data: *const u8, len: usize) -> usize {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    if len > 0 {
        for byte in unsafe { std::slice::from_raw_parts(data, len) } {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    (hash ^ (hash >> 32)) as usize
}
