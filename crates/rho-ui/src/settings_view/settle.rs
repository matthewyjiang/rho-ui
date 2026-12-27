//! What became of a save whose answer was lost with its connection. It may
//! have landed: the dialog that sent it remembers what it sent, and once the
//! machine is back, or the user saves again, it reads what is there now and
//! compares ([`Became`]). Until then it says that it doesn't know.
//!
//! The file dialog and the forms of a hook, a forge, an MCP server and a
//! trigger settle theirs here ([`Settles`]).

use std::fmt::Display;

use gpui_kit::component::alert::AlertVariant;
use gpui_kit::{
    AnyElement, App, AsyncWindowContext, Context, Entity, IntoElement as _, SharedString,
    Subscription, Task, Window,
};
use rho_ui_core::Became;

use super::configured::form::alerted;
use super::exit::{self, Leaves};
use crate::configured::Unsaved;
use crate::failure;

/// Why nothing was read or sent.
pub(super) const DISCONNECTED: &str = "The machine isn't connected.";

/// A read on its way of what is there now, or why it can't be read.
pub(super) type Reading<N> = Task<Result<N, SharedString>>;

/// Why the last save isn't known to be all there.
pub(super) enum Trouble<C> {
    /// It didn't: the daemon's reason, or why it wasn't asked.
    Refused(SharedString),
    /// The connection went before the daemon said whether it did. With why
    /// it can't be found out, once the user asked to save again.
    Unanswered(Option<SharedString>),
    /// What is there isn't what it was to replace.
    Conflict(C),
    /// It landed without all of its keys: what became of them, and why.
    Keys(&'static str, SharedString),
}

/// What a dialog says of a save that may have landed, in a box `id`.
pub(super) fn unanswered(id: impl Into<SharedString>, why: Option<&SharedString>) -> AnyElement {
    let why = why.cloned().unwrap_or_else(|| Unsaved::Unanswered.why());
    let title = Some("This may not have saved");
    alerted(id, AlertVariant::Warning, title, why).into_any_element()
}

/// Where a dialog stands with its saves.
enum Phase<C> {
    /// The user edits; why the last save isn't known to be all there, if
    /// it isn't.
    Editing(Option<Trouble<C>>),
    /// Reading what is there, to act on that. Nothing is sent before it's
    /// in, so a way out drops the read, back to why the last save failed.
    Rereading(
        Trouble<C>,
        #[expect(dead_code, reason = "held for its drop, which ends the read")] Task<()>,
    ),
    Saving,
}

/// A dialog's saves: `S` is one as it was sent, and `C` what is there
/// instead of what it was to replace.
pub(super) struct Saves<S, C> {
    phase: Phase<C>,
    /// The last save whose answer was lost, until what is there shows that
    /// it landed: one read too early may still land.
    lost: Option<S>,
    /// The read that finds out about it while the user goes on editing.
    checking: Option<Task<()>>,
    /// Whether the machine's connection changed during that read.
    check_again: bool,
}

impl<S, C> Default for Saves<S, C> {
    fn default() -> Self {
        Self {
            phase: Phase::Editing(None),
            lost: None,
            checking: None,
            check_again: false,
        }
    }
}

impl<S, C> Saves<S, C> {
    /// Whether one is on its way.
    pub(super) fn is_saving(&self) -> bool {
        matches!(self.phase, Phase::Saving)
    }

    /// Whether the dialog takes no edits now.
    pub(super) fn is_busy(&self) -> bool {
        !matches!(self.phase, Phase::Editing(_))
    }

    /// Why the last one isn't known to be all there, while the user edits.
    pub(super) fn trouble(&self) -> Option<&Trouble<C>> {
        match &self.phase {
            Phase::Editing(trouble) => trouble.as_ref(),
            Phase::Rereading(..) | Phase::Saving => None,
        }
    }

    /// Whether the last one may have landed, for all the dialog knows.
    pub(super) fn is_unanswered(&self) -> bool {
        matches!(
            self.phase,
            Phase::Editing(Some(Trouble::Unanswered(_)))
                | Phase::Rereading(Trouble::Unanswered(_), _)
        )
    }

    /// Whether one whose answer was lost may still land.
    pub(super) fn may_land(&self) -> bool {
        self.lost.is_some()
    }

    /// Drops the lost one unless it was `same` as the next: whatever becomes
    /// of it then, the next goes elsewhere.
    pub(super) fn keep_lost_if(&mut self, same: impl FnOnce(&S) -> bool) {
        self.lost = self.lost.take().filter(|lost| same(lost));
    }

