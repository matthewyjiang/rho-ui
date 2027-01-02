use rho_protocol::{
    methods::{HistoryEvent, SessionHistoryResponse},
    FastModeOptions, ModelChoice as WireModelChoice, ModelOptions as WireModelOptions,
    ModelRef as WireModelRef, PermissionMode as WirePermissionMode, PermissionModeOptions, Replay,
    SessionAttachResponse, StreamId,
};
use serde_json::json;

use super::*;
use crate::{
    input::{Form, Holder, InputChoice},
    options::{ModelChoice, ModelRef, PermissionMode},
    prompt::ImageFormat,
    tool_card::{SearchLine, ToolBody, ToolFact},
    Row, RunEnd, Runtime, Timeline,
};

fn update(value: serde_json::Value) -> SessionUpdate {
    SessionUpdate {
        seq: Seq(0),
        event: serde_json::from_value(value).expect("a valid session event"),
        at: None,
        notification: None,
        after_entry: None,
        about: None,
        origin: None,
    }
}

fn options() -> WireOptions {
    let model = WireModelRef {
        provider: "a".to_owned(),
        model: "org/x".to_owned(),
    };
    WireOptions {
        model: WireModelOptions {
            current: model.clone(),
            auth: "key".to_owned(),
            available: vec![WireModelChoice {
                model,
                label: "X".to_owned(),
                reasoning: None,
            }],
        },
        reasoning: None,
        fast_mode: Some(FastModeOptions { enabled: true }),
        permission_mode: PermissionModeOptions {
            current: WirePermissionMode::Plan,
            available: vec![WirePermissionMode::Auto, WirePermissionMode::Plan],
        },
        commands: Vec::new(),
        added_dirs: Vec::new(),
    }
}

/// An attach response for a session in `state`, whose replay is `replay`
/// events long.
fn attach_response(state: JobState, replay: u64) -> Attached {
    Attached {
        observed: false,
        ended: rho_protocol::SessionBackgroundEndedResponse::new(Vec::new(), 0, 1000),
        answer: Box::new(SessionAttachAnswer::new(SessionAttachResponse {
            stream: StreamId::new("stream"),
            workspace: PathBuf::from("/w"),
            replay: Replay::Reset,
            replay_events: replay,
            state,
            turn: None,
            turn_elapsed_ms: None,
            inputs: Vec::new(),
            title: None,
            options: options(),
            background: Vec::new(),
        })),
    }
}

fn session() -> Session {
    Session::following(SessionId::from("s1"))
}

fn texts(session: &Session) -> Vec<(&'static str, String)> {
    session
        .entries()
        .iter()
        .map(|entry| match entry {
            Entry::User(m) => ("user", m.text().to_owned()),
            Entry::Agent(m) => ("agent", m.text().to_owned()),
            Entry::Thought(m) => ("thought", m.text().to_owned()),
            Entry::Tool(t) => ("tool", t.title().to_owned()),
            Entry::Notice(n) => ("notice", n.title().to_owned()),
            Entry::Compaction(_) => ("compaction", String::new()),
            Entry::Handoff(_) => ("handoff", String::new()),
            Entry::Surface(shown) => ("surface", shown.surface().to_owned()),
            Entry::Child(child) => ("child", child.label().to_owned()),
            Entry::Wake(_) => ("wake", String::new()),
        })
        .collect()
}

/// A real turn from a rho daemon built from `daemon-v3` (bf3af5b): prompt,
/// one bash call, streamed reply.
#[test]
fn recorded_bash_turn_becomes_user_tool_and_agent_rows() {
    let mut session = session();
    for line in include_str!("../tests/fixtures/bash_turn.jsonl").lines() {
        session.apply(update(serde_json::from_str(line).unwrap()));
    }

    let rows = texts(&session);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(rows[0].0, "user");
    assert!(rows[0].1.starts_with("Run `echo hello-from-trace`"));
    assert_eq!(rows[1].0, "tool");
    assert!(rows[1].1.contains("echo hello-from-trace"), "{}", rows[1].1);
    assert_eq!(rows[2].0, "agent");
    assert!(rows[2].1.contains("hello-from-trace"), "{}", rows[2].1);

    let Entry::Tool(tool) = &session.entries()[1] else {
        unreachable!()
    };
    assert_eq!(tool.status(), ToolStatus::Done);
    assert_eq!(tool.kind(), ToolKind::Execute);
    assert!(
        matches!(&tool.content()[0], ToolContent::Text(out) if out.contains("hello-from-trace"))
    );

    assert_eq!(session.state(), &RunState::Idle);
    let usage = session.usage().unwrap();
    assert!(usage.used() > 0 && usage.size().is_some(), "{usage:?}");
}

/// A `sessions` call names the session it acted on once it finished, as
/// rho sends it, and its card's header says where that session's name
/// lies; content without the link, as a later update may send, drops it.
#[test]
fn a_sessions_call_names_its_session_and_where_its_header_says_it() {
    let mut session = Session::following(SessionId::from("lead"));
    let card = json!({"card": {"status": "ok", "family": "default",
        "header": {"kind": "status_first", "identity": "prompted", "detail": "Fix fold jump"},
        "facts": [{"kind": "meta", "text": "\"Now add a test.\""}]}});
    session.apply(update(
        json!({"type": "tool_call", "id": "c1", "title": "prompt 1a2b3c4d",
        "kind": "other", "status": "completed", "display": card,
        "content": [{"type": "text", "text": "{}"},
            {"type": "session", "session": "w1", "call": "named"}]}),
    ));
    let tool = |session: &Session| match session.entries() {
        [Entry::Tool(tool)] => tool.clone(),
        other => panic!("one call, which started no child: {other:?}"),
    };
    let prompted = tool(&session);
    assert_eq!(prompted.session(), Some(&SessionId::from("w1")));
    assert_eq!(prompted.content(), [ToolContent::Text("{}".to_owned())]);
    let card = prompted.card().expect("the daemon sent a card");
    assert_eq!(card.header(), "prompted · Fix fold jump");
    assert_eq!(
        card.detail().map(|at| &card.header()[at]),
        Some("Fix fold jump")
    );

    session.apply(update(json!({"type": "tool_call", "id": "c1",
        "content": [{"type": "text", "text": "{}"}]})));
    assert_eq!(tool(&session).session(), None);
}

/// A call that starts a child places its card after it, once per child:
/// a subagent an `agent` call runs, and a session a `sessions` call
/// started; a call that names a session there before it places none, as a
/// lead prompts a worker it started, or one another session started. A
/// card is labelled as rho says the call showed its run, else as the call
/// reads. The card that delivers a subagent's result joins its child's
/// card, and stays in the transcript, as it opens the turn that reads it;
/// news of the run before it ends, as its asking its parent to act, stays
/// a card of its own.
#[test]
fn a_child_shows_once_as_a_card_that_its_result_joins() {
    let mut session = Session::following(SessionId::from("lead"));
    let call = linking_call;
    let subagent = json!({"type": "subagent", "run": "r1", "session": "sub-1",
        "title": "Find lex's callers"});
    let started = json!({"type": "session", "session": "w1", "call": "started"});
    let named = json!({"type": "session", "session": "w1", "call": "named"});
    let older = json!({"type": "session", "session": "w2"});
    session.apply(call("c1", &subagent));
    session.apply(call("c2", &started));
    session.apply(call("c3", &named));
    session.apply(call("c4", &older));
    // A later update of a call that started a child places no second card.
    session.apply(call("c2", &started));
    session.apply(update(
        json!({"type": "agent_message_chunk", "message": "m1",
        "text": "Both are on it."}),
    ));
    let about_r1 = about_r1;
    session.apply(about_r1(
        "n-1",
        "action_requested",
        "Action requested · explorer",
        "Rebase?",
    ));
    let changed = session.apply(about_r1(
        "n-2",
        "completed",
        "Completed · explorer",
        "14 callers in 6 files.",
    ));
    let rows: Vec<_> = texts(&session).into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(
        rows,
        ["tool", "child", "tool", "child", "tool", "tool", "agent", "notice", "notice"]
    );
    let absorbed: Vec<bool> = session
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            Entry::Notice(notice) => Some(notice.is_absorbed()),
            _ => None,
        })
        .collect();
    assert_eq!(
        absorbed,
        [false, true],
        "only the run's result joins its card"
    );
    assert_eq!(changed, Some(1), "its child's card changed");
    let Some(Entry::Tool(agent)) = session.entries().first() else {
        panic!("the agent call first");
    };
    assert_eq!(
        agent.session(),
        None,
        "a subagent's card opens it, not its call"
    );
    let children: Vec<&ChildCall> = session
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            Entry::Child(child) => Some(child),
            _ => None,
        })
        .collect();
    let labels: Vec<&str> = children.iter().map(|child| child.label()).collect();
    assert_eq!(labels, ["Find lex's callers", "agent"]);
    let result = children[0].result().expect("the result joined its card");
    assert_eq!(result.text.as_deref(), Some("14 callers in 6 files."));
    assert!(children[1].result().is_none());
}

/// A result's card says how its run ended by its outcome, whatever its
/// tone: a stopped run's card reads as an accent, not an error.
#[test]
fn a_result_says_how_its_run_ended() {
    for (outcome, end) in [
        ("completed", RunEnd::Done),
        ("stopped", RunEnd::Stopped),
        ("timed_out", RunEnd::Failed),
    ] {
        let mut session = Session::following(SessionId::from("lead"));
        let link = json!({"type": "subagent", "run": "r1", "session": "sub-1"});
        session.apply(linking_call("c1", &link));
        session.apply(about_r1("n-1", outcome, "Ended · explorer", "Over."));
        let ended = session.entries().iter().find_map(|entry| match entry {
            Entry::Child(child) => child.result().map(|result| result.end),
            _ => None,
        });
        assert_eq!(ended, Some(end), "{outcome}");
    }
}

/// Call `id`, finished, whose content names `link`, as an `agent` call names
/// its subagent and a `sessions` call its session.
fn linking_call(id: &str, link: &serde_json::Value) -> SessionUpdate {
    update(
        json!({"type": "tool_call", "id": id, "title": "agent", "kind": "other",
        "status": "completed", "content": [{"type": "text", "text": "{}"}, link]}),
    )
}

/// A card about subagent run `r1`, in session `sub-1`: notification `id`,
/// of `outcome`, titled `title`, saying `text`.
fn about_r1(id: &str, outcome: &str, title: &str, text: &str) -> SessionUpdate {
    SessionUpdate {
        notification: Some(
            serde_json::from_value(json!({"id": id, "urgency": "notable",
                "subject": {"kind": "subagent", "run": "r1", "session": "sub-1"},
                "items": [{"outcome": outcome,
                    "subject": {"kind": "subagent", "run": "r1", "session": "sub-1"},
                    "text": title}]}))
            .expect("a valid notification"),
        ),
        ..update(json!({"type": "card", "title": title,
            "markdown": text, "plain": "", "tone": "success"}))
    }
}

/// A turn rho begins to read its subagents' results names them, in the
/// order they came: those that came before it, a plain notice between them
/// aside, or after it while it has only compacted, as rho compacts before
/// it delivers. A turn it begins for something else names none. A result
/// is the turn's it came in, or else the next turn's: not a later wake's
/// once a prompt read it, nor once its own turn ended without output.
#[test]
fn a_wake_names_the_agents_whose_results_opened_it() {
    let mut session = session();
    let result = |id: &str, run: &str| {
        let subject = json!({"kind": "subagent", "run": run, "session": format!("sub-{run}")});
        SessionUpdate {
            notification: Some(
                serde_json::from_value(json!({"id": id, "urgency": "notable",
                    "subject": subject, "items": [{"outcome": "completed",
                    "subject": subject, "text": "Completed"}]}))
                .expect("a valid notification"),
            ),
            ..update(json!({"type": "card", "title": "Completed",
                "markdown": "Found it.", "plain": "", "tone": "success"}))
        }
    };
    let chunk = |message: &str| {
        update(json!({"type": "agent_message_chunk", "message": message, "text": "On it."}))
    };
    let state =
        |state: &str, turn: &str| update(json!({"type": "state", "state": state, "turn": turn}));
    for run in ["1", "2", "3", "4", "5", "6", "7"] {
        let link = json!({"type": "subagent", "run": run, "session": format!("sub-{run}")});
        session.apply(linking_call(&format!("c{run}"), &link));
    }
    session.apply(chunk("m1"));
    session.apply(result("n-2", "2"));
    session.apply(update(json!({"type": "notice", "text": "advisor changed"})));
    session.apply(result("n-1", "1"));
    session.apply(state("running", "t1"));
    session.apply(chunk("m2"));
    session.apply(state("idle", "t1"));
    // Background work's end.
    session.apply(state("running", "t2"));
    session.apply(chunk("m3"));
    session.apply(state("idle", "t2"));
    // A turn that compacts first, and fails before any output.
    session.apply(state("running", "t3"));
    session.apply(update(
        json!({"type": "compaction", "id": "k1", "status": {"type": "completed",
        "counts": {"previous_messages": 9, "current_messages": 2,
            "previous_tokens": 900, "current_tokens": 200}}}),
    ));
    session.apply(result("n-3", "3"));
    session.apply(state("idle", "t3"));
    session.apply(result("n-4", "4"));
    session.apply(state("running", "t4"));
    session.apply(chunk("m4"));
    // A result after the reply, in a turn cancelled before it read it.
    session.apply(result("n-5", "5"));
    session.apply(update(
        json!({"type": "turn_ended", "turn": "t4", "outcome": {"type": "cancelled"}}),
    ));
    session.apply(result("n-6", "6"));
    session.apply(state("running", "t5"));
    session.apply(chunk("m5"));
    session.apply(state("idle", "t5"));
    // The prompt after a result reads it.
    session.apply(result("n-7", "7"));
    session.apply(update(json!({"type": "user_message", "message": "u1",
        "content": [{"type": "text", "text": "And?"}]})));
    session.apply(state("idle", "t6"));
    session.apply(state("running", "t7"));
    session.apply(chunk("m7"));
    let entries = session.entries();
    let wakes: Vec<Vec<&str>> = entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Wake(wake) => {
                let children = wake.children(entries);
                Some(
                    children
                        .filter_map(|child| child.link().session())
                        .map(SessionId::as_str)
                        .collect(),
                )
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        wakes,
        [
            vec!["sub-2", "sub-1"],
            vec![],
            vec!["sub-3"],
            vec!["sub-4"],
            vec!["sub-6"],
            vec![]
        ],
        "{:?}",
        texts(&session)
    );
}

/// A subagent's result its card shows has no row, and a running turn's
/// work before and after it is one row, as if it weren't there: it
/// arrives at the turn's next boundary, between two calls.
#[test]
fn work_goes_on_across_a_result_its_childs_card_shows() {
    let mut session = session();
    let read = |id: &str| {
        update(json!({"type": "tool_call", "id": id, "title": "read",
        "kind": "read", "status": "completed"}))
    };
    session.apply(linking_call(
        "c1",
        &json!({"type": "subagent", "run": "r1", "session": "sub-1"}),
    ));
    session.apply(read("c2"));
    session.apply(about_r1(
        "n-1",
        "completed",
        "Completed · explorer",
        "Done.",
    ));
    session.apply(read("c3"));
    let mut timeline = Timeline::default();
    timeline.sync(session.entries());
    assert_eq!(
        timeline.rows(),
        [Row::Work(0..1), Row::Message(1), Row::Work(2..5)]
    );
    assert_eq!(timeline.row_of(3), None, "the result has no row");
    assert_eq!(timeline.row_of(4), Some(2));
}

/// The replay can reach the UI before the attach response does. Nothing of
/// it may be lost, and the response's own state must not undo the replay's.
#[test]
fn events_before_the_attach_response_apply_after_it() {
    let mut session = Session::new(SessionId::from("s1"));
    let early = session.apply(update(
        json!({"type": "agent_message_chunk", "message": "m1", "text": "hello"}),
    ));
    session.apply(update(json!({"type": "state", "state": "running"})));
    assert_eq!(early, None, "held, so it names no row yet");
    assert_eq!(session.entries(), []);
    assert!(session.is_replaying());

    session.attached(attach_response(JobState::Idle, 3));

    assert_eq!(texts(&session), vec![("agent", "hello".to_owned())]);
    assert_eq!(session.state(), &RunState::Running);
    assert!(
        session.is_replaying(),
        "one replayed event is still to come"
    );
    session.apply(update(
        json!({"type": "agent_message_chunk", "message": "m1", "text": " world"}),
    ));
    assert!(!session.is_replaying());
    assert_eq!(texts(&session)[0].1, "hello world");
}

#[test]
fn interleaved_messages_and_tools_keep_first_seen_order() {
    let mut session = session();
    let thought = session.apply(update(
        json!({"type": "thought_chunk", "message": "t1", "text": "thinking"}),
    ));
    let tool = session.apply(update(json!({"type": "tool_call", "id": "c1",
        "title": "read a.rs", "kind": "read", "status": "in_progress"})));
    let message = session.apply(update(
        json!({"type": "agent_message_chunk", "message": "m1", "text": "done"}),
    ));
    assert_eq!((thought, tool, message), (Some(0), Some(1), Some(2)));
    // A late update to the first tool edits it in place.
    let late = session.apply(update(
        json!({"type": "tool_call", "id": "c1", "status": "failed"}),
    ));
    assert_eq!(late, Some(1), "the update names the row it changed");

    assert_eq!(
        texts(&session),
        vec![
            ("thought", "thinking".to_owned()),
            ("tool", "read a.rs".to_owned()),
            ("agent", "done".to_owned()),
        ]
    );
    let Entry::Tool(tool) = &session.entries()[1] else {
        unreachable!()
    };
    assert_eq!(tool.status(), ToolStatus::Failed);
    assert_eq!(tool.title(), "read a.rs", "omitted fields keep their value");
    assert_eq!(tool.kind(), ToolKind::Read);
}

