//! `Daemon` against the scripted fake daemon: rho-protocol's real server
//! side over a real Unix socket, without a model. The client side runs on
//! smol's executor, not Tokio, as it runs on GPUI's in the app.

use std::{path::Path, pin::pin, time::Duration};

use futures::FutureExt;
use rho_ui_core::{
    agent_settings::{SettingChange, SettingKey, SettingValue},
    fake_daemon::{
        surface::{FORM_SURFACE, REFUSED_EVENT},
        tree_start, tree_turn, AgentMethods, Answers, BotMethods, Delivered, DeviceMethods,
        FakeDaemon, JobLists, MeshMethods, NextHandoff, Pose, PullRequestMethods, ReportMethod,
        Script, SessionLists, Started, TreeChange, TuiJob, BROWSE_URL, HANDOFF_SUMMARY, KEY_AUTH,
        LOGIN_AUTH, LOGIN_URL, OTHER_KEY_AUTH, TUI_SESSION,
    },
    link_machines,
    surface::{Node, SurfaceStore},
    AgentError, AgentSettings, Answer, Answered, Attachment, AuthStatus, BackgroundKind,
    BackgroundStatus, BackgroundWork, BotChannelChange, BrowserFrameParams, BrowserState,
    BrowserWatch, BrowserWatched, Checkout, ChoiceKind, Choices, Continuity, Daemon, DaemonEnding,
    DaemonError, DaemonEvent, DaemonEvents, DaemonTarget, Detached, DeviceError,
    DevicePushRegisterParams, Entry, Form, Grant, GrantChange, HandoffState, Image, ImageFormat,
    Job, JobActivity, JobFeed, Jobs, LinkSide, LoginOutcome, MeshError, ModelRef, NewSessionMark,
    OpenWith, OptionChange, Origin, PermissionMode, Prompt, PromptKey, PullRequestError,
    PullRequestId, PushEnvironment, PushError, ReasoningLevel, ReportError, RestartCost,
    RewoundConversation, RhoNotice, RunState, Runtime, Session, SessionCompactionReport,
    SessionContextReport, SessionHooksReport, SessionId, SessionListing, SessionMark,
    SessionSummary, StartedMode, StartedSessionChange, StartedSessionDefaults, SurfaceActionError,
    ToolStatus, TreeError, TreeNodeId, Unsteered, VersionFix, WorktreeVerdict,
    MAX_PROMPT_ATTACHMENT_BYTES,
};
use rho_ui_core::{DaemonIdentity, LinkState};
use smol::block_on;

#[path = "daemon/limits.rs"]
mod limits;
#[path = "daemon/provider_change.rs"]
mod provider_change;
mod support;
#[path = "daemon/uploads.rs"]
mod uploads;
use support::{poll_until, within, WAIT};

async fn connect(fake: &FakeDaemon) -> (Daemon, DaemonEvents) {
    Daemon::connect(fake.target())
        .await
        .expect("the fake daemon answers the handshake")
}

/// Two machines linked already aren't linked again, nor one machine with
/// itself, which would give a new link's grant: whatever the page last
/// read of them.
#[test]
fn linking_linked_machines_again_keeps_their_grants() {
    let linking = || Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    };
    let (workstation, mac) = (FakeDaemon::start(linking()), FakeDaemon::start(linking()));
    workstation.link_with(&mac);
    block_on(async {
        let (from, _from_events) = connect(&workstation).await;
        let (to, _to_events) = connect(&mac).await;
        let narrow = Grant {
            sessions: false,
            ..Grant::default()
        };
        let peer = to.links().await.expect("mac lists its links").remove(0);
        let off = GrantChange {
            sessions: Some(false),
            ..GrantChange::default()
        };
        to.change_grant(&peer, &off).await.expect("mac keeps it");
        let again = link_machines(&from, &to).await.expect_err("linked already");
        assert_eq!(
            (again.side, again.error),
            (LinkSide::To, MeshError::AlreadyLinked)
        );
        assert_eq!(mac.grant_to(&workstation), Some(narrow));
        let (again_to, _events) = connect(&mac).await;
        let itself = link_machines(&to, &again_to)
            .await
            .expect_err("one machine");
        assert_eq!(itself.error, MeshError::SameMachine);
    });
}

/// A link one machine still keeps after the other unlinked it, as while
/// they were apart, counts: linking again would reset what it allows.
#[test]
fn a_half_kept_link_counts_as_linked() {
    let linking = || Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    };
    let (workstation, mac) = (FakeDaemon::start(linking()), FakeDaemon::start(linking()));
    let mac_is = DaemonIdentity::new(mac.daemon_id(), mac.machine_name());
    let online = LinkState::Online {
        since: 0,
        rtt_ms: None,
    };
    workstation.set_links(vec![(mac_is, online)]);
    block_on(async {
        let (from, _from_events) = connect(&workstation).await;
        let (to, _to_events) = connect(&mac).await;
        let again = link_machines(&from, &to).await.expect_err("half linked");
        assert_eq!(
            (again.side, again.error),
            (LinkSide::From, MeshError::AlreadyLinked)
        );
        assert_eq!(mac.grant_to(&workstation), None, "nothing linked");
    });
}

/// The next event, failing the test instead of hanging.
async fn next(events: &mut DaemonEvents) -> DaemonEvent {
    within(WAIT, "the next event", events.recv())
        .await
        .expect("the event stream is open")
}

/// Applies `session`'s events until `done` holds.
async fn until(events: &mut DaemonEvents, session: &mut Session, done: impl Fn(&Session) -> bool) {
    while !done(session) {
        match next(events).await {
            // Routed by session, as the app does; these tests follow one.
            DaemonEvent::Update {
                session: id,
                update,
            } => {
                if id == *session.id() {
                    session.apply(update);
                }
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
}

/// Applies changes to the agent settings until `done` holds.
async fn settings_until(
    events: &mut DaemonEvents,
    settings: &mut AgentSettings,
    done: impl Fn(&AgentSettings) -> bool,
) {
    while !done(settings) {
        match next(events).await {
            DaemonEvent::AgentSettingsChanged(changed) => settings.apply(changed),
            other => panic!("unexpected event: {other:?}"),
        }
    }
}

/// rho's settings follow every write, this app's and a hand edit's, and a
/// write is refused as a conflict only when someone else wrote since its
/// read: this app's own second write, sent before it heard of its first,
/// lands. A change the values don't carry still moves the revision a
/// write is good at.
#[test]
fn agent_settings_follow_writes_and_refuse_stale_ones() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut settings = daemon
            .agent_settings()
            .await
            .expect("the fake describes its settings");
        let compact = SettingKey::new("general.auto_compact");
        assert_eq!(settings.value(&compact), Some(&SettingValue::Bool(true)));
        assert!(!settings.is_set(&compact), "at its default");

        let read = settings.revision().clone();
        let off = SettingChange::Set {
            key: compact.clone(),
            value: SettingValue::Bool(false),
        };
        daemon
            .set_agent_settings(read.clone(), vec![off])
            .await
            .expect("a write against the current revision lands");
        assert_eq!(
            fake.agent_setting(compact.as_str()),
            Some(SettingValue::Bool(false))
        );
        let shell = SettingKey::new("tools.shell");
        let zsh = SettingChange::Set {
            key: shell.clone(),
            value: SettingValue::Text("zsh".to_owned()),
        };
        daemon
            .set_agent_settings(read, vec![zsh])
            .await
            .expect("only this app wrote since its read");
        settings_until(&mut events, &mut settings, |settings| {
            settings.value(&shell) == Some(&SettingValue::Text("zsh".to_owned()))
        })
        .await;
        assert_eq!(settings.value(&compact), Some(&SettingValue::Bool(false)));
        assert!(settings.is_set(&compact), "the file sets it now");

        // A hand edit reaches this client, and makes a write against the
        // revision before it a conflict.
        let before_edit = settings.revision().clone();
        fake.edit_agent_setting("tools.shell", SettingValue::Text("fish".to_owned()));
        settings_until(&mut events, &mut settings, |settings| {
            settings.value(&shell) == Some(&SettingValue::Text("fish".to_owned()))
        })
        .await;
        let reset = SettingChange::Reset {
            key: compact.clone(),
        };
        let stale = daemon
            .set_agent_settings(before_edit, vec![reset.clone()])
            .await;
        assert!(matches!(stale, Err(DaemonError::Conflict(_))), "{stale:?}");
        assert_eq!(
            fake.agent_setting(compact.as_str()),
            Some(SettingValue::Bool(false)),
            "a refused write changes nothing"
        );

        daemon
            .set_agent_settings(settings.revision().clone(), vec![reset])
            .await
            .expect("a write against the edited revision lands");
        settings_until(&mut events, &mut settings, |settings| {
            !settings.is_set(&compact)
        })
        .await;
        assert_eq!(
            settings.value(&compact),
            Some(&SettingValue::Bool(true)),
            "its default"
        );

        let before_auth = settings.revision().clone();
        fake.move_agent_settings_revision();
        settings_until(&mut events, &mut settings, |settings| {
            *settings.revision() != before_auth
        })
        .await;
        let off = SettingChange::Set {
            key: compact.clone(),
            value: SettingValue::Bool(false),
        };
        daemon
            .set_agent_settings(settings.revision().clone(), vec![off])
            .await
            .expect("a write at the moved revision lands");
    });
}

/// Opens a new session and follows it.
async fn new_session(daemon: &Daemon) -> Session {
    let setup = daemon
        .new_session(
            Path::new("/w/a"),
            &[],
            Checkout::Local,
            OpenWith::on(Runtime::Rho),
        )
        .await
        .expect("the fake opens a session");
    let mut session = Session::from_setup(setup);
    let attached = daemon.attach(session.id(), None).await;
    session.attached(attached.expect("the fake attaches to a session it opened"));
    session
}

fn last_reply(session: &Session) -> &str {
    match session.entries().last() {
        Some(Entry::Agent(reply)) => reply.text(),
        other => panic!("the transcript ends in {other:?}"),
    }
}

/// The next event that isn't a session's.
async fn next_login(events: &mut DaemonEvents) -> DaemonEvent {
    loop {
        match next(events).await {
            DaemonEvent::Update { .. } => {}
            other => return other,
        }
    }
}

/// A session whose model has no credentials still opens, signed out, and
/// a login started through the daemon reaches this client: its prompt,
/// then how it ended, whether approved or cancelled.
#[test]
fn a_signed_out_session_opens_and_a_login_is_relayed() {
    let fake = FakeDaemon::start(Script {
        signed_out: true,
        ..Script::default()
    });
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let session = new_session(&daemon).await;
        assert_eq!(session.auth(), Some(KEY_AUTH));

        // The fake is this machine's, so the login opens the browser: no
        // code to enter.
        let cancelled = daemon.login(LOGIN_AUTH).await.expect("a login starts");
        match next_login(&mut events).await {
            DaemonEvent::LoginPrompt { login, prompt } => {
                assert_eq!(
                    (login, prompt.url, prompt.user_code),
                    (cancelled.clone(), LOGIN_URL.to_owned(), None)
                );
            }
            other => panic!("expected the login's prompt, got {other:?}"),
        }
        daemon
            .cancel_login(&cancelled)
            .await
            .expect("the login stops");
        match next_login(&mut events).await {
            DaemonEvent::LoginFinished { login, outcome, .. } => {
                assert_eq!((login, outcome), (cancelled, LoginOutcome::Cancelled));
            }
            other => panic!("expected the login to end, got {other:?}"),
        }

        let approved = daemon
            .login(LOGIN_AUTH)
            .await
            .expect("a second login starts");
        assert!(matches!(
            next_login(&mut events).await,
            DaemonEvent::LoginPrompt { .. }
        ));
        fake.approve_login();
        match next_login(&mut events).await {
            DaemonEvent::LoginFinished { login, outcome, .. } => {
                assert_eq!((login, outcome), (approved, LoginOutcome::Succeeded));
            }
            other => panic!("expected the login to end, got {other:?}"),
        }
        let signed_in: Vec<_> = daemon
            .auths()
            .await
            .expect("the fake lists its profiles")
            .into_iter()
            .map(|auth| (auth.auth, auth.status))
            .collect();
        assert_eq!(
            signed_in,
            [
                (KEY_AUTH.to_owned(), AuthStatus::SignedOut),
                (LOGIN_AUTH.to_owned(), AuthStatus::SignedIn),
                (OTHER_KEY_AUTH.to_owned(), AuthStatus::SignedOut)
            ]
        );
    });
}

