//! The messages sent here or elsewhere that the conversation doesn't have
//! yet, which [`crate::transcript::tail`] draws at its end: in the order they
//! go, each from the moment it is sent until its entry comes, whoever holds
//! it meanwhile.

use std::{collections::HashMap, rc::Rc};

use gpui_kit::{App, Context, SharedString, WeakEntity, Window};
use rho_ui_core::{During, Entry, Origin, Prompt, QueuedMessage, SteerId, TurnId, UserMessage};

use super::{Link, Outgoing, SessionView, TICK};
use crate::transcript::tail::{TakeBack, Unread, WaitingAction, WaitingHandler};

const AFTER_STEP: &str = "Sends after this step";
const WHEN_DONE: &str = "Sends when done";

/// The messages on their way, as [`SessionView::sync_unread`] left them.
#[derive(Default)]
pub(super) struct UnreadMessages {
    /// Sent, or leaving the queue, with no event yet that shows them.
    early: Vec<Early>,
    /// What waits in rho's queue: its list names the start of each.
    queued: HashMap<TurnId, Queued>,
    #[cfg(test)]
    watched_read: Option<(TurnId, Rc<std::cell::Cell<bool>>)>,
    /// How the ones drawn as waiting are taken back.
    backs: Vec<Back>,
    /// The newest message of the conversation then, by its ID.
    newest: Option<String>,
}

/// Has the queue confirmed this send before its prompt answer arrived?
pub(super) enum Receipt {
    Pending,
    Verified,
}

struct Early {
    from_person: bool,
    prompt: Rc<Prompt>,
    /// How many attachments `prompt` lacks, if it was never read whole.
    attached: u32,
    role: Role,
    /// The turn rho named it by, once it answered or the queue listed it.
    turn: Option<TurnId>,
    /// The newest message of the conversation as it went, by its ID.
    after: Option<String>,
}

/// What a message on its way does, as it was when it went.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// It starts a turn.
    Starts,
    /// The turn under way reads it.
    Steers,
    /// It waits for a turn of its own.
    Queues,
}

struct Queued {
    from_person: bool,
    prompt: Prompt,
    /// Whether `prompt` is sure to be the whole message, sent here as this
    /// turn or read from rho.
    whole: bool,
    /// How many attachments `prompt` lacks, until it is read whole.
    attached: u32,
}

enum Back {
    No,
    Steer(SteerId),
    Held,
    Waiting,
    Queued(TurnId),
    /// One in the queue that the person did not send: from the composer it
    /// would go out as theirs.
    Theirs(TurnId),
}

/// The messages, whoever wrote them, newest first, down to the one named
/// `after`.
fn since<'a>(
    entries: &'a [Entry],
    after: Option<&'a str>,
) -> impl Iterator<Item = &'a UserMessage> {
    let users = entries.iter().rev().filter_map(|entry| match entry {
        Entry::User(message) => Some(message),
        _ => None,
    });
    users.take_while(move |message| Some(message.id()) != after)
}

/// Whether `listed`, a message as the queue names it, is `prompt`'s start.
pub(super) fn names(listed: &QueuedMessage, prompt: &Prompt) -> bool {
    let start = listed.text.trim_end_matches('…');
    let words: Vec<_> = prompt.text().split_whitespace().collect();
    // One of attachments alone has no start, which would name any.
    listed.from.is_none()
        && start.is_empty() == words.is_empty()
        && words.join(" ").starts_with(start)
}

fn from(origin: &Origin) -> String {
    match origin {
        Origin::Session { title, .. } => {
            format!("From {}", title.as_deref().unwrap_or("another session"))
        }
        Origin::Discord(asked) => format!("From {} in #{}", asked.name, asked.channel),
        Origin::Rho(_) => "From Rho".to_owned(),
        Origin::Other => "Not from you".to_owned(),
    }
}

fn with_origin(message: &QueuedMessage, why: &str) -> String {
    match &message.from {
        Some(origin) => format!("{} · {why}", from(origin)),
        None => why.to_owned(),
    }
}