/// A response the provider discarded mid-stream leaves the transcript,
/// thoughts and all, from where it began: the retry streams new messages.
/// The turn says it is retrying, and why, until its next event.
#[test]
fn a_discarded_response_leaves_only_its_retry() {
    let mut session = session();
    let feed = |session: &mut Session, value| session.apply(update(value));
    feed(
        &mut session,
        json!({"type": "agent_message_chunk", "message": "m0", "text": "Looking."}),
    );
    feed(&mut session, json!({"type": "provider_request"}));
    feed(
        &mut session,
        json!({"type": "thought_chunk", "message": "t1", "text": "hmm"}),
    );
    feed(
        &mut session,
        json!({"type": "agent_message_chunk", "message": "m1", "text": "Half an ans"}),
    );
    feed(&mut session, json!({"type": "response_discarded"}));
    assert_eq!(session.take_removed(), Some(1), "from the thought on");
    assert_eq!(session.take_removed(), None, "reported once");
    feed(
        &mut session,
        json!({"type": "provider_retry", "reason": "rate_limit", "retry_after_ms": 30_000}),
    );
    assert!(matches!(
        session.delay(),
        Some(Delay::Retrying {
            reason: RetryReason::RateLimit,
            until: Some(_)
        })
    ));
    feed(&mut session, json!({"type": "provider_request"}));
    assert_eq!(session.delay(), None, "the next event ends the wait");
    feed(
        &mut session,
        json!({"type": "agent_message_chunk", "message": "m2", "text": "The whole answer"}),
    );
    assert_eq!(
        texts(&session),
        vec![
            ("agent", "Looking.".to_owned()),
            ("agent", "The whole answer".to_owned())
        ]
    );
}

/// A reattach to a turn waiting to retry shows the wait, counted from when
/// the retry was sent. What the session reports around the turn, such as
/// the activity that ends every replay, doesn't end it; the turn's next
/// request does.
#[test]
fn a_replayed_retry_waits_out_the_rest_of_its_wait() {
    let mut session = session();
    session.attached(attach_response(JobState::Running, 3));
    // An hour into a day's wait: 23 hours are left at most, as the clock
    // only moves on, and over 22 unless the test stalls for an hour, so
    // the bounds hold on any machine.
    let sent = now() - chrono::TimeDelta::hours(1);
    session.apply(update(json!({"type": "provider_request"})));
    session.apply(SessionUpdate {
        at: Some(sent),
        ..update(
            json!({"type": "provider_retry", "reason": "rate_limit", "retry_after_ms": 86_400_000}),
        )
    });
    session.apply(update(json!({"type": "activity", "state": "active"})));
    assert!(!session.is_replaying());
    let Some(Delay::Retrying {
        reason: RetryReason::RateLimit,
        until: Some(until),
    }) = session.delay()
    else {
        panic!("the turn waits to retry: {:?}", session.delay());
    };
    let left = until.remaining();
    assert!(
        left > Duration::from_hours(22) && left <= Duration::from_hours(23),
        "{left:?} of the wait is left"
    );

    for report in [
        json!({"type": "background", "work": []}),
        json!({"type": "title_changed", "title": "Parser"}),
    ] {
        session.apply(update(report.clone()));
        assert_eq!(
            session.delay(),
            Some(Delay::Retrying {
                reason: RetryReason::RateLimit,
                until: Some(until)
            }),
            "{report}"
        );
    }
    session.apply(update(json!({"type": "provider_request"})));
    assert_eq!(session.delay(), None);
}

/// A turn's answer shows what its chunks didn't, as rho's terminal UI
/// does: a provider may send a reply whole at its end, and the daemon
/// streams only what the provider streamed.
#[test]
fn a_reply_only_the_turns_end_carries_shows() {
    /// What a case is, the events before its turn's end, its answer and
    /// why it stopped, and the rows it should show after the prompt.
    type Case = (
        &'static str,
        Vec<serde_json::Value>,
        (&'static str, &'static str),
        Vec<(&'static str, &'static str)>,
    );
    let chunk = |message: &str, text: &str| json!({"type": "agent_message_chunk", "message": message, "text": text});
    let tool = json!({"type": "tool_call", "id": "c1", "title": "ls", "kind": "execute",
        "status": "completed"});
    let compacted = json!({"type": "compaction", "id": "c1", "status": {"type": "completed",
        "counts": {"previous_messages": 9, "current_messages": 2,
            "previous_tokens": 900, "current_tokens": 200}}});
    let cases: [Case; 6] = [
        (
            "nothing streamed: the whole answer",
            vec![],
            ("Done.", "end_turn"),
            vec![("agent", "Done.")],
        ),
        (
            "part streamed: the rest, in the same message",
            vec![chunk("m1", "The whole")],
            ("The whole answer", "end_turn"),
            vec![("agent", "The whole answer")],
        ),
        (
            "a step after the streamed text: a later step's answer",
            vec![chunk("m1", "Looking."), tool.clone()],
            ("Found it.", "end_turn"),
            vec![
                ("agent", "Looking."),
                ("tool", "ls"),
                ("agent", "Found it."),
            ],
        ),
        (
            "all streamed: nothing more",
            vec![chunk("m1", "Done."), tool.clone(), chunk("m2", "Done.")],
            ("Done.", "end_turn"),
            vec![("agent", "Done."), ("tool", "ls"), ("agent", "Done.")],
        ),
        (
            "another reply streamed, as after a restart: left as shown",
            vec![chunk("m1", "Half an ans")],
            ("The whole answer", "end_turn"),
            vec![("agent", "Half an ans")],
        ),
        (
            "a command's answer, which a replay of `/compact` doesn't hold: nothing",
            vec![chunk("m1", "Looking."), tool, compacted],
            ("context compacted", "command"),
            vec![("agent", "Looking."), ("tool", "ls"), ("compaction", "")],
        ),
    ];
    for (case, events, (answer, stop), want) in cases {
        let mut session = session();
        session.apply(update(json!({"type": "user_message", "message": "u1",
            "content": [{"type": "text", "text": "go"}]})));
        for event in events {
            session.apply(update(event));
        }
        session.apply(update(json!({"type": "turn_ended", "turn": "t1",
            "outcome": {"type": "answered", "text": answer, "stop": stop}})));
        let mut want: Vec<_> = want
            .into_iter()
            .map(|(kind, text)| (kind, text.to_owned()))
            .collect();
        want.insert(0, ("user", "go".to_owned()));
        assert_eq!(texts(&session), want, "{case}");
    }

    // A turn the daemon began itself opens with a wake, as when it streams.
    let mut session = session();
    session.apply(update(
        json!({"type": "state", "state": "running", "turn": "t2"}),
    ));
    session.apply(update(json!({"type": "turn_ended", "turn": "t2",
        "outcome": {"type": "answered", "text": "Done.", "stop": "end_turn"}})));
    assert_eq!(
        texts(&session),
        vec![("wake", String::new()), ("agent", "Done.".to_owned())]
    );
}

/// A compaction holds the turn up from its start to its end, whatever
/// comes between.
#[test]
fn a_compaction_lasts_until_it_ends() {
    let mut session = session();
    session.apply(update(json!({"type": "compaction", "id": "c1",
        "status": {"type": "started"}})));
    session.apply(update(json!({"type": "provider_request"})));
    assert_eq!(session.delay(), Some(Delay::Compacting));
    session.apply(update(json!({"type": "compaction", "id": "c1",
        "status": {"type": "failed", "error": "no"}})));
    assert_eq!(session.delay(), None);
}

/// A turn waits for a slot while its job says it is queued, before it
/// starts or mid-turn, whatever its compaction does meanwhile, and no
/// longer once it runs again or ends.
#[test]
fn a_queued_turn_waits_until_it_runs_or_ends() {
    let mut session = session();
    let state = |state: &str| update(json!({"type": "state", "state": state, "turn": "t1"}));
    session.apply(state("queued"));
    assert_eq!(session.delay(), Some(Delay::Queued));
    assert!(session.state().is_busy(), "a queued turn is under way");
    session.apply(state("running"));
    assert_eq!(session.delay(), None);

    // Queued mid-compaction: the compaction goes on behind the wait.
    session.apply(update(json!({"type": "compaction", "id": "c1",
        "status": {"type": "started"}})));
    session.apply(state("queued"));
    session.apply(update(json!({"type": "compaction", "id": "c1",
        "status": {"type": "failed", "error": "no"}})));
    assert_eq!(session.delay(), Some(Delay::Queued), "still waits");
    session.apply(update(json!({"type": "compaction", "id": "c2",
        "status": {"type": "started"}})));
    session.apply(state("running"));
    assert_eq!(session.delay(), Some(Delay::Compacting), "the slot came");

    session.apply(state("queued"));
    session.apply(update(
        json!({"type": "turn_ended", "turn": "t1", "outcome": {"type": "cancelled"}}),
    ));
    assert_eq!(session.delay(), None, "a cancelled turn waits no more");
}

/// A finished compaction is a row where it happened, live or replayed as rho
/// replays a saved one, its end alone. Only a `/compact` turn's reply, which
/// says the same again, is left out.
#[test]
fn a_compaction_is_a_row_and_only_a_command_drops_its_reply() {
    let started = |trigger: &str| {
        json!({"type": "compaction", "id": "c1",
            "status": {"type": "started", "trigger": trigger}})
    };
    let completed = json!({"type": "compaction", "id": "c1", "status": {"type": "completed",
        "counts": {"previous_messages": 9, "current_messages": 2,
            "previous_tokens": 900, "current_tokens": 200}}});
    let prompt = json!({"type": "user_message", "message": "u1",
        "content": [{"type": "text", "text": "go"}]});
    let reply = json!({"type": "agent_message_chunk", "message": "m1", "text": "done"});
    let replayed = vec![prompt.clone(), completed.clone(), reply.clone()];
    let automatic = vec![
        prompt.clone(),
        started("automatic"),
        completed.clone(),
        reply.clone(),
    ];
    let command = vec![prompt, started("command"), completed, reply];
    for (name, events, kinds) in [
        ("replayed", replayed, &["user", "compaction", "agent"][..]),
        ("automatic", automatic, &["user", "compaction", "agent"]),
        ("command", command, &["user", "compaction"]),
    ] {
        let mut session = Session::new(SessionId::from("s1"));
        let replayed_events = if name == "replayed" { 3 } else { 0 };
        session.attached(attach_response(JobState::Idle, replayed_events));
        if name != "replayed" {
            session.apply(update(json!({"type": "state", "state": "running"})));
        }
        for event in events {
            session.apply(update(event));
        }
        let shown: Vec<_> = texts(&session).into_iter().map(|(kind, _)| kind).collect();
        assert_eq!(shown, kinds, "{name}");
        let compaction = session
            .entries()
            .iter()
            .find_map(|entry| match entry {
                Entry::Compaction(compaction) => Some(*compaction),
                _ => None,
            })
            .expect("a compaction row");
        assert_eq!(
            compaction,
            Compaction {
                before: ContextSize {
                    messages: 9,
                    tokens: 900
                },
                after: ContextSize {
                    messages: 2,
                    tokens: 200
                },
            },
            "{name}"
        );
    }
}

/// A handoff is one entry from its `handoff` events and its compaction,
/// live or replayed as rho replays a saved one: running until the
/// compaction ends, then done, with the summary the event sent again
/// carries, or failed, and gone once cancelled. It ran between turns, so
/// after an answered turn it opens no wake.
#[test]
fn a_handoff_is_one_entry_that_its_compaction_ends() {
    let status = |status| json!({"type": "compaction", "id": "h1", "status": status});
    let started = status(json!({"type": "started", "trigger": "handoff"}));
    let handoff = json!({"type": "handoff", "compaction": "h1", "handoff": {
        "from": {"runtime": "rho", "model": {"provider": "a", "model": "opus"}},
        "to": {"runtime": "antigravity"},
        "permission_mode_change": {"from": "auto", "to": "plan"}}});
    let mut summarized = handoff.clone();
    summarized["handoff"]["summary"] = json!("## Exact next step");
    let completed = status(
        json!({"type": "completed", "counts": {"previous_messages": 9,
        "current_messages": 2, "previous_tokens": 900, "current_tokens": 200}}),
    );
    let failed = status(json!({"type": "failed", "error": "rate limited"}));
    let cancelled = status(json!({"type": "cancelled"}));
    let turn = [
        json!({"type": "user_message", "message": "u1",
            "content": [{"type": "text", "text": "go"}]}),
        json!({"type": "agent_message_chunk", "message": "m1", "text": "done"}),
        json!({"type": "turn_ended", "turn": "t1",
            "outcome": {"type": "answered", "text": "done", "stop": "end_turn"}}),
    ];
    let moves = HandoffMove {
        from: HandoffSide {
            runtime: Some(Runtime::Rho),
            model: Some(ModelRef::new("a", "opus")),
        },
        to: HandoffSide {
            runtime: Some(Runtime::Antigravity),
            model: None,
        },
        mode_change: Some(PermissionModeChange {
            from: PermissionMode::Auto,
            to: PermissionMode::Plan,
        }),
        summary: None,
    };
    let summary = HandoffMove {
        summary: Some("## Exact next step".to_owned()),
        ..moves.clone()
    };
    let size = |messages, tokens| ContextSize { messages, tokens };
    let done = HandoffState::Done(Compaction {
        before: size(9, 900),
        after: size(2, 200),
    });
    let shown = |session: &Session| -> Vec<(&str, Option<(HandoffMove, HandoffState)>)> {
        let handoff = |entry: &Entry| match entry {
            Entry::Handoff(handoff) => Some((handoff.moves.clone(), handoff.state.clone())),
            _ => None,
        };
        let kinds = texts(session).into_iter().map(|(kind, _)| kind);
        kinds.zip(session.entries().iter().map(handoff)).collect()
    };
    let rate_limited = HandoffState::Failed("rate limited".to_owned());
    for (name, replayed, events, state) in [
        (
            "done",
            0,
            vec![&started, &handoff, &summarized, &completed],
            Some(done.clone()),
        ),
        ("replayed", 5, vec![&summarized, &completed], Some(done)),
        (
            "failed",
            0,
            vec![&started, &handoff, &failed],
            Some(rate_limited),
        ),
        ("cancelled", 0, vec![&started, &handoff, &cancelled], None),
    ] {
        let mut session = Session::new(SessionId::from("s1"));
        session.attached(attach_response(JobState::Idle, replayed));
        for event in turn.iter().chain(events) {
            session.apply(update(event.clone()));
            let last = shown(&session).pop().and_then(|(_, handoff)| handoff);
            if replayed == 0 && *event == handoff {
                assert_eq!(last, Some((moves.clone(), HandoffState::Running)), "{name}");
            }
        }
        let removed = state.is_none().then_some(2);
        let mut want = vec![("user", None), ("agent", None)];
        want.extend(state.map(|state| {
            let named = match state {
                HandoffState::Done(_) => summary.clone(),
                _ => moves.clone(),
            };
            ("handoff", Some((named, state)))
        }));
        assert_eq!(shown(&session), want, "{name}");
        assert_eq!(session.take_removed(), removed, "{name}");
    }
}

/// Only `/handoff`'s reply, which says again what its handoff did, stays
/// out: its handoff arrives live, after its prompt, and stays on the
/// session's model. A turn that hands off to its model first, after a
/// replayed conversation, keeps its reply. So does the turn after a quiet
/// session compacted, which hands off to the same model with no turn, also
/// one that began just before and waited for it.
#[test]
fn only_a_handoff_commands_reply_stays_out() {
    let side = |model: &str| json!({"runtime": "rho", "model": {"provider": "a", "model": model}});
    let user = |text: &str| {
        json!({"type": "user_message", "message": format!("u-{text}"),
            "content": [{"type": "text", "text": text}]})
    };
    let reply = |text: &str| json!({"type": "agent_message_chunk", "message": format!("m-{text}"), "text": text});
    let ended = |stop: &str| {
        json!({"type": "turn_ended", "turn": "t2",
            "outcome": {"type": "answered", "text": "said", "stop": stop}})
    };
    let handoff = |from: &str, to: &str| {
        [
            json!({"type": "compaction", "id": "h1",
                "status": {"type": "started", "trigger": "handoff"}}),
            json!({"type": "handoff", "compaction": "h1",
                "handoff": {"from": side(from), "to": side(to)}}),
            json!({"type": "compaction", "id": "h1", "status": {"type": "completed",
                "counts": {"previous_messages": 9, "current_messages": 2,
                    "previous_tokens": 900, "current_tokens": 200}}}),
        ]
    };
    let replayed = [user("go"), reply("done")];
    let before_turn = handoff("opus", "sonnet").into_iter().chain([
        user("next"),
        reply("said"),
        ended("end_turn"),
    ]);
    let running = json!({"type": "state", "state": "running", "turn": "t2"});
    let quiet = || handoff("sonnet", "sonnet").into_iter();
    let next = [user("next"), reply("said"), ended("end_turn")];
    let after_quiet = quiet().chain([running.clone()]).chain(next.clone());
    let waited_for_quiet = [running.clone()].into_iter().chain(quiet()).chain(next);
    let command = [running, user("/handoff")]
        .into_iter()
        .chain(handoff("sonnet", "sonnet"))
        .chain([reply("handed off"), ended("command")]);
    let cases: [(&str, Vec<serde_json::Value>, Vec<&str>); 4] = [
        (
            "a handoff before the turn",
            before_turn.collect(),
            vec!["user", "agent", "handoff", "user", "agent"],
        ),
        (
            "/handoff",
            command.collect(),
            vec!["user", "agent", "user", "handoff"],
        ),
        (
            "a turn after a quiet compaction",
            after_quiet.collect(),
            vec!["user", "agent", "handoff", "user", "agent"],
        ),
        (
            "a turn that waited for a quiet compaction",
            waited_for_quiet.collect(),
            vec!["user", "agent", "handoff", "user", "agent"],
        ),
    ];
    for (name, live, want) in cases {
        let mut session = Session::new(SessionId::from("s1"));
        // The two events of `replayed`.
        session.attached(attach_response(JobState::Idle, 2));
        for event in replayed.iter().chain(&live) {
            session.apply(update(event.clone()));
        }
        let kinds: Vec<&str> = texts(&session).into_iter().map(|(kind, _)| kind).collect();
        assert_eq!(kinds, want, "{name}");
    }
}