    /// The user goes on from what is there, whatever became of the last one.
    pub(super) fn clear(&mut self) {
        self.phase = Phase::Editing(None);
    }

    /// As [`Self::clear`], and a lost one doesn't matter any more.
    pub(super) fn forget(&mut self) {
        self.lost = None;
        self.clear();
    }

    /// A field changed: why the last one was refused no longer applies. That
    /// it may have landed still does.
    pub(super) fn edited(&mut self) {
        if self.trouble().is_some() && !self.is_unanswered() {
            self.clear();
        }
    }

    /// Drops the read under way, as the user leaves.
    pub(super) fn stop(&mut self) {
        self.phase = match std::mem::replace(&mut self.phase, Phase::Editing(None)) {
            Phase::Rereading(trouble, _) => Phase::Editing(Some(trouble)),
            phase => phase,
        };
    }
}

impl<S, C: Display> Saves<S, C> {
    /// The alert `id` of a form, which offers no way on from a conflict.
    pub(super) fn alert(&self, id: &'static str) -> Option<AnyElement> {
        let (title, why) = match self.trouble()? {
            Trouble::Unanswered(why) => return Some(unanswered(id, why.as_ref())),
            Trouble::Refused(why) => ("Not saved", why.clone()),
            Trouble::Conflict(why) => ("Not saved", why.to_string().into()),
            Trouble::Keys(title, why) => (*title, why.clone()),
        };
        Some(alerted(id, AlertVariant::Error, Some(title), why).into_any_element())
    }
}

/// What follows once a save whose answer was lost is settled.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    /// The user goes on editing.
    Wait,
    /// The user asked to save what they have now.
    Save,
}

/// The content of a dialog that settles its saves.
pub(super) trait Settles: Leaves {
    /// A save as it was sent, and what it was to replace.
    type Sent: 'static;
    /// What a read finds.
    type Now: 'static;
    /// What the next save goes over, or has left to do, once one landed.
    type Base;
    /// What is there instead.
    type Conflict: 'static;

    /// What it saves, as a notice names it.
    const NOUN: &'static str;

    /// Whether a notice says that an answer was lost once the dialog closed.
    const TELLS_LOST: bool = true;

    fn saves(&mut self) -> &mut Saves<Self::Sent, Self::Conflict>;

    /// Reads what is where `sent` went; `None` while its machine isn't
    /// connected.
    fn look(&self, sent: &Self::Sent, cx: &mut App) -> Option<Reading<Self::Now>>;

    fn became(&self, sent: &Self::Sent, now: Self::Now) -> Became<Self::Base, Self::Conflict>;