#[test]
fn a_prompt_runs_a_turn_through_an_approval() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        assert_eq!(daemon.info().skew(), None, "the fake is this build");

        let mut session = new_session(&daemon).await;
        assert_eq!(session.commands()[0].name(), "compact");

        daemon
            .prompt(session.id(), &"list files".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| !s.inputs().is_empty()).await;
        until(&mut events, &mut session, |s| {
            s.state() == &RunState::NeedsAction
        })
        .await;
        let request = session.inputs()[0].clone();
        assert_eq!(request.title(), "Run `ls`?");
        let Form::Choices { choices, .. } = request.form() else {
            panic!("an approval is answered by choosing");
        };
        assert_eq!(choices[0].id(), "allow-once");
        assert_eq!(choices[0].kind(), ChoiceKind::Accept);
        let allow = choices[0].answer("");
        let first = daemon.answer(session.id(), request.id(), &allow).await;
        assert_eq!(first, Ok(Answered::Taken));
        // A second answer finds the request closed: not an error, but it
        // says the answer went nowhere.
        let second = daemon.answer(session.id(), request.id(), &allow).await;
        assert_eq!(second, Ok(Answered::NotOpen));

        until(&mut events, &mut session, |s| !s.state().is_busy()).await;
        assert!(session.inputs().is_empty(), "the daemon closed the request");
        assert_eq!(last_reply(&session), "you chose allow_once");
        assert_eq!(session.state(), &RunState::Idle);
        let usage = session.usage().unwrap();
        assert_eq!((usage.used(), usage.size()), (2500, Some(10_000)));
        assert_eq!(usage.cost_usd(), Some(0.01));
    });
}

/// A session's browser follows its `browser` events and comes back with
/// the next attach. A watch of its tab gets frames past the event stream,
/// even those read before the watch's answer, in order and no more than
/// the acks allow, until it is dropped, which ends it on the daemon; a tab
/// the browser doesn't list is refused.
#[test]
fn a_sessions_browser_streams_a_tab_paced_by_acks() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        assert_eq!(session.browser(), None, "no browser call came yet");
        daemon
            .prompt(session.id(), &"browse".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| {
            s.browser()
                .is_some_and(|b| b.state == BrowserState::Running)
        })
        .await;
        let browser = session.browser().unwrap().clone();
        assert_eq!(browser.current.as_deref(), Some("tab-1"));
        assert_eq!(browser.tabs[0].url, BROWSE_URL);
        until(&mut events, &mut session, |s| !s.state().is_busy()).await;

        // Another client's attach replays it.
        let (other, mut other_events) = connect(&fake).await;
        let mut again = Session::new(session.id().clone());
        again.attached(other.attach(session.id(), None).await.unwrap());
        until(&mut other_events, &mut again, |s| !s.is_replaying()).await;
        assert_eq!(again.browser(), Some(&browser));

        // From here frames are all the events: drain them as the app does.
        smol::spawn(async move { while events.recv().await.is_some() {} }).detach();
        let refused = daemon.watch_browser(session.id(), "tab-9", 640, 400).await;
        assert!(
            matches!(refused, Err(DaemonError::Refused(_))),
            "{refused:?}"
        );
        let mut watch = daemon
            .watch_browser(session.id(), "tab-1", 640, 400)
            .await
            .unwrap();
        assert_eq!(
            (watch.viewport().width, watch.viewport().height),
            (1280, 800)
        );
        let first = next_frame(&mut watch).await;
        assert_eq!((first.seq, first.mime.as_str()), (1, "image/jpeg"));
        // One more goes ahead of the acks, then none until an ack.
        assert_eq!(fake.draw_browser(session.id(), "tab-1"), 1);
        assert_eq!(fake.draw_browser(session.id(), "tab-1"), 0);
        assert_eq!(next_frame(&mut watch).await.seq, 2);
        daemon.ack_browser_frame(watch.id(), 2).await.unwrap();
        assert_eq!(fake.draw_browser(session.id(), "tab-1"), 1);
        assert_eq!(next_frame(&mut watch).await.seq, 3);

        // Dropped, the watch ends on the daemon.
        drop(watch);
        poll_until(WAIT, "the watch's end", || !fake.browser_watches()[0].open).await;
        let seen = &fake.browser_watches()[0];
        assert_eq!(
            (seen.max_width, seen.max_height, seen.open),
            (640, 400, false)
        );
    });
}

/// `watch`'s next frame, past any cursor.
async fn next_frame(watch: &mut BrowserWatch) -> BrowserFrameParams {
    loop {
        if let BrowserWatched::Frame(frame) = watch.next().await.expect("the watch runs") {
            return frame;
        }
    }
}

/// A person's input goes to the tab in the order sent, without waiting for
/// each answer, once they take the browser over: while the agent drives,
/// the daemon refuses it, and the input is dropped without a word.
#[test]
fn a_persons_browser_input_keeps_its_order_once_they_drive() {
    use rho_ui_core::{fake_daemon::BrowserCall, BrowserDriver, BrowserInput};
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        daemon
            .prompt(session.id(), &"browse".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| {
            s.browser()
                .is_some_and(|b| b.state == BrowserState::Running)
        })
        .await;
        let text = |text: &str| BrowserInput::Text { text: text.into() };
        let (inputs, mut refusals) = daemon.browser_inputs(session.id(), "tab-1");
        inputs.send(text("ignored"));
        // Refused before the take-over, as the agent still drives.
        poll_until(WAIT, "the input while the agent drives", || {
            fake.browser_calls().len() == 1
        })
        .await;
        daemon.take_over_browser(session.id(), None).await.unwrap();
        until(&mut events, &mut session, |s| {
            s.browser().is_some_and(|b| b.driver == BrowserDriver::User)
        })
        .await;
        for n in 0..20 {
            inputs.send(text(&n.to_string()));
        }
        inputs.send(text("last"));
        poll_until(WAIT, "every input", || fake.browser_calls().len() == 23).await;
        let sent: Vec<String> = fake
            .browser_calls()
            .into_iter()
            .filter_map(|call| match call {
                BrowserCall::Input(_, BrowserInput::Text { text }) => Some(text),
                _ => None,
            })
            .collect();
        let mut expected = vec!["ignored".to_owned()];
        expected.extend((0..20).map(|n| n.to_string()));
        expected.push("last".to_owned());
        assert_eq!(sent, expected);
        assert!(
            refusals.next_refusal().now_or_never().is_none(),
            "the agent's refusal is no refusal to show"
        );
    });
}

/// A question with a timeout shows its fallback until a client holds it;
/// held, it waits for the questionnaire's answer.
#[test]
fn a_held_question_waits_for_its_answers() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        daemon
            .prompt(
                session.id(),
                &"questions timeout".into(),
                &PromptKey::generate(),
            )
            .await
            .unwrap();
        until(&mut events, &mut session, |s| !s.inputs().is_empty()).await;
        let request = session.inputs()[0].clone();
        let Form::Questions(questions) = request.form() else {
            panic!("a question is a questionnaire");
        };
        assert_eq!(questions.questions.len(), 2);
        let timeout = request.timeout().expect("the question times out");
        assert_eq!(timeout.fallback(), "Rust");

        daemon.hold(session.id(), request.id()).await.unwrap();
        until(&mut events, &mut session, |s| {
            s.inputs()
                .first()
                .is_some_and(|open| open.timeout().is_none())
        })
        .await;
        assert_eq!(fake.session_holds(), 1);

        let answers = Answer::questions(
            [
                ("lang".to_owned(), vec!["Zig".to_owned()]),
                (
                    "checks".to_owned(),
                    vec!["fmt".to_owned(), "test".to_owned()],
                ),
            ]
            .into(),
        );
        daemon
            .answer(session.id(), request.id(), &answers)
            .await
            .unwrap();
        until(&mut events, &mut session, |s| !s.state().is_busy()).await;
        assert_eq!(
            last_reply(&session),
            "you answered checks=fmt,test; lang=Zig"
        );
        // Holding a request that closed is no error.
        daemon.hold(session.id(), request.id()).await.unwrap();
    });
}

/// A session asked for a new worktree works in it, and takes another
/// session's settings, as a draft's worktree session takes the draft's.
#[test]
fn a_session_takes_another_sessions_settings() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let draft = new_session(&daemon).await;
        let planned = daemon
            .set_option(
                draft.id(),
                OptionChange::PermissionMode(PermissionMode::Plan),
            )
            .await
            .expect("the fake takes plan mode");
        let setup = daemon
            .new_session(
                Path::new("/w/a"),
                &[],
                Checkout::NewWorktree,
                OpenWith::on(Runtime::Rho),
            )
            .await
            .expect("the fake opens a session");
        let worktree = setup
            .worktree()
            .cloned()
            .expect("the setup names its worktree");
        let other = Session::from_setup(setup);
        assert!(worktree.branch().starts_with("rho/a-"));
        let attached = daemon
            .attach(other.id(), None)
            .await
            .expect("the fake attaches");
        assert_eq!(
            attached.workspace(),
            worktree.path(),
            "it works in its worktree"
        );
        let initial = other.options().expect("a new session has options").clone();
        assert_ne!(
            initial.permission_mode().map(Choices::current),
            planned.permission_mode().map(Choices::current)
        );
        let matched = daemon
            .match_options(other.id(), &planned, initial)
            .await
            .expect("the fake takes the settings");
        assert_eq!(matched, planned);
    });
}

/// What a person chose for the sessions a session starts reaches the
/// session as the daemon reports it, on each change and in a later
/// client's replay, and copies whole to another session, a part not chosen
/// too, sending only what differs; `None` clears a part, and a mode the
/// daemon reports as unknown keeps the model it sent.
#[test]
fn a_session_follows_the_choice_for_the_sessions_it_starts() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        let unchosen = StartedSessionDefaults::default();
        until(&mut events, &mut session, |s| {
            s.started_session_defaults() == Some(&unchosen)
        })
        .await;

        let large = ModelRef::new("fake", "large");
        for change in [
            StartedSessionChange::PermissionMode(Some(PermissionMode::Plan)),
            StartedSessionChange::Model {
                runtime: Runtime::Rho,
                model: Some(large.clone()),
            },
            StartedSessionChange::Reasoning(Some(ReasoningLevel::High)),
        ] {
            daemon
                .set_started_session_default(session.id(), change)
                .await
                .expect("the fake takes the choice");
        }
        let chosen = StartedSessionDefaults::new(
            StartedMode::Chosen(PermissionMode::Plan),
            Some(large.clone()),
        )
        .at(ReasoningLevel::High);
        until(&mut events, &mut session, |s| {
            s.started_session_defaults() == Some(&chosen)
        })
        .await;

        let (other, mut other_events) = connect(&fake).await;
        let mut replayed = Session::new(session.id().clone());
        replayed.attached(other.attach(replayed.id(), None).await.unwrap());
        until(&mut other_events, &mut replayed, |s| !s.is_replaying()).await;
        assert_eq!(replayed.started_session_defaults(), Some(&chosen));

        // As a draft's choice goes to the session it opens elsewhere.
        let mut matched = new_session(&daemon).await;
        daemon
            .match_started_session_defaults(matched.id(), &unchosen, &chosen)
            .await
            .expect("the fake takes each part");
        until(&mut events, &mut matched, |s| {
            s.started_session_defaults() == Some(&chosen)
        })
        .await;
        daemon
            .match_started_session_defaults(matched.id(), &chosen, &unchosen)
            .await
            .expect("the fake clears each part");
        until(&mut events, &mut matched, |s| {
            s.started_session_defaults() == Some(&unchosen)
        })
        .await;
        // This daemon refuses any such change on Claude Code.
        fake.run_on_claude(matched.id().as_str());
        daemon
            .match_started_session_defaults(matched.id(), &chosen, &chosen)
            .await
            .expect("nothing differs, so nothing is sent");

        for change in [
            StartedSessionChange::PermissionMode(None),
            StartedSessionChange::Model {
                runtime: Runtime::Rho,
                model: None,
            },
            StartedSessionChange::Reasoning(None),
        ] {
            daemon
                .set_started_session_default(session.id(), change)
                .await
                .expect("the fake clears the choice");
        }
        until(&mut events, &mut session, |s| {
            s.started_session_defaults() == Some(&unchosen)
        })
        .await;

        let saved = SessionId::from("s1");
        fake.save_unknown_started_mode(&saved);
        let mut unknown = Session::new(saved);
        unknown.attached(daemon.attach(unknown.id(), None).await.unwrap());
        until(&mut events, &mut unknown, |s| !s.is_replaying()).await;
        assert_eq!(
            unknown.started_session_defaults(),
            Some(&StartedSessionDefaults::new(
                StartedMode::Unknown,
                Some(large)
            ))
        );
    });
}