/// The daemon sends an edit as the old and new text; viewers read a patch,
/// which names the file from the session's workspace. A move comes as the
/// source's deletion, the new file and the move, and reads as one patch
/// that renames the file; a deletion no paired move names stays one.
#[test]
fn tool_diffs_become_git_patches() {
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 0));
    session.apply(update(
        json!({"type": "tool_call", "id": "c1", "title": "edit",
        "content": [
            {"type": "diff", "path": "/w/a.rs", "old_text": "one\ntwo\n", "new_text": "one\n2\n"},
            {"type": "diff", "path": "/elsewhere/new.rs", "new_text": "fresh\n"},
            {"type": "diff", "path": "/w/old.rs", "old_text": "keep\nold\n", "new_text": "", "deleted": true},
            {"type": "diff", "path": "/w/new.rs", "new_text": "keep\nnew\n"},
            {"type": "moved", "from": "/w/old.rs", "path": "/w/new.rs"},
            {"type": "diff", "path": "/w/gone.rs", "old_text": "bye\n", "new_text": "", "deleted": true},
            {"type": "moved", "from": "/w/gone.rs", "path": "/w/nowhere.rs"},
        ]}),
    ));
    let Entry::Tool(tool) = &session.entries()[0] else {
        unreachable!()
    };
    assert_eq!(
        tool.content(),
        &[
            ToolContent::Diff {
                path: PathBuf::from("/w/a.rs"),
                patch: "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n\
                        @@ -1,2 +1,2 @@\n one\n-two\n+2\n"
                    .to_owned(),
            },
            ToolContent::Diff {
                path: PathBuf::from("/elsewhere/new.rs"),
                patch: "diff --git a/elsewhere/new.rs b/elsewhere/new.rs\n--- /dev/null\n\
                        +++ b/elsewhere/new.rs\n@@ -0,0 +1 @@\n+fresh\n"
                    .to_owned(),
            },
            ToolContent::Diff {
                path: PathBuf::from("/w/new.rs"),
                patch: "diff --git a/old.rs b/new.rs\nrename from old.rs\nrename to new.rs\n\
                        --- a/old.rs\n+++ b/new.rs\n@@ -1,2 +1,2 @@\n keep\n-old\n+new\n"
                    .to_owned(),
            },
            ToolContent::Diff {
                path: PathBuf::from("/w/gone.rs"),
                patch: "diff --git a/gone.rs b/gone.rs\n--- a/gone.rs\n+++ /dev/null\n\
                        @@ -1 +0,0 @@\n-bye\n"
                    .to_owned(),
            },
        ]
    );
}

/// A replayed move's card counts both paths as files and names neither, so
/// its change is named by the path it moved to, which can come before it.
#[test]
fn a_replayed_move_changes_its_new_path() {
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 0));
    session.apply(update(
        json!({"type": "tool_call", "id": "c1", "title": "apply_patch",
        "kind": "move", "locations": [{"path": "/w/old.rs"}, {"path": "/w/new.rs"}]}),
    ));
    session.apply(update(
        json!({"type": "tool_call", "id": "c1", "status": "completed",
        "content": [{"type": "text", "text": "Success."}],
        "display": {"card": {"status": "ok", "family": "file_diff",
            "header": {"kind": "call", "verb": "apply_patch", "primary": "2 files"},
            "facts": [{"kind": "diff_stat", "added": 1, "removed": 0}],
            "body": {"kind": "diff", "lines": [{"kind": "added", "line": 1, "text": "x"}]}}}}),
    ));
    let Entry::Tool(tool) = &session.entries()[0] else {
        unreachable!()
    };
    let paths: Vec<_> = crate::presentation::shown_patches(tool)
        .map(|(path, _)| path)
        .collect();
    assert_eq!(paths, [Path::new("new.rs")]);
}

/// Calls from a real rho 3 daemon, streamed and finished: each keeps the
/// daemon's last card, which says what to show a person, while its content
/// stays what the model read.
#[test]
fn recorded_tool_cards_say_what_to_show() {
    let workspace = "/home/matthewjiang/.t3/worktrees/rho-ui/t3-27b0095d-da83f35b4b7ad271";
    let mut session = Session::new(SessionId::from("s1"));
    let mut attached = attach_response(JobState::Idle, 0);
    attached.answer.response.workspace = PathBuf::from(workspace);
    session.attached(attached);
    for line in include_str!("../tests/fixtures/tool_cards.jsonl").lines() {
        session.apply(update(serde_json::from_str(line).unwrap()));
    }
    let tool = |id: &str| {
        session
            .entries()
            .iter()
            .find_map(|entry| match entry {
                Entry::Tool(tool) if tool.id() == id => Some(tool),
                _ => None,
            })
            .expect("the fixture has the call")
    };
    let card = |id: &str| tool(id).card().expect("the daemon sent a card");

    // An edit: its line names the file, and its diff comes from the whole
    // texts; the receipt the model read ("edited ...; replaced 1
    // occurrence(s)" and the file) is not for a person.
    let edit = tool("toolu_01RghnHvEDT7oj5H9pau361o");
    assert_eq!(edit.label(), "str_replace(crates/rho-ui/src/main.rs)");
    assert_eq!(
        edit.card().map(ToolCard::facts),
        Some(
            &[ToolFact::Changed {
                added: 1,
                removed: 0
            }][..]
        )
    );
    assert_eq!(crate::presentation::shown_patches(edit).count(), 1);
    assert!(matches!(&edit.content()[0], ToolContent::Text(text) if text.starts_with("edited ")));
    assert!(
        matches!(&edit.content()[1], ToolContent::Diff { patch, .. }
            if patch.starts_with("diff --git a/crates/rho-ui/src/main.rs b/crates/rho-ui/src/main.rs\n")),
        "named from the workspace: {:?}",
        edit.content()[1]
    );

    // A failed command: its line is the command, its output shows without
    // the `stdout:` and `exit code:` wrapping, and only a nonzero exit is a
    // fact; the timeout budget is not.
    let command = tool("toolu_01GUrshmfQYBReaMtpbZi4yD");
    assert_eq!(command.status(), ToolStatus::Failed);
    assert!(command
        .label()
        .starts_with("cd ~/.cargo/registry/src/*/gpui-base-0.9.0/src;"));
    let card_text = |card: &ToolCard| match card.body() {
        ToolBody::Text(text) => text.clone(),
        other => panic!("a text body, not {other:?}"),
    };
    assert_eq!(
        card(command.id()).facts(),
        [ToolFact::Stat("exit 1".to_owned())]
    );
    let output = card_text(card(command.id()));
    assert!(output.contains("pub struct Observed<E>"), "{output}");
    assert!(
        !output.contains("stdout:") && !output.contains("exit code"),
        "{output}"
    );

    // A read: one line with how much it read, and nothing to open; the
    // file it read was for the model.
    let read = card("toolu_01LDcGvKTsB46oLXUwq5WTfF");
    assert_eq!(
        read.header(),
        "read_file(crates/rho-ui/src/ui_tests.rs:296-325)"
    );
    assert_eq!(read.facts(), [ToolFact::Stat("32 lines".to_owned())]);
    assert_eq!(read.body(), &ToolBody::None);

    // A search: what matched, file by file, with where the pattern matched
    // each line. rho 3 counts the matches for its fact from grep's old
    // `path:line:text` output, so the fact disagrees with the tool's own
    // count, which stays as a note.
    let search = card("toolu_01CM4t1CVpETbujQDpJJASqx");
    assert_eq!(
        search.facts(),
        [ToolFact::Stat("13 matches in 2 files".to_owned())]
    );
    let ToolBody::Search(lines) = search.body() else {
        panic!("a search body, not {:?}", search.body());
    };
    assert_eq!(
        lines[..2],
        [
            SearchLine::File("crates/rho-ui/src/transcript.rs".to_owned()),
            SearchLine::Hit {
                line: 3,
                text:
                    "//! [`crate::work`]. A finished turn's working folds behind one \"Worked for\""
                        .to_owned(),
                matches: vec![std::ops::Range { start: 65, end: 75 }],
            },
        ]
    );
    let files = lines
        .iter()
        .filter(|line| matches!(line, SearchLine::File(_)))
        .count();
    assert_eq!(files, 4);
    assert_eq!(
        lines.last(),
        Some(&SearchLine::Note("8 matches in 4 files".to_owned()))
    );

    // A failure says why once, as a fact, not again as output.
    let failed = card("call_cad01bbb216f46d5b2abbf6b2a3f2d5d");
    assert_eq!(
        failed.facts(),
        [ToolFact::Error(
            "Firecrawl search returned malformed results".to_owned()
        )]
    );
    assert_eq!(failed.body(), &ToolBody::None);

    // A checklist: one note per item.
    let todo = card("call_acfc85fafd694632a0490ea6fbb9bb97");
    assert_eq!(todo.header(), "todo");
    assert_eq!(todo.facts().len(), 4);
    assert!(matches!(&todo.facts()[0], ToolFact::Note(item) if item.starts_with("▸ Audit")));
}

/// A failed turn says why in its `turn_ended`; the `state` after it must not
/// wipe that out.
#[test]
fn a_failed_turn_keeps_its_reason_past_the_job_state() {
    let mut session = session();
    session.apply(update(
        json!({"type": "state", "state": "running", "turn": "t1"}),
    ));
    assert!(session.state().is_busy());
    session.apply(update(json!({"type": "turn_ended", "turn": "t1",
        "outcome": {"type": "failed",
                    "error": {"kind": "provider", "message": "provider failed: invalid response"}}})));
    session.apply(update(
        json!({"type": "state", "state": "failed", "turn": "t1"}),
    ));
    assert_eq!(
        session.state(),
        &RunState::Failed("provider failed: invalid response".to_owned())
    );

    // The next turn clears it, and a turn the daemon's restart cut short,
    // which sends no `turn_ended`, still stops being busy.
    session.apply(update(
        json!({"type": "state", "state": "running", "turn": "t2"}),
    ));
    session.apply(update(
        json!({"type": "state", "state": "interrupted", "turn": "t2"}),
    ));
    assert_eq!(session.state(), &RunState::Idle);
}

#[test]
fn options_become_the_settings_the_ui_lays_out() {
    let mut session = session();
    session.apply(update(
        json!({"type": "options_changed", "options": options()}),
    ));
    let config = session.options().expect("options were applied");
    let modes = config.permission_mode().expect("known permission mode");
    assert_eq!(modes.current(), PermissionMode::Plan);
    assert_eq!(
        modes.available(),
        [PermissionMode::Auto, PermissionMode::Plan]
    );
    assert_eq!(config.model().current(), &ModelRef::new("a", "org/x"));
    assert_eq!(
        config.model().current_choice().map(ModelChoice::label),
        Some("X")
    );
    assert_eq!(session.auth(), Some("key"));
    assert_eq!(
        config.reasoning(),
        None,
        "no reasoning option: the model's cannot be configured"
    );
    assert_eq!(config.fast_mode(), Some(true));
}

/// The daemon can read the settings for an attach before it takes a change,
/// and answer the attach after it: what the change was answered with stays,
/// until an event brings newer ones. A later attach's settings are newer.
#[test]
fn an_attach_answered_late_keeps_the_settings_changed_meanwhile() {
    let model = |session: &Session| session.options().map(|o| o.model().current().clone());
    let on = |name: &str| {
        let mut options = options();
        options.model.current.model = name.to_owned();
        options
    };
    let picked = SessionOptions::from_wire(&on("picked"));
    let newer = json!({"type": "options_changed", "options": on("newer")});

    let mut session = Session::new(SessionId::from("s1"));
    session.set_options(picked.clone());
    session.attached(attach_response(JobState::Idle, 0));
    assert_eq!(model(&session), Some(ModelRef::new("a", "picked")));
    session.reattach(None);
    session.attached(attach_response(JobState::Idle, 0));
    assert_eq!(model(&session), Some(ModelRef::new("a", "org/x")));

    session.reattach(None);
    session.set_options(picked);
    session.apply(update(newer));
    session.attached(attach_response(JobState::Idle, 0));
    assert_eq!(model(&session), Some(ModelRef::new("a", "newer")));
}

fn approval(id: u64) -> serde_json::Value {
    json!({"type": "input_requested", "request": {"id": id, "ask": {
        "kind": "approval",
        "source": {"kind": "built_in_tool", "name": "bash"},
        "operation": {"kind": "run_process", "program": "cargo", "args": ["test"], "cwd": "/w"},
        "reason": "runs a command"}}})
}

#[test]
fn requests_open_once_and_close_when_any_client_answers() {
    let mut session = session();
    session.apply(update(approval(7)));
    // A reset's replay may repeat a request the attach response listed.
    session.apply(update(approval(7)));
    assert_eq!(session.inputs().len(), 1);
    let Form::Choices { choices, .. } = session.inputs()[0].form() else {
        panic!("an approval is answered by choosing");
    };
    let ids: Vec<_> = choices.iter().map(InputChoice::id).collect();
    assert_eq!(ids, ["allow-once", "allow-session", "deny"]);

    session.apply(update(
        json!({"type": "input_resolved", "id": 7, "resolution": "answered"}),
    ));
    assert_eq!(session.inputs(), []);
}

/// A question a session holds waits on that session, not the person, and
/// becomes the person's when rho moves it to them: the stream says so, as
/// each move up the chain of holders.
#[test]
fn a_question_is_the_persons_once_no_session_holds_it() {
    let mut session = session();
    session.apply(update(
        json!({"type": "input_requested", "request": {"id": 3,
        "ask": {"kind": "question", "title": "Which base?", "questions": []},
        "told_starter": true, "held_by": "orchestrator"}}),
    ));
    let holder = |session: &Session| session.inputs()[0].holder().clone();
    let held = |id: &str| Holder::Session(SessionId::from(id));
    assert_eq!(holder(&session), held("orchestrator"));
    assert!(!session.waits_on_person());

    session.apply(update(
        json!({"type": "input_holder_changed", "id": 3, "held_by": "lead"}),
    ));
    assert_eq!(holder(&session), held("lead"));
    assert!(!session.waits_on_person());

    session.apply(update(json!({"type": "input_holder_changed", "id": 3})));
    assert_eq!(holder(&session), Holder::Person);
    assert!(session.waits_on_person());
}

/// A question with a timeout keeps it until a client holds it; one the
/// deadline answered says what the agent continued with, in case the user
/// meant to answer, as a question: it never folds on the rail.
#[test]
fn a_timed_out_question_leaves_the_answer_the_agent_continued_with() {
    let question = |id: u64| {
        update(json!({"type": "input_requested", "request": {"id": id,
            "ask": {"kind": "question", "title": "Which?", "questions": [{"id": "q",
                "prompt": "Pick", "selection": "one", "allow_other": false, "required": true,
                "choices": [{"value": "a", "label": "A"}]}]},
            "timeout": {"deadline_ms": 1, "reason": "r",
                "answer": {"kind": "answers", "answers": {"q": ["a"]}}}}}))
    };
    let mut session = session();
    session.apply(question(1));
    session.apply(update(json!({"type": "input_held", "id": 1})));
    assert_eq!(session.inputs()[0].timeout(), None, "held");
    session.apply(update(
        json!({"type": "input_resolved", "id": 1, "resolution": "answered"}),
    ));
    assert!(session.entries().is_empty(), "an answer leaves no notice");

    session.apply(question(2));
    let changed = session.apply(update(
        json!({"type": "input_resolved", "id": 2, "resolution": "timed_out"}),
    ));
    assert_eq!(session.inputs(), []);
    assert_eq!(changed, Some(0));
    match session.entries() {
        [Entry::Notice(notice)] => {
            assert_eq!(notice.title(), "Timed out; continued with A");
            assert_eq!(notice.tone(), NoticeTone::Accent);
        }
        other => panic!("the transcript holds {other:?}"),
    }
}

/// A timed question queued behind an older request counts nothing down
/// until the daemon starts its clock. The one the attach listed starts
/// from the event's deadline; the one that came after stays queued, as
/// the event names only the first. A held one stays held, and an id nobody
/// knows changes nothing.
#[test]
fn a_queued_question_counts_down_once_its_clock_starts() {
    let question = |id: u64| {
        json!({"id": id,
            "ask": {"kind": "question", "title": "Which?", "questions": [{"id": "q",
                "prompt": "Pick", "selection": "one", "allow_other": false, "required": true,
                "choices": [{"value": "a", "label": "A"}]}]},
            "timeout": {"deadline_ms": 1_000, "queued": true, "reason": "r",
                "answer": {"kind": "answers", "answers": {"q": ["a"]}}}})
    };
    let mut session = session();
    let mut attached = attach_response(JobState::WaitingForInput, 0);
    attached.answer.response.inputs =
        vec![serde_json::from_value(question(1)).expect("a valid request")];
    session.attached(attached);
    for id in [2, 3] {
        session.apply(update(
            json!({"type": "input_requested", "request": question(id)}),
        ));
    }
    session.apply(update(json!({"type": "input_held", "id": 3})));
    let now = UNIX_EPOCH + Duration::from_secs(10);
    let left = |session: &Session| -> Vec<Option<Option<Duration>>> {
        let timeouts = session.inputs().iter().map(InputRequest::timeout);
        timeouts
            .map(|timeout| timeout.map(|timeout| timeout.remaining(now)))
            .collect()
    };
    assert_eq!(
        left(&session),
        [Some(None), Some(None), None],
        "two queued, one held"
    );

    for id in [1, 3, 99] {
        session.apply(update(
            json!({"type": "input_timeout_started", "id": id, "deadline_ms": 70_000}),
        ));
    }
    assert_eq!(
        left(&session),
        [Some(Some(Duration::from_secs(60))), Some(None), None],
        "the first counts down from the event's deadline"
    );
}

/// The steer's answer and its `user_message` reach the UI on separate
/// paths, in either order.
#[test]
fn a_steer_waits_until_it_applies_and_comes_back_if_the_turn_drops_it() {
    let applied = |id: &str| {
        update(json!({"type": "user_message", "message": format!("u-{id}"),
            "content": [{"type": "text", "text": "use tabs"}], "steer": id}))
    };
    let mut session = session();
    session.apply(update(
        json!({"type": "state", "state": "running", "turn": "t1"}),
    ));

    session.steer_sent(SteerId("a".to_owned()), "use tabs".into());
    let pending: Vec<_> = session
        .pending_steers()
        .map(|steer| steer.prompt().text())
        .collect();
    assert_eq!(pending, ["use tabs"]);
    session.apply(applied("a"));
    assert_eq!(session.pending_steers().count(), 0);

    session.apply(applied("b"));
    session.steer_sent(SteerId("b".to_owned()), "use tabs".into());
    assert_eq!(
        session.pending_steers().count(),
        0,
        "it had already applied"
    );

    // Dropped steers come back as one message, attachments and all.
    let image = |byte: u8| Attachment::Image(Image::new(ImageFormat::Png, vec![byte]));
    let never_read = Prompt::new("never read".to_owned(), vec![image(1)]);
    session.steer_sent(SteerId("c".to_owned()), never_read);
    session.steer_sent(
        SteerId("d".to_owned()),
        Prompt::new(String::new(), vec![image(2)]),
    );
    session.apply(update(
        json!({"type": "turn_ended", "turn": "t1", "outcome": {"type": "cancelled"}}),
    ));
    assert_eq!(session.pending_steers().count(), 0);
    assert_eq!(
        session.take_dropped_steers(),
        Some(Prompt::new(
            "never read".to_owned(),
            vec![image(1), image(2)]
        ))
    );
    assert_eq!(session.state(), &RunState::Cancelled);
}

