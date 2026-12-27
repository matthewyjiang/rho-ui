//! The messages sent here or elsewhere that the conversation doesn't have
//! yet, which [`crate::transcript::tail`] draws at its end: in the order they
//! go, each from the moment it is sent until its entry comes, whoever holds
//! it meanwhile.

use std::{collections::HashMap, rc::Rc};

use gpui_kit::{App, Context, SharedString, WeakEntity, Window};
use rho_ui_core::{
    DaemonError, Entry, Origin, Prompt, Prompted, QueuedMessage, SteerId, TurnId, UserMessage,
};

use super::{Link, Outgoing, SessionView, TICK};
use crate::transcript::tail::{TakeBack, TakeBackHandler, Unread};

const FOR_THE_AGENT: &str = "Waiting for the agent";
const AFTER_THIS_TURN: &str = "Sends after this turn";

/// The messages on their way, as [`SessionView::sync_unread`] left them.
#[derive(Default)]
pub(super) struct UnreadMessages {
    /// Sent, or leaving the queue, with no event yet that shows them.
    early: Vec<Early>,
    /// What waits in rho's queue: its list names the start of each.
    queued: HashMap<TurnId, Queued>,
    /// How the ones drawn as waiting are taken back.
    backs: Vec<Back>,
    /// The newest message of the conversation then, by its ID.
    newest: Option<String>,
}

struct Early {
    prompt: Rc<Prompt>,
    /// How many attachments `prompt` lacks, if it was never read whole.
    attached: u32,
    stage: Stage,
    /// The newest message of the conversation as it went, by its ID.
    after: Option<String>,
}

enum Stage {
    /// It steers the turn, once rho answers.
    Steers,
    /// It starts a turn, once rho answers.
    Starts,
    /// It joins the queue, once rho answers.
    Queues,
    /// Rho has it: it starts this turn.
    Took(TurnId),
}

struct Queued {
    prompt: Prompt,
    /// How many attachments `prompt` lacks, until it is read whole.
    attached: u32,
}

enum Back {
    No,
    Steer(SteerId),
    Held,
    Waiting,
    Queued(TurnId),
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

fn waits(prompt: &Prompt, why: impl Into<SharedString>) -> Unread {
    Unread {
        prompt: prompt.clone(),
        attached: 0,
        why: why.into(),
        failed: false,
        take_backs: &[],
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
            Self::Steer(_) | Self::Held | Self::Queued(_) => &[TakeBack::Edit, TakeBack::Remove],
        }
    }
}

impl SessionView {
    /// `prompt` goes to rho now, to steer the turn.
    pub(super) fn steers_early(&mut self, prompt: &Rc<Prompt>) {
        let after = self.newest_message();
        self.goes_early(prompt, Stage::Steers, after);
    }

    /// `prompt` goes to rho now, for a turn of its own. It first went when
    /// `after` was the newest message.
    pub(super) fn prompts_early(&mut self, prompt: &Rc<Prompt>, after: Option<String>) {
        let stage = if self.turn_runs() {
            Stage::Queues
        } else {
            Stage::Starts
        };
        self.goes_early(prompt, stage, after);
    }

    fn goes_early(&mut self, prompt: &Rc<Prompt>, stage: Stage, after: Option<String>) {
        self.unread.early.push(Early {
            prompt: Rc::clone(prompt),
            attached: 0,
            stage,
            after,
        });
    }

    /// Rho answered `prompt`. If it took it, it names the turn that runs it.
    pub(super) fn took_early(
        &mut self,
        prompt: &Rc<Prompt>,
        answer: &Result<Prompted, DaemonError>,
    ) {
        let Ok(Prompted::Began(turn) | Prompted::Queued(turn)) = answer else {
            return;
        };
        let mut early = self.unread.early.iter_mut();
        if let Some(early) = early.find(|early| Rc::ptr_eq(&early.prompt, prompt)) {
            early.stage = Stage::Took(turn.clone());
        }
    }