    /// `sent` landed, which the page reads, and the next save goes over
    /// `base`. Returns whether that has something to save: a change since,
    /// or keys, which it says.
    fn go_on_from(
        &mut self,
        base: Self::Base,
        sent: Self::Sent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool;

    /// Whether the user has to see what the next save does before it is
    /// sent.
    fn asks_first(&self, _: &App) -> bool {
        false
    }

    /// What `sent` was for isn't as it was.
    fn conflicts(&mut self, _sent: &Self::Sent) {}

    /// Sends what the user has now, unless something is missing, which then
    /// shows.
    fn send(&mut self, window: &mut Window, cx: &mut Context<'_, Self>);
}

/// Checks on a lost save whenever `machines` changes, as when one is back.
pub(super) fn follow<T: Settles, M: 'static>(
    machines: &Entity<M>,
    window: &mut Window,
    cx: &mut Context<'_, T>,
) -> Subscription {
    cx.observe_in(machines, window, |this, _, window, cx| {
        check(this, window, cx);
    })
}

/// The user saves: at once, or once it is known what became of a save whose
/// answer was lost.
pub(super) fn save<T: Settles>(this: &mut T, window: &mut Window, cx: &mut Context<'_, T>) {
    if this.saves().is_busy() {
        return;
    }
    if !this.saves().is_unanswered() {
        this.send(window, cx);
        return;
    }
    let read = look(this, cx);
    if read.is_none() {
        let away = Trouble::Unanswered(Some(DISCONNECTED.into()));
        say(this, away, window, cx);
        return;
    }
    this.saves().checking = None;
    reread(this, read, window, cx, |this, now, window, cx| {
        settled(this, now, Then::Save, window, cx);
    });
}

/// Back to editing, with why the last save isn't known to be all there.
pub(super) fn say<T: Settles>(
    this: &mut T,
    trouble: Trouble<T::Conflict>,
    window: &mut Window,
    cx: &mut Context<'_, T>,
) {
    exit::take_back(this, window, cx);
    this.saves().phase = Phase::Editing(Some(trouble));
    cx.notify();
}

/// Hands what `read` finds to `then`, for a dialog that says why its last
/// save failed.
pub(super) fn reread<T: Settles>(
    this: &mut T,
    read: Option<Reading<T::Now>>,
    window: &mut Window,
    cx: &mut Context<'_, T>,
    then: impl FnOnce(&mut T, Result<T::Now, SharedString>, &mut Window, &mut Context<'_, T>) + 'static,
) {
    let saves = this.saves();
    saves.phase = match std::mem::replace(&mut saves.phase, Phase::Editing(None)) {
        Phase::Editing(Some(trouble)) => {
            let read = cx.spawn_in(window, async move |this, cx| {
                let now = answered(read).await;
                let _ = this.update_in(cx, |this, window, cx| then(this, now, window, cx));
            });
            Phase::Rereading(trouble, read)
        }
        phase => phase,
    };
    cx.notify();
}

/// What `read` found, or why it couldn't.
pub(super) async fn answered<N: 'static>(read: Option<Reading<N>>) -> Result<N, SharedString> {
    match read {
        Some(read) => read.await,
        None => Err(DISCONNECTED.into()),
    }
}

/// Follows a save of `sent` to its `answer`: does `landed`, or says why it
/// isn't known to be saved.
pub(super) fn sent<T: Settles, A: 'static, E: Into<Unsaved> + 'static>(
    this: &mut T,
    answer: Task<Result<A, E>>,
    sent: T::Sent,
    window: &mut Window,
    cx: &mut Context<'_, T>,
    landed: impl FnOnce(&mut T, A, T::Sent, &mut Window, &mut Context<'_, T>) + 'static,
) {
    this.saves().phase = Phase::Saving;
    cx.notify();
    // Kit drops the dialog's content once it closes; the save still answers
    // to it.
    let view = cx.entity();
    cx.spawn_in(window, async move |_, cx| {
        match answer.await.map_err(Into::into) {
            Ok(answer) => {
                let _ = view.update_in(cx, |this, window, cx| {
                    landed(this, answer, sent, window, cx);
                });
            }
            Err(Unsaved::Unanswered) => {
                let _ = view.update_in(cx, |this, window, cx| lose(this, sent, window, cx));
            }
            Err(unsaved) => refused(&view, &sent, unsaved, cx).await,
        }
    })
    .detach();
}

/// The answer to `sent` was lost. The dialog says so, and looks as soon as it
/// can.
fn lose<T: Settles>(this: &mut T, sent: T::Sent, window: &mut Window, cx: &mut Context<'_, T>) {
    if this.exit().is_closed() {
        if T::TELLS_LOST {
            let title = format!("The {} may not have been saved", T::NOUN);
            failure::tell(title, Unsaved::Unanswered.why(), window, cx);
        }
        return;
    }
    this.saves().lost = Some(sent);
    say(this, Trouble::Unanswered(None), window, cx);
    check(this, window, cx);
}

/// Finds out why `sent` was refused, and says so.
async fn refused<T: Settles>(
    view: &Entity<T>,
    sent: &T::Sent,
    refused: Unsaved,
    cx: &mut AsyncWindowContext,
) {
    if landed_late(view, &refused, cx).await {
        return;
    }
    let now = if let Unsaved::Refused(why) = &refused {
        Err(why.clone())
    } else {
        match view.update_in(cx, |this, _, cx| this.look(sent, cx)) {
            Ok(read) => answered(read).await,
            Err(_) => return,
        }
    };
    let _ = view.update_in(cx, |this, window, cx| {
        if left(this, &refused, window, cx) {
            return;
        }
        let trouble = match now.map(|now| this.became(sent, now)) {
            // It is there all the same, whoever wrote it.
            Ok(Became::Landed(_)) => return exit::close(this, window, cx),
            Ok(Became::Untouched) => {
                let noun = T::NOUN;
                let busy = format!("Another Rho is changing the {noun}. Save again in a moment.");
                Trouble::Refused(busy.into())
            }
            Ok(Became::Conflict(conflict)) => {
                this.conflicts(sent);
                Trouble::Conflict(conflict)
            }
            Err(why) => Trouble::Refused(why),
        };
        say(this, trouble, window, cx);
    });
}

/// Whether the dialog closed before its save was `refused`: then a notice
/// says so, and nothing more is sent.
fn left<T: Settles>(this: &mut T, refused: &Unsaved, window: &mut Window, cx: &mut App) -> bool {
    let closed = this.exit().is_closed();
    if closed {
        let title = format!("Couldn't save the {}", T::NOUN);
        failure::tell(title, refused.why(), window, cx);
    }
    closed
}

/// Reads what is where the lost save went, if there is one and its machine
/// is connected.
fn look<T: Settles>(this: &mut T, cx: &mut App) -> Option<Reading<T::Now>> {
    let lost = this.saves().lost.take()?;
    let read = this.look(&lost, cx);
    this.saves().lost = Some(lost);
    read
}

/// Finds out what became of a lost save, if the machine is back, while the
/// user goes on editing.
fn check<T: Settles>(this: &mut T, window: &mut Window, cx: &mut Context<'_, T>) {
    if this.saves().is_busy() || !this.saves().is_unanswered() {
        return;
    }
    if this.saves().checking.is_some() {
        this.saves().check_again = true;
        return;
    }
    let Some(read) = look(this, cx) else {
        return;
    };
    this.saves().check_again = false;
    this.saves().checking = Some(cx.spawn_in(window, async move |this, cx| {
        let now = read.await;
        let _ = this.update_in(cx, |this, window, cx| {
            this.saves().checking = None;
            let why = match now {
                Ok(now) => {
                    settled(this, Ok(now), Then::Wait, window, cx);
                    return;
                }
                Err(why) => why,
            };
            if this.saves().check_again {
                check(this, window, cx);
            } else if let Phase::Editing(Some(Trouble::Unanswered(Some(said)))) =
                &mut this.saves().phase
            {
                // What a Save said of it may no longer be why.
                *said = why;
                cx.notify();
            }
        });
    }));
}

/// `now` is there, which says what became of the lost save; what can't be
/// read says nothing.
fn settled<T: Settles>(
    this: &mut T,
    now: Result<T::Now, SharedString>,
    then: Then,
    window: &mut Window,
    cx: &mut Context<'_, T>,
) {
    let now = match now {
        Ok(now) => now,
        Err(why) => return say(this, Trouble::Unanswered(Some(why)), window, cx),
    };
    let Some(lost) = this.saves().lost.take() else {
        return;
    };
    match this.became(&lost, now) {
        Became::Landed(base) => landed(this, base, lost, then, window, cx),
        Became::Untouched => {
            this.saves().lost = Some(lost);
            let dropped = "The connection dropped before Rho wrote it. Save again.";
            say(this, Trouble::Refused(dropped.into()), window, cx);
            if then == Then::Save {
                this.send(window, cx);
            }
        }
        Became::Conflict(conflict) => {
            this.conflicts(&lost);
            say(this, Trouble::Conflict(conflict), window, cx);
        }
    }
}

/// `sent` landed, and `base` is what is there. With nothing left to save,
/// all is saved; else the user goes on from there.
fn landed<T: Settles>(
    this: &mut T,
    base: T::Base,
    sent: T::Sent,
    then: Then,
    window: &mut Window,
    cx: &mut Context<'_, T>,
) {
    this.saves().clear();
    let unsaved = this.go_on_from(base, sent, window, cx);
    if !unsaved {
        exit::close(this, window, cx);
    } else if then == Then::Save && !this.asks_first(cx) {
        this.send(window, cx);
    } else {
        exit::take_back(this, window, cx);
    }
    cx.notify();
}

/// Whether nothing is left to say of a save that was `refused`: an earlier
/// one, whose answer was lost, landed only now, and the user goes on from
/// there; or the dialog closed.
async fn landed_late<T: Settles>(
    view: &Entity<T>,
    refused: &Unsaved,
    cx: &mut AsyncWindowContext,
) -> bool {
    let read = view.update_in(cx, |this, window, cx| {
        let left = left(this, refused, window, cx);
        (!left).then(|| look(this, cx))
    });
    let Ok(Some(read)) = read else {
        return true;
    };
    let Some(read) = read else {
        return false;
    };
    let now = read.await;
    let went_on = view.update_in(cx, |this, window, cx| {
        if left(this, refused, window, cx) {
            return true;
        }
        let Ok(now) = now else {
            return false;
        };
        let Some(lost) = this.saves().lost.take() else {
            return false;
        };
        if let Became::Landed(base) = this.became(&lost, now) {
            landed(this, base, lost, Then::Save, window, cx);
            return true;
        }
        this.saves().lost = Some(lost);
        false
    });
    went_on.unwrap_or(true)
}