/// A steer the provider took can't be withdrawn, whether the daemon says
/// so before or after its answer to the steer reaches the UI.
#[test]
fn a_steer_the_provider_took_cannot_be_withdrawn() {
    let delivered = |id: &str| update(json!({"type": "steering_delivered", "id": id}));
    let mut session = session();
    session.apply(update(
        json!({"type": "state", "state": "running", "turn": "t1"}),
    ));
    session.steer_sent(SteerId("a".to_owned()), "use tabs".into());
    session.apply(delivered("a"));
    session.apply(delivered("b"));
    session.steer_sent(SteerId("b".to_owned()), "and spaces".into());
    session.steer_sent(SteerId("c".to_owned()), "not yet".into());
    let withdrawable: Vec<_> = session
        .pending_steers()
        .map(|steer| (steer.prompt().text(), steer.can_withdraw()))
        .collect();
    assert_eq!(
        withdrawable,
        [
            ("use tabs", false),
            ("and spaces", false),
            ("not yet", true)
        ]
    );
}

/// A daemon killed before the provider's request ended lists a steer that the
/// provider had already taken as unread again. It can be taken back then.
#[test]
fn a_new_daemon_says_anew_which_steers_were_taken() {
    let attach = |stream: &str| {
        let mut attached = attach_response(JobState::Running, 0);
        attached.answer.response.stream = StreamId::new(stream);
        let steer = rho_protocol::methods::QueuedMessage::new(
            rho_protocol::TurnId::new("t2"),
            "use tabs",
            0,
            None,
        );
        let queue = rho_protocol::methods::SessionQueue::new(false, vec![steer.steering()], None);
        *attached.answer = attached.answer.with_queue(queue);
        attached
    };
    let delivered = |session: &Session| session.queue().messages[0].delivered;
    let mut session = session();
    session.attached(attach("before"));
    session.apply(update(json!({"type": "steering_delivered", "id": "t2"})));
    assert!(delivered(&session), "the provider has it");
    session.reattach(None);
    session.attached(attach("before"));
    assert!(delivered(&session), "the same daemon says no more of it");
    session.reattach(None);
    session.attached(attach("after"));
    assert!(!delivered(&session));
}

/// A steer's answer can arrive after its whole turn. One the model read
/// must not come back as dropped, and one it never read must not wait on.
#[test]
fn a_steer_answered_after_its_turn_ended_is_settled_at_once() {
    let mut session = session();
    session.apply(update(
        json!({"type": "state", "state": "running", "turn": "t1"}),
    ));
    session.apply(update(json!({"type": "user_message", "message": "u-a",
        "content": [{"type": "text", "text": "read"}], "steer": "a"})));
    session.apply(update(
        json!({"type": "turn_ended", "turn": "t1", "outcome": {"type": "cancelled"}}),
    ));
    session.apply(update(
        json!({"type": "state", "state": "cancelled", "turn": "t1"}),
    ));

    session.steer_sent(SteerId("a".to_owned()), "read".into());
    session.steer_sent(SteerId("b".to_owned()), "unread".into());

    assert_eq!(session.pending_steers().count(), 0);
    assert_eq!(session.take_dropped_steers(), Some("unread".into()));
}

fn turn(id: &str) -> TurnId {
    TurnId::from_wire(&rho_protocol::TurnId::new(id))
}

/// The answer to a prompt and its turn's events reach the UI on separate
/// paths. Whichever comes first, the session runs for exactly the turn.
#[test]
fn a_prompts_answer_and_its_turns_events_may_come_in_either_order() {
    // The answer first: the session runs before any event says so.
    let mut session = session();
    session.turn_began(&turn("t1"), None);
    assert_eq!(session.state(), &RunState::Running);
    session.apply(update(
        json!({"type": "state", "state": "running", "turn": "t1"}),
    ));
    session.apply(update(json!({"type": "turn_ended", "turn": "t1",
        "outcome": {"type": "answered", "text": "", "stop": "end_turn"}})));
    assert_eq!(session.state(), &RunState::Idle);

    // The whole turn first: the late answer must not start it again.
    session.turn_began(&turn("t1"), None);
    assert_eq!(session.state(), &RunState::Idle);

    // A turn the daemon's restart cut short ends without a `turn_ended`.
    session.apply(update(
        json!({"type": "state", "state": "running", "turn": "t2"}),
    ));
    session.apply(update(
        json!({"type": "state", "state": "interrupted", "turn": "t2"}),
    ));
    session.turn_began(&turn("t2"), Some(&turn("t1")));
    assert_eq!(session.state(), &RunState::Idle);

    // Nor when another turn ended after it, as one of the daemon's own.
    session.turn_began(&turn("t1"), None);
    assert_eq!(session.state(), &RunState::Idle);
}

/// A turn the daemon begins by itself, to deliver finished background work,
/// opens with a wake row, so it is a turn of its own. A prompt's turn opens
/// with its prompt, even after a notice the daemon sent first. A turn under
/// way when the session was attached opens nothing as it runs on.
#[test]
fn a_turn_without_a_prompt_opens_with_a_wake() {
    let ended = |session: &mut Session, id: &str| {
        session.apply(update(json!({"type": "turn_ended", "turn": id,
            "outcome": {"type": "answered", "text": "", "stop": "end_turn"}})));
        session.apply(update(
            json!({"type": "state", "state": "completed", "turn": id}),
        ));
    };
    let turn = |session: &mut Session, id: &str, first: serde_json::Value| {
        session.apply(update(
            json!({"type": "state", "state": "running", "turn": id}),
        ));
        session.apply(update(first));
        ended(session, id);
    };
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Running, 1));
    // Running since before the attach: the replay's state is history.
    session.apply(update(
        json!({"type": "state", "state": "running", "turn": "t0"}),
    ));
    session.apply(update(
        json!({"type": "agent_message_chunk", "message": "m0", "text": "still going"}),
    ));
    ended(&mut session, "t0");
    turn(
        &mut session,
        "t1",
        json!({"type": "user_message", "message": "u1", "content": [{"type": "text", "text": "hi"}]}),
    );
    turn(
        &mut session,
        "t2",
        json!({"type": "agent_message_chunk", "message": "m2", "text": "it exited"}),
    );
    // A notice before the prompt's echo, as a settings change sends.
    session.apply(update(
        json!({"type": "state", "state": "running", "turn": "t3"}),
    ));
    session.apply(update(json!({"type": "notice", "text": "advisor changed"})));
    turn(
        &mut session,
        "t3",
        json!({"type": "user_message", "message": "u3", "content": [{"type": "text", "text": "go"}]}),
    );
    let kinds: Vec<&str> = texts(&session).into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(kinds, ["agent", "user", "wake", "agent", "notice", "user"]);
}

/// A replay marks no turn starts, so a card after the agent's reply opens
/// the daemon's turn that delivers it, with a `/compact` turn's compaction
/// between them too; a card a turn's tool calls lead to, or one before a
/// prompt, does not.
#[test]
fn a_replay_opens_a_wake_at_a_card_after_the_reply() {
    let card =
        || json!({"type": "card", "title": "Done", "markdown": "", "plain": "", "tone": "neutral"});
    let tool = |id: &str| json!({"type": "tool_call", "id": id, "title": "read", "kind": "read"});
    let say = |id: &str| json!({"type": "agent_message_chunk", "message": id, "text": "ok"});
    let saved = [
        json!({"type": "user_message", "message": "u1", "content": [{"type": "text", "text": "go"}]}),
        tool("t1"),
        card(),
        say("m1"),
        card(),
        tool("t2"),
        say("m2"),
        json!({"type": "compaction", "id": "c1", "status": {"type": "completed", "counts":
            {"previous_messages": 9, "current_messages": 1, "previous_tokens": 900, "current_tokens": 90}}}),
        card(),
        tool("t3"),
        say("m3"),
        card(),
        json!({"type": "user_message", "message": "u2", "content": [{"type": "text", "text": "more"}]}),
        say("m4"),
    ];
    let mut replayed = Session::new(SessionId::from("s2"));
    let events = u64::try_from(saved.len()).expect("a short history");
    replayed.attached(attach_response(JobState::Idle, events));
    for event in saved {
        replayed.apply(update(event));
    }
    assert!(!replayed.is_replaying());
    let kinds: Vec<&str> = texts(&replayed).into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(
        kinds,
        [
            "user",
            "tool",
            "notice",
            "agent",
            "notice",
            "wake",
            "tool",
            "agent",
            "compaction",
            "notice",
            "wake",
            "tool",
            "agent",
            "notice",
            "user",
            "agent"
        ]
    );
}

/// A session that falls behind mid-turn, and attaches again with its cursor
/// after the turn ended, carries on with the rest of that turn: the attach's
/// idle state starts no turn of the daemon's own, and the reply it streamed
/// before still answers the turn.
#[test]
fn a_turn_that_ended_while_detached_runs_on_in_its_tail() {
    let mut session = session();
    session.attached(attach_response(JobState::Idle, 0));
    session.apply(update(
        json!({"type": "state", "state": "running", "turn": "t1"}),
    ));
    session.apply(update(
        json!({"type": "user_message", "message": "u1", "content": [{"type": "text", "text": "go"}]}),
    ));
    session.apply(update(
        json!({"type": "tool_call", "id": "c1", "title": "read", "kind": "read"}),
    ));
    session.apply(update(
        json!({"type": "agent_message_chunk", "message": "m1", "text": "done"}),
    ));

    session.reattach(None);
    let mut tail = attach_response(JobState::Idle, 2);
    tail.answer.response.replay = Replay::Tail;
    assert_eq!(session.attached(tail), Continuity::Kept);
    session.apply(update(json!({"type": "turn_ended", "turn": "t1",
        "outcome": {"type": "answered", "text": "done", "stop": "end_turn"}})));
    session.apply(update(
        json!({"type": "state", "state": "completed", "turn": "t1"}),
    ));

    assert!(!session.is_replaying());
    let kinds: Vec<&str> = texts(&session).into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(kinds, ["user", "tool", "agent"]);
}

/// A message refused because a turn was under way is due once a turn ended
/// after it was sent and none runs: not while the refusing turn runs, and
/// at once if that turn ended before the refusal came back.
#[test]
fn a_held_message_is_due_once_a_later_turn_ended() {
    let run = |session: &mut Session, id: &str| {
        session.apply(update(
            json!({"type": "state", "state": "running", "turn": id}),
        ));
    };
    let end = |session: &mut Session, id: &str| {
        session.apply(update(json!({"type": "turn_ended", "turn": id,
            "outcome": {"type": "answered", "text": "", "stop": "end_turn"}})));
        session.apply(update(
            json!({"type": "state", "state": "completed", "turn": id}),
        ));
    };
    let mut session = session();
    run(&mut session, "t1");
    end(&mut session, "t1");

    // Sent after t1; the daemon's own t2 refused it.
    let sent_after = session.ended_turn().cloned();
    run(&mut session, "t2");
    session.hold("one".into(), sent_after);
    session.hold("two".into(), None);
    assert_eq!(session.take_due(), None, "t2 still runs");
    end(&mut session, "t2");
    assert_eq!(session.take_due(), Some("one\ntwo".into()));
    assert_eq!(session.held(), None);

    // The refusing turn ended before the refusal came back.
    run(&mut session, "t3");
    let sent_after = session.ended_turn().cloned();
    end(&mut session, "t3");
    session.hold("three".into(), sent_after);
    assert_eq!(session.take_due(), Some("three".into()));

    // Idle with no turn ended since: the refusing turn's events are late.
    let sent_after = session.ended_turn().cloned();
    session.hold("four".into(), sent_after);
    assert_eq!(session.take_due(), None);
    assert_eq!(session.take_held(), Some("four".into()));
}

/// A session waits on its running background work until the daemon says
/// it settled, as it does when all that runs is a service; a daemon that
/// never says leaves all running work counted.
#[test]
fn a_session_waits_on_running_work_until_it_settles() {
    let mut session = session();
    let activity = |state: &str| update(json!({"type": "activity", "state": state}));
    session.apply(update(json!({"type": "background", "work": [{"item":
        {"kind": "process", "id": "p1"}, "title": "npm run dev", "status": "running"}]})));
    let mut waits = vec![session.waits_on_background()];
    for state in ["active", "settled"] {
        session.apply(activity(state));
        waits.push(session.waits_on_background());
    }
    assert_eq!(waits, [true, true, false], "unknown, active, settled");
}

/// Work that ended stays in the session's record of ended work after the
/// daemon drops it from its list, once, in the order it ended.
#[test]
fn ended_background_work_outlives_the_daemons_list() {
    let mut session = session();
    let list = |work: serde_json::Value| update(json!({"type": "background", "work": work}));
    let process = |id: &str, status: &str| json!({"item": {"kind": "process", "id": id}, "title": id, "status": status});
    session.apply(list(json!([
        process("a", "running"),
        process("b", "running")
    ])));
    assert_eq!(session.ended_background(), []);
    session.apply(list(json!([
        process("a", "running"),
        process("b", "cancelled")
    ])));
    session.apply(list(json!([
        process("a", "completed"),
        process("b", "cancelled")
    ])));
    session.apply(list(json!([])));

    assert_eq!(session.background(), []);
    let ended: Vec<_> = session
        .ended_background()
        .iter()
        .map(|work| (work.title(), work.status()))
        .collect();
    assert_eq!(
        ended,
        [
            ("b", BackgroundStatus::Cancelled),
            ("a", BackgroundStatus::Completed)
        ]
    );
}

/// A session attached again adds what the daemon kept of its ended work,
/// each piece once though it saw it end before or the attach lists it, as
/// the daemon last says it ended, as for work run again under its ID; work
/// that ended out of the daemon's sight, or as a newer daemon says, as
/// ended. Work it saw running that
/// the daemon no longer lists once the attachment caught up ended while it
/// was away, unless the replay showed how; work still running is followed
/// as any other, and ends unseen too if a live list drops it while it runs.
#[test]
fn a_reattached_session_settles_its_background_work_once_caught_up() {
    let process = |id: &str, status: &str| json!({"item": {"kind": "process", "id": id}, "title": id, "status": status});
    let listed = |work: &[(&str, &str)]| {
        json!(work
            .iter()
            .map(|(id, status)| process(id, status))
            .collect::<Vec<_>>())
    };
    let ended = |session: &Session| -> Vec<(String, BackgroundStatus)> {
        session
            .ended_background()
            .iter()
            .map(|work| (work.title().to_owned(), work.status()))
            .collect()
    };
    let mut session = session();
    session.apply(update(json!({"type": "background", "work": listed(&[
        ("seen", "failed"),
        ("away", "running"),
        ("replayed", "running"),
        ("still", "running")
    ])})));
    session.reattach(None);
    let mut response = attach_response(JobState::Idle, 2);
    response.answer.response.background =
        serde_json::from_value(listed(&[("still", "running"), ("told", "completed")]))
            .expect("a valid list");
    let kept = |id: &str, status: &str| {
        let mut work = process(id, status);
        work["started_at"] = json!(1);
        work
    };
    let kept = [
        kept("seen", "failed"),
        kept("again", "completed"),
        kept("gone", "lost"),
        kept("newer", "paused"),
        kept("again", "failed"),
        kept("told", "completed"),
    ];
    response.ended = serde_json::from_value(json!({"work": kept, "dropped": 3, "limit": 1000}))
        .expect("a valid answer");
    session.attached(response);
    session.apply(update(json!({"type": "background",
        "work": listed(&[("replayed", "completed"), ("still", "running")])})));
    let caught_up = [
        ("seen".to_owned(), BackgroundStatus::Failed),
        ("again".to_owned(), BackgroundStatus::Failed),
        ("gone".to_owned(), BackgroundStatus::Ended),
        ("newer".to_owned(), BackgroundStatus::Ended),
        ("told".to_owned(), BackgroundStatus::Completed),
        ("replayed".to_owned(), BackgroundStatus::Completed),
    ];
    assert_eq!(
        ended(&session),
        caught_up,
        "the daemon's ended work, each piece once, and nothing ended unseen while the replay runs"
    );
    assert_eq!(session.ended_background_dropped(), 3);
    session.apply(update(
        json!({"type": "background", "work": listed(&[("still", "running")])}),
    ));
    assert_eq!(
        ended(&session)[caught_up.len()..],
        [("away".to_owned(), BackgroundStatus::Ended)]
    );
    assert_eq!(session.background()[0].status(), BackgroundStatus::Running);

    session.apply(update(json!({"type": "background", "work": listed(&[])})));
    assert_eq!(
        ended(&session).last(),
        Some(&("still".to_owned(), BackgroundStatus::Ended))
    );
}

/// `ui` calls as a rho daemon sends them: a surface takes its place after
/// the call that showed it, once however often the call repeats it, out
/// of the run of tool calls, so a view that folds the run keeps it
/// showing.
#[test]
fn a_ui_calls_surface_is_placed_once_after_the_call() {
    let mut session = session();
    let mut placed = Vec::new();
    for line in include_str!("../tests/fixtures/ui_surface.jsonl").lines() {
        session.apply(update(serde_json::from_str(line).unwrap()));
        placed.extend(
            session
                .take_placed_surfaces()
                .into_iter()
                .map(|placed| placed.shown().call().to_owned()),
        );
    }
    assert_eq!(placed, ["toolu_ui_1", "toolu_ui_2"]);
    assert_eq!(
        texts(&session),
        [
            ("tool", "ui(merge)".to_owned()),
            ("surface", "merge".to_owned()),
            ("tool", "git merge fix".to_owned()),
            ("tool", "ui(merge)".to_owned()),
            ("surface", "merge".to_owned()),
        ]
    );
    let mut timeline = Timeline::default();
    timeline.sync(session.entries());
    assert_eq!(
        timeline.rows(),
        [
            Row::Work(0..1),
            Row::Message(1),
            Row::Work(2..4),
            Row::Message(4),
        ]
    );
}

