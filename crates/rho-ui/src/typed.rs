//! Text the user typed in a field of its own, such as a pull request's
//! comment, which nothing keeps over a restart, as a message is
//! ([`crate::unsent`]). rho-ui's restart into its update waits while a view
//! holds some, and a page asks before it loads itself anew. A field of
//! one line isn't asked unless its view registers ([`waits_while`]).
//!
//! Text in the Files panel is kept, and registers only for when it isn't, or
//! is being saved ([`crate::unsaved_files`]).

use std::rc::{Rc, Weak};

use gpui_kit::{
    component::input::{Textarea, TextareaState},
    App, Context, Entity, Global,
};

/// What rho-ui's restart does to the text in a field.
pub(crate) enum OnRestart<'a> {
    /// Nothing: the app keeps it, or the field isn't in the app.
    Keeps,
    /// It would lose it, so it waits while the field's view says so.
    Waits(#[expect(dead_code, reason = "shows that the view registered")] &'a Waits),
    /// It loses it: a form may be left unanswered for good, and would hold
    /// the restart.
    Loses,
}

/// Kit's text box of several lines. Each is made here, so whoever adds one
/// says what a restart does to its text.
#[expect(
    clippy::disallowed_methods,
    reason = "the one place that makes Kit's text box of several lines"
)]
pub(crate) fn textarea(state: &Entity<TextareaState>, _: OnRestart<'_>) -> Textarea {
    Textarea::new(state)
}

/// Has the restart wait while a view would lose text, for as long as the
/// view keeps this.
pub(crate) struct Waits {
    _loses: Rc<Loses>,
}

/// Whether a view would lose text now.
type Loses = dyn Fn(&App) -> bool;

#[derive(Default)]
struct Views(Vec<Weak<Loses>>);

impl Global for Views {}

/// Has the restart wait while the view that `cx` is for `loses` text.
pub(crate) fn waits_while<V: 'static>(
    cx: &mut Context<'_, V>,
    loses: impl Fn(&V, &App) -> bool + 'static,
) -> Waits {
    let view = cx.weak_entity();
    let loses: Rc<Loses> = Rc::new(move |cx| {
        let view = view.upgrade();
        view.is_some_and(|view| loses(view.read(cx), cx))
    });
    let views = &mut cx.default_global::<Views>().0;
    views.retain(|view| view.strong_count() > 0);
    views.push(Rc::downgrade(&loses));
    Waits { _loses: loses }
}

/// Whether a view that waits ([`waits_while`]) would lose text now.
pub(crate) fn restart_loses_text(cx: &App) -> bool {
    let views = cx.try_global::<Views>();
    views.is_some_and(|views| {
        let mut views = views.0.iter().filter_map(Weak::upgrade);
        views.any(|loses| loses(cx))
    })
}
