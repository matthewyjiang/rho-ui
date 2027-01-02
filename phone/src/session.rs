use nsh_core::prelude::*;
use rho_mobile_core::{
    BotChatRow, Client, ClientError, ClientEvent, DetachReason, InputPrompt, InputReply, Messaging,
    OutgoingAttachment, PromptKey, Reply, RunningTurn, SessionTimeline, SessionWriter,
    TimelinePage, TurnState,
};
use std::sync::Arc;

/// How the page stands with its session's updates.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Following {
    Yes,
    /// Rho refused or stopped them. They can be asked for again.
    Dropped,
    Trying,
    /// The session or its machine is gone.
    Gone,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Submission {
    pub text: String,
    pub reply: Option<Reply>,
    pub attachments: Vec<Arc<OutgoingAttachment>>,
    pub key: PromptKey,
    turn: Option<RunningTurn>,
}

impl Submission {
    pub fn new(
        text: String,
        attachments: Vec<Arc<OutgoingAttachment>>,
        turn: Option<RunningTurn>,
    ) -> Self {
        Self {
            text,
            reply: None,
            attachments,
            key: PromptKey::new(),
            turn,
        }
    }

    pub fn payload(&self) -> Vec<OutgoingAttachment> {
        self.attachments
            .iter()
            .map(|a| a.as_ref().clone())
            .collect()
    }

    pub(crate) fn receipt<'a>(&self, kept: bool, draft: &'a str) -> Option<&'a str> {
        if self.text.is_empty() && self.attachments.is_empty() {
            return None;
        }
        if kept && self.attachments.is_empty() {
            return Some(draft);
        }
        // An ordinary prompt stays in the editor. A replacement is a new draft.
        ((kept || self.turn.is_none()) && self.text == draft).then_some("")
    }

    fn matches(&self, text: &str, attachments: &[Arc<OutgoingAttachment>]) -> bool {
        self.text == text && self.attachments == attachments
    }
}

// A prompt and a steer with the same key are unrelated to Rho.
fn submission(
    text: String,
    attachments: Vec<Arc<OutgoingAttachment>>,
    turn: Option<RunningTurn>,
    retry: Option<Arc<Submission>>,
    reply: Option<Reply>,
) -> Arc<Submission> {
    retry
        .filter(|last| last.matches(&text, &attachments) && last.reply == reply)
        .unwrap_or_else(|| {
            Arc::new(Submission {
                reply,
                ..Submission::new(text, attachments, turn)
            })
        })
}

// A queue listing contains a single-line preview. As on desktop it can
// replace a pending bubble, but only the key can settle an uncertain send.
fn matching(waiting: &[String], text: &str) -> usize {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    waiting
        .iter()
        .filter(|s| {
            line == **s
                || s.strip_suffix('…')
                    .is_some_and(|start| line.starts_with(start))
        })
        .count()
}

pub(crate) fn joined(mut first: String, later: &str) -> String {
    if !later.is_empty() {
        first.push_str("\n\n");
        first.push_str(later);
    }
    first
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum History {
    Ready,
    /// The timeline is the one shown when the session was left. Its pages
    /// can be asked for once it was read again.
    Left,
    Requested(u64),
    Failed,
}

#[derive(Clone, Copy)]
pub struct Open {
    pub timeline: Signal<Option<SessionTimeline>>,
    pub draft: Signal<String>,
    pub reply: Signal<Option<Reply>>,
    /// What Stop takes out of the queue, until Rho answers. It is saved with
    /// the draft by then, for the app may close first.
    stopping: Signal<Option<(String, Option<Reply>)>>,
    pub(crate) menu: crate::bot_chat::actions::Menu,
    pub attachments: crate::attachments::Attachments,
    pub messaging: Signal<Messaging>,
    pub settings: Signal<Option<rho_mobile_core::SessionSettings>>,
    pub replay: Signal<u64>,
    pub pictures: crate::images::Pictures,
    pub(crate) surfaces: crate::surfaces::Cards,
    pub inputs: Signal<Vec<InputPrompt>>,
    pub error: Signal<String>,
    pub busy: Signal<bool>,
    pub(crate) following: Signal<Following>,
    pub(crate) history: Signal<History>,
    pub arrivals: Signal<crate::transcript::Arrivals>,
    pub(crate) leaving: crate::transcript::sending::Sending,
    pub first: Signal<i64>,
    pub chat_first: Signal<i64>,
    pub details: Signal<bool>,
    /// The height of its message box on screen, which a notice stays above.
    pub(crate) message_box: Signal<Points>,
    /// The bot of a private chat, as the row it was opened from had it: its
    /// header until the timeline tells it.
    pub(crate) bot: Signal<Option<rho_mobile_core::BotHeader>>,
    pub(crate) client: Signal<Arc<Client>>,
    pub(crate) target: Signal<(String, String)>,
    pairing: Option<u64>,
    untouched: Signal<bool>,
    file_send: Signal<Option<Arc<Submission>>>,
    retry: Signal<Option<Arc<Submission>>>,
    sending: Signal<Option<usize>>,
}

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        // Each opening owns a fresh target signal, even for the same session.
        self.target == other.target
    }
}

impl Open {
    const QUOTE_HELD: &str = "Delivery unconfirmed. Edit the draft before changing the quote.";

