use std::sync::Once;

use nsh_core::element::desktop::window;
use nsh_core::prelude::*;

#[native_module("native-deps-e2e/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
    #[cfg(not(target_os = "android"))]
    report();
}

#[component]
pub fn App() -> impl IntoElement {
    report();
    window().id("main").content(|| text("nsh-native-deps"))
}

fn report() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        #[cfg(target_os = "android")]
        android::report();
        #[cfg(not(target_os = "android"))]
        if let Some(out) = std::env::var_os("E2E_OUT") {
            let (scanner, codec) = sdk::values();
            let line = format!("scanner={scanner} codec={codec}");
            println!("{line}");
            std::process::exit(match std::fs::write(out, line) {
                Ok(()) => 0,
                Err(_) => 1,
            });
        }
    });
}

#[cfg(target_os = "android")]
mod android {
    use nsh::jni::{
        JNIEnv,
        errors::Result,
        objects::{JClass, JObject, JString, JValue},
    };

    pub fn report() {
        let line = nsh::with_env(check).unwrap_or_else(|error| format!("failed: {error}"));
        let _ = nsh::with_env(|env| log(env, &line));
    }

    fn class<'local>(env: &mut JNIEnv<'local>, name: &str) -> Result<JClass<'local>> {
        // SAFETY: ndk_context holds a global reference to the application context for the life of the process.
        let context = unsafe { JObject::from_raw(ndk_context::android_context().context().cast()) };
        let loader = env
            .call_method(&context, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
            .l()?;
        let name = env.new_string(name)?;
        let class = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&name)],
            )?
            .l()?;
        Ok(JClass::from(class))
    }

    fn string(env: &mut JNIEnv<'_>, object: JObject<'_>) -> Result<String> {
        let object = JString::from(object);
        Ok(env.get_string(&object)?.into())
    }

    fn check(env: &mut JNIEnv<'_>) -> Result<String> {
        let gson = class(env, "com.google.gson.Gson")?;
        let gson = env.new_object(&gson, "()V", &[])?;
        let text = env.new_string("codec")?;
        let json = env
            .call_method(
                &gson,
                "toJson",
                "(Ljava/lang/Object;)Ljava/lang/String;",
                &[JValue::Object(&text)],
            )?
            .l()?;
        let json = string(env, json)?;
        let utils = class(env, "androidx.core.text.TextUtilsCompat")?;
        let text = env.new_string("<a>")?;
        let html = env
            .call_static_method(
                &utils,
                "htmlEncode",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&text)],
            )?
            .l()?;
        let html = string(env, html)?;
        Ok(format!("gson={json} html={html}"))
    }

    fn log(env: &mut JNIEnv<'_>, line: &str) -> Result<()> {
        let tag = env.new_string("native-deps-e2e")?;
        let line = env.new_string(line)?;
        env.call_static_method(
            "android/util/Log",
            "i",
            "(Ljava/lang/String;Ljava/lang/String;)I",
            &[JValue::Object(&tag), JValue::Object(&line)],
        )?;
        Ok(())
    }
}
