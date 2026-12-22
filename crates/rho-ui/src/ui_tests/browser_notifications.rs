//! Settings → Notifications in a page, whose browser decides whether it may
//! send any.

use super::*;
use crate::attention::browser::{Browser, Impossible, Permission};

/// Its name, what the browser allows, the state Settings then names, and
/// whether it offers which sessions send one.
type Case = (&'static str, fn() -> Permission, Option<&'static str>, bool);

/// Opening Settings never asks the browser; the button does, once a click.
/// It shows only while the browser would ask, and which sessions send one
/// can be picked only where the browser can send any.
#[test]
fn a_page_asks_its_browser_only_on_a_click() {
    let mut ui = Harness::start("browser-notifications", Script::default());
    let asked = Rc::new(RefCell::new(0));
    let cases: [Case; 5] = [
        ("not-asked", || Permission::NotAsked, None, true),
        ("allowed", || Permission::Allowed, Some("Allowed"), true),
        ("blocked", || Permission::Blocked, Some("Blocked"), true),
        (
            "plain-http",
            || Permission::Impossible(Impossible::PlainHttp),
            None,
            false,
        ),
        (
            "refused",
            || Permission::Impossible(Impossible::Browser),
            None,
            false,
        ),
    ];
    for (ix, (name, permission, says, picks)) in cases.into_iter().enumerate() {
        let asked_by = Rc::clone(&asked);
        ui.cx.update(|cx| {
            cx.set_global(Browser {
                permission,
                ask: Rc::new(move |_| *asked_by.borrow_mut() += 1),
            });
            cx.refresh_windows();
        });
        if ix == 0 {
            open_settings(&mut ui);
            open_settings_page(&mut ui, "Notifications");
        }
        ui.frame();
        let asks = ix == 0;
        let shown = ui
            .cx
            .update_window(ui.window, |_, window, _| {
                let choice = "Desktop notifications: Needs you only";
                (
                    is_visible(window, "allow-notifications"),
                    window.try_find_by_label(choice).is_some(),
                )
            })
            .expect("window is open");
        assert_eq!(shown, (asks, picks), "{name}");
        let state = ui.label("browser-notifications");
        assert_eq!(state.as_deref(), says, "{name}");
        shots(&mut ui, name);
        if asks {
            assert_eq!(*asked.borrow(), 0, "nothing asked without a click");
            ui.click("allow-notifications");
        }
    }
    assert_eq!(*asked.borrow(), 1);
}
