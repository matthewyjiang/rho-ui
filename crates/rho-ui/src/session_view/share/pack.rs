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
use crate::design::{command_line, space};

/// The guide's steps to install the page by hand.
const BY_HAND: &str =
    "https://matthewyjiang.github.io/rho-ui/guide/guest-links#install-or-upgrade-the-pack";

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
        .child(ways_on("Install by hand", cx))
        .into_any_element()
}

/// `command` installs the page on a machine that neither Rho UI nor its Rho
/// can download it to.
pub(super) fn by_hand(command: &'static str, cx: &Context<'_, Form>) -> AnyElement {
    v_flex()
        .gap(space::GROUP)
        .child("To share, run this on the machine running the session, then retry:")
        .child(command_line("share-copy-command", command, cx))
        .child(ways_on("Other ways to install", cx))
        .into_any_element()
}

/// The guide's steps, as `guide`, and Retry.
fn ways_on(guide: &'static str, cx: &Context<'_, Form>) -> impl IntoElement {
    h_flex()
        .justify_between()
        .child(
            Button::new("share-by-hand")
                .link()
                .label(guide)
                .on_click(|_, _, cx| cx.open_url(BY_HAND)),
        )
        .child(
            Button::new("share-retry")
                .primary()
                .label("Retry")
                .on_click(cx.listener(|this, _, _, cx| this.request(Request::Status, cx))),
        )
}