fn waits(prompt: &Prompt, why: impl Into<SharedString>) -> Unread {
    Unread {
        prompt: prompt.clone(),
        attached: 0,
        why: why.into(),
        failed: false,
        take_backs: &[],
        send_now: None,
    }
}

impl Early {
    fn unread(&self, why: &'static str) -> Unread {
        Unread {
            attached: self.attached,
            ..waits(&self.prompt, why)
        }
    }
}

impl Back {
    /// The buttons that take it back.
    fn offers(&self) -> &'static [TakeBack] {
        match self {
            Self::No => &[],
            Self::Waiting => &[TakeBack::Edit],
            Self::Theirs(_) => &[TakeBack::Remove],
            Self::Steer(_) | Self::Held | Self::Queued(_) => &[TakeBack::Edit, TakeBack::Remove],
        }
    }
}

impl SessionView {
    /// `prompt` goes to rho now, to steer the turn.
    pub(super) fn steers_early(&mut self, prompt: &Rc<Prompt>) {
        let after = self.newest_message();
        self.goes_early(prompt, Role::Steers, after);
    }

    /// `prompt` goes to rho now, for a turn of its own or for the one that
    /// runs, as `during` says. It first went when `after` was the newest
    /// message.
    pub(super) fn begin_send(
        &mut self,
        prompt: &Rc<Prompt>,
        during: During,
        after: Option<String>,
    ) {
        let role = match during {
            _ if !self.turn_runs() => Role::Starts,
            During::Steer => Role::Steers,
            During::Wait => Role::Queues,
        };
        self.goes_early(prompt, role, after);
        self.outgoing = Some(Outgoing::Sent(Rc::clone(prompt), Receipt::Pending));
    }

    fn goes_early(&mut self, prompt: &Rc<Prompt>, role: Role, after: Option<String>) {
        self.unread.early.push(Early {
            from_person: true,
            prompt: Rc::clone(prompt),
            attached: 0,
            role,
            turn: None,
            after,
        });
    }

    /// Rho took `prompt` as `turn`.
    pub(super) fn took_early(&mut self, prompt: &Rc<Prompt>, turn: &TurnId) {
        let mut early = self.unread.early.iter_mut();
        if let Some(early) = early.find(|early| Rc::ptr_eq(&early.prompt, prompt)) {
            early.turn = Some(turn.clone());
        }
        self.sent_as(prompt, turn);
    }

    /// The message that waits as `turn`, if the queue lists it by now, is
    /// `prompt`, which still names the files it was sent with.
    fn sent_as(&mut self, prompt: &Prompt, turn: &TurnId) {
        if let Some(queued) = self.unread.queued.get_mut(turn) {
            *queued = Queued {
                from_person: true,
                prompt: prompt.clone(),
                whole: true,
                attached: 0,
            };
        }
    }

    /// Rho took `prompt`, whose files went first, as `turn`. It went when
    /// `after` was the newest message.
    pub(super) fn uploaded_early(
        &mut self,
        prompt: &Prompt,
        during: During,
        turn: &TurnId,
        after: Option<String>,
    ) {
        self.unread.early.push(Early {
            from_person: true,
            prompt: Rc::new(prompt.clone()),
            attached: 0,
            role: match during {
                During::Steer => Role::Steers,
                During::Wait => Role::Queues,
            },
            turn: Some(turn.clone()),
            after,
        });
        self.sent_as(prompt, turn);
    }

    /// The newest message of the conversation, by its ID.
    pub(super) fn newest_message(&self) -> Option<String> {
        since(self.session.entries(), None)
            .next()
            .map(|message| message.id().to_owned())
    }

    /// Whether the conversation has `prompt`, sent when `after` was newest.
    pub(super) fn has_message(&self, prompt: &Prompt, after: Option<&str>) -> bool {
        since(self.session.entries(), after).any(|message| message.text() == prompt.text())
    }

    /// Whether the conversation has the outgoing message, though its answer
    /// was lost or is late.
    fn has_outgoing(&self) -> bool {
        match &self.outgoing {
            Some(Outgoing::Waiting(message)) => {
                message.tried && self.has_message(&message.prompt, message.after.as_deref())
            }
            Some(Outgoing::Sent(sent, _)) => {
                let mut early = self.unread.early.iter();
                !early.any(|early| Rc::ptr_eq(&early.prompt, sent))
            }
            _ => false,
        }
    }