/// From a daemon that sends no times, only what this client saw arrive
/// live has a time. A replay of the whole conversation over it keeps the
/// times this client saw up to the first entry that differs, and that
/// one's if it is the same message.
#[test]
fn only_live_entries_know_when_they_arrived() {
    let user = |id: &str, text: &str| {
        update(json!({"type": "user_message", "message": id,
            "content": [{"type": "text", "text": text}]}))
    };
    let notice = || update(json!({"type": "notice", "text": "PR merged"}));
    let arrived = |session: &Session| -> Vec<bool> {
        session
            .entries()
            .iter()
            .map(|entry| match entry {
                Entry::User(message) => message.arrived().is_some(),
                Entry::Notice(notice) => notice.arrived().is_some(),
                other => panic!("no {other:?} was sent"),
            })
            .collect()
    };
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 2));
    session.apply(user("u1", "replayed"));
    session.apply(notice());
    session.apply(user("u2", "live"));
    session.apply(notice());
    session.apply(user("u3", "live too"));
    assert_eq!(arrived(&session), [false, false, true, true, true]);

    let Continuity::Replaced { shown, .. } = session.attached(attach_response(JobState::Idle, 5))
    else {
        panic!("a reset replays the whole conversation");
    };
    session.apply(user("u1", "replayed"));
    session.apply(notice());
    session.apply(user("u2", "edited"));
    session.apply(notice());
    session.apply(user("u3", "live too"));
    assert_eq!(arrived(&session), [false; 5]);
    assert_eq!(
        session.keep_arrivals(&shown),
        2,
        "the edited message differs"
    );
    assert_eq!(arrived(&session), [false, false, true, false, false]);
}

/// A starter deleted while disconnected is absent from the new state
/// prefix, even when the conversation resumes after a saved entry.
#[test]
fn a_resume_after_an_entry_forgets_a_deleted_starter() {
    let mut session = session();
    session.apply(SessionUpdate {
        after_entry: Some(EntryId::new("e1")),
        ..update(json!({"type": "started_sessions_source", "session": "lead", "overridden": false}))
    });
    assert!(session.started_sessions_source().is_some());
    let mut resumed = attach_response(JobState::Idle, 0);
    resumed.answer.response.replay = Replay::Tail;
    resumed.answer.resumed_after = session.reattach(None).unwrap().entry;
    assert!(resumed.answer.resumed_after.is_some());
    session.attached(resumed);
    assert!(session.started_sessions_source().is_none());
}

/// A resume after a saved entry takes the session back to the first event
/// that marked it, which rho may mark again, and replays the rest once. A
/// turn's end that rho marks shows its answer, which the chunks left
/// unfinished, once: whether the resume ends that turn again, or rho, its
/// outcome cleared by the next turn, doesn't.
#[test]
fn a_resume_after_an_entry_shows_each_entry_once() {
    let marked = |value: serde_json::Value, entry: &str| SessionUpdate {
        after_entry: Some(EntryId::new(entry)),
        ..update(value)
    };
    let user = |id: &str| json!({"type": "user_message", "message": id, "content": [{"type": "text", "text": id}]});
    let ended = json!({"type": "turn_ended", "turn": "t1",
        "outcome": {"type": "answered", "text": "Hello world", "stop": "end_turn"}});
    let listed = json!({"type": "background", "work": []});
    // rho stamps the first event after the turn's save: its end, or what
    // it said changed before it.
    let stamped_end = || vec![marked(ended.clone(), "e1")];
    let stamped_list = || vec![marked(listed.clone(), "e1"), update(ended.clone())];
    let cases = [
        (
            "t1 ends again",
            stamped_end(),
            vec![marked(ended.clone(), "e1"), update(user("u2"))],
        ),
        (
            "t1's outcome is gone",
            stamped_end(),
            vec![marked(user("u2"), "e1")],
        ),
        (
            "a list before t1's end, which ends again",
            stamped_list(),
            [stamped_list(), vec![update(user("u2"))]].concat(),
        ),
        (
            "a list before t1's end, whose outcome is gone",
            stamped_list(),
            vec![marked(user("u2"), "e1")],
        ),
    ];
    for (case, live_end, replay) in cases {
        let mut session = Session::new(SessionId::from("s1"));
        session.attached(attach_response(JobState::Idle, 0));
        session.apply(update(user("u1")));
        session.apply(update(
            json!({"type": "agent_message_chunk", "message": "m1", "text": "Hello wor"}),
        ));
        for update in live_end {
            session.apply(update);
        }
        // rho marks the entry again after a turn that saved no row.
        session.apply(marked(user("u2"), "e1"));
        session.apply(update(
            json!({"type": "agent_message_chunk", "message": "m2", "text": "Lost"}),
        ));

        let cursor = session.reattach(None).expect("events arrived");
        assert_eq!(cursor.entry, Some(EntryId::new("e1")), "{case}");
        let mut resumed = attach_response(JobState::Idle, u64::try_from(replay.len()).unwrap());
        resumed.answer.response.replay = Replay::Tail;
        resumed.answer.resumed_after = Some(EntryId::new("e1"));
        assert!(
            matches!(
                session.attached(resumed),
                Continuity::Replaced { kept: 2, .. }
            ),
            "{case}"
        );
        for update in replay {
            session.apply(update);
        }
        assert_eq!(
            texts(&session),
            [
                ("user", "u1".to_owned()),
                ("agent", "Hello world".to_owned()),
                ("user", "u2".to_owned()),
            ],
            "{case}"
        );
    }
}

/// A replay cut short and resumed after an entry keeps the surfaces it
/// placed before that entry for the view to draw, which draws none until
/// caught up: the resume won't place them again.
#[test]
fn a_resume_keeps_the_surfaces_a_cut_replay_placed() {
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 100));
    for line in include_str!("../tests/fixtures/ui_surface.jsonl").lines() {
        session.apply(update(serde_json::from_str(line).unwrap()));
    }
    session.apply(SessionUpdate {
        after_entry: Some(EntryId::new("e1")),
        ..update(json!({"type": "user_message", "message": "u1",
            "content": [{"type": "text", "text": "u1"}]}))
    });

    session.reattach(None).expect("events arrived");
    let mut resumed = attach_response(JobState::Idle, 1);
    resumed.answer.response.replay = Replay::Tail;
    resumed.answer.resumed_after = Some(EntryId::new("e1"));
    session.attached(resumed);
    let placed: Vec<String> = session
        .take_placed_surfaces()
        .into_iter()
        .map(|placed| placed.shown().call().to_owned())
        .collect();
    assert_eq!(placed, ["toolu_ui_1", "toolu_ui_2"]);
}

/// Older history put before a turn under way keeps what follows indexed
/// to the same entries: a discarded response drops only its own reply,
/// and a resume after the window's first entry keeps the page.
#[test]
fn older_history_keeps_the_turn_and_the_saved_point_in_place() {
    let user = |id: &str| {
        json!({"type": "user_message", "message": id,
        "content": [{"type": "text", "text": id}]})
    };
    let mut session = Session::new(SessionId::from("s1"));
    let mut windowed = attach_response(JobState::Running, 0);
    windowed.answer.earlier = Some(EntryId::new("e0"));
    session.attached(windowed);
    session.apply(SessionUpdate {
        after_entry: Some(EntryId::new("e0")),
        ..update(user("u1"))
    });
    session.apply(update(json!({"type": "provider_request"})));
    session.apply(update(
        json!({"type": "agent_message_chunk", "message": "m1", "text": "partial"}),
    ));
    let through = session.earlier().cloned().expect("the window left u0 out");
    // u0 came from another session, which a page says as a replay does.
    let mut u0 = HistoryEvent::new(serde_json::from_value(user("u0")).unwrap());
    u0.origin = Some(MessageOrigin::session(
        rho_protocol::SessionId::new("w1"),
        None,
    ));
    let page = SessionHistoryResponse::new(vec![u0], None);
    assert_eq!(
        session.prepend_history(HistoryPage::from_wire(through, page)),
        Some(1)
    );
    assert_eq!(session.earlier(), None);
    let Some(Entry::User(paged)) = session.entries().first() else {
        panic!("u0 paged in first");
    };
    assert_eq!(
        paged.origin(),
        Some(&Origin::Session {
            on: None,
            id: SessionId::from("w1"),
            title: None
        })
    );

    session.apply(update(json!({"type": "response_discarded"})));
    let shown = [("user", "u0".to_owned()), ("user", "u1".to_owned())];
    assert_eq!(texts(&session), shown);

    session.reattach(None).expect("events arrived");
    let mut resumed = attach_response(JobState::Idle, 1);
    resumed.answer.response.replay = Replay::Tail;
    resumed.answer.resumed_after = Some(EntryId::new("e0"));
    session.attached(resumed);
    session.apply(update(user("u1")));
    assert_eq!(texts(&session), shown);
}

/// Conversations whose calls open in older history than they end, each with
/// its parts, oldest first: the last is what a session opens with, each other
/// a page.
fn split_conversations() -> Vec<(&'static str, Vec<Vec<serde_json::Value>>)> {
    let content = |id: &str| match id {
        "ui" => json!([{"type": "surface", "surface": "s", "messages": []}]),
        "agent" => json!([{"type": "subagent", "run": "r1", "title": "Look around"}]),
        _ => json!([{"type": "text", "text": id}]),
    };
    // As rho sends them: only the opening names the call, and a `ui` call's
    // has its surface.
    let opens = |id: &str| {
        let mut opened = json!({"type": "tool_call", "id": id, "title": format!("read {id}"),
            "kind": "read", "status": "in_progress"});
        if id == "ui" {
            opened["content"] = content(id);
        }
        opened
    };
    let ends = |id: &str| {
        json!({"type": "tool_call", "id": id, "status": "completed",
        "content": content(id)})
    };
    let cancelled = |id: &str| json!({"type": "tool_call", "id": id, "status": "cancelled"});
    let prompt = || {
        json!({"type": "user_message", "message": "u1",
        "content": [{"type": "text", "text": "go"}]})
    };
    let reply = || json!({"type": "agent_message_chunk", "message": "m1", "text": "done"});
    vec![
        (
            "one call",
            vec![vec![prompt(), opens("a")], vec![ends("a"), reply()]],
        ),
        (
            "a batch, in its middle",
            vec![
                vec![prompt(), opens("a"), opens("b"), opens("c"), ends("a")],
                vec![ends("b"), cancelled("c"), reply()],
            ],
        ),
        (
            "a call that still runs",
            vec![
                vec![prompt(), opens("a"), opens("b"), ends("a")],
                vec![json!({"type": "tool_call", "id": "b", "status": "in_progress"})],
            ],
        ),
        (
            "two pages apart",
            vec![
                vec![prompt(), opens("a"), opens("b"), opens("c")],
                vec![ends("a"), ends("b")],
                vec![ends("c"), reply()],
            ],
        ),
        (
            "a page between them, with more of the call",
            vec![
                vec![prompt(), opens("a")],
                vec![json!({"type": "tool_call", "id": "a", "status": "in_progress"})],
                vec![ends("a"), reply()],
            ],
        ),
        (
            "a page of nothing else",
            vec![vec![prompt()], vec![opens("a")], vec![ends("a"), reply()]],
        ),
        (
            "a subagent's card",
            vec![vec![prompt(), opens("agent")], vec![ends("agent"), reply()]],
        ),
        (
            "a surface",
            vec![
                vec![prompt(), opens("ui"), opens("a")],
                vec![ends("ui"), ends("a"), reply()],
            ],
        ),
    ]
}

/// A call whose opening is in older history than its result has one place
/// once that history is there, as a whole replay shows it: named by its
/// opening, done as its result says, with one surface or card, in order. One
/// with no result yet still runs. A resume that sends the result again, but
/// not the opening, leaves it whole.
#[test]
fn a_call_split_by_a_page_of_older_history_shows_once() {
    let calls = |session: &Session| -> Vec<(ToolStatus, ToolKind, Vec<ToolContent>)> {
        let tools = session.entries().iter().filter_map(|entry| match entry {
            Entry::Tool(tool) => Some((tool.status(), tool.kind(), tool.content().to_vec())),
            _ => None,
        });
        tools.collect()
    };
    for (case, parts) in split_conversations() {
        let mut whole = session();
        for event in parts.concat() {
            whole.apply(update(event));
        }
        let mut parts = parts.into_iter().rev();
        let window = parts.next().expect("what the session opens with");
        let mut session = Session::new(SessionId::from("s1"));
        let mut attach = attach_response(JobState::Idle, 0);
        attach.answer.earlier = Some(EntryId::new("e0"));
        session.attached(attach);
        let send_window = |session: &mut Session| {
            for (n, event) in window.iter().enumerate() {
                session.apply(SessionUpdate {
                    after_entry: (n == 0).then(|| EntryId::new("e0")),
                    ..update(event.clone())
                });
            }
        };
        send_window(&mut session);
        while let Some(page) = parts.next() {
            let through = session.earlier().cloned().expect("a page is left");
            let events = page
                .into_iter()
                .map(|event| HistoryEvent::new(serde_json::from_value(event).unwrap()))
                .collect();
            let earlier = (parts.len() > 0).then(|| EntryId::new("older"));
            let page = SessionHistoryResponse::new(events, earlier);
            session
                .prepend_history(HistoryPage::from_wire(through, page))
                .expect("the page joins");
        }
        assert_eq!(texts(&session), texts(&whole), "{case}");
        assert_eq!(calls(&session), calls(&whole), "{case}");

        session.reattach(None).expect("events arrived");
        let mut resumed = attach_response(JobState::Idle, 0);
        resumed.answer.response.replay = Replay::Tail;
        resumed.answer.resumed_after = Some(EntryId::new("e0"));
        session.attached(resumed);
        send_window(&mut session);
        assert_eq!(texts(&session), texts(&whole), "{case}, resumed");
        assert_eq!(calls(&session), calls(&whole), "{case}, resumed");
    }
}

/// The input of a `sessions` call that prompts `to`.
fn telling(to: &str, text: &str) -> serde_json::Value {
    json!({"action": "prompt", "session": to, "prompt": text})
}

/// Call `id` of `sessions`, with `input`, which rho says went to `to`.
fn told(id: &str, to: &str, input: &serde_json::Value) -> SessionUpdate {
    update(
        json!({"type": "tool_call", "id": id, "title": "sessions", "kind": "other",
        "status": "completed", "raw_input": input,
        "content": [{"type": "session", "session": to}]}),
    )
}

/// A call whose opening, in older history, says that it sent another session a
/// message stays the step it was, so no row changes under the reader. What
/// was said has the message.
#[test]
fn a_message_opened_in_older_history_stays_a_step() {
    let mut session = Session::new(SessionId::from("s1"));
    let mut attach = attach_response(JobState::Idle, 0);
    attach.answer.earlier = Some(EntryId::new("e0"));
    session.attached(attach);
    session.apply(SessionUpdate {
        after_entry: Some(EntryId::new("e0")),
        ..update(
            json!({"type": "tool_call", "id": "a", "status": "completed",
            "content": [{"type": "session", "session": "w1"}]}),
        )
    });
    session.take_removed();
    let page = [
        json!({"type": "user_message", "message": "u1",
            "content": [{"type": "text", "text": "go"}]}),
        json!({"type": "tool_call", "id": "a", "title": "sessions", "kind": "other",
            "status": "in_progress", "raw_input": telling("w1", "Go on.")}),
    ];
    let page = page.map(|event| HistoryEvent::new(serde_json::from_value(event).unwrap()));
    let through = session.earlier().cloned().expect("a page is left");
    let page = SessionHistoryResponse::new(page.into(), None);
    session
        .prepend_history(HistoryPage::from_wire(through, page))
        .expect("the page joins");
    assert!(session.entries()[1].as_step().is_some());
    assert_eq!(session.take_removed(), None);
    let said = said_with(session.entries(), &"w1".into());
    let said: Vec<_> = said.iter().map(|said| (said.entry, said.text)).collect();
    assert_eq!(said, [(1, "Go on.")]);
}

/// What was said with a session is the messages to it and from it, under
/// either name a session on another machine has, and the answer of a turn it
/// asked for, which a steer goes on with; nothing said to anyone else.
#[test]
fn what_was_said_with_a_session_leaves_out_the_rest() {
    let mut session = session();
    let answered = |turn: &str| {
        update(json!({"type": "turn_ended", "turn": turn,
            "outcome": {"type": "answered", "text": "", "stop": "end_turn"}}))
    };
    let says = |id: &str, text: &str| {
        update(json!({"type": "agent_message_chunk", "message": id, "text": text}))
    };
    let from = |id: &str| {
        Some(Origin::Session {
            id: SessionId::from(id),
            on: None,
            title: None,
        })
    };
    let subject = json!({"kind": "session", "id": "mac:w1"});
    let stopped = SessionUpdate {
        notification: Some(
            serde_json::from_value(json!({"id": "n1", "urgency": "notable", "subject": subject,
                "items": [{"outcome": "cancelled", "subject": subject, "text": "Cancelled"}]}))
            .expect("a valid notification"),
        ),
        ..update(
            json!({"type": "card", "title": "Cancelled", "markdown": "", "plain": "",
            "tone": "neutral"}),
        )
    };
    let waits = json!({"action": "wait", "session": "mac:w1"});
    let starts = json!({"action": "new", "prompt": "Port it."});
    for event in [
        turn_starts("t1"),
        asked("u1", "mine"),
        told("c1", "mac:w1", &starts),
        told("c2", "mac:w1", &waits),
        told("c3", "w2", &telling("w2", "not this")),
        says("m1", "for the person"),
        answered("t1"),
        turn_starts("t2"),
        SessionUpdate {
            origin: from("w1"),
            ..asked("u2", "Which branch?")
        },
        says("m2", "Let me look."),
        asked("u3", "and be quick"),
        says("m3", "On main."),
        answered("t2"),
        turn_starts("t3"),
        SessionUpdate {
            origin: from("w2"),
            ..asked("u4", "someone else")
        },
        says("m4", "for someone else"),
        answered("t3"),
        stopped,
    ] {
        session.apply(event);
    }
    let said = said_with(session.entries(), &SessionId::from("mac:w1"));
    let said: Vec<_> = said.iter().map(|said| (said.side, said.text)).collect();
    let want = [
        (Side::Ours, "Port it."),
        (Side::Theirs, "Which branch?"),
        (Side::Ours, "On main."),
        (Side::Rho, "Cancelled"),
    ];
    assert_eq!(said, want);
}

/// A card about one `subject` that says `body`.
fn card_about(id: &str, subject: &serde_json::Value, body: &str) -> SessionUpdate {
    let info = json!({"id": id, "urgency": "notable", "subject": subject,
        "items": [{"outcome": "completed", "subject": subject, "text": "Done"}]});
    SessionUpdate {
        notification: Some(serde_json::from_value(info).expect("a valid notification")),
        ..update(
            json!({"type": "card", "title": "Done", "markdown": body, "plain": body,
            "tone": "neutral"}),
        )
    }
}

