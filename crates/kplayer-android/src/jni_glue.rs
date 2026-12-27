//! The functions that `app.kplayer.Core` declares as native.

use crate::App;
use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JByteArray, JClass, JObject, JString};
use jni::sys::jint;
use jni::EnvUnowned;
use std::sync::OnceLock;

static APP: OnceLock<App> = OnceLock::new();

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_kplayer_Core_start<'l>(
    mut env: EnvUnowned<'l>,
    _: JClass<'l>,
    context: JObject<'l>,
    device_id: JString<'l>,
    device_name: JString<'l>,
    data: JString<'l>,
) {
    env.with_env(|env| -> Result<(), jni::errors::Error> {
        rustls_platform_verifier::android::init_with_env(env, context)?;
        let (id, name, data) = (device_id.try_to_string(env)?, device_name.try_to_string(env)?, data.try_to_string(env)?);
        APP.get_or_init(|| App::new(&id, &name, data.into()));
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_kplayer_Core_call<'l>(mut env: EnvUnowned<'l>, _: JClass<'l>, request: JString<'l>) -> JString<'l> {
    env.with_env(|env| -> Result<_, jni::errors::Error> {
        let request = request.try_to_string(env)?;
        let answer = APP.get().map_or_else(|| r#"{"error":"not started"}"#.into(), |app| app.call(&request));
        env.new_string(answer)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// A picture, or an empty array when there is none.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_kplayer_Core_image<'l>(
    mut env: EnvUnowned<'l>,
    _: JClass<'l>,
    id: JString<'l>,
    kind: JString<'l>,
    width: jint,
) -> JByteArray<'l> {
    env.with_env(|env| -> Result<_, jni::errors::Error> {
        let (id, kind) = (id.try_to_string(env)?, kind.try_to_string(env)?);
        let bytes = APP.get().and_then(|app| app.image(&id, kind == "backdrop", width.max(1) as u32)).unwrap_or_default();
        env.byte_array_from_slice(&bytes)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