    /// Whether `prompt` went as the outgoing message, unanswered yet.
    pub(super) fn is_outgoing(&self, prompt: &Rc<Prompt>) -> bool {
        matches!(&self.outgoing, Some(Outgoing::Sent(sent, _)) if Rc::ptr_eq(sent, prompt))
    }

    fn confirm_queued(&mut self, sent: &Rc<Prompt>, cx: &mut Context<'_, Self>) {
        let Some(Outgoing::Sent(current, receipt)) = &mut self.outgoing else {
            return;
        };
        if Rc::ptr_eq(current, sent) {
            *receipt = Receipt::Verified;
            cx.notify();
        }
    }

    /// The message that waits as `turn`, if it is here whole.
    pub(super) fn whole_queued(&self, turn: &TurnId) -> Option<Prompt> {
        let queued = self.unread.queued.get(turn).filter(|queued| queued.whole)?;
        Some(queued.prompt.clone())
    }

    /// The queue changed, in a session that may not be drawn: a message that
    /// joins and leaves it unseen is not on its way any more.
    pub(super) fn queue_changed(&mut self, cx: &mut Context<'_, Self>) {
        self.sync_queued(cx);
        self.settle_early();
    }

    /// Drops what the conversation or the queue shows by now, and what went
    /// back to the composer.
    fn settle_early(&mut self) {
        let mut early = std::mem::take(&mut self.unread.early);
        early.retain(|early| {
            let on_its_way = match &early.turn {
                None => {
                    let mut sent = self.in_flight.iter();
                    self.is_outgoing(&early.prompt)
                        || sent.any(|sent| Rc::ptr_eq(sent, &early.prompt))
                }
                Some(turn) => {
                    self.turn_runs()
                        && !self.unread.queued.contains_key(turn)
                        && self.session.ended_turn() != Some(turn)
                }
            };
            let after = early.after.as_deref();
            let arrived = || match early.role {
                Role::Steers => self.has_message(&early.prompt, after),
                // A command's entry may say more than was typed.
                Role::Starts | Role::Queues => {
                    since(self.session.entries(), after).any(|message| !message.is_steer())
                }
            };
            on_its_way && !arrived()
        });
        self.unread.early = early;
    }

    /// Follows the queue: a message new there is read whole, and one whose
    /// turn starts shows until its entry comes. One the turn under way read
    /// leaves the list as its entry comes ([`Session::queue`]).
    fn sync_queued(&mut self, cx: &mut Context<'_, Self>) {
        let listed = &self.session.queue().messages;
        let mut queued = std::mem::take(&mut self.unread.queued);
        let left = queued.extract_if(|turn, _| listed.iter().all(|now| now.turn != *turn));
        for (turn, message) in left {
            if self.session.running_turn() == Some(&turn) {
                self.unread.early.push(Early {
                    from_person: message.from_person,
                    prompt: Rc::new(message.prompt),
                    attached: message.attached,
                    role: Role::Queues,
                    turn: Some(turn),
                    after: self.unread.newest.clone(),
                });
            }
        }
        for message in listed {
            if rho_ui_core::chat::is_reaction(message.about.as_deref()) {
                continue;
            }
            let from_person = rho_ui_core::told::from_person(message.from.as_ref());
            if let Some(known) = queued.get_mut(&message.turn) {
                known.from_person = from_person;
                continue;
            }
            // One sent here may be listed before rho answers.
            let mut early = self.unread.early.iter_mut();
            let sent = early.find(|early| match &early.turn {
                Some(turn) => *turn == message.turn,
                None => {
                    (early.role != Role::Steers || message.steer) && names(message, &early.prompt)
                }
            });
            let known = if let Some(sent) = sent {
                let whole = sent.turn.is_some();
                if !whole {
                    // It may be another client's that starts the same.
                    let sent = Some(Rc::clone(&sent.prompt));
                    Self::read_whole(&self.daemon, self.session.id(), message, sent, cx);
                }
                sent.turn = Some(message.turn.clone());
                Queued {
                    from_person,
                    prompt: Prompt::clone(&sent.prompt),
                    whole,
                    attached: 0,
                }
            } else if let Some(prompt) = Self::upload_listed(&mut self.outgoing, message) {
                Self::read_whole(&self.daemon, self.session.id(), message, None, cx);
                Queued {
                    from_person,
                    prompt,
                    whole: false,
                    attached: 0,
                }
            } else {
                Self::read_whole(&self.daemon, self.session.id(), message, None, cx);
                Queued {
                    from_person,
                    prompt: Prompt::new(message.text.clone(), Vec::new()),
                    whole: false,
                    attached: message.attachments,
                }
            };
            queued.insert(message.turn.clone(), known);
        }
        self.unread.queued = queued;
    }