#[test]
fn cancel_withdraws_the_approval_and_ends_the_turn() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        daemon
            .prompt(session.id(), &"list files".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| !s.inputs().is_empty()).await;

        daemon.cancel(session.id(), None).await.unwrap();

        until(&mut events, &mut session, |s| !s.state().is_busy()).await;
        assert_eq!(session.state(), &RunState::Cancelled);
        assert_eq!(session.inputs(), []);
    });
}

/// A worktree's report names the session it was added for, which the
/// prune's own answer leaves out, and none for a job the daemon no longer
/// lists.
#[test]
fn checked_worktrees_name_their_sessions() {
    let fake = FakeDaemon::start(Script::default());
    fake.add_session_worktree(Some("s1"), "rho/one", WorktreeVerdict::Dirty);
    fake.add_session_worktree(None, "rho/gone", WorktreeVerdict::Dirty);
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let sessions: Vec<_> = daemon
            .check_worktrees()
            .await
            .unwrap()
            .into_iter()
            .map(|worktree| (worktree.worktree.branch, worktree.session))
            .collect();
        assert_eq!(
            sessions,
            [
                ("rho/gone".to_owned(), None),
                ("rho/one".to_owned(), Some(SessionId::from("s1"))),
            ]
        );
    });
}

/// A daemon from before pull requests reads as one that serves none, not
/// as a failure to retry, and text that names no pull request as the
/// daemon's reason, for a person; a link the daemon takes names its pull
/// request and comes back in the session's links.
#[test]
fn pull_request_refusals_read_as_what_they_are() {
    let older = FakeDaemon::start(Script {
        pull_requests: PullRequestMethods::Unserved,
        ..Script::default()
    });
    let served = FakeDaemon::start(Script::default());
    let s1 = SessionId::from("s1");
    let widgets = PullRequestId::new("github.com", "acme", "widgets", 12);
    block_on(async {
        let (daemon, _events) = connect(&older).await;
        let unserved = daemon.list_pull_requests(&[SessionId::from("s1")]).await;
        assert_eq!(unserved, Err(PullRequestError::Unserved));

        let (daemon, _events) = connect(&served).await;
        let refused = daemon.link_pull_request(&s1, "widgets").await;
        assert!(
            matches!(refused, Err(PullRequestError::Invalid(_))),
            "{refused:?}"
        );
        let linked = daemon
            .link_pull_request(&s1, "acme/widgets#12")
            .await
            .expect("the daemon links acme/widgets#12");
        let links: Vec<_> = linked
            .pull_requests
            .linked
            .iter()
            .map(|link| &link.id)
            .collect();
        assert_eq!((&linked.pull_request, links), (&widgets, vec![&widgets]));
    });
}

/// A daemon from before paired devices reads as one that serves none, and
/// a machine without a bridge as such, with the daemon's word on what to
/// run, for every device call.
#[test]
fn device_refusals_read_as_what_they_are() {
    let refusals = |methods: DeviceMethods| {
        let fake = FakeDaemon::start(Script {
            devices: methods,
            ..Script::default()
        });
        block_on(async {
            let (daemon, _events) = connect(&fake).await;
            [
                daemon.devices().await.expect_err("no list"),
                daemon.pair_device().await.expect_err("no pairing"),
                daemon.revoke_device("phone").await.expect_err("no revoke"),
            ]
        })
    };
    assert_eq!(
        refusals(DeviceMethods::Missing),
        [const { DeviceError::Unserved }; 3]
    );
    for refusal in refusals(DeviceMethods::Served) {
        assert!(
            matches!(&refusal, DeviceError::NoBridge(message) if !message.is_empty()),
            "no bridge, not {refusal:?}"
        );
    }
}

/// The hello says whether the machine sends push. Off the bridge, as over
/// the daemon's socket, push is refused as the connection's being no
/// device's, whether or not push is set up; a daemon from before paired
/// devices reads as one from before push.
#[test]
fn push_is_as_the_hello_says_and_refused_off_the_bridge() {
    let registration = DevicePushRegisterParams::new(
        "0a1b2c3d",
        PushEnvironment::Sandbox,
        "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA",
    );
    for (methods, sends, refused) in [
        (DeviceMethods::Served, true, PushError::NotABridgeDevice),
        (DeviceMethods::NoPush, false, PushError::NotABridgeDevice),
        (DeviceMethods::Missing, false, PushError::Unserved),
    ] {
        let fake = FakeDaemon::start(Script {
            devices: methods,
            ..Script::default()
        });
        block_on(async {
            let (daemon, _events) = connect(&fake).await;
            assert_eq!(daemon.info().sends_push(), sends, "{methods:?}");
            assert_eq!(
                daemon.register_push(&registration).await,
                Err(refused.clone()),
                "{methods:?}"
            );
            assert_eq!(daemon.unregister_push().await, Err(refused), "{methods:?}");
        });
    }
}

/// Each agent refusal reads as what it is, so Settings → Agents can say
/// it plainly: text that defines no valid agent, a file changed since it
/// was read, an agent without a file, and an override rho won't clear;
/// and a daemon from before agents as one that lists none.
#[test]
fn agent_refusals_read_as_what_they_are() {
    let older = FakeDaemon::start(Script {
        agents: AgentMethods::Missing,
        ..Script::default()
    });
    let listed = block_on(async { connect(&older).await.0.agents(None).await });
    assert_eq!(listed, Ok(None), "a daemon from before agents lists none");

    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let read = daemon.agent_file("reviewer", None).await.expect("a file");
        let invalid = daemon
            .set_agent_file(
                "reviewer",
                "no frontmatter".to_owned(),
                read.revision.clone(),
                None,
            )
            .await;
        assert!(
            matches!(invalid, Err(AgentError::Invalid(_))),
            "{invalid:?}"
        );
        fake.edit_agent_file("reviewer", &read.text.replace("bugs", "typos"));
        let stale = daemon
            .set_agent_file("reviewer", read.text.clone(), read.revision, None)
            .await;
        assert!(
            matches!(stale, Err(AgentError::Daemon(DaemonError::Conflict(_)))),
            "{stale:?}"
        );
        let no_file = daemon.agent_file("compaction", None).await;
        assert!(
            matches!(no_file, Err(AgentError::NotEditable(_))),
            "{no_file:?}"
        );
        let required = daemon.set_agent_model("advisor", None, None, None).await;
        assert!(
            matches!(required, Err(AgentError::Daemon(DaemonError::Refused(_)))),
            "{required:?}"
        );
    });
}

/// A session's reports come between turns, typed: a turn under way reads
/// as busy, a session the daemon hasn't loaded as such, and a daemon from
/// before typed reports as one that serves none, so the app can say each
/// plainly rather than fail. A rho that would reload the session's hooks
/// to report them isn't asked for that report.
#[test]
fn reports_come_between_turns_and_refusals_read_as_what_they_are() {
    let older = FakeDaemon::start(Script {
        reports: ReportMethod::Unserved,
        ..Script::default()
    });
    let served = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = connect(&older).await;
        let session = new_session(&daemon).await;
        let unserved = daemon
            .session_report::<SessionContextReport>(session.id())
            .await;
        assert_eq!(unserved, Err(ReportError::Unserved));

        let (daemon, mut events) = connect(&served).await;
        let unloaded = daemon
            .session_report::<SessionContextReport>(&SessionId::from("s1"))
            .await;
        assert_eq!(unloaded, Err(ReportError::NotLoaded));

        let mut session = new_session(&daemon).await;
        daemon
            .prompt(session.id(), &"list files".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| !s.inputs().is_empty()).await;
        let busy = daemon
            .session_report::<SessionHooksReport>(session.id())
            .await;
        assert_eq!(busy, Err(ReportError::Busy));

        let request = session.inputs()[0].clone();
        let Form::Choices { choices, .. } = request.form() else {
            panic!("an approval is answered by choosing");
        };
        let allow = choices[0].answer("");
        daemon
            .answer(session.id(), request.id(), &allow)
            .await
            .unwrap();
        until(&mut events, &mut session, |s| !s.state().is_busy()).await;
        let id = session.id();
        // Each type reads its own report: another would be refused.
        let context = daemon.session_report::<SessionContextReport>(id).await;
        assert!(context.is_ok(), "{context:?}");
        let hooks = daemon.session_report::<SessionHooksReport>(id).await;
        assert!(hooks.is_ok(), "{hooks:?}");
        let compaction = daemon.session_report::<SessionCompactionReport>(id).await;
        assert!(compaction.is_ok(), "{compaction:?}");

        // A rho before 3.8 reloads the session's hooks to report them, so
        // it isn't asked; it reports the rest.
        served.set_version("3.7.2");
        let (daemon, _events) = connect(&served).await;
        let session = new_session(&daemon).await;
        let hooks = daemon
            .session_report::<SessionHooksReport>(session.id())
            .await;
        assert_eq!(hooks, Err(ReportError::Unserved));
        let context = daemon
            .session_report::<SessionContextReport>(session.id())
            .await;
        assert!(context.is_ok(), "{context:?}");
    });
}

/// The ids of `listing`'s sessions, in its order.
fn ids_of(listing: &SessionListing) -> Vec<String> {
    let sessions = listing.sessions.iter();
    sessions.map(|s| s.id().as_str().to_owned()).collect()
}

/// A session saved while the list's pages are read moves ahead of the
/// cursor, onto the first page: the list still has it, and every session
/// once, newest first.
#[test]
fn a_session_saved_during_a_paged_list_stays_listed() {
    let fake = FakeDaemon::start(Script::default());
    fake.page_sessions_by(2);
    fake.save_session("new", Path::new("/w/c"), "new");
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        fake.hold(Answers::SessionLists);
        let listing = smol::spawn({
            let daemon = daemon.clone();
            async move { daemon.list_sessions().await }
        });
        poll_until(WAIT, "the first page read", || {
            fake.waiting(Answers::SessionLists) == 1
        })
        .await;
        // The oldest, on the second page, saves a turn's end.
        fake.pose("old", Pose::Working);
        fake.finish("old");
        fake.release(Answers::SessionLists);
        let sessions = listing.await.unwrap().sessions;
        let ids: Vec<_> = sessions.iter().map(|s| s.id().as_str()).collect();
        assert_eq!(ids, ["old", "new", "s1"]);
    });
}

#[test]
fn list_follows_the_cursor_and_attach_replays_the_conversation() {
    let fake = FakeDaemon::start(Script::default());
    fake.page_sessions_by(2);
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let sessions = daemon.list_sessions().await.unwrap().sessions;
        let ids: Vec<_> = sessions.iter().map(|s| s.id().as_str()).collect();
        assert_eq!(ids, ["s1", "old"]);
        assert_eq!(sessions[0].title(), Some("first"));
        assert_eq!(sessions[1].cwd(), Path::new("/w/b"));

        // A prompted new session is saved, so with three the list takes
        // more than one page.
        let mut new = new_session(&daemon).await;
        daemon
            .prompt(new.id(), &"list files".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut new, |s| !s.inputs().is_empty()).await;
        let mut parts = Vec::new();
        let listing = daemon.list_sessions_by_page(|part| parts.push(ids_of(part)));
        let listing = listing.await.unwrap();
        let all = ["new-1", "s1", "old"];
        assert_eq!(parts, [&all[..2], &all[2..]], "each page alone");
        assert_eq!(ids_of(&listing), all);
        let sessions = listing.sessions;

        let mut old = Session::new(sessions[2].id().clone());
        old.attached(daemon.attach(old.id(), None).await.unwrap());
        until(&mut events, &mut old, |s| !s.is_replaying()).await;
        assert!(matches!(old.entries(), [Entry::Agent(m)] if m.text() == "replayed"));
    });
}

/// What a list's first page brings of the later ones shows with it, and those
/// pages only with the whole list: "worker" lands before "old", which started
/// it, so shown by itself it would stand on its own until then. The whole
/// list has each session once, as its own page has it.
#[test]
fn a_first_page_shows_with_what_places_the_others() {
    let fake = FakeDaemon::start(Script::default());
    fake.start_session("old", "worker", "Worker", Started::Idle);
    fake.save_session("new", Path::new("/w/new"), "New");
    fake.page_sessions_by(1);
    fake.list_with_top(&["s1"]);
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let mut parts = Vec::new();
        let listing = daemon.list_sessions_by_page(|part| {
            parts.push(ids_of(part));
            fake.retitle("s1", "Renamed since");
        });
        let listing = listing.await.unwrap();
        assert_eq!(parts, [["new", "s1"]]);
        assert_eq!(ids_of(&listing), ["new", "worker", "s1", "old"]);
        assert_eq!(listing.sessions[2].title(), Some("Renamed since"));
    });
}

