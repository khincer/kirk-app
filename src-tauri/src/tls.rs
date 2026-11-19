//! TLS certificate verification setup.
//!
//! reqwest (rustls) verifies server certificates with
//! `rustls-platform-verifier`, i.e. the operating system's trust store. On
//! Android that verifier calls Android's TrustManager through JNI, so it must
//! be given the app's JavaVM and Context once, before the first HTTPS request;
//! otherwise the first request panics ("Expect rustls-platform-verifier to be
//! initialized"). Its Kotlin half comes from the rustls Maven repository (see
//! `gen/android/app/build.gradle.kts` and docs/android.md).
//!
//! Desktop platforms need no setup.

/// Prepares certificate verification. Call once at start-up, before any
/// network request.
#[cfg(target_os = "android")]
pub fn init() -> Result<(), String> {
    let ctx = ndk_context::android_context();
    // SAFETY: tao initializes ndk-context with the process JavaVM and the
    // activity Context before the Tauri setup hook runs; both pointers stay
    // valid for the life of the process.
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) };
    vm.attach_current_thread(|env| -> Result<(), jni::errors::Error> {
        // SAFETY: `ctx.context()` is a live global reference to the Context.
        let context = unsafe { jni::objects::JObject::from_raw(env, ctx.context().cast()) };
        rustls_platform_verifier::android::init_with_env(env, context)
    })
    .map_err(|err| format!("could not set up certificate verification: {err}"))
}

#[cfg(not(target_os = "android"))]
pub fn init() -> Result<(), String> {
    Ok(())
}