    /// Signals when the UI has handled the full queue read for `turn`.
    #[cfg(test)]
    pub(crate) fn watch_queue_read(&mut self, turn: TurnId) -> Rc<std::cell::Cell<bool>> {
        let done = Rc::default();
        self.unread.watched_read = Some((turn, Rc::clone(&done)));
        done
    }

    /// Reads the message that waits as `turn`, which may be `sent`, one on
    /// its way.
    fn read_whole(
        daemon: &rho_ui_core::Daemon,
        session: &rho_ui_core::SessionId,
        listed: &rho_ui_core::QueuedMessage,
        sent: Option<Rc<Prompt>>,
        cx: &Context<'_, Self>,
    ) {
        let (daemon, session, listed) = (daemon.clone(), session.clone(), listed.clone());
        cx.spawn(async move |this, cx| {
            // One that can't be read shows as the queue lists it.
            let Ok(prompt) = daemon.read_waiting(&session, &listed).await else {
                return;
            };
            let turn = listed.turn;
            let _ = this.update(cx, |this, cx| {
                if let Some(sent) = sent.filter(|sent| **sent == prompt) {
                    this.confirm_queued(&sent, cx);
                }
                let queued = this.unread.queued.get_mut(&turn);
                // Rho's answer to one sent here may have named it first.
                if let Some(queued) = queued.filter(|queued| !queued.whole) {
                    queued.prompt = prompt;
                    queued.whole = true;
                    queued.attached = 0;
                    cx.notify();
                }
                #[cfg(test)]
                if let Some((_, done)) = this.unread.watched_read.take_if(|(id, _)| *id == turn) {
                    done.set(true);
                }
            });
        })
        .detach();
    }