/// A `/compact` turn shows its prompt and reply live, but rho saves no row
/// for either: a client that attaches afresh once the turn ended replays
/// the compaction alone.
#[test]
fn a_compact_turn_replays_as_its_compaction_alone() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        daemon
            .prompt(session.id(), &"/compact".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| {
            s.state() == &RunState::Idle && s.entries().len() == 2
        })
        .await;

        let (other, mut other_events) = connect(&fake).await;
        let mut replayed = Session::new(session.id().clone());
        replayed.attached(other.attach(replayed.id(), None).await.unwrap());
        until(&mut other_events, &mut replayed, |s| !s.is_replaying()).await;
        assert!(
            matches!(replayed.entries(), [Entry::Compaction(_)]),
            "{:?}",
            replayed.entries()
        );
    });
}

/// Prompts `session` with "move" and waits for its turn to end on its
/// reply.
async fn answered_turn(daemon: &Daemon, session: &mut Session, events: &mut DaemonEvents) {
    let prompts = |s: &Session| {
        let prompt = |entry: &&Entry| matches!(entry, Entry::User(_));
        s.entries().iter().filter(prompt).count()
    };
    let asked = prompts(session) + 1;
    daemon
        .prompt(session.id(), &"move".into(), &PromptKey::generate())
        .await
        .expect("the fake takes the prompt");
    until(events, session, |s| {
        s.state() == &RunState::Idle
            && matches!(s.entries().last(), Some(Entry::Agent(reply)) if reply.text() == "Moved.")
            && prompts(s) == asked
    })
    .await;
}

/// The fake hands a model change off as rho answers one: a handoff that
/// fails or is cancelled refuses the change, the session on its model; one
/// that completes switches it, with the permission mode it moved, and a
/// change with no reply since then switches plainly. A client
/// that attaches afresh once a later turn saved replays the completed
/// handoff alone, with its summary, as rho saves no other.
#[test]
fn a_handoff_answers_its_change_as_it_ends_and_only_a_completed_one_replays() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        let id = session.id().clone();
        fake.hand_off_model_changes(&id);
        answered_turn(&daemon, &mut session, &mut events).await;
        let large = ModelRef::new("fake", "large");
        let change = || daemon.set_option(&id, OptionChange::Model(large.clone()));
        let handoffs = |session: &Session| -> Vec<HandoffState> {
            session
                .entries()
                .iter()
                .filter_map(|entry| match entry {
                    Entry::Handoff(handoff) => Some(handoff.state.clone()),
                    _ => None,
                })
                .collect()
        };
        let runs = |s: &Session| handoffs(s).last() == Some(&HandoffState::Running);

        fake.script_handoff(&id, NextHandoff::Fails("rate limited".to_owned()));
        let failed = change().await;
        until(&mut events, &mut session, |s| {
            handoffs(s).len() == 1 && !runs(s)
        })
        .await;
        fake.script_handoff(&id, NextHandoff::Holds);
        let (cancelled, ()) = futures::join!(change(), async {
            until(&mut events, &mut session, |s| {
                handoffs(s).len() == 2 && runs(s)
            })
            .await;
            daemon.cancel(&id, None).await.expect("the fake cancels");
        });
        fake.script_handoff(&id, NextHandoff::MovesMode(PermissionMode::Plan));
        let switched = change()
            .await
            .expect("a handoff that moves the mode completes");
        let huge = ModelRef::new("fake", "huge");
        let plain = daemon
            .set_option(&id, OptionChange::Model(huge.clone()))
            .await
            .expect("a change with no reply since the handoff switches plainly");
        answered_turn(&daemon, &mut session, &mut events).await;

        let (other, mut other_events) = connect(&fake).await;
        let mut replayed = Session::new(id.clone());
        replayed.attached(other.attach(&id, None).await.unwrap());
        until(&mut other_events, &mut replayed, |s| !s.is_replaying()).await;
        assert!(
            matches!(failed, Err(DaemonError::HandoffFailed(_))),
            "{failed:?}"
        );
        assert!(
            matches!(cancelled, Err(DaemonError::HandoffFailed(_))),
            "{cancelled:?}"
        );
        assert_eq!(
            (
                switched.model().current(),
                switched.permission_mode().map(Choices::current)
            ),
            (&large, Some(PermissionMode::Plan))
        );
        assert_eq!(plain.model().current(), &huge);
        assert!(
            matches!(
                handoffs(&session)[..],
                [HandoffState::Failed(_), HandoffState::Done(_)]
            ),
            "the cancelled one went: {:?}",
            session.entries()
        );
        assert!(
            matches!(handoffs(&replayed)[..], [HandoffState::Done(_)]),
            "{:?}",
            replayed.entries()
        );
        let summaries = |session: &Session| -> Vec<Option<String>> {
            let summary = |entry: &Entry| match entry {
                Entry::Handoff(handoff) => Some(handoff.moves.summary.clone()),
                _ => None,
            };
            session.entries().iter().filter_map(summary).collect()
        };
        let written = Some(HANDOFF_SUMMARY.to_owned());
        assert_eq!(summaries(&session), [None, written.clone()]);
        assert_eq!(summaries(&replayed), [written]);
    });
}

/// A user message another session sent, or rho wrote, keeps who wrote it,
/// live and when a client attaches afresh and replays it.
#[test]
fn a_message_the_person_did_not_write_keeps_its_origin_live_and_replayed() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        let worker = Origin::Session {
            on: None,
            id: SessionId::from("w1"),
            title: Some("ARCTIC loader".to_owned()),
        };
        let restart = Origin::Rho(RhoNotice::Restart);
        fake.deliver_messages(
            session.id(),
            &[
                Delivered::Message(worker.clone(), "PR 1 is ready for review."),
                Delivered::Message(restart.clone(), "The rho daemon restarted."),
            ],
            "Merged it.",
        );
        let ended = |s: &Session| {
            s.state() == &RunState::Idle && matches!(s.entries().last(), Some(Entry::Agent(_)))
        };
        until(&mut events, &mut session, ended).await;
        let origins = |s: &Session| -> Vec<Option<Origin>> {
            s.entries()
                .iter()
                .filter_map(|entry| match entry {
                    Entry::User(message) => Some(message.origin().cloned()),
                    _ => None,
                })
                .collect()
        };
        let expected = [Some(worker), Some(restart)];
        assert_eq!(origins(&session), expected, "live");

        let (other, mut other_events) = connect(&fake).await;
        let mut replayed = Session::new(session.id().clone());
        replayed.attached(other.attach(replayed.id(), None).await.unwrap());
        until(&mut other_events, &mut replayed, |s| !s.is_replaying()).await;
        assert_eq!(origins(&replayed), expected, "replayed");
    });
}

/// The list and the job list name the session that started a session, so
/// the sidebar can fold it under that one; a rho from before
/// `list_detailed` still lists it, naming none, and is asked for
/// `list_detailed` once a connection.
#[test]
fn the_session_list_names_the_session_that_started_each() {
    let fake = FakeDaemon::start(Script::default());
    fake.start_session("s1", "w1", "Write the parser", Started::Idle);
    fake.start_session("s1", "w2", "Test the parser", Started::Working);
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let sessions = daemon.list_sessions().await.unwrap().sessions;
        let parents: Vec<_> = sessions
            .iter()
            .map(|s| (s.id().as_str(), s.parent().map(SessionId::as_str)))
            .collect();
        assert_eq!(
            parents,
            [
                ("w2", Some("s1")),
                ("w1", Some("s1")),
                ("s1", None),
                ("old", None)
            ]
        );
        assert_eq!(sessions[0].agent(), Some("default"));

        // The job list names it too, for a session that saved nothing yet,
        // and has the starter at rest.
        let jobs = daemon.jobs().await.unwrap().active;
        let [starter, job] = jobs.as_slice() else {
            panic!("one job runs, under another: {jobs:?}")
        };
        assert_eq!(starter.session().as_str(), "s1");
        assert_eq!(starter.activity(), JobActivity::Resting);
        assert_eq!(job.session().as_str(), "w2");
        assert_eq!(job.parent().map(SessionId::as_str), Some("s1"));
    });

    let older = FakeDaemon::start(Script {
        session_lists: SessionLists::Plain,
        ..Script::default()
    });
    older.start_session("s1", "w1", "Write the parser", Started::Idle);
    block_on(async {
        let (daemon, _events) = connect(&older).await;
        for _ in 0..2 {
            let sessions = daemon.list_sessions().await.unwrap().sessions;
            let parents: Vec<_> = sessions
                .iter()
                .map(|s| (s.id().as_str(), s.parent()))
                .collect();
            assert_eq!(parents, [("w1", None), ("s1", None), ("old", None)]);
        }
    });
    assert_eq!(older.detailed_lists(), 1);
}

/// A daemon from before a bot could use linked machines' folders is asked
/// for none: it would let the bot read its own folder at that path.
#[test]
fn no_linked_folder_is_asked_of_a_daemon_that_would_take_its_own() {
    let there = rho_ui_core::DaemonId::new("00000000-0000-4000-8000-000000000001").unwrap();
    let fake = FakeDaemon::start(Script {
        bot: BotMethods::Alone,
        ..Script::default()
    });
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let change = BotChannelChange::CanRead {
            machine: Some(there),
            path: "/w/shop".into(),
            allowed: true,
        };
        let bot = daemon.bot_client(None).expect("legacy daemon");
        let answer = bot.change_bot_channel("c-agents", change).await;
        // Its own words: the daemon would say that there is no bot.
        let why = "Rho there is too old for folders of linked machines.";
        assert!(matches!(answer, Err(DaemonError::Refused(said)) if said == why));
    });
}

/// A daemon of rho 3.16 names itself, and names a session another
/// machine's session started by that one's address, in the list and in its
/// job. Its list's first page carries the sessions its own started on
/// linked machines, however many pages follow, and it lists those machines
/// with how each link is doing. One from before names none of it.
#[test]
fn a_linked_machines_daemon_names_itself_and_sessions_by_address() {
    let workstation = rho_ui_core::DaemonId::new("00000000-0000-4000-8000-000000000001").unwrap();
    let mac = rho_ui_core::DaemonId::new("00000000-0000-4000-8000-000000000002").unwrap();
    let lead =
        rho_ui_core::SessionAddress::new(workstation.clone(), rho_protocol::SessionId::new("lead"));
    let fake = FakeDaemon::start(Script::default());
    fake.set_identity(rho_ui_core::DaemonIdentity::new(mac.clone(), "mac"));
    fake.start_from(
        (&workstation, "lead"),
        "worker",
        "Build the Swift app",
        Started::Working,
    );
    let there = rho_ui_core::DaemonIdentity::new(workstation.clone(), "workstation");
    fake.hear_of(&there, ("far", "s1"), "Run the tests", 7, None);
    let asleep = rho_ui_core::LinkState::Asleep {
        since: 9,
        reason: rho_ui_core::AwayReason::Sleep,
    };
    fake.set_links(vec![(there, asleep.clone())]);
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        assert_eq!(
            daemon.info().identity().map(|identity| &identity.id),
            Some(&mac)
        );
        let listing = daemon.list_sessions().await.unwrap();
        assert_eq!(listing.sessions.len(), 3, "two pages");
        let worker = &listing.sessions[0];
        assert_eq!(worker.id().as_str(), "worker");
        assert_eq!(
            (worker.parent(), worker.parent_address()),
            (None, Some(&lead))
        );
        let [heard] = listing.remote.as_slice() else {
            panic!("one session heard of: {:?}", listing.remote)
        };
        assert_eq!(heard.address.machine, workstation);
        assert_eq!(
            (heard.address.session.as_str(), heard.parent.as_str()),
            ("far", "s1")
        );
        assert_eq!(heard.title.as_deref(), Some("Run the tests"));

        let jobs = daemon.jobs().await.unwrap().active;
        let [job] = jobs.as_slice() else {
            panic!("one job runs: {jobs:?}")
        };
        assert_eq!(job.parent_address(), Some(&lead));

        let links = daemon.links().await.unwrap();
        let [link] = links.as_slice() else {
            panic!("one link: {links:?}")
        };
        assert_eq!((&link.machine, link.state.clone()), (&workstation, asleep));
    });

    let older = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = connect(&older).await;
        assert_eq!(daemon.info().identity(), None);
        assert!(daemon.links().await.unwrap().is_empty(), "not asked");
    });
}

/// A mark one client saves is listed with the session, and a client
/// attached to the session hears it as it changes.
#[test]
fn a_mark_is_listed_and_reaches_the_sessions_followers() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let (follower, mut events) = connect(&fake).await;
        let s1 = SessionId::from("s1");
        let mut session = Session::new(s1.clone());
        session.attached(follower.attach(&s1, None).await.unwrap());
        until(&mut events, &mut session, |s| !s.is_replaying()).await;

        daemon
            .mark_session(&s1, NewSessionMark::Done)
            .await
            .unwrap();
        let listed = daemon.list_sessions().await.unwrap().sessions;
        let mark = listed
            .iter()
            .find(|listed| *listed.id() == s1)
            .and_then(SessionSummary::mark);
        assert!(matches!(mark, Some(SessionMark::Done { .. })), "{mark:?}");
        let heard = loop {
            match next(&mut events).await {
                DaemonEvent::Update { update, .. } => {
                    if let Some(mark) = update.mark_changed() {
                        break mark;
                    }
                }
                other => panic!("unexpected event: {other:?}"),
            }
        };
        assert_eq!(heard, mark, "the follower hears the mark as listed");
    });
}