    pub fn new(client: Signal<Arc<Client>>, machine: String, id: String) -> Self {
        let (text, missing, reply) = crate::saved::BoxId::Session {
            machine: machine.clone(),
            session: id.clone(),
        }
        .restore();
        let open = Self {
            untouched: signal(true),
            file_send: signal(None),
            pairing: client.get().machine_pairing(&machine),
            client,
            target: signal((machine, id)),
            timeline: signal(None),
            draft: signal(text),
            reply: signal(reply),
            stopping: signal(None),
            menu: crate::bot_chat::actions::Menu::new(),
            attachments: crate::attachments::Attachments::new(),
            messaging: signal(Messaging::Unknown),
            settings: signal(None),
            replay: signal(0),
            pictures: crate::images::Pictures::new(),
            surfaces: crate::surfaces::Cards::new(),
            inputs: signal(Vec::new()),
            error: signal(String::new()),
            busy: signal(false),
            following: signal(Following::Yes),
            history: signal(History::Ready),
            arrivals: signal_with(Default::default(), SignalEquals::Never),
            leaving: crate::transcript::sending::Sending::new(),
            first: signal(0),
            chat_first: signal(0),
            details: signal(false),
            message_box: signal(px(0.)),
            bot: signal(None),
            retry: signal(None),
            sending: signal(None),
        };
        open.attachments
            .on_change(missing, move || open.edit(&open.draft.get()));
        open
    }
    /// What it shows is from before it was left ([`History::Left`]).
    pub(crate) fn left(self) -> bool {
        self.history.get() == History::Left
    }
    pub(crate) fn matches(self, machine: &str, id: &str) -> bool {
        self.target.with(|(m, i)| m == machine && i == id)
    }
    pub(crate) async fn attach(self) {
        let (m, id) = self.target.get();
        if self.following.get_untracked() == Following::Dropped {
            self.following.set(Following::Trying);
        }
        if let Err(e) = self.client.get().attach(&m, &id).await {
            self.following.set(match e {
                ClientError::UnknownMachine { .. } => Following::Gone,
                _ => Following::Dropped,
            });
            self.failed(e);
        }
    }
    /// Follows the session again, after the daemon refused to or stopped.
    pub(crate) async fn reconnect(self) {
        // An answer at once would hide that it tried, and take the second
        // tap of two as another try.
        timer(crate::composer::DOUBLE_TAP).await;
        let (m, id) = self.target.get_untracked();
        // The client still wants a session it was refused, and so wouldn't
        // ask for it again.
        self.client.get_untracked().end_follow(&m, &id).await;
        self.attach().await;
    }
    pub(crate) async fn close(self) {
        let (m, id) = self.target.get();
        self.client.get().end_follow(&m, &id).await;
        batch(|| {
            self.history.set(History::Left);
            self.arrivals.set(Default::default());
            // An answer from here could reach another question with its number.
            self.inputs.set(Vec::new());
        });
    }

    /// Drops what the session showed last if the client no longer has the rest
    /// of it, such as its pictures and quotes.
    pub(crate) fn forget_unless_remembered(self) {
        let (m, id) = self.target.get_untracked();
        if self.client.get_untracked().remembers(&m, &id)
            || self.timeline.with_untracked(Option::is_none)
        {
            return;
        }
        self.settings.set(None);
        self.messaging.set(Messaging::Unknown);
        self.timeline.set(None);
        self.history.set(History::Ready);
        self.pictures.truncate(&(m, id), 0);
    }
    pub(crate) fn earlier(self) {
        if self.detached() || self.history.get() != History::Ready {
            return;
        }
        let Some(key) = self.timeline.with(|t| t.as_ref()?.earlier) else {
            return;
        };
        self.history.set(History::Requested(key));
        spawn(async move {
            let (m, id) = self.target.get();
            if let Err(e) = self.client.get().load_earlier(&m, &id, key).await
                && e != ClientError::HistoryMoved
                && self.history.get() == History::Requested(key)
            {
                self.history.set(History::Failed);
            }
        });
    }
    pub(crate) async fn answer(self, input: u64, reply: InputReply) -> Result<(), ClientError> {
        let (m, id) = self.target.get();
        if self.detached() {
            return Err(ClientError::NotAttached { session: id });
        }
        self.client.get().answer(&m, &id, input, reply).await
    }
    pub(crate) fn refresh_settings(self) {
        let client = self.client.get();
        let next = self.target.with(|(m, id)| {
            // A reconnect is not a change of session. Keep its draft or channel label.
            let messaging = client.messaging(m, id);
            let missing_name = messaging == Messaging::Channel(None)
                && matches!(self.messaging.get_untracked(), Messaging::Channel(Some(_)));
            if messaging != Messaging::Unknown && !missing_name {
                self.messaging.set(messaging);
            }
            client.session_settings(m, id)
        });
        if self.settings.with(|shown| *shown != next) {
            self.settings.set(next);
        }
    }
    pub(crate) fn choose(
        self,
        setting: rho_mobile_core::Setting,
    ) -> Option<rho_mobile_core::ModelPick> {
        let (m, id) = self.target.get();
        match self.client.get().change_setting(&m, &id, setting) {
            Ok(ask) => ask,
            Err(e) => {
                self.failed(e);
                self.refresh_settings();
                None
            }
        }
    }
    /// Whether what it shows gets no more updates.
    pub(crate) fn detached(self) -> bool {
        self.following.get() != Following::Yes
    }
    pub(crate) fn writable(self) -> bool {
        self.messaging.get() == Messaging::Direct
            && !self.detached()
            && self.timeline.with(|t| {
                t.as_ref().is_some_and(|t| {
                    !matches!(t.state, TurnState::NotRestored { .. })
                        && matches!(
                            t.composing.writer,
                            SessionWriter::Person | SessionWriter::Ended { continuable: true }
                        )
                })
            })
    }
    pub(crate) fn running(self) -> bool {
        self.timeline.with(|t| {
            t.as_ref().is_some_and(|t| {
                matches!(
                    t.state,
                    TurnState::Running { .. } | TurnState::NeedsYou { .. }
                )
            })
        })
    }
    /// Whether a model change writes its summary, which Stop cancels.
    pub(crate) fn handing_off(self) -> bool {
        self.timeline
            .with(|t| t.as_ref().is_some_and(|t| t.composing.handing_off))
    }
    pub(crate) fn failed(self, error: ClientError) {
        self.leaving.land();
        self.error.set(match error {
            ClientError::NotConnected { .. } | ClientError::Closed => "Disconnected".into(),
            ClientError::NotAttached { .. } => "Session unavailable".into(),
            other => other.to_string(),
        });
    }
    pub(crate) fn unlisted(self, waiting: &[String]) -> Option<String> {
        let before = self.sending.get()?;
        let send = self.retry.get()?;
        // Attachment sends are already visible in the locked composer.
        (send.attachments.is_empty() && matching(waiting, &send.text) <= before)
            .then(|| send.text.clone())
    }