/// Cards about the same job are one story, but not those that only say the
/// same kind of thing, as answers to two questions.
#[test]
fn a_story_joins_only_what_is_about_one_thing() {
    let job = json!({"kind": "process", "id": "p1"});
    let answer = json!({"kind": "answer"});
    let mut session = session();
    for (id, subject, body) in [
        ("n1", &job, "Started."),
        ("n2", &answer, "Blue"),
        ("n3", &job, "Ended."),
        ("n4", &answer, "Tomorrow"),
    ] {
        let mut card = card_about(id, subject, body);
        if let Some(info) = card.notification.as_mut().filter(|_| subject == &answer) {
            info.answers = vec![NotificationAnswer::new(None, body)];
        }
        session.apply(card);
    }
    let story = |at| -> Vec<&str> {
        let said = said_about(session.entries(), at, 0);
        said.iter().map(|said| said.text).collect()
    };
    assert_eq!(story(0), ["Started.", "Ended."]);
    assert_eq!(story(1), ["Blue"]);
}

/// What came of some news in a bot's chat is what the bot sent there, not what
/// it wrote for itself after.
#[test]
fn a_bots_story_has_what_it_sent() {
    let mut session = session();
    let subject = json!({"kind": "process", "id": "p1"});
    for event in [
        card_about("n1", &subject, "All passed."),
        turn_starts("t1"),
        update(
            json!({"type": "tool_call", "id": "c1", "title": "message_channel", "kind": "other",
            "status": "completed", "raw_input": {"text": "The build is green."}}),
        ),
        update(json!({"type": "agent_message_chunk", "message": "m1", "text": "Done."})),
    ] {
        session.apply(event);
    }
    let said = said_about(session.entries(), 0, 0);
    let said: Vec<_> = said.iter().map(|said| (said.side, said.text)).collect();
    let want = [
        (Side::Theirs, "All passed."),
        (Side::Ours, "The build is green."),
    ];
    assert_eq!(said, want);
}

/// A card shows its body, without the line of IDs rho puts over it in the
/// card's text. A subtitle of its own stays, and so does all the text of a rho
/// that sends no typed card.
#[test]
fn a_cards_text_leaves_out_who_sent_it_to_whom() {
    let display = |subtitle: Option<&str>| {
        json!({"title": "Done", "sender": "w1", "recipient": "parent", "delivery": "received",
            "tone": "success", "reference": "w1", "subtitle": subtitle, "body": "On main.",
            "details": []})
    };
    let cases = [
        ("w1 → parent · w1", display(None), "On main."),
        ("ran 2m", display(Some("ran 2m")), "ran 2m\nOn main."),
        (
            "w1 → parent",
            serde_json::Value::Null,
            "w1 → parent\nOn main.",
        ),
    ];
    for (first, display, want) in cases {
        let mut session = session();
        let text = format!("{first}\nOn main.");
        session.apply(update(
            json!({"type": "card", "title": "Done", "markdown": text,
            "plain": text, "tone": "success", "display": display}),
        ));
        let Some(Entry::Notice(card)) = session.entries().last() else {
            panic!("a card under {first:?}");
        };
        assert_eq!(card.description(), Some(want));
    }
}

/// Only what rho says the person answered is theirs: each question with its
/// reply, or a surface's text as a rho that doesn't split them sends it,
/// without the surface. A question the session asked itself is else news, whose
/// detail is the answer as typed, never the JSON the model reads.
#[test]
fn only_the_persons_answers_are_theirs() {
    let one = json!([{"question": "Which color?", "reply": "*Blue*"}]);
    let each = [NotificationAnswer::new(
        Some("Which color?".into()),
        "*Blue*",
    )];
    let (own, surface) = (("notable", None), ("routine", Some("on surface plan")));
    let theirs = Some(AnswerText::Each(&each));
    let cases = [
        (surface, json!({"answers": one}), theirs, Some("{}")),
        (
            surface,
            json!({}),
            Some(AnswerText::Whole("{}")),
            Some("{}"),
        ),
        (own, json!({"answers": one}), theirs, Some(r"\*Blue\*")),
        (
            own,
            json!({"answers": one, "resolution": "answered_by_session"}),
            None,
            Some(r"\*Blue\*"),
        ),
        (
            own,
            json!({"answers": one, "resolution": "from_a_newer_rho"}),
            None,
            Some(r"\*Blue\*"),
        ),
        (own, json!({}), None, None),
    ];
    for ((urgency, subtitle), said, want, detail) in cases {
        let mut info = json!({"id": "n1", "urgency": urgency,
            "subject": {"kind": "answer"}, "items": []});
        for (field, value) in said.as_object().expect("fields") {
            info[field] = value.clone();
        }
        let text = format!("{}\n{{}}", subtitle.unwrap_or("answer → session"));
        let mut session = session();
        session.apply(SessionUpdate {
            notification: Some(serde_json::from_value(info).expect("a valid notification")),
            ..update(
                json!({"type": "card", "title": "Which color?", "markdown": text,
                "plain": text, "tone": "neutral", "display": {"title": "Which color?",
                    "sender": "answer", "recipient": "session", "delivery": "received",
                    "tone": "neutral", "subtitle": subtitle, "body": "{}", "details": []}}),
            )
        });
        let Some(Entry::Notice(card)) = session.entries().last() else {
            panic!("a card");
        };
        let is = (card.answered(), card.description());
        assert_eq!(is, (want, detail), "{urgency} {said}");
    }
}

/// Rho's reminder to a bot that it sent nothing.
fn reminder() -> SessionUpdate {
    let info = json!({"id": "n1", "urgency": "routine",
        "subject": {"kind": "reminder"}, "items": []});
    SessionUpdate {
        notification: Some(serde_json::from_value(info).expect("a valid notification")),
        ..update(json!({"type": "card", "title": "Reminded", "markdown": "",
            "plain": "", "tone": "neutral"}))
    }
}

/// Rho reminds a bot once it has answered, unlike any other card within the
/// turn: what the bot does next is no turn of its own.
#[test]
fn a_reminder_begins_no_turn() {
    let reply =
        |id: &str| update(json!({"type": "agent_message_chunk", "message": id, "text": id}));
    let mut session = session();
    let prompt = update(json!({"type": "user_message", "message": "u0",
        "content": [{"type": "text", "text": "go"}]}));
    for event in [prompt, reply("m0"), reminder(), reply("m1")] {
        session.apply(event);
    }
    let shown: Vec<&str> = texts(&session).into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(shown, ["user", "agent", "notice", "agent"]);
}

/// A window that starts in rho's own turn, after the result card that
/// woke it or at it, opens that turn with its wake once older history comes,
/// as a whole replay does: its work isn't the prompt's turn before.
#[test]
fn older_history_wakes_the_turn_the_window_starts_in() {
    let card = || {
        json!({"type": "card", "title": "Done", "markdown": "", "plain": "",
            "tone": "neutral"})
    };
    let live = |events: Vec<serde_json::Value>| events.into_iter().map(update).collect::<Vec<_>>();
    let reply = |id: &str| json!({"type": "agent_message_chunk", "message": id, "text": id});
    let prompt = json!({"type": "user_message", "message": "u0",
        "content": [{"type": "text", "text": "go"}]});
    let cases = [
        (
            "the window starts after the card",
            vec![prompt.clone(), reply("m0"), card()],
            live(vec![reply("m1")]),
            &["user", "agent", "notice", "wake", "agent"][..],
        ),
        (
            "the window starts at the card",
            vec![prompt.clone(), reply("m0")],
            live(vec![card(), reply("m1")]),
            &["user", "agent", "wake", "notice", "agent"],
        ),
        (
            "the window starts at Rho's reminder, within the turn",
            vec![prompt, reply("m0")],
            vec![reminder(), update(reply("m1"))],
            &["user", "agent", "notice", "agent"],
        ),
    ];
    for (case, paged, windowed, kinds) in cases {
        let mut session = Session::new(SessionId::from("s1"));
        let mut attach = attach_response(JobState::Idle, 0);
        attach.answer.earlier = Some(EntryId::new("e0"));
        session.attached(attach);
        for (n, event) in windowed.into_iter().enumerate() {
            session.apply(SessionUpdate {
                after_entry: (n == 0).then(|| EntryId::new("e0")),
                ..event
            });
        }
        let through = session
            .earlier()
            .cloned()
            .expect("the window left the rest out");
        let page = SessionHistoryResponse::new(
            paged
                .into_iter()
                .map(|event| HistoryEvent::new(serde_json::from_value(event).unwrap()))
                .collect(),
            None,
        );
        assert!(
            session
                .prepend_history(HistoryPage::from_wire(through, page))
                .is_some(),
            "{case}"
        );
        let shown: Vec<&str> = texts(&session).into_iter().map(|(kind, _)| kind).collect();
        assert_eq!(shown, kinds, "{case}");
    }
}

/// What a rho that sends no times showed, replayed whole by one that does,
/// as after it upgrades in place, takes the times the replay gives.
#[test]
fn a_replay_with_times_gives_them_to_what_had_none() {
    let notice = |at| SessionUpdate {
        at,
        ..update(json!({"type": "notice", "text": "PR merged"}))
    };
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 1));
    session.apply(notice(None));
    let Continuity::Replaced { shown, .. } = session.attached(attach_response(JobState::Idle, 1))
    else {
        panic!("a reset replays the whole conversation");
    };
    let at = DateTime::from_timestamp_millis(1_000);
    session.apply(notice(at));
    assert_eq!(session.keep_arrivals(&shown), 1, "nothing changed");
    let [Entry::Notice(notice)] = session.entries() else {
        panic!("one notice: {:?}", session.entries());
    };
    assert_eq!(notice.arrived(), at);
}

/// A notification card the daemon sends again, by its id, as a catch-up
/// after a reattach may, stays one row, with the time it first came.
#[test]
fn a_card_sent_again_stays_one_row() {
    let card = |at: i64| SessionUpdate {
        at: DateTime::from_timestamp_millis(at),
        notification: Some(
            serde_json::from_value(json!({"id": "n-1", "urgency": "needs_you",
                "subject": {"kind": "process", "id": "p-1"},
                "items": [{"outcome": "failed", "subject": {"kind": "process", "id": "p-1"},
                    "text": "Failed · build"}]}))
            .expect("a valid notification"),
        ),
        ..update(
            json!({"type": "card", "title": "Failed · build", "markdown": "",
            "plain": "", "tone": "error"}),
        )
    };
    let mut session = session();
    session.apply(card(1_000));
    session.apply(card(2_000));
    let [Entry::Notice(notice)] = session.entries() else {
        panic!("one card: {:?}", session.entries());
    };
    assert_eq!(
        notice.arrived().map(|at| at.timestamp_millis()),
        Some(1_000)
    );
}

/// Each item of a card is as urgent as rho says it is, so routine news on a
/// card with a failure stays routine; one from a rho that doesn't say, or that
/// says a value this client doesn't know, is as urgent as its card.
#[test]
fn a_cards_item_is_as_urgent_as_rho_says_or_as_its_card() {
    let subject = json!({"kind": "other"});
    let cases = [
        (Some("routine"), Urgency::Routine),
        (Some("notable"), Urgency::Notable),
        (Some("needs_you"), Urgency::NeedsYou),
        (None, Urgency::NeedsYou),
        (Some("someday"), Urgency::NeedsYou),
    ];
    let items = cases.map(|(urgency, _)| {
        let mut item = json!({"outcome": "new_commits", "subject": subject, "text": "New"});
        if let Some(urgency) = urgency {
            item["urgency"] = json!(urgency);
        }
        item
    });
    let mut session = session();
    session.apply(SessionUpdate {
        notification: Some(
            serde_json::from_value(json!({"id": "n-1", "urgency": "needs_you",
                "subject": subject, "items": items}))
            .expect("a valid notification"),
        ),
        ..update(
            json!({"type": "card", "title": "New commits, checks failed",
            "markdown": "", "plain": "", "tone": "error"}),
        )
    });
    let [Entry::Notice(notice)] = session.entries() else {
        panic!("one card: {:?}", session.entries());
    };
    let read = notice.items().iter().map(|item| notice.item_urgency(item));
    let want = cases.map(|(_, want)| want);
    assert_eq!(read.collect::<Vec<_>>(), want);
}

/// A notice of several lines, as a provider's diagnostic is, reads its
/// first line on one row and keeps the rest to open.
#[test]
fn a_notice_of_several_lines_keeps_the_rest_as_its_detail() {
    let mut session = session();
    session.apply(update(
        json!({"type": "notice", "text": "provider diagnostic:\nquota exceeded\nretry later"}),
    ));
    session.apply(update(json!({"type": "notice", "text": "PR merged\n"})));
    let notices: Vec<(&str, Option<&str>)> = session
        .entries()
        .iter()
        .map(|entry| match entry {
            Entry::Notice(notice) => (notice.title(), notice.description()),
            other => panic!("no {other:?} was sent"),
        })
        .collect();
    assert_eq!(
        notices,
        [
            ("provider diagnostic:", Some("quota exceeded\nretry later")),
            ("PR merged", None),
        ]
    );
}

/// The session's browser, running tab `tab-1`.
fn browsing(session: &mut Session) {
    let tab = rho_protocol::BrowserTab::new("tab-1", "Docs", "https://docs.test/", false);
    let browser = rho_protocol::SessionBrowser::new(
        rho_protocol::BrowserState::Running,
        vec![tab],
        Some("tab-1".to_owned()),
        rho_protocol::BrowserDriver::Agent,
    );
    session.apply(SessionUpdate {
        seq: Seq(0),
        event: SessionEvent::Browser {
            browser: Box::new(browser),
        },
        at: None,
        notification: None,
        after_entry: None,
        about: None,
        origin: None,
    });
}

/// rho's card for a call of tool `name` of `family`, `status`.
fn card_of(name: &str, family: &str, status: &str) -> serde_json::Value {
    json!({"card": {"status": status, "family": family,
        "header": {"kind": "call", "verb": name}}})
}

/// A browser call's line and point come from its input, which rho sends
/// once, as the call starts: an update that says its title again, then its
/// finish, which says the tab, keep them.
#[test]
fn a_browser_calls_step_outlives_its_later_updates() {
    let mut session = session();
    browsing(&mut session);
    session.apply(update(json!({"type": "tool_call", "id": "c1",
        "title": "left_click", "kind": "fetch", "status": "pending",
        "display": card_of("left_click", "browser", "running")})));
    session.apply(update(json!({"type": "tool_call", "id": "c1",
        "title": "left_click", "status": "in_progress",
        "raw_input": {"target": {"type": "coordinate", "x": 320, "y": 145}},
        "display": card_of("left_click", "browser", "running")})));
    session.apply(update(
        json!({"type": "tool_call", "id": "c1", "title": "left_click"}),
    ));
    session.apply(update(
        json!({"type": "tool_call", "id": "c1", "status": "completed",
        "content": [{"type": "browser", "tab": "tab-1"}],
        "display": card_of("left_click", "browser", "ok")}),
    ));
    let Some(Entry::Tool(tool)) = session.entries().last() else {
        panic!("the call");
    };
    assert_eq!(tool.label(), "Click (320, 145)");
    assert_eq!(
        tool.browser_step().and_then(BrowserStep::tab),
        Some("tab-1")
    );
    assert_eq!(
        session.browser_mark(),
        Some(BrowserMark {
            tab: "tab-1",
            at: crate::MarkAt::Point(320., 145.)
        })
    );
}

/// A click by coordinate that failed acted on no page rho says, so it
/// marks none, nor does a call before it.
#[test]
fn a_failed_browser_call_marks_nothing() {
    let mut session = session();
    browsing(&mut session);
    let click = |id: &str| {
        update(json!({"type": "tool_call", "id": id, "title": "left_click",
            "kind": "fetch", "status": "in_progress",
            "raw_input": {"target": {"type": "coordinate", "x": 10, "y": 20}},
            "display": card_of("left_click", "browser", "running")}))
    };
    session.apply(click("c1"));
    session.apply(update(
        json!({"type": "tool_call", "id": "c1", "status": "completed",
        "content": [{"type": "browser", "tab": "tab-1"}]}),
    ));
    session.apply(click("c2"));
    assert!(session.browser_mark().is_some(), "a running click marks");
    session.apply(update(
        json!({"type": "tool_call", "id": "c2", "status": "failed",
        "content": [{"type": "text", "text": "no such tab"}]}),
    ));
    assert_eq!(session.browser_mark(), None);
}

/// A call is a browser's by its card's family, not by its name: an MCP
/// server's `find` is no browser call, and a browser tool rho-ui doesn't
/// know yet still is one.
#[test]
fn a_call_is_a_browsers_by_its_card() {
    let mut session = session();
    let call = |id: &str, name: &str, family: &str| {
        update(
            json!({"type": "tool_call", "id": id, "title": name, "kind": "fetch",
            "status": "in_progress", "raw_input": {"query": "issues"},
            "display": card_of(name, family, "running")}),
        )
    };
    session.apply(call("c1", "find", "default"));
    session.apply(call("c2", "drag", "browser"));
    let lines: Vec<_> = session
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            Entry::Tool(tool) => Some((tool.browser_step().is_some(), tool.label())),
            _ => None,
        })
        .collect();
    assert_eq!(lines, [(false, "find"), (true, "drag")]);
}

/// A fetched item fills the place its ref names, and fills it again when
/// a reattach replays the call deferred, and when a page of older history
/// brings it back, so the view needn't fetch it twice.
#[test]
fn a_fetched_item_fills_its_call_again_after_a_replay_and_in_a_page() {
    let call = || {
        json!({"type": "tool_call", "id": "c1", "title": "read_file(log)",
            "kind": "read", "status": "completed",
            "content": [{"type": "deferred", "kind": "text", "bytes": 20_000, "item": "t1.ab"}]})
    };
    let shown = |session: &Session| {
        let tool = session
            .entries()
            .iter()
            .find_map(|entry| match entry {
                Entry::Tool(tool) => Some(tool),
                _ => None,
            })
            .expect("the call");
        match tool.content() {
            [ToolContent::Text(text)] => Some(text.clone()),
            [ToolContent::Deferred(_)] => None,
            other => panic!("one item: {other:?}"),
        }
    };
    let mut session = session();
    session.attached(attach_response(JobState::Idle, 1));
    session.apply(update(call()));
    assert_eq!(shown(&session), None, "deferred until fetched");

    let item = OutputRef(rho_protocol::ToolOutputRef::new("t1.ab"));
    let fetched = FetchedOutput(rho_protocol::ToolContent::Text {
        text: "the log".to_owned(),
    });
    assert_eq!(session.fill_output(&item, fetched), [0]);
    assert_eq!(shown(&session).as_deref(), Some("the log"));

    session.reattach(None);
    session.attached(attach_response(JobState::Idle, 1));
    session.apply(update(call()));
    assert_eq!(shown(&session).as_deref(), Some("the log"), "replayed");

    // A windowed reset leaves the call out, for a page to bring back.
    session.reattach(None);
    let mut windowed = attach_response(JobState::Idle, 1);
    windowed.answer.earlier = Some(EntryId::new("e0"));
    session.attached(windowed);
    session.apply(SessionUpdate {
        after_entry: Some(EntryId::new("e0")),
        ..update(json!({"type": "user_message", "message": "u1",
            "content": [{"type": "text", "text": "u1"}]}))
    });
    let through = session
        .earlier()
        .cloned()
        .expect("the window left the call out");
    let page = SessionHistoryResponse::new(
        vec![HistoryEvent::new(serde_json::from_value(call()).unwrap())],
        None,
    );
    assert_eq!(
        session.prepend_history(HistoryPage::from_wire(through, page)),
        Some(1)
    );
    assert_eq!(shown(&session).as_deref(), Some("the log"), "paged in");
}

