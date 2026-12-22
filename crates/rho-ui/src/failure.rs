//! The notice that something the user asked for failed. It stays until they
//! dismiss it, however long the work took and whatever they look at when it
//! fails; a notice that something went well goes by itself, as Kit's do.

use gpui_kit::component::{notification::Notification, WindowExt as _};
use gpui_kit::{App, SharedString, Window};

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
    window.push_notification(notice, cx);
}