    fn clear_quote_warning(self) {
        if self.error.with_untracked(|error| error == Self::QUOTE_HELD) {
            self.error.set(String::new());
        }
    }

    pub(crate) fn confirmed_after_restart(self, text: String) {
        if self.untouched.get() {
            self.clear_quote_warning();
            let (machine, session) = self.target.get();
            let (_, missing, reply) = crate::saved::BoxId::Session { machine, session }.restore();
            self.attachments.missing.set(missing);
            self.reply.set(reply);
            self.draft.set(text);
        }
    }

    pub(crate) fn edit(self, text: &str) {
        self.attachments.missing.set(false);
        self.leaving.write(text);
        self.save_edit(text);
        self.draft.set(text.to_owned());
    }

    fn save_edit(self, text: &str) {
        self.clear_quote_warning();
        self.file_send.set(None);
        // Kept steers own a separate bubble. Other sends lose the editor on edit.
        if self.sending.with(Option::is_none) {
            self.retry.set(None);
        }
        self.save(text);
    }

    /// Saves the draft with Stop's messages. `false` if it can't.
    fn save_stopped(self) -> bool {
        // Only a restored draft whose files are missing still reads as one.
        if !self.untouched.get() || !self.attachments.missing.get() {
            return self.save(&self.draft.get());
        }
        let (machine, session) = self.target.get();
        let (text, reply) = self.with_stopping(self.draft.get());
        let saved = self.client.get().machine_pairing(&machine) == self.pairing
            && crate::saved::BoxId::Session { machine, session }
                .return_held(&text, reply)
                .is_ok();
        if !saved {
            self.untouched.set(false);
            self.error.set("Couldn’t save draft".into());
        }
        saved
    }

    /// The draft `text` as it is once Stop's messages are back in the box.
    fn with_stopping(self, text: String) -> (String, Option<Reply>) {
        match self.stopping.get() {
            Some((back, quote)) => {
                let text = if back.is_empty() {
                    text
                } else {
                    joined(back, &text)
                };
                (text, quote.or(self.reply.get()))
            }
            None => (text, self.reply.get()),
        }
    }

    fn save(self, text: &str) -> bool {
        self.untouched.set(false);
        let (machine, session) = self.target.get();
        if self.client.get().machine_pairing(&machine) != self.pairing {
            return false;
        }
        let (text, own_reply) = self.with_stopping(text.to_owned());
        let target = crate::saved::BoxId::Session { machine, session };
        let kept = self.sending.with(Option::is_some);
        let attached = self.attachments.missing.get() || !self.attachments.is_empty();
        let saved = if let Some(send) = self.retry.get()
            && let Some(later) = send.receipt(kept, &text)
        {
            let reply = if kept && send.attachments.is_empty() {
                own_reply
            } else {
                None
            };
            target.sending(&send, later, attached, reply)
        } else {
            target.save(&text, attached, own_reply)
        };
        if saved.is_err() {
            self.error.set("Couldn’t save draft".into());
        }
        saved.is_ok()
    }
    fn received(self, send: &Submission) {
        if !self.attachments.loading()
            && send.reply == self.reply.get()
            && send.matches(&self.draft.get(), &self.attachments.snapshot())
        {
            self.draft.set(String::new());
            self.reply.set(None);
            self.attachments.clear();
        }
    }

    fn give_back(self, text: String, reply: Option<Reply>) {
        self.leaving.land();
        if reply.is_some() {
            self.reply.set(reply);
        }
        if !text.is_empty() {
            let restored = joined(text, &self.draft.get());
            self.draft.set(restored);
        }
    }
    pub(crate) fn editor_locked(self) -> bool {
        self.awaiting_attachments() || (self.busy.get() && !self.attachments.is_empty())
    }

    pub(crate) fn edit_reply(self, reply: Option<Reply>) -> bool {
        if !self.writable() || self.editor_locked() {
            return false;
        }
        if self.delivery_unconfirmed() {
            self.error.set(Self::QUOTE_HELD.into());
            return false;
        }
        self.reply.set(reply);
        self.save_edit(&self.draft.get_untracked());
        true
    }

    pub(crate) fn awaiting_attachments(self) -> bool {
        self.attachments.uncertain()
            || self.sending.with(Option::is_some)
                && self
                    .retry
                    .with(|retry| retry.as_ref().is_some_and(|s| !s.attachments.is_empty()))
    }

    fn delivery_unconfirmed(self) -> bool {
        if !self.untouched.get() {
            return false;
        }
        let (machine, session) = self.target.get();
        crate::saved::BoxId::Session { machine, session }.unconfirmed()
    }