/// A daemon from before marks refuses one, with an error the user can
/// read rather than the protocol's.
#[test]
fn a_daemon_from_before_marks_refuses_one() {
    let fake = FakeDaemon::start(Script {
        session_lists: SessionLists::Plain,
        ..Script::default()
    });
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let refused = daemon
            .mark_session(&SessionId::from("s1"), NewSessionMark::Done)
            .await;
        assert!(
            matches!(refused, Err(DaemonError::Refused(_))),
            "{refused:?}"
        );
    });
}

/// A session at rest isn't settled while a turn it started in another
/// session runs, yet waits on no work of its own. A daemon that says so on
/// the job is asked for the background work once, as that begins, and not
/// at each change of the others; an older one beside it at every change.
#[test]
fn a_session_does_not_wait_on_the_turns_it_started_in_others() {
    let daemon = |jobs| {
        FakeDaemon::start(Script {
            jobs,
            ..Script::default()
        })
    };
    let newer = daemon(JobLists::Pushed);
    let older = daemon(JobLists::PushedWithoutActivity);
    block_on(async {
        for (fake, reads) in [(&newer, [0, 1, 1]), (&older, [1, 2, 3])] {
            let (daemon, mut events) = connect(fake).await;
            // The feed's changes arrive as the connection's events are read.
            let mut read = pin!(async { while events.recv().await.is_some() {} });
            let mut feed = daemon.follow_jobs().await.unwrap();
            feed.refresh().await.unwrap();
            assert_eq!(fake.background_lists(), reads[0], "all settled");
            for (worker, reads) in [("w1", reads[1]), ("w2", reads[2])] {
                fake.start_session("s1", worker, "Worker", Started::Working);
                let works = |feed: &JobFeed, id: &str| {
                    let jobs = feed.jobs().active;
                    let job = jobs.iter().find(|job| job.session().as_str() == id);
                    job.map(Job::activity)
                };
                while works(&feed, worker).is_none() {
                    let changed = pin!(feed.changed());
                    let either = futures::future::select(changed, &mut read);
                    within(WAIT, "the worker's job", either).await;
                }
                feed.refresh().await.unwrap();
                assert_eq!(works(&feed, "s1"), Some(JobActivity::Resting));
                assert_eq!(fake.background_lists(), reads, "{worker} started");
            }
        }
    });
}

/// A daemon from before `rho/session/background/list` still lists its
/// jobs: only the processes a turn left running go unseen.
#[test]
fn a_daemon_from_before_background_lists_lists_its_jobs() {
    let fake = FakeDaemon::start(Script {
        session_lists: SessionLists::Plain,
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let jobs = daemon.jobs().await.unwrap().active;
        let activities: Vec<_> = jobs.iter().map(rho_ui_core::Job::activity).collect();
        assert_eq!(activities, [JobActivity::Working]);
    });
}

/// A job that comes with another's change is sent again if its turn's time
/// counts as one, as Rho then does for each running turn twice a second.
#[test]
fn a_turn_that_only_ran_on_is_not_sent_again() {
    let fake = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut feed = daemon.follow_jobs().await.unwrap();
        let ran = |jobs: Jobs| {
            let turn = (jobs.active.iter()).find_map(rho_ui_core::Job::turn_elapsed);
            turn.expect("a turn runs")
        };
        let first = ran(feed.jobs());
        while ran(daemon.jobs().await.unwrap()) == first {}
        fake.retitle("s1", "Another");
        let read = async { while events.recv().await.is_some() {} };
        futures::future::select(Box::pin(feed.changed()), pin!(read)).await;
        assert_eq!(ran(feed.jobs()), first);
    });
}

/// Stop returns the full reply to the composer, not a reaction's history line.
#[test]
fn stopping_keeps_the_quote_and_leaves_the_reaction_waiting() {
    use rho_ui_core::{
        chat::{AboutAuthor, PromptAbout, SearchLocation},
        Bot, BotFace,
    };

    let fake = FakeDaemon::start(Script {
        bot: BotMethods::Served,
        ..Script::default()
    });
    fake.edit_bot(|bot| *bot = Some(Bot::new("helper", BotFace::Cat, None, None)));
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        let id = session.id().clone();
        fake.set_bot_chat(id.as_str());
        daemon
            .prompt(&id, &"list files".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| !s.inputs().is_empty()).await;

        let post = SearchLocation::ToolCall {
            id: rho_protocol::ToolCallId::new("post"),
        };
        let reaction =
            Prompt::default().with_about(PromptAbout::reaction(post.clone(), "Done", "👍"));
        let reply = Prompt::from("Thanks.\nShow the changes.").with_about(PromptAbout::reply(
            post,
            AboutAuthor::Bot,
            "Done",
        ));
        for prompt in [&reaction, &reply] {
            daemon
                .prompt(&id, prompt, &PromptKey::generate())
                .await
                .unwrap();
        }
        daemon.cancel(&id, None).await.unwrap();
        until(&mut events, &mut session, |s| s.queue().held).await;
        let queue = session.queue();
        assert_eq!(queue.messages[0].about.as_deref(), reaction.about());
        let mut queue = queue.clone();
        queue.messages[1].delivered = true;
        let mut stopped = queue.take_back_stopped();
        let waiting = stopped.next().expect("the queued reply");
        assert_eq!(daemon.read_waiting(&id, waiting).await.unwrap(), reply);
        assert_eq!(stopped.next(), None);
    });
}

/// A legacy steer carries only content, so it must not silently drop a quote.
#[test]
fn steering_refuses_a_quoted_reply() {
    use rho_ui_core::chat::{AboutAuthor, PromptAbout, SearchLocation};

    let fake = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    fake.without_prompt_about();
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let post = SearchLocation::ToolCall {
            id: rho_protocol::ToolCallId::new("post"),
        };
        let reply =
            Prompt::from("wait").with_about(PromptAbout::reply(post, AboutAuthor::Bot, "Done"));
        let id = SessionId::from(TUI_SESSION);
        let result = daemon
            .steer(&id, &reply, &PromptKey::generate(), None)
            .await;
        assert!(matches!(result, Err(DaemonError::Refused(_))), "{result:?}");
        assert_eq!(fake.steers(TUI_SESSION), []);
    });
}

#[test]
fn a_job_another_client_started_is_listed_attached_and_steered() {
    let fake = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    let ran = Duration::from_secs(90);
    fake.ran_for(TUI_SESSION, ran);
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let jobs = daemon.jobs().await.unwrap().active;
        let [job] = jobs.as_slice() else {
            panic!("one job runs: {jobs:?}")
        };
        assert_eq!(job.session().as_str(), TUI_SESSION);
        assert_eq!(job.title(), Some("from the tui"));
        assert_eq!(job.activity(), JobActivity::Working);
        assert!(job.turn_elapsed() >= Some(ran), "{:?}", job.turn_elapsed());

        let mut session = Session::new(job.session().clone());
        let attached = daemon.attach(session.id(), None).await.unwrap();
        assert!(attached.turn_elapsed() >= Some(ran));
        session.attached(attached);
        until(&mut events, &mut session, |s| !s.is_replaying()).await;
        assert_eq!(session.title(), Some("from the tui"));
        assert_eq!(session.state(), &RunState::Running);
        assert_eq!(last_reply(&session), "Reading the parser.");

        // A steer the model has not read can be taken back.
        let waiting = daemon
            .steer(session.id(), &"wait".into(), &PromptKey::generate(), None)
            .await
            .unwrap();
        session.steer_sent(waiting.clone(), "wait".into());
        let withdrawn = daemon.unsteer(session.id(), &waiting).await.unwrap();
        assert_eq!(withdrawn, Unsteered::Withdrawn);
        assert_eq!(session.withdraw_steer(&waiting), Some("wait".into()));

        let steer = daemon
            .steer(
                session.id(),
                &"keep the old API".into(),
                &PromptKey::generate(),
                None,
            )
            .await
            .unwrap();
        session.steer_sent(steer, "keep the old API".into());
        until(&mut events, &mut session, |s| !s.state().is_busy()).await;
        assert_eq!(last_reply(&session), "steered: keep the old API");
        assert!(
            matches!(&session.entries()[session.entries().len() - 2],
                Entry::User(m) if m.text() == "keep the old API"),
            "the steer joined the conversation: {:?}",
            session.entries()
        );
        assert_eq!(session.pending_steers().count(), 0);
        assert_eq!(session.take_dropped_steers(), None);
        assert!(daemon.jobs().await.unwrap().active.is_empty());

        // Between turns nothing takes a steer.
        let refused = daemon
            .steer(
                session.id(),
                &"too late".into(),
                &PromptKey::generate(),
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(
            refused,
            DaemonError::Busy("no model request is taking input".to_owned())
        );
    });
}

/// A refused prompt is an error in the daemon's words, and one that finds a
/// turn under way, as one the daemon started itself, is told apart as busy,
/// so the UI can hold it for later.
#[test]
fn refused_prompts_say_why_and_busy_ones_are_told_apart() {
    let fake = FakeDaemon::start(Script::default());
    fake.keep_no_queue();
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let session = new_session(&daemon).await;
        let refused = daemon
            .prompt(session.id(), &"fail".into(), &PromptKey::generate())
            .await;
        assert_eq!(
            refused,
            Err(DaemonError::Refused(
                "the fake daemon refuses this prompt".to_owned()
            ))
        );
        let busy = daemon
            .prompt(session.id(), &"busy".into(), &PromptKey::generate())
            .await;
        assert!(matches!(busy, Err(DaemonError::Busy(_))), "{busy:?}");
    });
}

/// A prompt too large for one message is refused before it is sent, and
/// the connection stays up.
#[test]
fn a_prompt_past_the_message_limit_is_refused_and_the_connection_lives() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let session = new_session(&daemon).await;
        let huge = Image::new(
            ImageFormat::Png,
            vec![0; MAX_PROMPT_ATTACHMENT_BYTES / 4 * 3 + 1],
        );
        let prompt = Prompt::new(String::new(), vec![Attachment::Image(huge)]);
        let error = daemon
            .prompt(session.id(), &prompt, &PromptKey::generate())
            .await
            .unwrap_err();
        assert!(matches!(&error, DaemonError::Refused(_)), "{error:?}");
        daemon
            .prompt(session.id(), &"list files".into(), &PromptKey::generate())
            .await
            .expect("the connection survives the refusal");
    });
}

/// What a restart would cost reaches the app every way rho says it: in the
/// refusal of a daemon older than rho-ui, which a restart fixes, in the
/// answer of one of another build, which a restart replaces with the
/// client's, and in the status of a connected one, whose other clients only
/// a daemon from rho 3.9 on counts.
#[test]
fn a_daemon_that_needs_a_restart_says_what_it_costs() {
    let fake = FakeDaemon::start(Script::default());
    let cost = RestartCost {
        in_progress: 2,
        clients: 1,
    };
    let dir = tempfile::tempdir().expect("a folder for the marker");
    let replaced = dir.path().join("replaced");
    fake.speak_older_protocol(cost, &replaced);
    let refused = block_on(Daemon::connect(fake.target()));
    let Err(DaemonError::Incompatible(mismatch)) = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(
        (mismatch.fix, mismatch.restart),
        (VersionFix::RestartDaemon, Some(cost))
    );

    std::fs::write(&replaced, "").expect("the marker");
    fake.run_another_build(cost);
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        assert_eq!(daemon.info().skew(), Some(cost));
        daemon.restart().await.expect("the restart");
        let (daemon, _events) = connect(&fake).await;
        assert_eq!(daemon.info().skew(), None, "the restart ran this build");

        let clients = || async { daemon.status().await.expect("the status").clients };
        assert_eq!(clients().await, None, "an older daemon counts none");
        fake.set_clients(Some(2));
        assert_eq!(clients().await, Some(2));
    });
}

/// A rho that isn't there fails the connection with a reason that names
/// it, so the user knows which path to fix.
#[test]
fn a_missing_rho_fails_the_connection_with_a_reason() {
    // A home with no daemon, so the connection must start one.
    let target = DaemonTarget::Home {
        home: "/nonexistent/rho-home".into(),
        rho: "/nonexistent/missing-rho".into(),
    };
    let result = block_on(Daemon::connect(target));
    let Err(DaemonError::Unreachable(reason)) = &result else {
        panic!("{result:?}");
    };
    assert!(reason.contains("/nonexistent/missing-rho"), "{reason}");
}

