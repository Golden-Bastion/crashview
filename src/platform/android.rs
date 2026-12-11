//! Android glue over JNI. Uses the Activity that android-activity registers
//! with `ndk-context` (works under Bevy's android_main / bevy_main).

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use jni::objects::{JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};

use crate::report::truncate_for_ipc;

/// Stay well under the ~1 MB Binder transaction limit.
const MAX_IPC_BYTES: usize = 200_000;

fn with_env<R>(
    f: impl FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> jni::errors::Result<R>,
) -> Result<R, String> {
    let ctx = ndk_context::android_context();
    // SAFETY: android-activity guarantees both pointers live for the process.
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.map_err(|e| e.to_string())?;
    let activity = unsafe { JObject::from_raw(ctx.context().cast()) };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;

    // AttachCurrentThread is a no-op when this is already an attached thread.
    // In that case, local JNI references would otherwise accumulate until the
    // thread exits. Bound every platform operation to its own local frame.
    let result = env.with_local_frame(32, |env| f(env, &activity));
    if result.is_err() {
        let _ = env.exception_clear();
    }
    result.map_err(|e| e.to_string())
}

fn file_path(env: &mut JNIEnv<'_>, file: &JObject<'_>) -> jni::errors::Result<String> {
    let p = env
        .call_method(file, "getAbsolutePath", "()Ljava/lang/String;", &[])?
        .l()?;
    let s: String = env.get_string(&JString::from(p))?.into();
    Ok(s)
}

pub fn default_data_dir(_app: &str) -> Option<PathBuf> {
    with_env(|env, act| {
        let f = env
            .call_method(act, "getFilesDir", "()Ljava/io/File;", &[])?
            .l()?;
        file_path(env, &f)
    })
    .ok()
    .map(PathBuf::from)
}

/// `Android/data/<pkg>/files`: browsable with a file manager, no root needed.
pub fn mirror_dir() -> Option<PathBuf> {
    with_env(|env, act| {
        let f = env
            .call_method(
                act,
                "getExternalFilesDir",
                "(Ljava/lang/String;)Ljava/io/File;",
                &[JValue::Object(&JObject::null())],
            )?
            .l()?;
        if f.is_null() {
            return Ok(None);
        }
        file_path(env, &f).map(Some)
    })
    .ok()
    .flatten()
    .map(PathBuf::from)
}

/// An app can read its own log lines without any special permission.
pub fn logcat_tail(lines: usize) -> Option<String> {
    let out = Command::new("logcat")
        .args(["-d", "-v", "threadtime", "-t"])
        .arg(lines.to_string())
        .stdin(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    let text = truncate_for_ipc(text, MAX_IPC_BYTES);
    with_env(|env, act| {
        let svc = env.new_string("clipboard")?;
        let cm = env
            .call_method(
                act,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::from(&svc)],
            )?
            .l()?;
        let label = env.new_string("crash report")?;
        let body = env.new_string(&*text)?;
        let clip_cls = env.find_class("android/content/ClipData")?;
        let clip = env
            .call_static_method(
                &clip_cls,
                "newPlainText",
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
                &[JValue::from(&label), JValue::from(&body)],
            )?
            .l()?;
        env.call_method(
            &cm,
            "setPrimaryClip",
            "(Landroid/content/ClipData;)V",
            &[JValue::from(&clip)],
        )?;
        Ok(())
    })
}

/// Opens the system share sheet (messengers, notes, email, ...).
pub fn share_text(subject: &str, text: &str) -> Result<(), String> {
    let text = truncate_for_ipc(text, MAX_IPC_BYTES);
    with_env(|env, act| {
        let intent_cls = env.find_class("android/content/Intent")?;
        let action = env.new_string("android.intent.action.SEND")?;
        let intent = env.new_object(
            &intent_cls,
            "(Ljava/lang/String;)V",
            &[JValue::from(&action)],
        )?;
        let mime = env.new_string("text/plain")?;
        env.call_method(
            &intent,
            "setType",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::from(&mime)],
        )?;
        for (key, value) in [
            ("android.intent.extra.TEXT", &*text),
            ("android.intent.extra.SUBJECT", subject),
        ] {
            let k = env.new_string(key)?;
            let v = env.new_string(value)?;
            env.call_method(
                &intent,
                "putExtra",
                "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::from(&k), JValue::from(&v)],
            )?;
        }
        let title = env.new_string("Share crash report")?;
        let chooser = env
            .call_static_method(
                &intent_cls,
                "createChooser",
                "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;",
                &[JValue::from(&intent), JValue::from(&title)],
            )?
            .l()?;
        env.call_method(
            act,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::from(&chooser)],
        )?;
        Ok(())
    })
}

/// Relaunch the app's launcher activity in a fresh task, then exit this process.
pub fn restart_app() -> Result<(), String> {
    with_env(|env, act| {
        let pm = env
            .call_method(
                act,
                "getPackageManager",
                "()Landroid/content/pm/PackageManager;",
                &[],
            )?
            .l()?;
        let pkg = env
            .call_method(act, "getPackageName", "()Ljava/lang/String;", &[])?
            .l()?;
        let intent = env
            .call_method(
                &pm,
                "getLaunchIntentForPackage",
                "(Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::from(&pkg)],
            )?
            .l()?;
        if intent.is_null() {
            return Err(jni::errors::Error::NullPtr("launch intent"));
        }
        // FLAG_ACTIVITY_NEW_TASK | FLAG_ACTIVITY_CLEAR_TASK
        env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(0x1000_0000 | 0x0000_8000)],
        )?;
        env.call_method(
            act,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::from(&intent)],
        )?;
        Ok(())
    })?;
    // Let the launch request reach the system before this process goes away.
    std::thread::sleep(Duration::from_millis(300));
    std::process::exit(0)
}