    pub(crate) fn submit(self) {
        if self.busy.get() || self.attachments.loading() || !self.writable() {
            self.leaving.land();
            return;
        }
        if self.sending.with(Option::is_some) {
            self.leaving.land();
            self.check_delivery();
            return;
        }
        let (m, id) = self.target.get();
        let client = self.client.get();
        let text = self.draft.get();
        let stop = text.trim().is_empty() && self.attachments.is_empty();
        if !stop && self.delivery_unconfirmed() {
            self.leaving.land();
            self.error
                .set("Delivery unconfirmed. Edit the draft to send again.".into());
            return;
        }
        let turn = self.timeline.with(|t| match &t.as_ref()?.state {
            TurnState::Running { turn } | TurnState::NeedsYou { turn } => Some(turn.clone()),
            _ => None,
        });
        self.busy.set(true);
        self.error.set(String::new());
        if stop {
            spawn(async move {
                let keep = |all: &rho_mobile_core::StoppedDraft| {
                    let reply = all.reply.as_deref().cloned();
                    self.stopping.set(Some((all.text.clone(), reply)));
                    self.save_stopped()
                };
                let stopped = client.stop_keeping(&m, &id, turn, keep).await;
                let kept = self.stopping.with(Option::is_some);
                self.stopping.set(None);
                match stopped {
                    Ok(removed) => {
                        self.give_back(removed.text, removed.reply.map(Arc::unwrap_or_clone));
                    }
                    Err(error) => self.failed(error),
                }
                if kept {
                    self.save_stopped();
                }
                self.busy.set(false);
            });
            return;
        }
        let reply = self.reply.get();
        self.attachments.keep_pictures();
        if self.attachments.has_files() {
            if !self.attachments.supported(&client, &m) {
                self.busy.set(false);
                return;
            }
            // A receipt lookup belongs to the original send, not today's editor contents.
            if !self.attachments.uncertain() {
                let send = Arc::new(Submission {
                    reply: reply.clone(),
                    ..Submission::new(text.clone(), vec![], None)
                });
                if self.client.get().machine_pairing(&m) != self.pairing
                    || (crate::saved::BoxId::Session {
                        machine: m.clone(),
                        session: id.clone(),
                    })
                    .uploading(&send)
                    .is_err()
                {
                    self.error.set("Couldn’t save draft".into());
                    self.busy.set(false);
                    return;
                }
                self.file_send.set(Some(send));
            }
            spawn(async move {
                let target = crate::saved::BoxId::Session {
                    machine: m.clone(),
                    session: id.clone(),
                };
                let send = self.file_send.get();
                let keep = |key| {
                    (send.as_ref()).is_some_and(|send| target.dispatching(send, &key).is_ok())
                };
                let accepted = self
                    .attachments
                    .upload(&client, &m, &id, &text, reply.as_ref(), turn, keep)
                    .await;
                self.finish_upload(accepted);
                self.busy.set(false);
            });
            return;
        }
        let send = submission(
            text,
            self.attachments.snapshot(),
            turn,
            self.retry.get(),
            reply,
        );
        self.retry.set(Some(send.clone()));
        let kept = send.turn.is_some() && (send.reply.is_some() || client.keeps_steers(&m, &id));
        if kept {
            let before = self.timeline.with(|t| {
                t.as_ref()
                    .map_or(0, |t| matching(&t.composing.waiting, &send.text))
            });
            self.sending.set(Some(before));
            // Only text-only steers move into an optimistic queue bubble.
            if send.attachments.is_empty() {
                self.reply.set(None);
                self.draft.set(String::new());
            }
        }
        self.save(&self.draft.get());
        spawn(async move {
            let attachments = send.payload();
            let result = if let Some(reply) = &send.reply {
                client
                    .reply(&m, &id, &send.text, attachments, &send.key, reply)
                    .await
            } else if let Some(turn) = &send.turn {
                client
                    .steer(
                        &m,
                        &id,
                        &send.text,
                        attachments,
                        &send.key,
                        turn.key.clone(),
                    )
                    .await
            } else {
                client
                    .prompt(&m, &id, &send.text, attachments, &send.key)
                    .await
            };
            self.finished(&send, kept, result);
        });
    }
    fn finish_upload(self, accepted: bool) {
        if accepted {
            self.attachments.clear();
            self.retry.set(None);
            if let Some(send) = self.file_send.get() {
                let (machine, session) = self.target.get();
                let receipt = crate::saved::BoxId::Session { machine, session };
                if receipt.settle(&send, true).is_err() {
                    self.error.set("Couldn’t clear draft".into());
                }
                if self.draft.get() == send.text && self.reply.get() == send.reply {
                    self.reply.set(None);
                    self.draft.set(String::new());
                }
            }
        }
        if !self.attachments.uncertain() {
            // Refused, so a restart has nothing to ask about.
            if !accepted && self.file_send.with(Option::is_some) {
                self.save(&self.draft.get());
            }
            self.file_send.set(None);
        }
    }

