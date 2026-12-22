use std::{path::Path, sync::Arc};

use gpui_kit::{
    px, size, test::TestWindowExt as _, Action, App, Bounds, Focusable as _, HeadlessAppContext,
    Window, WindowBounds, WindowOptions,
};

use super::{init, Guest, Role, Snapshot};
use crate::guest::Line;

/// The guest page is the owner's program on another path: it must have no way
/// to the owner's sessions or links, by a key or an action.
fn assert_no_owner_controls(window: &mut Window, cx: &mut App) {
    assert!(!cx.has_global::<crate::session_view::GuestOrigins>());
    let owner = |action: &dyn Action| {
        let namespace = action.name().split("::").next();
        ["rho_ui", "folder_chooser", "project_picker", "pull_request"].contains(&namespace.unwrap())
    };
    let bound = cx.key_bindings();
    assert!(!bound.borrow().bindings().any(|key| owner(key.action())));
    let actions = window.available_actions(cx);
    assert!(!actions.iter().any(|action| owner(action.as_ref())));
}

/// A poll crossing a tap on Send must not consume the draft. A rejection
/// leaves it editable, but only another tap can submit it again.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the test sizes a phone viewport in pixels"
)]
fn guest_prompt_survives_a_poll_and_rejection() {
    #[cfg(not(windows))]
    use gpui_kit::platform::current_headless_renderer as renderer;
    #[cfg(windows)]
    let renderer = || {
        let renderer: Box<dyn gpui_kit::PlatformHeadlessRenderer> =
            Box::new(gpui_wgpu::WgpuHeadlessRenderer::new()?);
        Ok(Some(renderer))
    };
    let mut cx = HeadlessAppContext::with_platform(
        crate::ui_tests::text_system(),
        Arc::new(crate::Assets::new("")),
        renderer,
    );
    let opening = cx.update(|cx| {
        init(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: gpui_kit::Point::default(),
                    size: size(px(360.), px(640.)),
                })),
                focus: false,
                show: false,
                ..Default::default()
            },
            cx,
            Guest::new,
        )
    });
    let (handle, guest) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("open guest window");
    let mut snapshot = Snapshot {
        messages: vec![
            Line {
                role: Role::User,
                text: "What changed in the route planner?".into(),
            },
            Line {
                role: Role::Assistant,
                text: "It checks the slope before picking a trail. A longer route can be gentler."
                    .into(),
            },
        ],
        writable: false,
        truncated: false,
    };
    cx.update_window(handle, |_, window, cx| {
        guest.update(cx, |guest, cx| guest.show(snapshot.clone(), window, cx));
        window.render_frame(cx);
        assert!(window.try_find("guest-send").is_none());
        assert!(window.find(("guest-line", 1_usize)).visible());
        snapshot.writable = true;
        guest.update(cx, |guest, cx| guest.show(snapshot.clone(), window, cx));
        window.render_frame(cx);
        window.focus(&guest.read(cx).input.focus_handle(cx), cx);
        window.render_frame(cx);
        window.input("Show me an example.", cx);
        assert_no_owner_controls(window, cx);
    })
    .expect("type in the guest composer");
    cx.run_until_parked();
    if std::env::var("RHO_UI_SHOTS").as_deref() == Ok("1") {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-shots");
        std::fs::create_dir_all(&dir).expect("create screenshot directory");
        cx.capture_screenshot(handle)
            .expect("render guest window")
            .save(dir.join("guest-phone.png"))
            .expect("save guest screenshot");
    }
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("guest-send", cx);
        guest.update(cx, |guest, cx| {
            guest.show(snapshot, window, cx);
            assert_eq!(guest.take_prompt().as_deref(), Some("Show me an example."));
            guest.reject("Session is busy.", cx);
            assert!(guest.take_prompt().is_none());
        });
        window.render_frame(cx);
        assert_eq!(
            guest.read(cx).input.read(cx).value().as_ref(),
            "Show me an example."
        );
        guest.update(cx, |guest, cx| guest.close("Link closed.", cx));
        window.render_frame(cx);
        assert!(window.try_find("guest-send").is_none());
        assert!(window.try_find(("guest-line", 1_usize)).is_none());
    })
    .expect("send from the guest window");
}
