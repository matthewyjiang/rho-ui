use nsh_core::prelude::*;
use rho_mobile_core::{
    Client, ClientError, ClientEvent, DetachReason, InputPrompt, InputReply, Messaging, PromptKey,
    RunningTurn, SessionTimeline, SessionWriter, TimelinePage, TurnState,
};
use std::sync::Arc;

type Submission = (String, PromptKey, Option<RunningTurn>);

fn submission(text: &str, turn: Option<RunningTurn>, retry: Option<Submission>) -> Submission {
    // A prompt and a steer with the same key are unrelated to Rho.
    retry
        .filter(|(last, ..)| last == text)
        .unwrap_or_else(|| (text.to_owned(), PromptKey::new(), turn))
}

#[derive(Clone, Copy, PartialEq)]
pub struct Open {
    pub timeline: Signal<Option<SessionTimeline>>,
    pub draft: Signal<String>,
    pub messaging: Signal<Messaging>,
    pub settings: Signal<Option<rho_mobile_core::SessionSettings>>,
    pub replay: Signal<u64>,
    pub surfaces: Signal<std::collections::HashMap<String, String>>,
    pub inputs: Signal<Vec<InputPrompt>>,
    pub error: Signal<String>,
    pub busy: Signal<bool>,
    detached: Signal<bool>,
    pub arrivals: Signal<crate::transcript::Arrivals>,
    pub first: Signal<i64>,
    pub chat_first: Signal<i64>,
    pub details: Signal<bool>,
    client: Signal<Arc<Client>>,
    pub(crate) target: Signal<(String, String)>,
    retry: Signal<Option<Submission>>,
}

impl Open {
    pub fn new(client: Signal<Arc<Client>>, machine: String, id: String) -> Self {
        Self {
            client,
            target: signal((machine, id)),
            timeline: signal(None),
            draft: signal(String::new()),
            messaging: signal(Messaging::Unknown),
            settings: signal(None),
            replay: signal(0),
            surfaces: signal(Default::default()),
            inputs: signal(Vec::new()),
            error: signal(String::new()),
            busy: signal(false),
            detached: signal(false),
            arrivals: signal_with(Default::default(), SignalEquals::Never),
            first: signal(0),
            chat_first: signal(0),
            details: signal(false),
            retry: signal(None),
        }
    }
    pub(crate) fn matches(self, machine: &str, id: &str) -> bool {
        self.target.with(|(m, i)| m == machine && i == id)
    }
    pub(crate) async fn attach(self) {
        let (m, id) = self.target.get();
        if let Err(e) = self.client.get().attach(&m, &id).await {
            self.failed(e);
        }
    }
    pub(crate) async fn close(self) {
        let (m, id) = self.target.get();
        self.client.get().end_follow(&m, &id).await;
        self.settings.set(None);
        self.messaging.set(Messaging::Unknown);
        self.timeline.set(None);
        self.inputs.set(Vec::new());
    }
    pub(crate) fn earlier(self) {
        if self.detached.get() {
            return;
        }
        let Some(key) = self.timeline.with(|t| t.as_ref()?.earlier) else {
            return;
        };
        spawn(async move {
            let (m, id) = self.target.get();
            if let Err(e) = self.client.get().load_earlier(&m, &id, key).await
                && e != ClientError::HistoryMoved
            {
                self.failed(e);
            }
        });
    }
    pub(crate) async fn answer(self, input: u64, reply: InputReply) -> Result<(), ClientError> {
        let (m, id) = self.target.get();
        if self.detached.get() {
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
    pub(crate) fn writable(self) -> bool {
        self.messaging.get() == Messaging::Direct
            && !self.detached.get()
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
    fn failed(self, error: ClientError) {
        self.error.set(match error {
            ClientError::NotConnected { .. } | ClientError::Closed => "Disconnected".into(),
            ClientError::NotAttached { .. } => "Session unavailable".into(),
            other => other.to_string(),
        });
    }
    pub(crate) fn submit(self) {
        if self.busy.get() || !self.writable() {
            return;
        }
        let (m, id) = self.target.get();
        let client = self.client.get();
        let text = self.draft.get();
        let stop = text.trim().is_empty();
        let turn = self.timeline.with(|t| match &t.as_ref()?.state {
            TurnState::Running { turn } | TurnState::NeedsYou { turn } => Some(turn.clone()),
            _ => None,
        });
        self.busy.set(true);
        self.error.set(String::new());
        spawn(async move {
            let result = if stop {
                client.stop(&m, &id, turn).await
            } else {
                let send = submission(&text, turn, self.retry.get());
                self.retry.set(Some(send.clone()));
                let (_, key, steer) = send;
                if let Some(turn) = steer {
                    let result = client.steer(&m, &id, &text, vec![], &key, turn.key).await;
                    if matches!(result, Err(ClientError::Busy { .. })) {
                        // No turn took it. Leave the draft for a fresh send.
                        self.retry.set(None);
                    }
                    result
                } else {
                    client.prompt(&m, &id, &text, vec![], &key).await
                }
            };
            self.busy.set(false);
            match result {
                Err(error) => self.failed(error),
                Ok(()) if !stop => {
                    self.retry.set(None);
                    if self.draft.get() == text {
                        self.draft.set(String::new());
                    }
                }
                Ok(()) => (),
            }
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
                self.detached.set(false);
                self.error.set(String::new());
                self.first.set(0);
                self.chat_first.set(0);
                self.arrivals.update(|a| a.pending.clear());
                // The daemon can reuse input IDs after a restart.
                self.replay.update(|n| *n += 1);
                self.inputs.set(timeline.inputs.clone());
                self.timeline.set(Some(timeline));
            }
            SessionDetached { reason, .. } => {
                self.settings.set(None);
                self.detached.set(true);
                self.inputs.set(Vec::new());
                self.error.set(match reason {
                    DetachReason::Deleted => "Session deleted".into(),
                    DetachReason::Failed { message } => message,
                });
            }
            SurfaceChanged { surface, .. } => self.surfaces.update(|calls| {
                if let Some(call) = surface.call {
                    calls.insert(surface.id, call);
                } else {
                    calls.remove(&surface.id);
                }
            }),
            InputAsked { input, .. } => self.inputs.update(|inputs| inputs.push(input)),
            InputResolved { input, .. } => self
                .inputs
                .update(|inputs| inputs.retain(|i| i.id != input)),
            _ => self.timeline.update(|t| {
                let Some(t) = t else { return };
                match event {
                    TimelineChanged { change, .. } => {
                        self.arrivals.update(|a| a.changed(t, &change));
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

    #[test]
    fn retry_after_the_turn_ends_is_still_the_same_steer() {
        let turn = RunningTurn {
            key: None,
            index: None,
            since: std::time::UNIX_EPOCH,
            delay: None,
        };
        let first = submission("wait", Some(turn), None);
        assert_eq!(submission("wait", None, Some(first.clone())), first);
        let (_, key, turn) = submission("new message", None, Some(first.clone()));
        assert_ne!(key, first.1);
        assert!(turn.is_none());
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
