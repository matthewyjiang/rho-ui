//! What the core needs of Android before it dials: the OS's certificate
//! check for `wss://` is Java code, which `rustls-platform-verifier`, under
//! rho-ui-core's bridge, calls through the app's JVM and `Context`. A
//! `wss://` connection panics without them.

use jni::{
    errors::ThrowRuntimeExAndDefault,
    objects::{JClass, JObject},
    EnvUnowned,
};

/// `RhoCore.initialize` (`android/core`): keeps the JVM and the app's
/// `context` for the certificate check. Later calls change nothing.
#[expect(
    unreachable_pub,
    reason = "the JVM finds it by its exported name, and jni_mangle takes only `pub`"
)]
#[jni::jni_mangle("com.matthewyjiang.rho.core.RhoCore")]
pub fn initialize_native<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    context: JObject<'local>,
) {
    env.with_env(|env| rustls_platform_verifier::android::init_with_env(env, context))
        .resolve::<ThrowRuntimeExAndDefault>();
}