    /// Rho took `prompt`, whose files went first, and runs it as `turn`. It
    /// went when `after` was the newest message.
    pub(super) fn uploaded_early(&mut self, prompt: &Prompt, turn: &TurnId, after: Option<String>) {
        self.unread.early.push(Early {
            prompt: Rc::new(prompt.clone()),
            attached: 0,
            stage: Stage::Took(turn.clone()),
            after,
        });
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
            Some(Outgoing::Sent(sent)) => {
                let mut early = self.unread.early.iter();
                !early.any(|early| Rc::ptr_eq(&early.prompt, sent))
            }
            _ => false,
        }
    }

    /// Drops what the conversation or the queue shows by now, and what went
    /// back to the composer.
    fn settle_early(&mut self) {
        let mut early = std::mem::take(&mut self.unread.early);
        early.retain(|early| {
            let after = early.after.as_deref();
            let outgoing = || {
                matches!(&self.outgoing, Some(Outgoing::Sent(sent))
                    if Rc::ptr_eq(sent, &early.prompt))
            };
            // A command's entry may say more than was typed.
            let has_prompt =
                || since(self.session.entries(), after).any(|message| !message.is_steer());
            match &early.stage {
                Stage::Steers => {
                    let mut sent = self.in_flight.iter();
                    sent.any(|sent| Rc::ptr_eq(sent, &early.prompt))
                        && !self.has_message(&early.prompt, after)
                }
                Stage::Starts | Stage::Queues => outgoing() && !has_prompt(),
                Stage::Took(turn) => {
                    let listed = self.unread.queued.contains_key(turn);
                    self.turn_runs()
                        && !listed
                        && self.session.ended_turn() != Some(turn)
                        && !has_prompt()
                }
            }
        });
        self.unread.early = early;
    }

    /// Follows the queue: a message new there is read whole, and one whose
    /// turn starts shows until its entry comes.
    fn sync_queued(&mut self, cx: &mut Context<'_, Self>) {
        let listed = &self.session.queue().messages;
        let mut queued = std::mem::take(&mut self.unread.queued);
        let left = queued.extract_if(|turn, _| listed.iter().all(|now| now.turn != *turn));
        for (turn, message) in left {
            if self.session.running_turn() == Some(&turn) {
                self.unread.early.push(Early {
                    prompt: Rc::new(message.prompt),
                    attached: message.attached,
                    stage: Stage::Took(turn),
                    after: self.unread.newest.clone(),
                });
            }
        }
        for message in listed {
            if queued.contains_key(&message.turn) {
                continue;
            }
            // One sent here may be listed before rho answers.
            let mut early = self.unread.early.iter_mut();
            let sent = early.find(|early| match &early.stage {
                Stage::Queues | Stage::Starts => names(message, &early.prompt),
                Stage::Took(turn) => *turn == message.turn,
                Stage::Steers => false,
            });
            let known = if let Some(sent) = sent {
                sent.stage = Stage::Took(message.turn.clone());
                Queued {
                    prompt: Prompt::clone(&sent.prompt),
                    attached: 0,
                }
            } else if let Some(prompt) = Self::upload_listed(&mut self.outgoing, message) {
                Queued {
                    prompt,
                    attached: 0,
                }
            } else {
                Self::read_whole(&self.daemon, self.session.id(), &message.turn, cx);
                Queued {
                    prompt: Prompt::new(message.text.clone(), Vec::new()),
                    attached: message.attachments,
                }
            };
            queued.insert(message.turn.clone(), known);
        }
        self.unread.queued = queued;
    }

    fn read_whole(
        daemon: &rho_ui_core::Daemon,
        session: &rho_ui_core::SessionId,
        turn: &TurnId,
        cx: &Context<'_, Self>,
    ) {
        let (daemon, session, turn) = (daemon.clone(), session.clone(), turn.clone());
        cx.spawn(async move |this, cx| {
            // One that can't be read shows as the queue lists it.
            let Ok(prompt) = daemon.read_queued(&session, &turn).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(queued) = this.unread.queued.get_mut(&turn) {
                    *queued = Queued {
                        prompt,
                        attached: 0,
                    };
                    cx.notify();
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
        let mut going = (self.unread.early.iter())
            .find(|early| match &early.stage {
                Stage::Starts => sent,
                Stage::Took(turn) => self.session.running_turn() == Some(turn),
                Stage::Steers | Stage::Queues => false,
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
            waiting.push((waits(steer.prompt(), FOR_THE_AGENT), back));
        }
        let running = self.session.running_turn();
        let early = |queues: bool| {
            let early = self.unread.early.iter();
            early.filter(move |early| match &early.stage {
                Stage::Steers => !queues,
                Stage::Queues => queues && sent,
                Stage::Took(turn) => queues && running != Some(turn),
                Stage::Starts => false,
            })
        };
        waiting.extend(early(false).map(|early| (early.unread(FOR_THE_AGENT), Back::No)));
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
            waiting.push((waits(held, self.held_for(cx)), Back::Held));
        }
        let queue = self.session.queue();
        for (at, message) in queue.messages.iter().enumerate() {
            let Some(queued) = self.unread.queued.get(&message.turn) else {
                continue;
            };
            let problem = queue.problem.as_ref().filter(|_| at == 0);
            let why = match problem {
                Some(problem) => problem.as_str(),
                None if queue.held => "Sends after your next message",
                None => AFTER_THIS_TURN,
            };
            let why = match &message.from {
                Some(origin) => format!("{} · {why}", from(origin)),
                None => why.to_owned(),
            };
            let mut unread = waits(&queued.prompt, why);
            unread.attached = queued.attached;
            unread.failed = problem.is_some();
            let back = if takes_back {
                Back::Queued(message.turn.clone())
            } else {
                Back::No
            };
            waiting.push((unread, back));
        }
        waiting.extend(early(true).map(|early| (early.unread(AFTER_THIS_TURN), Back::No)));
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

    /// What the held message waits for. One behind a prompt rho has yet to
    /// answer most often steers its turn a moment later.
    fn held_for(&self, cx: &App) -> &'static str {
        let behind = matches!(
            self.outgoing,
            Some(Outgoing::Sent(_) | Outgoing::Waiting(_))
        );
        let now = cx.background_executor().now();
        let just =
            (self.held_since).is_some_and(|since| now.saturating_duration_since(since) < TICK);
        match (behind, just) {
            (true, true) => FOR_THE_AGENT,
            (true, false) => "Sends after the last message",
            (false, _) => AFTER_THIS_TURN,
        }
    }

    pub(super) fn take_back_handler(view: &WeakEntity<Self>) -> TakeBackHandler {
        let view = view.clone();
        Rc::new(move |at, how, window, cx| {
            let _ = view.update(cx, |this, cx| this.take_back(at, how, window, cx));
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
            (Back::Queued(turn), TakeBack::Edit) => self.edit_queued(turn.clone(), window, cx),
            (Back::Queued(turn), TakeBack::Remove) => self.remove_queued(turn.clone(), cx),
        }
    }
}