/// A moved file's two diffs, both deferred, show as one rename once both
/// are fetched, as they would have sent whole.
#[test]
fn a_moved_files_fetched_diffs_pair_up_as_one_move() {
    let mut session = session();
    session.attached(attach_response(JobState::Idle, 1));
    session.apply(update(
        json!({"type": "tool_call", "id": "c1", "title": "apply_patch",
        "kind": "edit", "status": "completed",
        "content": [
            {"type": "deferred", "kind": "diff", "bytes": 20_000, "item": "t1.old"},
            {"type": "deferred", "kind": "diff", "bytes": 20_000, "item": "t1.new"},
            {"type": "moved", "from": "/w/old.rs", "path": "/w/new.rs"}]}),
    ));
    let old = rho_protocol::ToolContent::Diff {
        path: PathBuf::from("/w/old.rs"),
        old_text: Some("fn walk() {}\n".to_owned()),
        new_text: String::new(),
        deleted: true,
    };
    let new = rho_protocol::ToolContent::Diff {
        path: PathBuf::from("/w/new.rs"),
        old_text: None,
        new_text: "fn walk() {}\n".to_owned(),
        deleted: false,
    };
    for (item, diff) in [("t1.old", old), ("t1.new", new)] {
        let item = OutputRef(rho_protocol::ToolOutputRef::new(item));
        session.fill_output(&item, FetchedOutput(diff));
    }
    let [Entry::Tool(tool)] = session.entries() else {
        panic!("one call");
    };
    match tool.content() {
        [ToolContent::Diff { path, patch }] => {
            assert_eq!(path, &PathBuf::from("/w/new.rs"));
            assert!(patch.contains("rename from"), "{patch}");
        }
        other => panic!("one move: {other:?}"),
    }
}

/// A switch asks first only when it hands the conversation off: another
/// model, on rho's loop, with a prompt or reply since the last handoff
/// that finished, or a turn under way, whose handoff waits for its end.
#[test]
fn a_switch_asks_only_when_it_hands_off() {
    let current = ModelRef::new("a", "org/x");
    let other = ModelRef::new("a", "org/y");
    let status = |status| json!({"type": "compaction", "id": "h1", "status": status});
    // `/handoff`'s: it starts over on the same model.
    let handoff = [
        status(json!({"type": "started", "trigger": "handoff"})),
        json!({"type": "handoff", "compaction": "h1", "handoff": {
            "from": {"runtime": "rho", "model": {"provider": "a", "model": "org/x"}},
            "to": {"runtime": "rho", "model": {"provider": "a", "model": "org/x"}}}}),
    ];
    let done = status(
        json!({"type": "completed", "counts": {"previous_messages": 2,
        "current_messages": 1, "previous_tokens": 20, "current_tokens": 10}}),
    );
    let failed = status(json!({"type": "failed", "error": "rate limited"}));
    let turn = [
        json!({"type": "user_message", "message": "u1",
            "content": [{"type": "text", "text": "go"}]}),
        json!({"type": "agent_message_chunk", "message": "m1", "text": "done"}),
        json!({"type": "turn_ended", "turn": "t1",
            "outcome": {"type": "answered", "text": "done", "stop": "end_turn"}}),
    ];
    let claude = json!({"type": "engine", "engine": "claude-cli", "capabilities": []});
    let ask = |after_turn| {
        Some(HandoffAsk {
            from: current.clone(),
            to: other.clone(),
            after_turn,
            hides_tools: false,
        })
    };
    for (name, state, events, asks) in [
        ("nothing said", JobState::Idle, vec![], None),
        ("a reply", JobState::Idle, turn.to_vec(), ask(false)),
        (
            "a reply, then a handoff",
            JobState::Idle,
            [&turn[..], &handoff[..], std::slice::from_ref(&done)].concat(),
            None,
        ),
        (
            "a reply, then a failed handoff",
            JobState::Idle,
            [&turn[..], &handoff[..], &[failed]].concat(),
            ask(false),
        ),
        (
            "a handoff, then a reply",
            JobState::Idle,
            [&handoff[..], &[done], &turn[..]].concat(),
            ask(false),
        ),
        ("a turn under way", JobState::Running, vec![], ask(true)),
        (
            "Claude Code keeps its conversation",
            JobState::Idle,
            [&[claude], &turn[..]].concat(),
            None,
        ),
    ] {
        let mut session = Session::new(SessionId::from("s1"));
        session.attached(attach_response(state, 0));
        for event in events {
            session.apply(update(event));
        }
        let asked = |switch| match switch {
            Switch::Ask(ask) => Some(ask),
            Switch::Go(change) => {
                assert_eq!(change.model(), &other, "{name}");
                None
            }
        };
        assert_eq!(asked(session.switch_to(other.clone())), asks, "{name}");
        assert_eq!(
            session.switch_to(current.clone()),
            Switch::Go(ModelChange(current.clone())),
            "{name}: the model it runs asks nothing"
        );
    }
}

/// A session on Claude Code asks before it goes back to rho's loop, which
/// hands off, and says that tool calls leave the chat only where Claude Code
/// made some since the handoff that brought it there; rho's own stay.
#[test]
fn a_switch_back_to_rho_says_when_tool_calls_leave_the_chat() {
    let said = json!({"type": "agent_message_chunk", "message": "m1", "text": "done"});
    let call = |id: &str| {
        json!({"type": "tool_call", "id": id, "name": "bash", "title": "ls",
            "kind": "execute", "status": "completed"})
    };
    let handoff = [
        json!({"type": "compaction", "id": "h1",
            "status": {"type": "started", "trigger": "handoff"}}),
        json!({"type": "handoff", "compaction": "h1", "handoff": {
            "from": {"runtime": "rho", "model": {"provider": "b", "model": "x"}},
            "to": {"runtime": "claude-cli", "model": {"provider": "a", "model": "org/x"}}}}),
        json!({"type": "compaction", "id": "h1", "status": {"type": "completed",
            "counts": {"previous_messages": 2, "current_messages": 1,
                "previous_tokens": 20, "current_tokens": 10}}}),
    ];
    for (name, before, after, hides) in [
        (
            "Claude Code's call",
            vec![],
            vec![call("t1"), said.clone()],
            true,
        ),
        ("rho's call", vec![call("t1")], vec![said], false),
    ] {
        let mut session = Session::new(SessionId::from("s1"));
        session.attached(attach_response(JobState::Idle, 0));
        let claude = json!({"type": "engine", "engine": "claude-cli", "capabilities": []});
        for event in [&before[..], &handoff[..], &[claude], &after[..]].concat() {
            session.apply(update(event));
        }
        let Switch::Ask(ask) = session.switch_to(ModelRef::new("b", "x")) else {
            panic!("{name}: a switch back to rho asks");
        };
        assert_eq!(ask.hides_tools(), hides, "{name}");
    }
}

fn asked(id: &str, text: &str) -> SessionUpdate {
    update(json!({"type": "user_message", "message": id,
        "content": [{"type": "text", "text": text}]}))
}

fn turn_starts(id: &str) -> SessionUpdate {
    update(json!({"type": "state", "state": "running", "turn": id}))
}

fn turn_fails(id: &str) -> SessionUpdate {
    update(json!({"type": "turn_ended", "turn": id,
        "outcome": {"type": "failed", "error": {"kind": "provider", "message": "overloaded"}}}))
}

/// How a turn that [`turn_fails`] ended was cut short.
fn failed() -> CutShort {
    CutShort::Failed {
        reason: Some("overloaded".into()),
    }
}

/// How each of the session's turns was cut short.
fn cuts(session: &Session) -> Vec<Option<CutShort>> {
    let mut timeline = Timeline::default();
    timeline.sync(session.entries());
    (0..timeline.turns().len())
        .map(|turn| timeline.cut_short(turn, session.entries()).cloned())
        .collect()
}

/// A turn that was stopped or failed keeps so after later turns, and
/// through a replay of the whole conversation, which tells only of the
/// latest turn's end.
#[test]
fn a_turn_cut_short_stays_so_through_later_turns_and_a_replay() {
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 0));
    session.apply(turn_starts("t1"));
    session.apply(asked("u1", "one"));
    session.apply(update(
        json!({"type": "turn_ended", "turn": "t1", "outcome": {"type": "cancelled"}}),
    ));
    session.apply(turn_starts("t2"));
    session.apply(asked("u2", "two"));
    session.apply(turn_fails("t2"));
    session.apply(turn_starts("t3"));
    session.apply(asked("u3", "three"));
    session.apply(update(json!({"type": "turn_ended", "turn": "t3",
        "outcome": {"type": "answered", "text": "", "stop": "end_turn"}})));
    let ended = [Some(CutShort::Stopped), Some(failed()), None];
    assert_eq!(cuts(&session), ended);

    let Continuity::Replaced { shown, .. } = session.attached(attach_response(JobState::Idle, 3))
    else {
        panic!("a reset replays the whole conversation");
    };
    for (id, text) in [("u1", "one"), ("u2", "two"), ("u3", "three")] {
        session.apply(asked(id, text));
    }
    assert_eq!(cuts(&session), [None, None, None]);
    assert_eq!(session.keep_arrivals(&shown), 3, "nothing changed");
    assert_eq!(cuts(&session), ended);
}

/// A failed turn whose prompt is in older history says so once the page
/// with it loads; until then nothing but Continue can go on from it. The
/// daemon's own turn that failed before any output marks no turn before it.
#[test]
fn a_failure_finds_its_turn_or_no_turn() {
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 2));
    session.earlier = Some(Earlier::new(rho_protocol::EntryId::new("e1")));
    session.apply(update(
        json!({"type": "tool_call", "id": "c1", "title": "read", "kind": "read"}),
    ));
    session.apply(turn_fails("t1"));
    assert_eq!(session.recovery(), Some(Recovery::Continue));
    let through = session.earlier().cloned().expect("older history");
    let page = SessionHistoryResponse::new(
        ["u0", "u1"]
            .into_iter()
            .map(|id| HistoryEvent::new(asked(id, id).event))
            .collect(),
        None,
    );
    session.prepend_history(HistoryPage::from_wire(through, page));
    assert_eq!(cuts(&session), [None, Some(failed())]);

    session.apply(turn_starts("t2"));
    session.apply(asked("u2", "two"));
    session.apply(update(
        json!({"type": "agent_message_chunk", "message": "m2", "text": "done"}),
    ));
    session.apply(update(json!({"type": "turn_ended", "turn": "t2",
        "outcome": {"type": "answered", "text": "done", "stop": "end_turn"}})));
    session.apply(turn_starts("t3"));
    session.apply(turn_fails("t3"));
    assert_eq!(cuts(&session), [None, Some(failed()), None]);
    assert_eq!(
        session.recovery(),
        Some(Recovery::Continue),
        "the answered prompt isn't asked again"
    );
}

/// The turn that was cut short is the one that ended: not the stopped one
/// before a turn of the daemon's own that failed before any output, and
/// still the one whose reply a background result came after.
#[test]
fn a_turn_end_marks_no_turn_but_its_own() {
    let mut session = session();
    session.apply(turn_starts("t1"));
    session.apply(asked("u1", "one"));
    session.apply(update(
        json!({"type": "turn_ended", "turn": "t1", "outcome": {"type": "cancelled"}}),
    ));
    session.apply(turn_starts("t2"));
    session.apply(turn_fails("t2"));
    assert_eq!(cuts(&session), [Some(CutShort::Stopped)]);
    assert_eq!(
        session.recovery(),
        Some(Recovery::Continue),
        "the stopped prompt isn't asked again"
    );

    session.apply(turn_starts("t3"));
    session.apply(asked("u3", "three"));
    session.apply(update(
        json!({"type": "agent_message_chunk", "message": "m3", "text": "First,"}),
    ));
    session.apply(update(
        json!({"type": "card", "title": "Done", "markdown": "",
        "plain": "", "tone": "neutral"}),
    ));
    session.apply(turn_fails("t3"));
    let ended = [Some(CutShort::Stopped), Some(failed())];
    assert_eq!(cuts(&session), ended);
    assert!(matches!(session.recovery(), Some(Recovery::Retry(_))));
}

/// `event` as sent at `second` of a minute.
fn at_second(second: u32, event: serde_json::Value) -> SessionUpdate {
    let at = format!("2026-12-24T15:00:{second:02}Z");
    SessionUpdate {
        at: Some(at.parse().expect("a time")),
        ..update(event)
    }
}

fn prompt_at(second: u32, id: &str) -> SessionUpdate {
    at_second(
        second,
        json!({"type": "user_message", "message": id, "content": [{"type": "text", "text": id}]}),
    )
}

fn reply_at(second: u32, id: &str) -> SessionUpdate {
    at_second(
        second,
        json!({"type": "agent_message_chunk", "message": id, "text": "So,"}),
    )
}

/// The saved turn before it ended as `end`, which holds what
/// `past_turn_end` does beside its type; its last row is of `second`.
fn told_at(second: u32, end: &serde_json::Value) -> SessionUpdate {
    let mut event = json!({"type": "past_turn_end"});
    event
        .as_object_mut()
        .expect("an object")
        .extend(end.as_object().expect("an object").clone());
    at_second(second, event)
}

/// How each of the session's turns was cut short, and how many
/// milliseconds it ran.
fn ends(session: &Session) -> Vec<(Option<CutShort>, Option<u128>)> {
    let mut timeline = Timeline::default();
    timeline.sync(session.entries());
    let worked = |turn| timeline.worked(turn, session.entries());
    (cuts(session).into_iter().enumerate())
        .map(|(turn, cut)| (cut, worked(turn).map(|worked| worked.as_millis())))
        .collect()
}

/// A page of history through where `session` starts, after entry `earlier`,
/// if any.
fn prepend(session: &mut Session, events: Vec<SessionUpdate>, earlier: Option<&str>) {
    let through = session.earlier().cloned().expect("older history");
    let events = events.into_iter().map(|sent| {
        let mut event = HistoryEvent::new(sent.event);
        event.at = (sent.at).and_then(|at| u64::try_from(at.timestamp_millis()).ok());
        event
    });
    let earlier = earlier.map(rho_protocol::EntryId::new);
    let page = SessionHistoryResponse::new(events.collect(), earlier);
    session
        .prepend_history(HistoryPage::from_wire(through, page))
        .expect("the page goes before");
}

/// Each saved turn says how it ended and how long it ran, also one whose
/// prompt comes with an older page than its last row, and only as much as
/// the daemon knows of it.
#[test]
fn a_replay_and_its_pages_tell_how_each_turn_ended() {
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 8));
    session.earlier = Some(Earlier::new(rho_protocol::EntryId::new("e2")));
    for sent in [
        // Of a turn that opens before the window.
        reply_at(30, "m3"),
        told_at(30, &json!({"end": "token_limit", "duration_ms": 6400})),
        prompt_at(40, "u4"),
        reply_at(42, "m4"),
        told_at(42, &json!({"end": "from_a_newer_rho", "duration_ms": 2100})),
        // The daemon died in it.
        prompt_at(50, "u5"),
        reply_at(53, "m5"),
        told_at(53, &json!({"end": "stopped"})),
    ] {
        session.apply(sent);
    }
    let newest = [(None, Some(2100)), (Some(CutShort::Stopped), Some(3000))];
    assert_eq!(ends(&session), newest);

    // The page ends a turn that opens before it too.
    prepend(
        &mut session,
        vec![
            reply_at(10, "m1"),
            told_at(
                10,
                &json!({"end": "failed", "duration_ms": 9000,
                "error": {"kind": "provider", "message": "overloaded"}}),
            ),
            prompt_at(20, "u2"),
            told_at(20, &json!({"end": "refused", "duration_ms": 900})),
            prompt_at(25, "u3"),
        ],
        Some("e0"),
    );
    let mut all = vec![
        (Some(CutShort::Refused), Some(900)),
        (Some(CutShort::TokenLimit), Some(6400)),
    ];
    all.extend(newest);
    assert_eq!(ends(&session), all);

    // One an older rho saved, without why.
    let first = [
        prompt_at(1, "u0"),
        told_at(1, &json!({"end": "failed"})),
        prompt_at(2, "u1"),
    ];
    prepend(&mut session, first.to_vec(), None);
    let unsaid = CutShort::Failed { reason: None };
    all.splice(0..0, [(Some(unsaid), None), (Some(failed()), Some(9000))]);
    assert_eq!(ends(&session), all);
}

/// Once the replay told the saved turns' ends, a `turn_ended` of a turn it
/// didn't start says how the session stands, and marks no turn: it may be
/// of one that saved nothing. A turn from an older rho, which has no end,
/// says nothing, and lends the next one's its start no more than the time
/// between them.
#[test]
fn a_turn_that_saved_nothing_marks_none_before_it() {
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 6));
    session.apply(prompt_at(1, "u1"));
    session.apply(reply_at(2, "m1"));
    session.apply(prompt_at(20, "u2"));
    session.apply(told_at(
        21,
        &json!({"end": "answered", "duration_ms": 1500}),
    ));
    session.apply(prompt_at(30, "u3"));
    let signed_out = json!({"type": "turn_ended", "turn": "t9", "outcome": {"type": "failed",
        "error": {"kind": "authentication", "message": "Log in to Anthropic"}}});
    session.apply(at_second(40, signed_out));
    let state = RunState::Unauthenticated("Log in to Anthropic".into());
    assert_eq!(*session.state(), state);
    assert_eq!(session.recovery(), Some(Recovery::Continue));
    let ends_told = [(None, Some(1000)), (None, Some(1500)), (None, Some(0))];
    assert_eq!(ends(&session), ends_told);
}

