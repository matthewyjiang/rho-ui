use nsh_core::prelude::*;

#[cfg(any(target_os = "ios", target_os = "android"))]
pub(super) fn saver() -> Signal<bool> {
    let (notify, mut changes) = tokio::sync::mpsc::channel(1);
    #[cfg(target_os = "android")]
    if !native::observe(notify) {
        return signal(true);
    }
    #[cfg(target_os = "ios")]
    native::observe(notify);
    let low = signal(native::low_power());
    spawn(async move {
        while changes.recv().await.is_some() {
            low.set(native::low_power());
        }
    });
    effect(move || {
        if lifecycle() == nsh_core::platform::Lifecycle::Active {
            low.set(native::low_power());
        }
    });
    low
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(super) fn saver() -> Signal<bool> {
    signal(false)
}

#[cfg(target_os = "ios")]
mod native {
    use objc2_foundation::{
        NSNotificationCenter, NSProcessInfo, NSProcessInfoPowerStateDidChangeNotification,
    };

    pub(super) fn low_power() -> bool {
        NSProcessInfo::processInfo().isLowPowerModeEnabled()
    }

    pub(super) fn observe(notify: tokio::sync::mpsc::Sender<()>) {
        let center = NSNotificationCenter::defaultCenter();
        let block = block2::RcBlock::new(move |_| {
            let _ = notify.try_send(());
        });
        // SAFETY: the copied block only wakes the engine through a thread-safe sender.
        let observer = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSProcessInfoPowerStateDidChangeNotification),
                None,
                None,
                &block,
            )
        };
        // SAFETY: this is the retained observer token from the same center.
        nsh_core::prelude::cleanup(move || unsafe { center.removeObserver((*observer).as_ref()) });
    }
}

#[cfg(target_os = "android")]
mod native {
    use jni::objects::{JObject, JValue};
    use nsh_platform_android::{receiver, with_env};

    pub(super) fn low_power() -> bool {
        with_env(|env| {
            let raw = env.get_raw();
            // SAFETY: with_env attached this thread and opened a local frame.
            let copy = unsafe { (**raw).NewLocalRef }.expect("JNI provides NewLocalRef");
            // SAFETY: NSH holds the global application reference for the VM lifetime.
            let local = unsafe { copy(raw, ndk_context::android_context().context().cast()) };
            // SAFETY: only this local copy is wrapped as a JObject.
            let context = unsafe { JObject::from_raw(local) };
            let power = env.new_string("power")?;
            let manager = env
                .call_method(
                    &context,
                    "getSystemService",
                    "(Ljava/lang/String;)Ljava/lang/Object;",
                    &[JValue::Object(&power)],
                )?
                .l()?;
            env.call_method(manager, "isPowerSaveMode", "()Z", &[])?.z()
        })
        .unwrap_or(true)
    }

    pub(super) fn observe(notify: tokio::sync::mpsc::Sender<()>) -> bool {
        let Ok(subscription) = with_env(|env| {
            receiver::register(
                env,
                "android.os.action.POWER_SAVE_MODE_CHANGED",
                move |_, _| {
                    let _ = notify.try_send(());
                    Ok(())
                },
            )
        }) else {
            return false;
        };
        nsh_core::prelude::cleanup(move || drop(subscription));
        true
    }
}