#[test]
fn the_stream_ends_when_the_daemon_goes() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async move {
        let (_daemon, mut events) = connect(&fake).await;
        drop(fake);
        let ended = end(&mut events).await;
        assert!(ended.is_none(), "{ended:?}");
    });
}

/// The stream's end, failing the test instead of hanging.
async fn end(events: &mut DaemonEvents) -> Option<DaemonEvent> {
    within(WAIT, "the stream's end", events.recv()).await
}

/// What a test has the fake daemon do.
type Act = fn(&FakeDaemon);

/// A daemon that says how it ends says so last, before it closes each
/// connection; an earlier one closes without a word.
#[test]
fn a_daemon_says_how_it_ends_before_it_closes() {
    let fake = FakeDaemon::start(Script::default());
    let ends: [(Act, DaemonEnding); 4] = [
        (FakeDaemon::restart, DaemonEnding::Restart),
        (
            |fake| {
                fake.replace_program("9.9.10", 0);
                fake.restart();
            },
            DaemonEnding::upgrade("9.9.10"),
        ),
        (FakeDaemon::replace, DaemonEnding::Replace),
        (FakeDaemon::stop, DaemonEnding::Stop),
    ];
    block_on(async {
        for (act, ending) in ends {
            let (daemon, mut events) = connect(&fake).await;
            assert!(daemon.info().says_how_it_ends());
            act(&fake);
            let said = end(&mut events).await;
            assert!(
                matches!(&said, Some(DaemonEvent::Stopping(said)) if *said == ending),
                "{ending:?}: {said:?}"
            );
            assert!(
                end(&mut events).await.is_none(),
                "{ending:?}: the stream ends"
            );
        }
        fake.say_nothing_of_how_it_ends();
        let (daemon, mut events) = connect(&fake).await;
        assert!(!daemon.info().says_how_it_ends());
        fake.restart();
        let said = end(&mut events).await;
        assert!(said.is_none(), "an earlier daemon says nothing: {said:?}");
    });
}

/// Connecting again to a daemon that restarts or is replaced never
/// starts one, which would race the one coming back.
#[cfg(unix)]
#[test]
fn connecting_to_a_running_daemon_never_starts_one() {
    use rho_ui_core::fake_daemon::write_program;

    let dir = tempfile::tempdir().expect("a folder");
    let rho = dir.path().join("rho");
    write_program(&rho, "#!/bin/sh\ntouch \"$(dirname \"$0\")/ran\"\nexit 1\n");
    let target = DaemonTarget::Home {
        home: dir.path().join("home"),
        rho,
    };
    let result = block_on(Daemon::connect_running(target.clone()));
    assert!(
        matches!(result, Err(DaemonError::Unreachable(_))),
        "{result:?}"
    );
    assert!(!dir.path().join("ran").exists(), "rho ran");
    // As Retry does, which starts it.
    let _ = block_on(Daemon::connect(target));
    assert!(dir.path().join("ran").exists(), "rho never ran");
}

/// The daemon on this machine looks for an agent's program on the PATH
/// rho-ui sends, which starts with the machine's login PATH: rho-ui
/// started from the desktop, whose PATH lacks the folder a login profile
/// adds, still finds Claude Code installed there. Windows has no login
/// shell: rho-ui sends its own environment there.
#[cfg(unix)]
#[test]
fn a_local_daemon_finds_an_agent_on_the_login_path() {
    // Only the login PATH names this folder; this process's doesn't.
    let shims = tempfile::tempdir().expect("a folder");
    let fake = FakeDaemon::start(Script::default());
    fake.install_claude_code(shims.path());
    let path = shims.path().to_str().expect("a UTF-8 folder").to_owned();
    fake.set_login_environment([("PATH".to_owned(), path)].into_iter().collect());
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let runtimes = daemon.list_runtimes().await.expect("a runtime list");
        let claude = runtimes
            .iter()
            .flatten()
            .find(|info| info.runtime() == Runtime::ClaudeCode)
            .expect("Claude Code is listed");
        assert_eq!(claude.unavailable(), None);
    });
}

/// A turn ends while the process it started runs on, which the session
/// lists, as does the answer to a later attach. A stopped process is
/// listed as stopped while the daemon's own turn tells the model, and
/// leaves the list as that turn ends.
#[test]
fn background_work_is_listed_until_the_model_has_its_result() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        daemon
            .prompt(session.id(), &"background".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |session| {
            session.state() == &RunState::Idle && !session.background().is_empty()
        })
        .await;
        let work = session.background()[0].clone();
        assert_eq!(
            (work.kind(), work.title(), work.status()),
            (
                BackgroundKind::Process,
                "sleep 30",
                BackgroundStatus::Running
            )
        );

        let (other, _other_events) = connect(&fake).await;
        let mut theirs = Session::new(session.id().clone());
        theirs.attached(other.attach(session.id(), None).await.unwrap());
        assert_eq!(theirs.background(), session.background());

        daemon
            .stop_background(session.id(), work.id())
            .await
            .unwrap();
        until(&mut events, &mut session, |session| {
            session.state() == &RunState::Running
                && session.background()[0].status() == BackgroundStatus::Cancelled
        })
        .await;
        let again = daemon.stop_background(session.id(), work.id()).await;
        assert!(matches!(again, Err(DaemonError::Refused(_))), "{again:?}");

        daemon
            .steer(session.id(), &"thanks".into(), &PromptKey::generate(), None)
            .await
            .unwrap();
        until(&mut events, &mut session, |session| {
            session.state() == &RunState::Idle && session.background().is_empty()
        })
        .await;
    });
}

/// The surfaces `session`'s transcript places, as (call, surface).
fn surfaces(session: &Session) -> Vec<(&str, &str)> {
    session
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            Entry::Surface(shown) => Some((shown.call(), shown.surface())),
            _ => None,
        })
        .collect()
}

/// A store shown every surface `session` placed.
fn store(session: &mut Session) -> SurfaceStore {
    let mut store = SurfaceStore::default();
    for placed in session.take_placed_surfaces() {
        store.show(placed);
    }
    store
}

/// A `ui` call's surface takes one place in the transcript however often
/// the call repeats it, a pressed button's event reaches the session,
/// which the waiting call returns, and an event the session refuses says
/// the surface is stale instead of failing like a lost connection.
#[test]
fn a_surface_is_placed_once_and_its_actions_reach_the_session() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        daemon
            .prompt(session.id(), &"ui".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| !surfaces(s).is_empty()).await;
        assert_eq!(surfaces(&session), [("tool-1", FORM_SURFACE)]);
        let mut shown = store(&mut session);

        let mut press = |id: &str| {
            let tree = shown.tree(FORM_SURFACE).unwrap();
            let button = tree
                .root
                .descendants()
                .find_map(|node| match node {
                    Node::Button(button) if button.target.component() == id => Some(button),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("the form has no button {id}"));
            let action = button.action.clone().expect("the button can be pressed");
            let acted = shown.act(FORM_SURFACE, &button.target, &action);
            acted.send.expect("the button's action is an event")
        };
        let refused = press("stale");
        let error = daemon.surface_action(session.id(), &refused).await;
        assert!(
            matches!(error, Err(SurfaceActionError::Stale(_))),
            "{error:?}"
        );

        let cancel = press("cancel");
        daemon.surface_action(session.id(), &cancel).await.unwrap();
        until(&mut events, &mut session, |s| !s.state().is_busy()).await;
        let names: Vec<_> = fake
            .surface_actions(session.id())
            .iter()
            .map(|sent| sent.action["action"]["name"].clone())
            .collect();
        assert_eq!(names, [REFUSED_EVENT, "cancel"]);
        assert_eq!(last_reply(&session), "you sent cancel");
        // The finished call repeated its surface: still one place.
        let call = session.entries().iter().find_map(|entry| match entry {
            Entry::Tool(tool) => Some(tool.status()),
            _ => None,
        });
        assert_eq!(call, Some(ToolStatus::Done));
        assert_eq!(surfaces(&session), [("tool-1", FORM_SURFACE)]);
    });
}

/// Applies `session`'s events until the daemon stops sending them, and
/// says why: what it published last may still be on its way.
async fn until_detached(events: &mut DaemonEvents, session: &mut Session) -> Detached {
    loop {
        match next(events).await {
            DaemonEvent::Detached {
                session: id,
                reason,
            } if id == *session.id() => return reason,
            DaemonEvent::Update { update, .. } => {
                session.apply(update);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
}

/// A session the daemon detached as fallen behind attaches again with its
/// cursor and carries on: the daemon sends only what it missed, which
/// lands once, after what it showed, a turn of the daemon's own opening
/// as it would have live. Work it saw running, and that ended meanwhile,
/// is listed as it ended.
#[test]
fn a_session_that_fell_behind_carries_on_from_its_cursor() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        daemon
            .prompt(session.id(), &"background".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| {
            s.state() == &RunState::Idle && !s.background().is_empty()
        })
        .await;
        fake.fall_behind(session.id());
        assert_eq!(
            until_detached(&mut events, &mut session).await,
            Detached::Behind
        );
        let shown = session.entries().to_vec();
        // The daemon's own turn, while nothing follows the session.
        fake.finish_background(session.id(), 0);

        let cursor = session.reattach(None);
        assert!(cursor.is_some(), "events arrived, so there is a place");
        let attached = daemon.attach(session.id(), cursor.as_ref()).await.unwrap();
        assert_eq!(session.attached(attached), Continuity::Kept);
        until(&mut events, &mut session, |s| !s.is_replaying()).await;
        assert_eq!(&session.entries()[..shown.len()], shown.as_slice());
        assert_eq!(
            session.entries().len(),
            shown.len() + 4,
            "the daemon's turn's result card, wake, thought and reply, once"
        );
        assert!(
            matches!(session.entries()[shown.len() + 1], Entry::Wake(_)),
            "the missed turn opens as it would have live"
        );
        assert_eq!(last_reply(&session), "`sleep 30` exited with 0.");
        assert_eq!(session.state(), &RunState::Running);
        let ended: Vec<_> = session
            .ended_background()
            .iter()
            .map(BackgroundWork::status)
            .collect();
        assert_eq!(ended, [BackgroundStatus::Completed]);
    });
}

/// The suggested next message comes back to who opens the session while rho
/// has one, and one withdrawn while the client was away doesn't stay.
#[test]
fn a_suggestion_lasts_as_long_as_rho_has_it() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        fake.suggest(session.id(), Some("run the tests"));
        until(&mut events, &mut session, |s| s.suggestion().is_some()).await;

        let (other, mut other_events) = connect(&fake).await;
        let mut again = Session::new(session.id().clone());
        again.attached(other.attach(session.id(), None).await.unwrap());
        until(&mut other_events, &mut again, |s| !s.is_replaying()).await;
        assert_eq!(again.suggestion(), Some("run the tests"));
        fake.suggest(session.id(), None);
        until(&mut other_events, &mut again, |s| s.suggestion().is_none()).await;

        fake.suggest(session.id(), Some("commit it"));
        until(&mut events, &mut session, |s| {
            s.suggestion() == Some("commit it")
        })
        .await;
        fake.fall_behind(session.id());
        until_detached(&mut events, &mut session).await;
        fake.suggest(session.id(), None);
        let cursor = session.reattach(None);
        session.attached(daemon.attach(session.id(), cursor.as_ref()).await.unwrap());
        until(&mut events, &mut session, |s| !s.is_replaying()).await;
        assert_eq!(session.suggestion(), None);
    });
}

/// A daemon from before rho kept ended background work, which answers
/// `rho/session/background/ended` with `MethodNotFound`, still attaches:
/// the session starts with no ended work.
#[test]
fn a_daemon_that_keeps_no_ended_work_still_attaches() {
    let fake = FakeDaemon::start(Script::default());
    let s1 = SessionId::from("s1");
    fake.ended_while_away(&s1, 3);
    fake.without_ended_background();
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = Session::new(s1.clone());
        let attached = daemon
            .attach(&s1, None)
            .await
            .expect("the attach asks only for what the daemon serves");
        session.attached(attached);
        until(&mut events, &mut session, |s| !s.is_replaying()).await;
        assert_eq!(session.ended_background(), []);
        assert_eq!(session.ended_background_dropped(), 0);
    });
}

