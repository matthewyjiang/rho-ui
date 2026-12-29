use std::ptr::NonNull;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::{MainThreadMarker, runtime::Bool};
use objc2_foundation::{NSDictionary, NSError, NSURL};
use objc2_ui_kit::{UIApplication, UIApplicationOpenSettingsURLString};
use objc2_user_notifications::{
    UNAuthorizationOptions as Options, UNAuthorizationStatus as Status, UNNotificationSettings,
    UNUserNotificationCenter,
};
use rho_mobile_core::PushEnvironment;

use super::Permission;

pub(super) async fn permission(ask: bool) -> Option<Permission> {
    let (send, receive) = async_channel::bounded(1);
    {
        let callback = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
            // SAFETY: The center keeps its nonnull settings alive during this callback.
            let status = unsafe { settings.as_ref() }.authorizationStatus();
            let _ = send.try_send(status);
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .getNotificationSettingsWithCompletionHandler(&callback);
    }
    match receive.recv().await.ok()? {
        Status::Authorized | Status::Provisional | Status::Ephemeral => Some(Permission::Granted),
        Status::Denied => Some(Permission::Denied),
        Status::NotDetermined if ask => request().await,
        Status::NotDetermined => Some(Permission::Unknown),
        _ => None,
    }
}

async fn request() -> Option<Permission> {
    let (send, receive) = async_channel::bounded(1);
    {
        let callback = RcBlock::new(move |granted: Bool, error: *mut NSError| {
            if error.is_null() {
                let _ = send.try_send(granted.as_bool());
            }
            send.close();
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .requestAuthorizationWithOptions_completionHandler(
                Options::Alert | Options::Sound | Options::Badge,
                &callback,
            );
    }
    Some(if receive.recv().await.ok()? {
        Permission::Granted
    } else {
        Permission::Denied
    })
}

pub(super) fn settings() {
    DispatchQueue::main().exec_async(|| {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        // SAFETY: UIKit provides this immutable app settings URL on iOS.
        let Some(url) = NSURL::URLWithString(unsafe { UIApplicationOpenSettingsURLString }) else {
            return;
        };
        let app = UIApplication::sharedApplication(main);
        // SAFETY: On the main queue, with UIKit's URL and no options or callback.
        unsafe { app.openURL_options_completionHandler(&url, &NSDictionary::new(), None) };
    });
}

#[cfg(any(target_abi = "sim", target_arch = "x86_64"))]
pub(super) fn environment() -> Option<PushEnvironment> {
    None
}

#[cfg(not(any(target_abi = "sim", target_arch = "x86_64")))]
pub(super) fn environment() -> Option<PushEnvironment> {
    let bundle = objc2_foundation::NSBundle::mainBundle()
        .bundlePath()
        .to_string();
    super::environment::installed(std::path::Path::new(&bundle))
}
