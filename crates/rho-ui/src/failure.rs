//! The notice that something the user asked for failed. It stays until they
//! dismiss it, however long the work took and whatever they look at when it
//! fails; a notice that something went well goes by itself, as Kit's do.

use gpui_kit::component::{notification::Notification, v_flex, WindowExt as _};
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
    let notice = Notification::error(why.clone())
        .id1::<Failure>(SharedString::from(format!("{title}\n{why}")))
        .title(title)
        .autohide(false);
    window.push_notification(closed_by_tap(notice, |_, _| None), cx);
}

/// `notice`, one that stays, closed by a finger's tap on it, with `more`
/// under its text. A button in `more` has to `occlude`, or a tap on it closes
/// the notice too.
///
/// Kit shows a notice's Close only under a mouse (gpui-component 0.13.0 and
/// 1.1.0, `Notification::render`), so without this a finger can't close one.
/// Drop it once Kit shows Close on a touch screen. Kit's own `on_click` would
/// close it on a mouse's click as well, which could lose an error unread.
pub(crate) fn closed_by_tap(
    notice: Notification,
    more: impl Fn(&mut Window, &mut App) -> Option<AnyElement> + 'static,
) -> Notification {
    notice.content(move |_, window, cx| {
        // Kit draws this under the title and message, in a column that cuts
        // off what leaves it: reach up and left over all of that.
        let tap = div()
            .id("close-on-tap")
            .absolute()
            .top(-window.viewport_size().height)
            .left(rems(-1.5))
            .right_0()
            .bottom_0()
            .on_click(cx.listener(|notice, _, window, cx| {
                if window.last_input_was_touch() {
                    notice.dismiss(window, cx);
                }
            }));
        v_flex()
            .child(tap)
            .children(more(window, cx))
            .into_any_element()
    })
}
