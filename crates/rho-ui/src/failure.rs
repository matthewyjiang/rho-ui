//! The notice that something the user asked for failed. It stays until they
//! dismiss it, however long the work took and whatever they look at when it
//! fails; a notice that something went well goes by itself, as Kit's do.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    h_flex,
    notification::{Notification, NotificationType},
    v_flex, ActiveTheme as _, Icon, IconName, StyledExt as _, WindowExt as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};

/// Names each failure's notice, with its title and reason.
struct Failure;

/// Says that `title` happened, such as "Couldn't rename the session", and
/// `why`. The same failure again replaces its notice rather than stack.
pub(crate) fn tell(
    title: impl Into<SharedString>,
    why: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, why) = (title.into(), why.into());
    let id = SharedString::from(format!("{title}\n{why}"));
    let notice = closed_by_tap(NotificationType::Error, title, Some(why), |_, _| None)
        .id1::<Failure>(id)
        .autohide(false);
    window.push_notification(notice, cx);
}

/// As [`tell`], for work that outlives the view that began it.
pub(crate) fn tell_app(title: impl Into<SharedString>, why: impl Into<SharedString>, cx: &mut App) {
    let (title, why) = (title.into(), why.into());
    in_app(cx, |window, cx| tell(title, why, window, cx));
}

/// Says a fact that the user may want to act on, `title`, and how, if `text`
/// does, until dismissed. As with [`tell_app`], whatever view is there by now.
pub(crate) fn note_app(title: impl Into<SharedString>, text: Option<SharedString>, cx: &mut App) {
    struct Noted;
    let title = title.into();
    let notice = closed_by_tap(NotificationType::Info, title.clone(), text, |_, _| None)
        .id1::<Noted>(title)
        .autohide(false);
    in_app(cx, |window, cx| window.push_notification(notice, cx));
}

/// Has `show` show something in the app's window, once none is being
/// updated.
fn in_app(cx: &mut App, show: impl FnOnce(&mut Window, &mut App) + 'static) {
    cx.defer(|cx| {
        let shown = cx.active_window();
        if let Some(window) = shown.or_else(|| cx.windows().first().copied()) {
            let _ = window.update(cx, |_, window, cx| show(window, cx));
        }
    });
}

/// Says `why` a control does nothing, until dismissed.
pub(crate) fn explain(why: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    struct Explained;
    let why = why.into();
    let notice = closed_by_tap(NotificationType::Info, why.clone(), None, |_, _| None)
        .id1::<Explained>(why)
        .autohide(false);
    window.push_notification(notice, cx);
}

/// Says that what the user asked for is done, as `title` says it, where
/// nothing else shows it. It goes by itself.
pub(crate) fn tell_done(title: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let notice = closed_by_tap(NotificationType::Success, title, None, |_, _| None);
    window.push_notification(notice, cx);
}

/// A notice of `tone` that says `title`, then `text`, then `more`, closed by
/// a finger's tap anywhere on it. A button in `more` has to `occlude`, or a
/// tap on it closes the notice too.
///
/// Kit shows a notice's Close only under a mouse (gpui-component 1.1.0,
/// `Notification::render`), so without this a finger can't close one. Kit's
/// own `on_click` would close it on a mouse's click as well, which could lose
/// an error unread. And Kit keeps what a notice is given clear of its icon
/// and padding, so this draws those itself, as Kit does. Go back to Kit's
/// icon, title and message once it shows Close on a touch screen.
pub(crate) fn closed_by_tap(
    tone: NotificationType,
    title: impl Into<SharedString>,
    text: Option<SharedString>,
    more: impl Fn(&mut Window, &mut App) -> Option<AnyElement> + 'static,
) -> Notification {
    let title = title.into();
    let notice = Notification::new().p_0();
    notice.content(move |_, window, cx| {
        let tap = div()
            .id("close-on-tap")
            .absolute()
            .inset_0()
            .on_click(cx.listener(|notice, _, window, cx| {
                if window.last_input_was_touch() {
                    notice.dismiss(window, cx);
                }
            }));
        let line = || div().text_sm().line_height(rems(LINE_REMS));
        let icon = h_flex()
            .flex_none()
            .h(rems(LINE_REMS))
            .child(icon(tone, cx));
        let words = v_flex()
            .id("notice-words")
            .test_support()
            .aria_label(title.clone())
            .flex_1()
            .min_w_0()
            .child(line().font_semibold().child(title.clone()))
            .children(text.clone().map(|text| line().child(text)))
            .children(more(window, cx));
        h_flex()
            .relative()
            .items_start()
            .gap_3()
            .px_4()
            .py_3p5()
            .child(tap)
            .child(icon)
            .child(words)
            .into_any_element()
    })
}

/// The height of a notice's lines, and of its icon beside the first.
const LINE_REMS: f32 = 1.25;

/// Kit's icon for `tone`, which it doesn't share.
fn icon(tone: NotificationType, cx: &App) -> Icon {
    let theme = cx.theme();
    let (icon, color) = match tone {
        NotificationType::Info => (IconName::Info, theme.info),
        NotificationType::Success => (IconName::CircleCheck, theme.success),
        NotificationType::Warning => (IconName::TriangleAlert, theme.warning),
        NotificationType::Error => (IconName::CircleX, theme.danger),
    };
    Icon::new(icon).text_color(color)
}