/// A session whose daemon restarted, which took its stream and so its
/// cursor, resumes after the last saved entry it saw: the daemon sends
/// only what followed that entry, which takes the place of what the
/// session showed after it, so the saved turn stays as it was and the turn
/// under way shows once.
#[test]
fn a_session_resumes_after_its_last_saved_entry_across_a_restart() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        daemon
            .prompt(session.id(), &"background".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| s.state() == &RunState::Idle).await;
        let saved = session.entries().len();
        // A turn under way, which rho saves only once it ends.
        daemon
            .prompt(session.id(), &"list files".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| s.inputs().len() == 1).await;
        let shown = session.entries().to_vec();
        assert!(shown.len() > saved, "the turn under way shows");

        fake.restart();
        let (daemon, mut events) = connect(&fake).await;
        let cursor = session.reattach(None);
        let attached = daemon.attach(session.id(), cursor.as_ref()).await.unwrap();
        assert!(matches!(
            session.attached(attached),
            Continuity::Replaced { .. }
        ));
        until(&mut events, &mut session, |s| !s.is_replaying()).await;
        assert_eq!(fake.resumes(session.id().as_str()), 1, "resumed, not reset");
        assert_eq!(
            &session.entries()[..saved],
            &shown[..saved],
            "the saved turn kept"
        );
        assert_eq!(session.entries().len(), shown.len(), "each entry once");
        assert_eq!(session.inputs().len(), 1, "its approval still asked");
    });
}

/// A long session opens with only its newest saved turns, and pages in
/// the rest, newest page first, until it shows every turn once, in order,
/// back to its first message.
#[test]
fn a_long_session_opens_at_its_newest_turns_and_pages_in_the_rest() {
    const TURNS: usize = 60;
    let fake = FakeDaemon::start(Script {
        replay_turns: TURNS,
        ..Script::default()
    });
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = Session::new(SessionId::from("old"));
        let attached = daemon.attach(session.id(), None).await.unwrap();
        session.attached(attached);
        until(&mut events, &mut session, |s| !s.is_replaying()).await;
        let questions = |session: &Session| -> Vec<String> {
            session
                .entries()
                .iter()
                .filter_map(|entry| match entry {
                    Entry::User(message) => Some(message.text().to_owned()),
                    _ => None,
                })
                .collect()
        };
        let opened = questions(&session).len();
        assert!(
            (1..TURNS).contains(&opened),
            "opened with {opened} of {TURNS} turns"
        );
        assert_eq!(
            questions(&session).last().map(String::as_str),
            Some("Question 59: what does this do?")
        );

        let mut pages = 0;
        while let Some(through) = session.earlier().cloned() {
            let page = daemon.history(session.id(), &through).await.unwrap();
            let added = session.prepend_history(page);
            assert!(added.is_some_and(|added| added > 0), "page {pages}");
            pages += 1;
        }
        assert!(pages > 1, "{pages} pages");
        let all: Vec<String> = (0..TURNS)
            .map(|n| format!("Question {n}: what does this do?"))
            .collect();
        assert_eq!(questions(&session), all);
        assert!(
            matches!(session.entries().first(), Some(Entry::Agent(first)) if first.text() == "replayed")
        );

        let shown = session.entries().len();
        fake.restart();
        let (daemon, mut events) = connect(&fake).await;
        let cursor = session.reattach(None);
        let attached = daemon.attach(session.id(), cursor.as_ref()).await.unwrap();
        session.attached(attached);
        until(&mut events, &mut session, |s| !s.is_replaying()).await;
        assert_eq!(fake.resumes("old"), 1, "resumed, not reset");
        assert_eq!(questions(&session), all);
        assert_eq!(session.entries().len(), shown, "each entry once");
        assert_eq!(session.earlier(), None);
    });
}

/// A prompt sent again with its key, as after a connection that closed
/// before the daemon answered, answers with the turn it started and starts
/// no other.
#[test]
fn a_prompt_sent_again_with_its_key_runs_once() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let session = new_session(&daemon).await;
        let (prompt, key) = (Prompt::from("list files"), PromptKey::generate());
        let turn = daemon.prompt(session.id(), &prompt, &key).await.unwrap();
        // Its turn waits for an approval, so a prompt without the key
        // would be refused as busy.
        let (later, _later_events) = connect(&fake).await;
        let again = later.prompt(session.id(), &prompt, &key).await;
        assert_eq!(again, Ok(turn));
        assert_eq!(fake.prompts(session.id().as_str()), 1);
    });
}

/// A client the daemon detached as fallen behind attaches again with a
/// new session, whose replay rebuilds the surface, once, where it was.
#[test]
fn a_replay_rebuilds_a_surface_once() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        daemon
            .prompt(session.id(), &"gallery".into(), &PromptKey::generate())
            .await
            .unwrap();
        until(&mut events, &mut session, |s| !surfaces(s).is_empty()).await;
        until(&mut events, &mut session, |s| !s.state().is_busy()).await;
        let live = surfaces(&session)
            .into_iter()
            .map(|(call, surface)| (call.to_owned(), surface.to_owned()))
            .collect::<Vec<_>>();
        let drawn = store(&mut session).tree("gallery");
        assert!(drawn.is_some(), "the gallery draws");

        fake.fall_behind(session.id());
        assert_eq!(
            until_detached(&mut events, &mut session).await,
            Detached::Behind
        );
        let mut again = Session::new(session.id().clone());
        again.attached(daemon.attach(again.id(), None).await.unwrap());
        until(&mut events, &mut again, |s| !s.is_replaying()).await;
        let replayed = surfaces(&again)
            .into_iter()
            .map(|(call, surface)| (call.to_owned(), surface.to_owned()))
            .collect::<Vec<_>>();
        assert_eq!(replayed, live);
        assert_eq!(store(&mut again).tree("gallery"), drawn);
    });
}

/// A session's tree and a rewind's preview come from the daemon, and a
/// rewind undoes the turns its preview showed or nothing: once the
/// conversation moved on, as when another client's turn ended, it reads as
/// moved, so the app previews again rather than undo a turn the person
/// never saw. One that goes ahead answers where the conversation went, so
/// the app reads it rather than guess from a detach.
#[test]
fn a_rewind_undoes_the_turns_its_preview_showed_or_nothing() {
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let session = new_session(&daemon).await;
        let id = session.id();
        fake.set_tree(
            id,
            vec![
                tree_start("start"),
                tree_turn("a", "start", Some("cp-a")),
                tree_turn("b", "a", Some("cp-b")),
                tree_turn("c", "b", Some("cp-c")),
            ],
            "c",
        );
        let checkpoint = TreeNodeId::new("cp-b");

        let tree = daemon.session_tree(id).await.unwrap();
        let preview = daemon.rewind_preview(id, &checkpoint).await.unwrap();
        fake.move_tree_tip(id, "b");
        let stale = daemon.rewind_workspace(&preview).await;
        let changes_after_stale = fake.tree_changes(id);
        let again = daemon.rewind_preview(id, &checkpoint).await.unwrap();
        let fresh = daemon.rewind_workspace(&again).await;

        assert_eq!(
            (
                tree.current().map(|row| row.id().clone()),
                preview.plan().turns.clone(),
                stale,
                changes_after_stale,
                again.plan().turns.clone(),
                fresh.map(|answer| (answer.turns, answer.conversation)),
                fake.tree_changes(id),
            ),
            (
                Some(TreeNodeId::new("c")),
                vec![checkpoint.clone(), TreeNodeId::new("cp-c")],
                Err(TreeError::Moved),
                Vec::new(),
                vec![checkpoint.clone()],
                Ok((
                    vec![checkpoint.clone()],
                    RewoundConversation::Moved {
                        to: TreeNodeId::new("a")
                    }
                )),
                vec![TreeChange::Rewind(checkpoint)],
            )
        );
    });
}

/// Turning an MCP server off rewrites its whole entry, which drops any
/// secret the write leaves out: its stored values stay as they were.
#[test]
fn turning_an_mcp_server_off_keeps_its_secrets() {
    let fake = FakeDaemon::start(Script::default());
    let secrets = [
        (rho_ui_core::McpSecretKind::Env, "TOKEN", "t0ken"),
        (
            rho_ui_core::McpSecretKind::Header,
            "Authorization",
            "Bearer x",
        ),
    ];
    fake.edit_mcp_server(
        "docs",
        Some((
            serde_json::json!({"transport": "streamable_http", "url": "https://docs.example/mcp"}),
            &secrets,
        )),
    );
    let (before_value, before) = fake.mcp_server("docs").expect("docs is configured");
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        daemon
            .set_mcp_server_enabled("docs", rho_ui_core::Enablement::Disabled)
            .await
            .expect("the daemon turns it off");
    });
    let (value, after) = fake.mcp_server("docs").expect("docs stays");
    assert_eq!(value["enabled"], false);
    assert_eq!(value["url"], before_value["url"]);
    assert_eq!(after, before, "every secret kept, value and all");
}

/// A new server's entry is written before its values are stored: one the
/// daemon refuses leaves no secret stored for a server that isn't there.
#[test]
fn a_refused_save_stores_nothing() {
    use rho_ui_core::{DraftSource, DraftValue, McpEditError, McpRuns, McpSave, McpServerDraft};
    let fake = FakeDaemon::start(Script::default());
    let mut draft = McpServerDraft::default();
    draft.identity = "linear".to_owned();
    draft.runs = McpRuns::Url;
    // Plain HTTP to another host, which rho's loader refuses.
    draft.url = "http://mcp.linear.app/mcp".to_owned();
    draft.values = vec![DraftValue {
        name: "Authorization".to_owned(),
        source: DraftSource::Secret(Some("Bearer lin_api".to_owned())),
    }];
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let saved = daemon.save_mcp_server(&draft, McpSave::Add).await;
        // Nor does it say that a server which isn't there lacks one.
        assert!(matches!(saved, Err(McpEditError::Daemon(_))), "{saved:?}");
    });
    assert_eq!(fake.mcp_server("linear"), None);
    assert_eq!(fake.stored_secret("linear", "Authorization"), None);
}

/// Moving a server with a new key deletes the old key, writes the entry,
/// then stores the new one. Wherever that stops, no key is stored beside an
/// address it wasn't typed for, and what is gone is said; the same save
/// again ends it.
#[test]
fn a_move_never_leaves_a_key_beside_another_address() {
    use rho_ui_core::fake_daemon::McpFault::{Lost, Refused};
    use rho_ui_core::{
        DraftSource, DraftValue, McpEditError, McpRuns, McpSave, McpServerDraft, SecretStep,
    };
    const OLD: (&str, Option<&str>) = ("https://old.test/mcp", Some("old key"));
    const NEW: (&str, Option<&str>) = ("https://new.test/mcp", Some("new key"));
    // Which write fails, and what is there then.
    let cases = [
        (0, Refused, OLD),
        (0, Lost, (OLD.0, None)),
        (1, Refused, (OLD.0, None)),
        (1, Lost, (NEW.0, None)),
        (2, Refused, (NEW.0, None)),
        (2, Lost, NEW),
    ];
    for (step, fault, want) in cases {
        let case = format!("write {step} {fault:?}");
        let fake = FakeDaemon::start(Script::default());
        let entry = |url: &str| {
            serde_json::json!({"transport": "streamable_http", "url": url,
                "headers_from_secret": ["KEY"]})
        };
        fake.edit_mcp_server("docs", Some((entry(OLD.0), &[])));
        let there = || {
            let (value, _) = fake.mcp_server("docs").expect("docs stays");
            let url = value["url"].as_str().expect("a URL").to_owned();
            (url, fake.stored_secret("docs", "KEY"))
        };
        let as_owned = |(url, key): (&str, Option<&str>)| (url.to_owned(), key.map(str::to_owned));
        block_on(async {
            let (daemon, _events) = connect(&fake).await;
            daemon
                .set_mcp_secret("docs", "KEY", "old key")
                .await
                .expect("it stores");
            let read = daemon
                .mcp_config()
                .await
                .expect("it reads")
                .expect("it serves");
            let mut draft = McpServerDraft::from_entry(&read.servers[0]);
            assert_eq!(draft.runs, McpRuns::Url);
            NEW.0.clone_into(&mut draft.url);
            draft.values = vec![DraftValue {
                name: "KEY".to_owned(),
                source: DraftSource::Secret(Some("new key".to_owned())),
            }];
            fake.fail_mcp_write(step, fault);
            let saved = daemon.save_mcp_server(&draft, McpSave::Edit).await;
            assert_eq!(there(), as_owned(want), "{case}");
            match (step, &saved) {
                // Nothing is gone, and nothing is said to be.
                (0, Err(McpEditError::Daemon(_))) => assert_eq!(fault, Refused),
                (0, Err(McpEditError::Cleared { gone, unsure, .. })) => {
                    assert_eq!((gone.len(), unsure.as_deref()), (0, Some("KEY")), "{case}");
                    assert_eq!(fault, Lost);
                }
                (1, Err(McpEditError::Cleared { gone, .. })) => {
                    assert_eq!((&gone[..], fault), (&["KEY".to_owned()][..], Refused));
                }
                (1, Err(McpEditError::Unanswered { gone, .. })) => {
                    assert_eq!((&gone[..], fault), (&["KEY".to_owned()][..], Lost));
                }
                (2, Ok(left)) => {
                    assert_eq!(left[0].step, SecretStep::Store { cleared: true });
                    assert_eq!(left[0].error.lost_answer(), fault == Lost, "{case}");
                }
                _ => panic!("{case}: {saved:?}"),
            }
            let (daemon, _events) = connect(&fake).await;
            let again = daemon.save_mcp_server(&draft, McpSave::Edit).await;
            assert!(
                matches!(&again, Ok(left) if left.is_empty()),
                "{case}: {again:?}"
            );
            assert_eq!(there(), as_owned(NEW), "{case}");
        });
    }
}