    /// Brings the transcript's end up to date with what waits.
    pub(super) fn sync_unread(&mut self, cx: &mut Context<'_, Self>) {
        self.sync_queued(cx);
        self.settle_early();
        self.unread.newest = self.newest_message();
        let wait = self.waiting(cx);
        // One whose connection went shows as waiting for it instead.
        let sent = wait.is_none();
        let wait = wait.filter(|_| !self.has_outgoing());
        let private = self.bot_session().is_some_and(|bot| {
            bot.seat == super::Seat::Private && bot.details == crate::bot::Details::Hidden
        });
        let visible = |from_person: bool| !private || from_person;
        let mut going = (self.unread.early.iter())
            .filter(|early| visible(early.from_person))
            .find(|early| match &early.turn {
                None => early.role == Role::Starts && sent,
                Some(turn) => self.session.running_turn() == Some(turn),
            })
            .map(|early| early.unread(""));
        let mut waiting = Vec::new();
        let takes_back = self.holds() && !self.in_channel();
        for steer in self.session.pending_steers() {
            let back = if steer.can_withdraw() && takes_back {
                Back::Steer(steer.id().clone())
            } else {
                Back::No
            };
            waiting.push((waits(steer.prompt(), AFTER_STEP), back));
        }
        let running = self.session.running_turn();
        let this = &*self;
        let early = |role: Role| {
            let early = this
                .unread
                .early
                .iter()
                .filter(move |early| early.role == role && visible(early.from_person));
            early.filter(move |early| match &early.turn {
                None => sent || !this.is_outgoing(&early.prompt),
                Some(turn) => running != Some(turn),
            })
        };
        waiting.extend(early(Role::Steers).map(|early| (early.unread(AFTER_STEP), Back::No)));
        if let Some(wait) = wait {
            if self.waits_a_moment(cx) {
                going = going.or(Some(waits(wait.prompt, "")));
            } else {
                let back = if wait.withdrawable {
                    Back::Waiting
                } else {
                    Back::No
                };
                waiting.push((waits(wait.prompt, wait.why), back));
            }
        }
        if let Some(held) = self.session.held() {
            waiting.push((waits(held, self.held_for()), Back::Held));
        }
        let offer_now = self.daemon.info().supports_send_now()
            && self.bot_session().is_none()
            && self.link == Link::Following;
        let queue = self.session.queue();
        for (at, message) in queue.messages.iter().enumerate() {
            let Some(queued) = self.unread.queued.get(&message.turn) else {
                continue;
            };
            if !visible(queued.from_person) {
                continue;
            }
            let problem = queue.problem.as_ref().filter(|_| at == 0);
            let why = match problem {
                Some(problem) => problem.as_str(),
                None if queue.held => "Sends after your next message",
                None if message.steer => AFTER_STEP,
                None => WHEN_DONE,
            };
            let mut unread = waits(&queued.prompt, with_origin(message, why));
            unread.attached = queued.attached;
            unread.failed = problem.is_some();
            let back = if !takes_back || message.delivered {
                Back::No
            } else if message.from.is_some() {
                Back::Theirs(message.turn.clone())
            } else {
                unread.send_now = (offer_now && message.can_send_now).then(|| message.turn.clone());
                Back::Queued(message.turn.clone())
            };
            waiting.push((unread, back));
        }
        waiting.extend(early(Role::Queues).map(|early| (early.unread(WHEN_DONE), Back::No)));
        let (waiting, backs) = (waiting.into_iter())
            .map(|(mut unread, back): (Unread, Back)| {
                unread.take_backs = back.offers();
                (unread, back)
            })
            .unzip();
        self.unread.backs = backs;
        self.transcript.set_tail(going, waiting, cx);
    }

    /// Whether the message that waits does so for a settings change just
    /// picked: most are answered at once, and what it waits for would only
    /// flash.
    fn waits_a_moment(&self, cx: &App) -> bool {
        let Some(Outgoing::Waiting(message)) = &self.outgoing else {
            return false;
        };
        let waited = (cx.background_executor().now()).saturating_duration_since(message.since);
        self.link == Link::Following && self.settings.read(cx).changing() && waited < TICK
    }

    fn held_for(&self) -> &'static str {
        match self.outgoing {
            Some(Outgoing::Sent(..) | Outgoing::Waiting(_)) => "Sends after the last message",
            _ => WHEN_DONE,
        }
    }

    pub(super) fn waiting_handler(view: &WeakEntity<Self>) -> WaitingHandler {
        let view = view.clone();
        Rc::new(move |action, window, cx| {
            let _ = view.update(cx, |this, cx| match action {
                WaitingAction::TakeBack(at, how) => this.take_back(at, how, window, cx),
                WaitingAction::SendNow(turn) => this.send_now(turn, cx),
            });
        })
    }

    fn take_back(
        &mut self,
        at: usize,
        how: TakeBack,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(back) = self.unread.backs.get(at) else {
            return;
        };
        // Editing goes on in the composer, and so does the keyboard when
        // the button it was on goes.
        self.focus_composer(window, cx);
        match (back, how) {
            (Back::No, _) => {}
            (Back::Steer(steer), how) => self.unsteer(steer.clone(), how, window, cx),
            (Back::Held, TakeBack::Edit) => self.take_back_held(window, cx),
            (Back::Held, TakeBack::Remove) => {
                self.session.take_held();
                cx.notify();
            }
            (Back::Waiting, _) => self.take_back_waiting(window, cx),
            (Back::Queued(turn), TakeBack::Edit) => {
                let turn = turn.clone();
                self.edit_queued(&[turn], window, cx);
            }
            (Back::Queued(turn), TakeBack::Remove) | (Back::Theirs(turn), _) => {
                self.remove_queued(turn.clone(), cx);
            }
        }
    }
}