    fn finished(self, send: &Submission, kept: bool, result: Result<(), ClientError>) {
        self.busy.set(false);
        self.leaving.answered();
        if self.retry.with(Option::is_none) {
            if let Err(error) = result {
                self.failed(error);
            }
            return;
        }
        if kept
            && matches!(
                result,
                Err(ClientError::Closed | ClientError::NotAttached { .. })
            )
        {
            self.failed(ClientError::Closed);
            return;
        }
        self.sending.set(None);
        match result {
            Err(error) => {
                if matches!(
                    error,
                    ClientError::Busy { .. }
                        | ClientError::Unsupported { .. }
                        | ClientError::InvalidAttachment { .. }
                ) {
                    self.retry.set(None);
                }
                if kept && send.attachments.is_empty() {
                    self.give_back(send.text.clone(), send.reply.clone());
                }
                self.save(&self.draft.get());
                self.failed(error);
            }
            Ok(()) => {
                self.retry.set(None);
                if !kept || !send.attachments.is_empty() {
                    self.received(send);
                }
                self.save(&self.draft.get());
            }
        }
    }
    fn check_delivery(self) {
        if self.attachments.uncertain() {
            self.submit();
            return;
        }
        if self.busy.get() || self.sending.with(Option::is_none) {
            return;
        }
        let Some(send) = self.retry.get() else {
            return;
        };
        let (m, id) = self.target.get();
        self.busy.set(true);
        spawn(async move {
            match self.client.get().steer_known(&m, &id, &send.key).await {
                Ok(known) => {
                    self.retry.set(None);
                    self.sending.set(None);
                    self.error.set(String::new());
                    if known && !send.attachments.is_empty() {
                        self.received(&send);
                    } else if !known && send.attachments.is_empty() {
                        self.give_back(send.text.clone(), send.reply.clone());
                    }
                    self.save(&self.draft.get());
                }
                Err(error) => self.failed(error),
            }
            self.busy.set(false);
        });
    }
    pub(crate) fn apply(self, event: ClientEvent) {
        use ClientEvent::*;
        if matches!(
            event,
            TimelineReplaced { .. } | ComposingChanged { .. } | TurnChanged { .. }
        ) {
            self.refresh_settings();
        }
        batch(|| match event {
            TimelineReplaced { timeline, .. } => {
                self.following.set(Following::Yes);
                self.history.set(History::Ready);
                self.error.set(String::new());
                let same = self.timeline.with(|old| Same::of(old.as_ref(), &timeline));
                self.first.update(|first| *first = same.first(*first));
                self.chat_first
                    .update(|first| *first = same.chat_first(*first));
                self.arrivals.update(|a| a.truncate(0));
                // The daemon can reuse input IDs after a restart.
                self.replay.update(|n| *n += 1);
                self.pictures.truncate(&self.target.get(), same.entries);
                self.inputs.set(timeline.inputs.clone());
                self.timeline.set(Some(timeline));
                self.check_delivery();
            }
            SessionDetached { reason, .. } => {
                self.settings.set(None);
                self.following.set(match reason {
                    DetachReason::Deleted => Following::Gone,
                    DetachReason::Failed { .. } => Following::Dropped,
                });
                self.inputs.set(Vec::new());
                self.error.set(match reason {
                    DetachReason::Deleted => {
                        self.sending.set(None);
                        self.retry.set(None);
                        self.reply.set(None);
                        self.attachments.missing.set(false);
                        self.save("");
                        self.draft.set(String::new());
                        "Session deleted".into()
                    }
                    DetachReason::Failed { message } => message,
                });
            }
            SurfaceChanged { surface, .. } => self.surfaces.changed(surface),
            InputAsked { input, .. } => self.inputs.update(|inputs| inputs.push(input)),
            InputResolved { input, .. } => self
                .inputs
                .update(|inputs| inputs.retain(|i| i.id != input)),
            _ => self.timeline.update(|t| {
                let Some(t) = t else { return };
                match event {
                    TimelineChanged { change, .. } => {
                        if let Some(from) = change.truncated_entry {
                            self.pictures.truncate(&self.target.get(), from);
                        }
                        let direct = self.messaging.get_untracked() == Messaging::Direct;
                        self.arrivals.update(|a| a.changed(t, &change, direct));
                        t.rows.truncate(change.rows_from as usize);
                        t.rows.extend(change.rows);
                        t.turns.truncate(change.turns_from as usize);
                        t.turns.extend(change.turns);
                        t.bot_chat = change.bot_chat;
                    }
                    TimelinePrepended { page, .. } if t.earlier == Some(page.key) => {
                        // A joined work row can gain an earlier first entry, but keeps its list slot.
                        self.first.update(|first| {
                            *first -= page.rows.len() as i64 - i64::from(page.replaces)
                        });
                        if let (Some(old), Some(new)) = (&t.bot_chat, &page.bot_chat) {
                            self.chat_first.update(|first| {
                                *first -= new.rows.len() as i64 - old.rows.len() as i64
                            });
                        }
                        self.history.set(History::Ready);
                        prepend(t, page)
                    }
                    TurnChanged { state, .. } => t.state = state,
                    ComposingChanged { composing, .. } => t.composing = composing,
                    _ => (),
                }
            }),
        });
    }
}

/// What a timeline read again has in common with the one it replaces, so that
/// the rows of both keep their place, and what they show.
struct Same {
    /// How many rows further on the first one is than it was, if any is both.
    rows: Option<i64>,
    chat: Option<i64>,
    /// The first entry that may have changed.
    entries: u32,
}

impl Same {
    fn of(old: Option<&SessionTimeline>, new: &SessionTimeline) -> Self {
        let Some(old) = old else {
            return Self {
                rows: None,
                chat: None,
                entries: 0,
            };
        };
        let chat = |t: &SessionTimeline| t.bot_chat.as_ref().map_or(vec![], |c| c.rows.clone());
        let (old_chat, new_chat) = (chat(old), chat(new));
        let (rows, last) = shared(&old.rows, &new.rows, |row| {
            crate::transcript::message(row).map(|(entry, _)| entry)
        });
        let (chat, last_chat) = shared(&old_chat, &new_chat, |row| match row {
            BotChatRow::Person { entry, .. } | BotChatRow::Post { entry, .. } => Some(*entry),
            _ => None,
        });
        Self {
            rows,
            chat,
            entries: last.max(last_chat).map_or(0, |entry| entry + 1),
        }
    }

    fn first(&self, before: i64) -> i64 {
        self.rows.map_or(0, |shift| before + shift)
    }

    fn chat_first(&self, before: i64) -> i64 {
        self.chat.map_or(0, |shift| before + shift)
    }
}