/// The next save of a form deletes what the last one couldn't, though the
/// entry doesn't name it any more. A save stopped between two deletions says
/// which key is gone and which may be.
#[test]
fn a_save_again_deletes_what_the_last_one_could_not() {
    use rho_ui_core::fake_daemon::McpFault;
    use rho_ui_core::{DraftSource, DraftValue, McpEditError, McpSave, McpServerDraft};
    let fake = FakeDaemon::start(Script::default());
    let entry = serde_json::json!({"transport": "stdio", "command": "docs-mcp",
        "env_from_secret": ["A", "B", "OLD"]});
    fake.edit_mcp_server("docs", Some((entry, &[])));
    let typed = |name: &str| DraftValue {
        name: name.to_owned(),
        source: DraftSource::Secret(Some("new".to_owned())),
    };
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        for name in ["A", "B", "OLD"] {
            let stored = daemon.set_mcp_secret("docs", name, "old").await;
            stored.expect("it stores");
        }
        let read = daemon.mcp_config().await.expect("it reads");
        let mut draft = McpServerDraft::from_entry(&read.expect("it serves").servers[0]);
        draft.values = vec![typed("A"), typed("B")];
        fake.fail_mcp_write(1, McpFault::Lost);
        let saved = daemon.save_mcp_server(&draft, McpSave::Edit).await;
        assert!(
            matches!(&saved, Err(McpEditError::Cleared { gone, unsure: Some(unsure), .. })
                if gone[..] == ["A"] && unsure == "B"),
            "{saved:?}"
        );

        // Two deletions, the entry and two values, then OLD's deletion.
        let (daemon, _events) = connect(&fake).await;
        fake.fail_mcp_write(5, McpFault::Refused);
        let saved = daemon.save_mcp_server(&draft, McpSave::Edit).await;
        assert!(
            matches!(&saved, Ok(left) if left[0].name == "OLD"),
            "{saved:?}"
        );
        assert_eq!(fake.stored_secret("docs", "OLD").as_deref(), Some("old"));
        let mut draft = draft.landed();
        let saved = daemon.save_mcp_server(&draft, McpSave::Edit).await;
        assert!(matches!(&saved, Ok(left) if left.is_empty()), "{saved:?}");
        assert_eq!(fake.stored_secret("docs", "OLD"), None);
        assert_eq!(fake.stored_secret("docs", "A").as_deref(), Some("new"));

        // Nor does it go to another command that names it again.
        let stored = daemon.set_mcp_secret("docs", "OLD", "old").await;
        stored.expect("it stores");
        "other-mcp".clone_into(&mut draft.command);
        draft.values.push(DraftValue {
            name: "OLD".to_owned(),
            source: DraftSource::Secret(None),
        });
        let saved = daemon.save_mcp_server(&draft, McpSave::Edit).await;
        assert!(matches!(&saved, Ok(left) if left.is_empty()), "{saved:?}");
        assert_eq!(fake.stored_secret("docs", "OLD"), None);
    });
}

/// Adding a server refuses one of its name, even the same entry, and keeps
/// its key.
#[test]
fn an_add_keeps_the_key_of_a_server_someone_else_added() {
    use rho_ui_core::{DraftSource, DraftValue, McpEditError, McpRuns, McpSave, McpServerDraft};
    let mut draft = McpServerDraft::default();
    draft.identity = "docs".to_owned();
    draft.runs = McpRuns::Url;
    draft.url = "https://docs.test/mcp".to_owned();
    draft.values = vec![DraftValue {
        name: "KEY".to_owned(),
        source: DraftSource::Secret(Some("mine".to_owned())),
    }];
    let fake = FakeDaemon::start(Script::default());
    let entry = serde_json::json!({"transport": "streamable_http",
        "url": "https://docs.test/mcp", "headers_from_secret": ["KEY"]});
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        fake.edit_mcp_server("docs", Some((entry, &[])));
        let stored = daemon.set_mcp_secret("docs", "KEY", "theirs").await;
        stored.expect("it stores");
        let saved = daemon.save_mcp_server(&draft, McpSave::Add).await;
        assert!(matches!(saved, Err(McpEditError::Taken(_))), "{saved:?}");
        assert_eq!(fake.stored_secret("docs", "KEY").as_deref(), Some("theirs"));
    });
}

/// A new key for a server that stays where it is goes straight over the old
/// one, which stays when the store refuses it. A save that finds the entry
/// changed deletes nothing.
#[test]
fn a_save_deletes_no_key_it_need_not() {
    use rho_ui_core::fake_daemon::McpFault;
    use rho_ui_core::{DraftSource, McpEditError, McpSave, McpServerDraft, SecretStep};
    let fake = FakeDaemon::start(Script::default());
    let entry = |command: &str| serde_json::json!({"transport": "stdio", "command": command, "env_from_secret": ["KEY"]});
    fake.edit_mcp_server("docs", Some((entry("docs-mcp"), &[])));
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        daemon
            .set_mcp_secret("docs", "KEY", "old key")
            .await
            .expect("it stores");
        let read = daemon
            .mcp_config()
            .await
            .expect("it reads")
            .expect("it serves");
        let mut draft = McpServerDraft::from_entry(&read.servers[0]);
        draft.values[0].source = DraftSource::Secret(Some("new key".to_owned()));
        // The entry is written as it was, then the key.
        fake.fail_mcp_write(1, McpFault::Refused);
        let saved = daemon.save_mcp_server(&draft, McpSave::Edit).await;
        assert!(
            matches!(&saved, Ok(left) if left[0].step == SecretStep::Store { cleared: false }),
            "{saved:?}"
        );
        assert_eq!(
            fake.stored_secret("docs", "KEY").as_deref(),
            Some("old key")
        );

        "other-mcp".clone_into(&mut draft.command);
        fake.edit_mcp_server("docs", Some((entry("theirs"), &[])));
        let saved = daemon.save_mcp_server(&draft, McpSave::Edit).await;
        assert!(matches!(saved, Err(McpEditError::Changed(_))), "{saved:?}");
        assert_eq!(
            fake.stored_secret("docs", "KEY").as_deref(),
            Some("old key")
        );
    });
}

/// An edit writes over the entry its draft was read from, or nothing: a
/// hand edit made while the form was open is kept, not lost.
#[test]
fn an_edit_keeps_a_hand_edit_made_since_its_read() {
    use rho_ui_core::{McpEditError, McpSave, McpServerDraft};
    let fake = FakeDaemon::start(Script::default());
    let stdio = serde_json::json!({"transport": "stdio", "command": "tidy-mcp"});
    fake.edit_mcp_server("tidy", Some((stdio, &[])));
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let read = daemon
            .mcp_config()
            .await
            .expect("it reads")
            .expect("it serves");
        let entry = read
            .servers
            .iter()
            .find(|entry| entry.identity == "tidy")
            .expect("tidy is there");
        let mut draft = McpServerDraft::from_entry(entry);
        draft.folder = "/srv/tidy".to_owned();
        let edited = serde_json::json!({"transport": "stdio", "command": "tidy-mcp",
            "env_from_secret": ["TIDY_TOKEN"]});
        fake.edit_mcp_server("tidy", Some((edited.clone(), &[])));
        let saved = daemon.save_mcp_server(&draft, McpSave::Edit).await;
        assert!(matches!(saved, Err(McpEditError::Changed(_))), "{saved:?}");
        let (value, _) = fake.mcp_server("tidy").expect("tidy stays");
        assert_eq!(value, edited);
    });
}

/// Test connection starts a draft with the values typed for it and stores
/// none of them. A new server under a name another server has goes
/// unnamed, so it can't borrow that server's stored secrets; an edited one
/// keeps its name, and so its own.
#[test]
fn a_test_stores_nothing_and_borrows_no_other_servers_secrets() {
    use rho_ui_core::fake_daemon::{McpConfigSeed, Probed, MCP_NOTES, MCP_NOTES_SECRET};
    use rho_ui_core::{DraftSource, DraftValue, McpRuns, McpServerDraft};
    let fake = FakeDaemon::start(Script {
        mcp_config: McpConfigSeed::Listed,
        ..Script::default()
    });
    let stored = fake.stored_secret(MCP_NOTES, MCP_NOTES_SECRET);
    assert!(stored.is_some(), "notes has its key stored");
    let added = |source: DraftSource| {
        let mut draft = McpServerDraft::default();
        MCP_NOTES.clone_into(&mut draft.identity);
        draft.runs = McpRuns::Url;
        "https://notes.test/mcp".clone_into(&mut draft.url);
        draft.values = vec![DraftValue {
            name: MCP_NOTES_SECRET.to_owned(),
            source,
        }];
        draft
    };
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        for draft in [
            added(DraftSource::Secret(None)),
            added(DraftSource::Secret(Some("typed".to_owned()))),
        ] {
            daemon.probe_mcp_draft(&draft).await.expect("it tests");
        }
        let read = daemon
            .mcp_config()
            .await
            .expect("it reads")
            .expect("rho reads entries");
        let notes = read
            .servers
            .iter()
            .find(|it| it.identity == MCP_NOTES)
            .expect("notes is saved");
        let edited = McpServerDraft::from_entry(notes);
        daemon.probe_mcp_draft(&edited).await.expect("it tests");
    });
    let probed = |identity: Option<&str>, typed: &[&str]| Probed {
        identity: identity.map(str::to_owned),
        typed: typed.iter().map(|it| (*it).to_owned()).collect(),
    };
    assert_eq!(
        fake.probes(),
        [
            probed(None, &[]),
            probed(None, &[MCP_NOTES_SECRET]),
            probed(Some(MCP_NOTES), &[]),
        ]
    );
    assert_eq!(
        fake.stored_secret(MCP_NOTES, MCP_NOTES_SECRET),
        stored,
        "nothing stored"
    );
}

/// A hook's edit writes over the hook its draft was read from, or
/// nothing: a hand edit made while the form was open is kept.
#[test]
fn a_hook_edit_keeps_a_hand_edit_made_since_its_read() {
    use rho_ui_core::{HookDraft, HookEditError, HooksConfigScope};
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let read = daemon
            .hooks_config(&HooksConfigScope::User)
            .await
            .expect("it reads")
            .expect("it serves");
        let mut draft = HookDraft::from_entry(&read.hooks[0]);
        draft.timeout = "9".to_owned();
        fake.edit_hooks_file(Some(HAND_EDITED_HOOKS));
        let saved = daemon.save_hook(&HooksConfigScope::User, &draft).await;
        assert!(matches!(saved, Err(HookEditError::Changed(_))), "{saved:?}");
    });
    assert_eq!(fake.hooks_file().as_deref(), Some(HAND_EDITED_HOOKS));
}

/// A new hook takes no name its file has: adding one over a hook of the
/// same name, as another client or a hand edit may have added since the
/// form read the file, is refused and leaves the file be.
#[test]
fn a_new_hook_does_not_replace_one_of_its_name() {
    use rho_ui_core::{HookDraft, HookEditError, HooksConfigScope};
    let fake = FakeDaemon::start(Script::default());
    let before = fake.hooks_file();
    block_on(async {
        let (daemon, _events) = connect(&fake).await;
        let mut draft = HookDraft::default();
        "notify".clone_into(&mut draft.id);
        "say done".clone_into(&mut draft.command);
        let saved = daemon.save_hook(&HooksConfigScope::User, &draft).await;
        assert!(matches!(saved, Err(HookEditError::Taken(_))), "{saved:?}");
    });
    assert_eq!(fake.hooks_file(), before);
}

/// The user's hooks file after a hand edit of `notify`'s command.
const HAND_EDITED_HOOKS: &str =
    "version = 1\n\n[[hook]]\nid = \"notify\"\non = \"run_completed\"\n\
                                 command = [\"notify-send\", \"done\"]\ntimeout = \"5s\"\n";
