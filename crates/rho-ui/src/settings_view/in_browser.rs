//! What Settings → Notifications adds in a page: whether its browser lets
//! it send any, and the button that has the browser ask.

use gpui_kit::component::setting::SettingGroup;

use super::*;
use crate::attention::browser::{Browser, Impossible, Permission};

/// `choice`, which picks the sessions that send one, and what the browser
/// allows; where it can allow none, why, in place of a choice that would do
/// nothing here. On the desktop, `choice` alone.
pub(super) fn items(front: Front, choice: SettingItem, cx: &App) -> SettingGroup {
    let group = front.group();
    let Some(browser) = cx.try_global::<Browser>() else {
        return group.item(choice);
    };
    let state = |mark, text| status_field("browser-notifications", text, mark, text);
    let row = |field| {
        SettingItem::new("In this browser", field).keywords([
            "desktop notifications",
            "alerts",
            "mute",
            "permission",
        ])
    };
    match (browser.permission)() {
        Permission::NotAsked => {
            let ask = SettingField::render(|_, _, _| {
                Button::new("allow-notifications")
                    .label("Allow…")
                    .on_click(|_, _, cx| {
                        let ask = Rc::clone(&cx.global::<Browser>().ask);
                        ask(cx);
                    })
            });
            group.item(choice).item(row(ask))
        }
        Permission::Allowed => group.item(choice).item(row(state(Mark::Good, "Allowed"))),
        Permission::Blocked => group.item(choice).item(
            row(state(Mark::Warn, "Blocked"))
                .description("Allow them in the browser's settings for this site"),
        ),
        Permission::Impossible(why) => {
            let why = match why {
                Impossible::PlainHttp => {
                    "This page came over plain http, and browsers allow notifications only over \
                     https or on localhost."
                }
                Impossible::Browser => "This browser doesn't let a page send notifications.",
            };
            group.item(
                // Unlike a status, a value wraps in a narrow window.
                SettingItem::new(
                    "Desktop notifications",
                    value("Not possible here", Tone::Muted),
                )
                .description(format!(
                    "{why} The tab's title still counts the sessions that want you."
                ))
                .keywords(["alerts", "mute"]),
            )
        }
    }
}