/// Where `new` starts in `old`, and the last entry before which nothing
/// changed: none if `new` opens with a row that `old` didn't have.
fn shared<T: PartialEq>(
    old: &[T],
    new: &[T],
    entry: impl Fn(&T) -> Option<u32>,
) -> (Option<i64>, Option<u32>) {
    let Some((at, was)) = new
        .iter()
        .enumerate()
        .find_map(|(at, row)| Some((at, old.iter().position(|other| other == row)?)))
    else {
        return (None, None);
    };
    let last = if at == 0 {
        new.iter()
            .zip(&old[was..])
            .take_while(|(new, old)| new == old)
            .filter_map(|(row, _)| entry(row))
            .last()
    } else {
        None
    };
    (Some(was as i64 - at as i64), last)
}

fn prepend(t: &mut SessionTimeline, page: TimelinePage) {
    let shift = page.rows.len() as u32 - page.replaces;
    t.rows.splice(..page.replaces as usize, page.rows);
    for turn in &mut t.turns {
        for span in std::iter::once(&mut turn.rows).chain(&mut turn.working) {
            span.start += shift;
            span.end += shift;
        }
        for pin in &mut turn.pinned {
            *pin += shift;
        }
    }
    t.turns.splice(..0, page.turns);
    t.state = page.state;
    t.earlier = page.earlier;
    t.bot_chat = page.bot_chat;
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::FakeMachine;

    /// Rows keep their place by any row both timelines have, but pictures only
    /// before the first change: a rewritten reply can name the same file.
    #[test]
    fn a_timeline_read_again_shares_what_comes_before_its_first_change() {
        let shared = |old: &[(u32, &str)], new: &[(u32, &str)]| {
            super::shared(old, new, |(entry, _)| Some(*entry))
        };
        let old = [(0, "a"), (1, "b"), (2, "c")];
        assert_eq!(shared(&old, &old), (Some(0), Some(2)));
        assert_eq!(
            shared(&old, &old[1..]),
            (Some(1), Some(2)),
            "cut at the top"
        );
        assert_eq!(
            shared(&old, &[(0, "a"), (1, "new"), (2, "c")]),
            (Some(0), Some(0))
        );
        assert_eq!(
            shared(&old, &[(0, "new"), (1, "b"), (2, "c")]),
            (Some(0), None)
        );
        assert_eq!(shared(&old, &[(0, "new")]), (None, None));
    }

    /// Clearing and retyping makes a new draft, even if the text is identical.
    #[test]
    fn retyping_after_send_survives_confirmation() -> Result<(), String> {
        let machine = FakeMachine::start();
        machine.save_session("atlas", "Chart routes");
        machine.hold_prompt_answers();
        let mut app = crate::tests::phone(&machine, None);
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "flaky")?;
        app.press("id:send")?;
        app.clear("id:composer")?;
        app.type_text("id:composer", "flaky")?;
        machine.release_prompt_answers();
        app.wait_until("answer", std::time::Duration::from_secs(5), |s| {
            s.enabled("id:send").unwrap_or(false)
        })?;
        assert_eq!(machine.prompts("atlas"), 1);
        assert_eq!(app.screen().input_text("id:composer")?, Some("flaky"));
        Ok(())
    }

    #[component]
    fn FileReply() -> impl IntoElement {
        let open = Open::new(
            signal_with(Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "atlas".into(),
        );
        open.edit("Map");
        open.file_send.set(Some(Arc::new(Submission::new(
            open.draft.get(),
            vec![],
            None,
        ))));
        view()
            .child(crate::composer::extras(open))
            .child(crate::composer::composer(
                open,
                element_ref(),
                Owner::current(),
            ))
            .child(
                nsh_base::button()
                    .test_id("ack")
                    .on_press(move || open.finish_upload(true))
                    .child(text("Confirm")),
            )
    }

    /// A receipt only owns the editor until the next edit, even for identical text.
    #[test]
    fn uploaded_text_is_cleared_only_if_unedited() -> Result<(), String> {
        for replacement in [None, Some("Map"), Some("Later")] {
            let mut app = Headless::start(EngineConfig::new(Root::of::<FileReply>())).unwrap();
            app.wait_for("id:composer")?;
            if let Some(text) = replacement {
                app.clear("id:composer")?;
                app.type_text("id:composer", text)?;
            }
            app.press("id:ack")?;
            assert_eq!(
                app.screen().input_text("id:composer")?,
                Some(replacement.unwrap_or_default())
            );
        }
        Ok(())
    }

    #[component]
    fn RefusedFile() -> impl IntoElement {
        let open = Open::new(
            signal_with(Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "atlas".into(),
        );
        open.edit("Map");
        let send = Arc::new(Submission::new("Map".into(), vec![], None));
        let target = crate::saved::BoxId::Session {
            machine: "desk".into(),
            session: "atlas".into(),
        };
        target.uploading(&send).unwrap();
        target.dispatching(&send, &PromptKey::new()).unwrap();
        open.file_send.set(Some(send));
        open.finish_upload(false);
        text("Refused")
    }

    /// Rho said no to a file message, so after a restart it can go out again
    /// without asking what became of it.
    #[test]
    fn a_refused_file_message_is_an_ordinary_draft_after_a_restart() -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let drafts = dir.path().join("drafts");
        let file = drafts.clone();
        let root = Root::new::<RefusedFile>(move || crate::saved::tests::open(file.clone()));
        let mut app = Headless::start(EngineConfig::new(root)).unwrap();
        app.wait_for("text:Refused")?;
        drop(app);
        crate::saved::tests::open(drafts);
        let target = crate::saved::BoxId::Session {
            machine: "desk".into(),
            session: "atlas".into(),
        };
        assert!(!target.unconfirmed());
        assert_eq!(target.restore().0, "Map");
        Ok(())
    }

    #[test]
    fn retry_after_the_turn_ends_is_still_the_same_steer() {
        let turn = RunningTurn {
            key: None,
            index: None,
            since: std::time::UNIX_EPOCH,
            delay: None,
        };
        let image = |byte| {
            vec![Arc::new(OutgoingAttachment::Image {
                bytes: vec![byte],
                mime_type: "image/png".into(),
            })]
        };
        let first = submission("wait".into(), image(1), Some(turn), None, None);
        let retry = |text: &str, byte| {
            submission(text.into(), image(byte), None, Some(first.clone()), None)
        };
        let same = retry("wait", 1);
        assert_eq!(same.key, first.key);
        assert_eq!(same.turn, first.turn);
        assert_ne!(retry("new message", 1).key, first.key);
        let changed = retry("wait", 2);
        assert_ne!(changed.key, first.key);
        assert!(changed.turn.is_none());
    }

    #[derive(Clone, PartialEq, Props)]
    struct Lost {
        photo: bool,
    }
    #[component]
    fn LostAnswer(props: Lost) -> impl IntoElement {
        let photo = props.photo;
        let open = Open::new(
            signal_with(Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "atlas".into(),
        );
        let machine = FakeMachine::start();
        machine.save_session("atlas", "Map");
        let client = open.client.get();
        client.connect(&machine.machine("desk".into())).unwrap();
        let machine = stored(machine);
        let message = "Wait for the map";
        spawn(async move {
            open.attach().await;
            while !matches!(
                client.next_event().await,
                ClientEvent::TimelineReplaced { .. }
            ) {}
            client
                .prompt("desk", "atlas", "flaky", vec![], &PromptKey::new())
                .await
                .unwrap();
            if photo {
                open.attachments.add_photo().await;
            }
            let send = Arc::new(Submission::new(
                message.into(),
                open.attachments.snapshot(),
                None,
            ));
            client
                .steer("desk", "atlas", message, send.payload(), &send.key, None)
                .await
                .unwrap();
            // The server took it. Deliver only the lost-reply outcome to the app.
            open.retry.set(Some(send.clone()));
            open.sending.set(Some(0));
            open.draft.set(if photo { message } else { "Later" }.into());
            open.finished(&send, true, Err(ClientError::Closed));
        });
        view()
            .child(text(move || open.draft.get()))
            .child(text(move || open.error.get()))
            .child(crate::composer::extras(open))
            .child(crate::composer::composer(
                open,
                element_ref(),
                Owner::current(),
            ))
            .child(
                nsh_base::button()
                    .test_id("reopen")
                    .child(text("Reopen"))
                    .on_press(move || {
                        let client = open.client.get();
                        spawn(async move {
                            client.detach("desk", "atlas").await.unwrap();
                            open.attach().await;
                            loop {
                                let event = client.next_event().await;
                                if matches!(event, ClientEvent::TimelineReplaced { .. }) {
                                    open.apply(event);
                                    break;
                                }
                            }
                        });
                    }),
            )
            .child(text(move || {
                if open.sending.with(Option::is_none)
                    && open
                        .timeline
                        .with(|t| t.as_ref().is_some_and(|t| t.composing.waiting == [message]))
                {
                    assert_eq!(machine.with(|m| m.steer_texts("atlas")), [message]);
                    if photo {
                        assert!(open.draft.get().is_empty() && open.attachments.is_empty());
                    }
                    "Confirmed"
                } else {
                    ""
                }
            }))
    }

    /// A reply lost for good must not prepend a possibly accepted message
    /// to newer typing: Send would give the combined draft a fresh key.
    #[test]
    fn an_uncertain_steer_does_not_become_part_of_the_next_message() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::new::<LostAnswer>(|| Lost {
            photo: false,
        })))
        .unwrap();
        app.wait_for("text:Disconnected")?;
        assert!(app.screen().matches("text:Later")?);
        app.press("id:reopen")?;
        app.wait_for("text:Confirmed")?;
        assert!(app.screen().matches("text:Later")?);
        Ok(())
    }

    #[test]
    fn a_photo_awaiting_receipt_cannot_be_edited_and_sent_again() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::new::<LostAnswer>(|| Lost {
            photo: true,
        })))
        .unwrap();
        app.wait_for("text:Disconnected")?;
        app.wait_for("id:attachment")?;
        assert_eq!(app.screen().count("label:Remove attachment 1")?, 0);
        let _ = app.type_text("id:composer", "Later");
        assert!(!app.screen().matches("text:Later")?);
        app.press("id:reopen")?;
        app.wait_for("text:Confirmed")?;
        assert_eq!(app.screen().count("id:attachment")?, 0);
        Ok(())
    }

    /// A cut before Rho even lists the steer must not hide it while the
    /// phone is finding out whether the write reached Rho.
    #[test]
    fn waiting_before_rho_lists_the_steer() -> Result<(), String> {
        use std::time::{Duration, Instant};
        let machine = FakeMachine::start();
        machine.save_session("atlas", "Chart routes");
        let mut app = crate::tests::phone(&machine, None);
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "flaky")?;
        app.press("id:send")?;
        app.wait_for("label:Stop")?;
        machine.hold_prompts();
        app.type_text("id:composer", "Wait for the map")?;
        app.press("id:send")?;
        let start = Instant::now();
        while !machine.prompt_waiting() {
            assert!(start.elapsed() < Duration::from_secs(5));
            app.next_batch(Duration::from_millis(10));
        }
        app.wait_for("text:Wait for the map")?;
        assert!(machine.steer_texts("atlas").is_empty());
        machine.lose_prompt_reply();
        app.type_text("id:composer", "Later")?;
        app.wait_until("receipt", Duration::from_secs(60), |s| {
            assert_eq!(s.count("text:Wait for the map").unwrap(), 1);
            s.enabled("id:send").unwrap_or(false)
        })?;
        assert_eq!(app.screen().input_text("id:composer")?, Some("Later"));
        assert_eq!(machine.steer_texts("atlas"), ["Wait for the map"]);
        Ok(())
    }

    /// A new app sees the other device's message once. Stop gives both
    /// back in order without replacing the draft typed while it stops.
    #[test]
    fn kept_steers_after_reopening() -> Result<(), String> {
        let machine = FakeMachine::start();
        machine.save_session("atlas", "Chart routes");
        let open = || -> Result<Headless, String> {
            let mut app = crate::tests::phone(&machine, None);
            app.wait_for("label:Chart routes")?;
            app.press("label:Chart routes")?;
            app.wait_for("id:composer")?;
            Ok(app)
        };
        let mut app = open()?;
        app.type_text("id:composer", "flaky")?;
        app.press("id:send")?;
        app.wait_for("label:Stop")?;
        machine.hold_prompt_answers();
        app.type_text("id:composer", "Wait for the map")?;
        app.press("id:send")?;
        app.wait_for("text:Wait for the map")?;
        assert_eq!(app.screen().input_text("id:composer")?, Some(""));
        assert!(!app.screen().enabled("id:send")?);
        app.type_text("id:composer", "Later")?;
        assert!(!app.screen().enabled("id:send")?);
        drop(app);
        machine.release_prompt_answers();
        let mut app = open()?;
        app.wait_for("text:Wait for the map")?;
        assert_eq!(app.screen().count("text:Wait for the map")?, 1);
        assert_eq!(app.screen().input_text("id:composer")?, Some(""));
        app.type_text("id:composer", "Wait for the new route notes too.")?;
        app.press("id:send")?;
        app.wait_for("text:Wait for the new route notes too.")?;
        app.wait(std::time::Duration::from_millis(350))?;
        app.press("id:send")?;
        app.type_text("id:composer", "Later")?;
        app.wait_until(
            "draft restored",
            std::time::Duration::from_secs(5),
            |screen| {
                screen.input_text("id:composer").ok().flatten()
                    == Some("Wait for the map\nWait for the new route notes too.\n\nLater")
            },
        )?;
        Ok(())
    }

    #[component]
    fn ReusedRequest() -> impl IntoElement {
        let open = Open::new(
            signal_with(Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "work".into(),
        );
        let replace = move |title: &'static str| {
            open.apply(ClientEvent::TimelineReplaced {
                machine: "desk".into(),
                session: "work".into(),
                resume: rho_mobile_core::Resume::Reset,
                timeline: SessionTimeline {
                    rows: vec![],
                    turns: vec![],
                    state: TurnState::Idle,
                    earlier: None,
                    bot_chat: None,
                    composing: rho_mobile_core::Composing {
                        queued: None,
                        waiting: vec![],
                        handing_off: false,
                        writer: SessionWriter::Person,
                        agent: None,
                        model: None,
                        reasoning: None,
                        context: None,
                    },
                    inputs: vec![InputPrompt {
                        id: 1,
                        title: title.into(),
                        description: None,
                        for_person: true,
                        form: rho_mobile_core::InputForm::Choices {
                            choices: vec![rho_mobile_core::InputOption {
                                id: "once".into(),
                                label: "Allow once".into(),
                                kind: rho_mobile_core::OptionKind::Accept,
                            }],
                            text: None,
                            plan: false,
                        },
                    }],
                },
            })
        };
        spawn(async move { replace("First command") });
        view()
            .flex_1()
            .child(crate::cards::cards(open))
            .child(
                nsh_base::button()
                    .test_id("replay")
                    .on_press(move || {
                        spawn(async move { replace("Second command") });
                    })
                    .child(text("Replay")),
            )
            .child(text(move || format!("Replay {}", open.replay.get())))
    }

    #[test]
    fn replay_with_reused_input_id_shows_the_new_command() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<ReusedRequest>())).unwrap();
        app.wait_for("text:First command")?;
        app.press("id:replay")?;
        app.wait_for("text:Replay 2")?;
        app.wait_for("text:Second command")?;
        assert!(!app.screen().matches("text:First command")?);
        Ok(())
    }

    #[component]
    fn Recovery() -> impl IntoElement {
        let client = Arc::new(Client::new());
        let open = Open::new(
            signal_with(client.clone(), SignalEquals::Never),
            "desk".into(),
            "old".into(),
        );
        let done = signal(false);
        spawn(async move {
            let machine = FakeMachine::start_history();
            client.connect(&machine.machine("desk".into())).unwrap();
            loop {
                match client.next_event().await {
                    ClientEvent::SessionListState {
                        state: rho_mobile_core::ListState::Current,
                        ..
                    } => open.attach().await,
                    replay @ ClientEvent::TimelineReplaced { .. } => {
                        open.apply(replay.clone());
                        let before = open.timeline.get().unwrap();
                        assert!(open.writable());
                        open.apply(ClientEvent::SessionDetached {
                            machine: "desk".into(),
                            session: "old".into(),
                            reason: DetachReason::Failed {
                                message: "Unavailable".into(),
                            },
                        });
                        assert_eq!(open.timeline.get().unwrap(), before);
                        assert_eq!(open.error.get(), "Unavailable");
                        assert!(!open.writable());
                        assert!(matches!(
                            open.answer(1, InputReply::Decline).await,
                            Err(ClientError::NotAttached { .. })
                        ));
                        open.apply(replay);
                        assert!(open.error.get().is_empty());
                        assert!(open.writable());
                        done.set(true);
                        break;
                    }
                    _ => (),
                }
            }
        });
        text(move || if done.get() { "Recovered" } else { "Opening" })
    }

    #[test]
    fn detach_keeps_history_read_only_until_reattached() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Recovery>())).unwrap();
        app.wait_for("text:Recovered")
    }
}
