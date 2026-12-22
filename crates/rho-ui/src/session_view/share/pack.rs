//! What the Share dialog shows while the machine running the session gets
//! the page guests open ([`rho_ui_core::Daemon::prepare_guest`]).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex,
    spinner::Spinner,
    v_flex, Sizable as _,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
};
use rho_ui_core::GuestPackSource;

use super::{Form, Request};
use crate::design::space;

/// The guide's steps to install the page by hand.
const BY_HAND: &str =
    "https://matthewyjiang.github.io/rho-ui/guide/guest-links/#install-or-upgrade-the-pack";

/// Which releases this build takes the page from: a release build, which
/// `.github/workflows/release.yml` makes with `RHO_UI_RELEASE` set for the
/// desktop and the web alike, its own.
pub(super) fn source() -> GuestPackSource {
    if option_env!("RHO_UI_RELEASE").is_none() {
        return GuestPackSource::Newest;
    }
    GuestPackSource::Release(
        semver::Version::parse(env!("CARGO_PKG_VERSION")).expect("cargo checks the version"),
    )
}

pub(super) fn downloading() -> AnyElement {
    h_flex()
        .id("share-downloading")
        .test_support()
        .gap(space::PART)
        .child(Spinner::new().small())
        .child("Downloading the guest page…")
        .into_any_element()
}

pub(super) fn failed(why: &str, cx: &Context<'_, Form>) -> AnyElement {
    v_flex()
        .gap(space::GROUP)
        .child(Alert::error("share-pack-error", why.to_owned()).small())
        .child(
            h_flex()
                .justify_between()
                .child(
                    Button::new("share-by-hand")
                        .link()
                        .label("Install by hand")
                        .on_click(|_, _, cx| cx.open_url(BY_HAND)),
                )
                .child(
                    Button::new("share-retry")
                        .primary()
                        .label("Try again")
                        .on_click(cx.listener(|this, _, _, cx| this.request(Request::Status, cx))),
                ),
        )
        .into_any_element()
}