/// A turn that was steered and one the daemon began itself after a stopped
/// one read back as they did live, and the turn under way isn't ended by
/// what a replay tells of those before it.
#[test]
fn turns_read_back_as_they_ended_live() {
    let ends_at = |second, turn: &str, outcome: serde_json::Value| {
        at_second(
            second,
            json!({"type": "turn_ended", "turn": turn, "outcome": outcome}),
        )
    };
    let mut steer = prompt_at(5, "u2");
    if let SessionEvent::UserMessage { steer, .. } = &mut steer.event {
        *steer = Some(rho_protocol::SteerId::new("a"));
    }
    let mut live = Session::new(SessionId::from("s1"));
    live.attached(attach_response(JobState::Idle, 0));
    for sent in [
        turn_starts("t1"),
        prompt_at(1, "u1"),
        reply_at(3, "m1"),
        steer,
        reply_at(6, "m2"),
        ends_at(9, "t1", json!({"type": "cancelled"})),
        turn_starts("t2"),
        reply_at(12, "m3"),
        ends_at(
            14,
            "t2",
            json!({"type": "failed",
            "error": {"kind": "provider", "message": "overloaded"}}),
        ),
        turn_starts("t3"),
        prompt_at(20, "u4"),
        reply_at(22, "m4"),
    ] {
        live.apply(sent);
    }
    let ended = [
        (None, Some(2000)),
        (Some(CutShort::Stopped), Some(4000)),
        (Some(failed()), Some(2000)),
        (None, Some(2000)),
    ];
    assert_eq!(ends(&live), ended);

    let saved = [
        prompt_at(1, "u1"),
        reply_at(3, "m1"),
        prompt_at(5, "u2"),
        reply_at(6, "m2"),
        told_at(6, &json!({"end": "stopped", "duration_ms": 8000})),
        reply_at(12, "m3"),
        told_at(
            12,
            &json!({"end": "failed", "duration_ms": 2000,
            "error": {"kind": "provider", "message": "overloaded"}}),
        ),
        turn_starts("t3"),
        prompt_at(20, "u4"),
        reply_at(22, "m4"),
    ];
    let mut opened = Session::new(SessionId::from("s1"));
    let events = u64::try_from(saved.len()).expect("a few events");
    opened.attached(attach_response(JobState::Running, events));
    for sent in saved.clone() {
        opened.apply(sent);
    }
    assert_eq!(ends(&opened), ended);

    // Replayed whole to the client that watched, nothing changes.
    let Continuity::Replaced { shown, .. } =
        live.attached(attach_response(JobState::Running, events))
    else {
        panic!("a reset replays the whole conversation");
    };
    for sent in saved {
        live.apply(sent);
    }
    assert_eq!(live.keep_arrivals(&shown), shown.len(), "nothing changed");
    assert_eq!(ends(&live), ended);
    for session in [&mut live, &mut opened] {
        session.apply(ends_at(25, "t3", json!({"type": "cancelled"})));
        assert_eq!(ends(session)[3], (Some(CutShort::Stopped), Some(5000)));
    }
}

/// A steer in a page that starts in its turn isn't taken for the turn's
/// prompt, which is in a page still older.
#[test]
fn a_steer_alone_does_not_say_how_long_its_turn_ran() {
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 2));
    session.earlier = Some(Earlier::new(rho_protocol::EntryId::new("e2")));
    session.apply(reply_at(50, "m3"));
    session.apply(told_at(
        50,
        &json!({"end": "stopped", "duration_ms": 49_000}),
    ));
    let page = vec![reply_at(29, "m1"), prompt_at(30, "u2"), reply_at(35, "m2")];
    prepend(&mut session, page, Some("e1"));
    assert_eq!(ends(&session), [(Some(CutShort::Stopped), Some(20_000))]);
}

/// What rho did between turns opens none: a `/compact`, of whose turn only
/// the compaction is saved, whether it comes with the turn before it or
/// that comes with a page, and a handoff, whose reply a replay still has.
#[test]
fn a_command_after_a_told_turn_opens_no_wake() {
    let compaction = || {
        let counts = json!({"previous_messages": 9, "current_messages": 2,
            "previous_tokens": 900, "current_tokens": 100});
        update(json!({"type": "compaction", "id": "k1",
            "status": {"type": "completed", "counts": counts}}))
    };
    let answered = || {
        vec![
            prompt_at(1, "u1"),
            reply_at(2, "m1"),
            told_at(2, &json!({"end": "answered", "duration_ms": 1500})),
        ]
    };
    let kinds = |session: &Session| -> Vec<_> {
        texts(session).into_iter().map(|(kind, _)| kind).collect()
    };

    let mut whole = Session::new(SessionId::from("s1"));
    whole.attached(attach_response(JobState::Idle, 5));
    for sent in answered()
        .into_iter()
        .chain([compaction(), reply_at(5, "says it again")])
    {
        whole.apply(sent);
    }
    assert_eq!(kinds(&whole), ["user", "agent", "compaction", "agent"]);
    assert_eq!(ends(&whole).len(), 1);

    let mut paged = Session::new(SessionId::from("s1"));
    paged.attached(attach_response(JobState::Idle, 1));
    paged.earlier = Some(Earlier::new(rho_protocol::EntryId::new("e1")));
    paged.apply(compaction());
    prepend(&mut paged, answered(), None);
    assert_eq!(kinds(&paged), ["user", "agent", "compaction"]);

    // A result that comes after one still wakes the agent, though the turn
    // before was stopped at work.
    let tool = json!({"type": "tool_call", "id": "c1", "title": "read", "kind": "read"});
    let stopped = vec![
        prompt_at(1, "u1"),
        at_second(2, tool),
        told_at(2, &json!({"end": "stopped", "duration_ms": 1500})),
    ];
    let woken = vec![
        compaction(),
        at_second(
            5,
            json!({"type": "card", "title": "Done", "markdown": "", "plain": "",
            "tone": "neutral"}),
        ),
        reply_at(7, "m2"),
    ];
    let failure = json!({"end": "failed", "duration_ms": 3000,
        "error": {"kind": "provider", "message": "overloaded"}});
    let ended = [
        (Some(CutShort::Stopped), Some(1500)),
        (Some(failed()), Some(3000)),
    ];
    for paged in [false, true] {
        let mut session = Session::new(SessionId::from("s1"));
        let mut events = woken.clone();
        events.push(told_at(7, &failure));
        if !paged {
            events.splice(0..0, stopped.clone());
        }
        let count = u64::try_from(events.len()).expect("a few events");
        session.attached(attach_response(JobState::Idle, count));
        session.earlier = paged.then(|| Earlier::new(rho_protocol::EntryId::new("e1")));
        for sent in events {
            session.apply(sent);
        }
        if paged {
            prepend(&mut session, stopped.clone(), None);
        }
        assert_eq!(ends(&session), ended, "paged: {paged}");
    }
}

/// A resume after a saved entry tells the ends of the turns saved since,
/// once each, and the turn under way, whose start a replay may have lost,
/// still ends as its own.
#[test]
fn a_resume_tells_the_ends_it_missed() {
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 0));
    session.apply(turn_starts("t1"));
    session.apply(prompt_at(1, "u1"));
    session.apply(at_second(
        3,
        json!({"type": "turn_ended", "turn": "t1", "outcome": {"type": "cancelled"}}),
    ));
    session.apply(SessionUpdate {
        after_entry: Some(EntryId::new("e1")),
        ..turn_starts("t2")
    });
    session.apply(prompt_at(10, "u2"));

    session.reattach(None).expect("events arrived");
    let replay = [
        prompt_at(10, "u2"),
        reply_at(12, "m2"),
        told_at(12, &json!({"end": "token_limit", "duration_ms": 4000})),
        prompt_at(20, "u3"),
        reply_at(21, "m3"),
    ];
    let events = u64::try_from(replay.len()).expect("a few events");
    let mut resumed = attach_response(JobState::Running, events);
    resumed.answer.response.replay = Replay::Tail;
    resumed.answer.resumed_after = Some(EntryId::new("e1"));
    session.attached(resumed);
    for sent in replay {
        session.apply(sent);
    }
    let mut ended = vec![
        (Some(CutShort::Stopped), Some(2000)),
        (Some(CutShort::TokenLimit), Some(4000)),
        (None, Some(1000)),
    ];
    assert_eq!(ends(&session), ended);
    session.apply(at_second(
        25,
        json!({"type": "turn_ended", "turn": "t3", "outcome": {"type": "cancelled"}}),
    ));
    ended[2] = (Some(CutShort::Stopped), Some(5000));
    assert_eq!(ends(&session), ended);
}

/// A session that a rho before 3.33 loads again tells of its last turn's end alone,
/// with when it was loaded, and leaves out a prompt it never saved, such as
/// a failed `/compact`: an answered turn isn't said to have failed, and no
/// turn is said to have run until now.
#[test]
fn a_replayed_turn_end_claims_only_what_it_can_tell() {
    let timed = |update: SessionUpdate, at: &str| SessionUpdate {
        at: Some(at.parse().expect("a time")),
        ..update
    };
    let asked = || timed(asked("u1", "one"), "2026-09-22T07:30:00Z");
    let output = |event: serde_json::Value| timed(update(event), "2026-09-22T07:30:04Z");
    let tool = json!({"type": "tool_call", "id": "c1", "title": "read", "kind": "read"});
    let reply = json!({"type": "agent_message_chunk", "message": "m1", "text": "Done."});
    let cases = [
        ("answered", Some(reply), None, Some(4)),
        ("at work", Some(tool), Some(failed()), Some(4)),
        ("just asked", None, Some(failed()), None),
    ];
    for (case, last, cut, worked) in cases {
        let mut session = Session::new(SessionId::from("s1"));
        let events = 2 + u64::from(last.is_some());
        session.attached(attach_response(JobState::Idle, events));
        session.apply(asked());
        if let Some(last) = last {
            session.apply(output(last));
        }
        session.apply(timed(turn_fails("t1"), "2026-09-23T01:30:00Z"));
        assert_eq!(cuts(&session), [cut], "{case}");
        let mut timeline = Timeline::default();
        timeline.sync(session.entries());
        assert_eq!(
            timeline.worked(0, session.entries()),
            worked.map(Duration::from_secs),
            "{case}"
        );
        assert_eq!(session.recovery(), Some(Recovery::Continue), "{case}");
    }
}

/// A turn that runs as the session is opened keeps how it was cut short,
/// though the attach said it runs before the replay did.
#[test]
fn a_turn_joined_midway_says_it_was_stopped() {
    let mut session = Session::new(SessionId::from("s1"));
    let reply =
        |id: &str| update(json!({"type": "agent_message_chunk", "message": id, "text": "So,"}));
    session.attached(attach_response(JobState::Running, 5));
    session.apply(asked("u1", "one"));
    session.apply(reply("m1"));
    session.apply(turn_starts("t2"));
    session.apply(asked("u2", "two"));
    session.apply(reply("m2"));
    session.apply(update(
        json!({"type": "turn_ended", "turn": "t2", "outcome": {"type": "cancelled"}}),
    ));
    assert_eq!(cuts(&session), [None, Some(CutShort::Stopped)]);
}

/// A prompt the daemon refused is back with the person, so there is nothing
/// to continue, whichever comes first: the refusal or its turn's end.
#[test]
fn a_refused_prompt_offers_no_way_on() {
    for refused_first in [true, false] {
        let mut session = session();
        session.apply(turn_starts("t1"));
        if refused_first {
            session.prompt_returned();
        }
        session.apply(turn_fails("t1"));
        if !refused_first {
            session.prompt_returned();
        }
        assert_eq!(session.recovery(), None, "refused first: {refused_first}");
    }
}

/// A replay that starts later than the entries it replaced, with a message
/// it no longer marks as a steer, keeps how each turn was cut short.
#[test]
fn a_shorter_replay_keeps_how_turns_ended() {
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 0));
    session.apply(turn_starts("t0"));
    session.apply(asked("u0", "gone from the replay"));
    session.apply(turn_fails("t0"));
    session.apply(turn_starts("t1"));
    session.apply(asked("u1", "one"));
    session.apply(update(json!({"type": "user_message", "message": "u2",
        "content": [{"type": "text", "text": "two"}], "steer": "a"})));
    session.apply(turn_fails("t1"));

    let Continuity::Replaced { shown, .. } = session.attached(attach_response(JobState::Idle, 2))
    else {
        panic!("a reset replays the conversation");
    };
    session.apply(asked("u1", "one"));
    session.apply(asked("u2", "two"));
    session.keep_arrivals(&shown);
    let cut: Vec<_> = (session.entries().iter())
        .map(|entry| {
            (
                entry.end().and_then(|end| end.cut.clone()),
                matches!(entry, Entry::User(m) if m.is_steer()),
            )
        })
        .collect();
    assert_eq!(cut, [(None, false), (Some(failed()), true)]);
}

/// The prompt of a failed turn goes again whole, unless that could repeat
/// what its tools did or send what the person didn't write.
#[test]
fn a_failed_turn_offers_its_prompt_again_only_if_it_ran_no_tools() {
    let image = json!({"type": "image", "mime_type": "image/png", "data": "aGk="});
    let prompt = |extra: serde_json::Value| {
        let mut event = json!({"type": "user_message", "message": "u1",
            "content": [{"type": "text", "text": "go"}, image]});
        event
            .as_object_mut()
            .expect("an object")
            .extend(extra.as_object().expect("an object").clone());
        update(event)
    };
    let by_rho = SessionUpdate {
        origin: Some(Origin::Rho(RhoNotice::Restart)),
        ..prompt(json!({}))
    };
    let tool = json!({"type": "tool_call", "id": "c1", "title": "read", "kind": "read"});
    let reply = json!({"type": "agent_message_chunk", "message": "m1", "text": "First,"});
    let whole = Prompt::from_wire(
        &serde_json::from_value::<Vec<_>>(json!([{"type": "text", "text": "go"}, image]))
            .expect("content blocks"),
    );
    let cases = [
        ("a partial reply", prompt(json!({})), &reply, true),
        ("a tool", prompt(json!({})), &tool, false),
        ("a steer", prompt(json!({"steer": "a"})), &reply, false),
        ("rho's own message", by_rho, &reply, false),
    ];
    for (case, opener, output, again) in cases {
        let mut session = session();
        session.apply(turn_starts("t1"));
        session.apply(opener);
        session.apply(update(output.clone()));
        assert_eq!(session.recovery(), None, "{case}: it runs");
        session.apply(turn_fails("t1"));
        let want = if again {
            Recovery::Retry(&whole)
        } else {
            Recovery::Continue
        };
        assert_eq!(session.recovery(), Some(want), "{case}");
    }
}

/// A turn longer than a page takes fewer round trips: each page without a
/// prompt doubles the next, up to a limit, and one with a prompt starts over.
#[test]
fn pages_grow_within_a_long_turn() {
    let work = |id: &str| {
        update(json!({"type": "tool_call", "id": id, "title": "read", "kind": "read"})).event
    };
    let mut session = Session::new(SessionId::from("s1"));
    session.attached(attach_response(JobState::Idle, 0));
    let mut through = Earlier::new(EntryId::new("e9"));
    let first = through.page_bytes;
    session.earlier = Some(through.clone());
    for (event, times) in [
        (work("c5"), 2),
        (work("c4"), 4),
        (work("c3"), 4),
        (asked("u1", "u1").event, 1),
        (work("c2"), 2),
    ] {
        let page =
            SessionHistoryResponse::new(vec![HistoryEvent::new(event)], Some(EntryId::new("e8")));
        let page = HistoryPage::from_wire(through, page);
        assert_eq!(session.prepend_history(page), Some(1));
        through = session.earlier().cloned().expect("more is left");
        assert_eq!(through.page_bytes, first * times);
    }
}

/// Watching a session again keeps what its attach said it runs without, as
/// an observe's answer may not say, and takes what it does say.
#[test]
fn an_observe_keeps_the_missing_hooks_an_attach_said() {
    let missing = |id: &str| {
        MissingHook::new(
            PathBuf::from("/w/.rho/hooks.toml"),
            Some(id.to_owned()),
            "missing field `timeout`".to_owned(),
            /*may_block*/ true,
        )
    };
    let (guard, audit) = (missing("guard"), missing("audit"));
    let observe = |missing| {
        let mut observe = attach_response(JobState::Idle, 0);
        observe.observed = true;
        observe.answer.missing = missing;
        observe
    };
    let mut session = Session::new(SessionId::from("s1"));
    let mut attach = attach_response(JobState::Idle, 0);
    attach.answer.missing = vec![guard.clone()];
    session.attached(attach);
    session.attached(observe(Vec::new()));
    assert_eq!(session.missing_hooks(), [guard]);
    session.attached(observe(vec![audit.clone()]));
    assert_eq!(session.missing_hooks(), [audit]);
    session.attached(attach_response(JobState::Idle, 0));
    assert!(session.missing_hooks().is_empty(), "an attach says it anew");
}

/// A steer changes which message the bot answers. A reaction isn't a steer
/// to draw or a new target, even though it has a readable history line.
#[test]
fn chat_marks_follow_the_last_words_and_the_last_choice() {
    use crate::chat::{Actions, Marks};
    let mut session = session();
    for event in [
        prompt_at(1, "first"),
        turn_starts("t1"),
        prompt_at(2, "later"),
        update(
            json!({"type":"tool_call","id":"post","title":"message_channel","kind":"other","status":"completed","raw_input":{"text":"Done"}}),
        ),
    ] {
        session.apply(event);
    }
    let post = session.entries().len() - 1;
    let actions = Actions::new(&session.entries()[post], crate::chat::Chat::Private).unwrap();
    let choice = actions.reaction("👍", None).unwrap();
    let pending = Marks::new(session.entries(), session.queue(), choice.about());
    assert!(!pending.get(post).unwrap().taken);
    let mut sent = prompt_at(3, "mine");
    sent.about = choice.about().cloned().map(Box::new);
    session.apply(sent);
    session.apply(update(json!({"type":"tool_call","id":"r","title":"react","kind":"other","status":"completed","raw_input":{"emoji":"🎉"}})));
    let marks = Marks::new(session.entries(), session.queue(), []);
    assert_eq!(marks.get(post - 1).unwrap().emoji, "🎉");
    assert!(marks.get(post).unwrap().taken);
    let undo = Actions::new(&session.entries()[post], crate::chat::Chat::Private)
        .unwrap()
        .reaction("👍", marks.get(post))
        .unwrap();
    assert!(Marks::new(session.entries(), session.queue(), undo.about())
        .get(post)
        .is_none());
}
