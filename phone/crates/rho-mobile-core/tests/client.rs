//! The `Client` against rho-ui-core's fake daemon behind its fake bridge,
//! as the app reaches a machine: `rho daemon serve --http` in front of a
//! daemon, a token handed in, and no model behind it. The client's calls
//! run on smol's executor, not Tokio, as Swift's drives them in the app.
//! A bridge whose certificate the OS refuses is a bare TLS server instead.

use std::{
    collections::HashMap,
    io::{BufReader, Read, Write as _},
    net::{Shutdown, TcpListener, TcpStream},
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use futures::FutureExt as _;
use rho_mobile_core::{
    AgentItem, AgentPart, AgentsListing, BridgeRefusal, ChildRole, Client, ClientError,
    ClientEvent, Composing, ConnectionFailure, ConnectionState, DetachReason, Focus, HandoffMode,
    HandoffModel, HandoffRow, HandoffStage, Heard, ImageError, ImageRef, InboxActivity, InputForm,
    InputReply, Lead, ListFold, ListItem, ListState, ListToggle, Machine, MarkKind, NoticeLine,
    NoticeTone, OptionKind, Origin, OutgoingAttachment, Part, PromptKey, Resume, RhoNotice,
    RowSpan, SearchLine, SectionHeader, SessionListing, SessionMove, SessionOrigin,
    SessionTimeline, SessionWriter, Snooze, StreamKind, TimelineRow, ToolBody, ToolFact, ToolKind,
    Turn, TurnState, UnderMark, Urgency, WorkStep,
};
use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{
        Answers, Delivered, FakeDaemon, JobLists, NextHandoff, Pose, Script, SessionLists, Started,
        TuiJob, COMPACTED, LEAD_CARDS, TUI_SESSION,
    },
    Attachment, BridgeTarget, Daemon, DaemonEvent, DaemonId, DaemonIdentity, DaemonTarget, Image,
    ImageFormat, LinkedPullRequest, MachineStarter, ModelRef, NewSessionMark, OptionChange,
    PermissionMode, Prompt, PullRequestLinkOrigin, PullRequestRollup, PullRequestState, SessionId,
    SessionMark, MAX_PROMPT_ATTACHMENT_BYTES, REREAD,
};
use smol::block_on;

const TOKEN: &str = "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
const WAIT: Duration = Duration::from_secs(10);

/// A fake daemon behind a fake bridge that takes [`TOKEN`].
struct Machine1 {
    fake: FakeDaemon,
    bridge: FakeBridge,
}

impl Machine1 {
    fn start(script: Script) -> Self {
        let fake = FakeDaemon::start(script);
        let bridge = FakeBridge::start(fake.socket(), TOKEN);
        Self { fake, bridge }
    }

    fn machine(&self, token: &str) -> Machine {
        Machine {
            id: "devbox".to_owned(),
            address: self.bridge.address().to_string(),
            token: token.to_owned(),
        }
    }

    /// Another client of the daemon, as rho's terminal UI is.
    async fn other_client(&self) -> Daemon {
        let target =
            BridgeTarget::with_token(self.bridge.address(), TOKEN.parse().expect("a token"));
        let (daemon, _events) = Daemon::connect_running(DaemonTarget::Bridge(target))
            .await
            .expect("the other client connects");
        daemon
    }
}

/// A TLS server on 127.0.0.1 whose certificate signs itself, so no CA the
/// OS trusts vouches for it. It counts the connections it takes, and runs
/// until the test ends.
struct SelfSigned {
    port: u16,
    accepted: Arc<AtomicUsize>,
}

impl SelfSigned {
    #[expect(deprecated, reason = "ring, as rho-ui-core's TLS is")]
    fn start() -> Self {
        use rustls::{
            crypto::ring,
            pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer},
            ServerConfig, ServerConnection, StreamOwned,
        };

        let rcgen::CertifiedKey { cert, signing_key } =
            rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()])
                .expect("a certificate");
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(signing_key.serialize_der()));
        let config = Arc::new(
            ServerConfig::builder_with_provider(Arc::new(ring::default_provider()))
                .with_safe_default_protocol_versions()
                .expect("TLS versions")
                .with_no_client_auth()
                .with_single_cert(vec![cert.der().clone()], key)
                .expect("a server configuration"),
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&accepted);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                counted.fetch_add(1, Ordering::SeqCst);
                let connection =
                    ServerConnection::new(Arc::clone(&config)).expect("a TLS connection");
                // Runs the handshake until the client refuses it.
                let _ = StreamOwned::new(connection, stream).read(&mut [0; 1]);
            }
        });
        Self { port, accepted }
    }
}

/// Reads events until `want` picks one, failing the test after [`WAIT`].
async fn until<T>(
    client: &Client,
    what: &str,
    mut want: impl FnMut(ClientEvent) -> Option<T>,
) -> T {
    let read = async {
        loop {
            if let Some(found) = want(client.next_event().await) {
                return found;
            }
        }
    };
    within(what, read).await
}

async fn within<T>(what: &str, future: impl std::future::Future<Output = T>) -> T {
    let timeout = async {
        smol::Timer::after(WAIT).await;
        None
    };
    smol::future::or(async { Some(future.await) }, timeout)
        .await
        .unwrap_or_else(|| panic!("{what} took over {WAIT:?}"))
}

/// Waits until `fact` holds, yielding rather than sleeping: the fake
/// daemon and bridge run on threads of their own.
async fn until_fact(what: &str, mut fact: impl FnMut() -> bool) {
    within(what, async {
        while !fact() {
            smol::future::yield_now().await;
        }
    })
    .await;
}

async fn connected(client: &Client) {
    until(client, "connected", |event| match event {
        ClientEvent::Connection {
            state: ConnectionState::Connected,
            ..
        } => Some(()),
        _ => None,
    })
    .await;
}

/// The last agent reply of `session`'s timeline, once its turn is idle.
async fn idle_reply(client: &Client, session: &str) -> String {
    until(client, "the turn's end", |event| match event {
        ClientEvent::TurnChanged {
            state: TurnState::Idle,
            session: id,
            ..
        } if id == session => Some(()),
        _ => None,
    })
    .await;
    let timeline = client.timeline("devbox", session).expect("attached");
    match timeline.rows.last() {
        Some(TimelineRow::Agent { text, .. }) => text.clone(),
        other => panic!("the timeline ends in {other:?}"),
    }
}

/// The whole timeline of `session` once an attach's replay caught up, with
/// what the daemon sent again.
async fn replaced(client: &Client, session: &str) -> (Resume, SessionTimeline) {
    until(client, "the replay", |event| match event {
        ClientEvent::TimelineReplaced {
            session: id,
            resume,
            timeline,
            ..
        } if id == session => Some((resume, timeline)),
        _ => None,
    })
    .await
}

/// Each row's kind and the entry it starts at, to compare with the rows
/// rho-ui-core's `Timeline` makes of the same entries.
fn shape(rows: &[TimelineRow]) -> Vec<(&'static str, u32)> {
    rows.iter()
        .map(|row| match row {
            TimelineRow::User { entry, .. } => ("user", *entry),
            TimelineRow::Agent { entry, .. } => ("agent", *entry),
            TimelineRow::Notice { entry, .. } => ("notice", *entry),
            TimelineRow::Compaction { entry, .. } => ("compaction", *entry),
            TimelineRow::Handoff(handoff) => ("handoff", handoff.entry),
            TimelineRow::Child { entry, .. } => ("child", *entry),
            TimelineRow::Wake { entry, .. } => ("wake", *entry),
            TimelineRow::Surface { entry, .. } => ("surface", *entry),
            TimelineRow::Sent { entry, .. } => ("sent", *entry),
            TimelineRow::Work(work) => ("work", work.entry),
        })
        .collect()
}

/// A byte offset the app reads.
fn byte(offset: u32) -> usize {
    usize::try_from(offset).expect("an offset in memory")
}

/// A turn of rows `rows` whose working is `working`, which worked for
/// `secs` seconds.
fn turn(rows: (u32, u32), working: Option<(u32, u32)>, secs: u64) -> Turn {
    let span = |(start, end)| RowSpan { start, end };
    Turn {
        rows: span(rows),
        working: working.map(span),
        pinned: Vec::new(),
        took: Some(Duration::from_secs(secs)),
    }
}

/// What session `id` of `list` is doing, by its row's mark; `None` for one
/// at rest, or not listed.
fn status(list: &SessionListing, id: &str) -> Option<MarkKind> {
    let row = list.rows.iter().find(|row| row.id == id)?;
    row.status.as_ref().map(|mark| mark.kind)
}

/// Every line `list` draws, top to bottom.
fn items(list: &SessionListing) -> impl Iterator<Item = &ListItem> {
    list.sections
        .iter()
        .flat_map(|section| section.lines.iter().map(|line| &line.item))
}

/// The ID of `list`'s session at index `ix`.
fn id(list: &SessionListing, ix: u32) -> &str {
    list.rows[usize::try_from(ix).expect("an index")]
        .id
        .as_str()
}

/// The sessions `list`'s lines draw as `pick` picks them, by ID, in order.
fn drawn(list: &SessionListing, pick: impl Fn(&ListItem) -> Option<u32>) -> Vec<&str> {
    items(list)
        .filter_map(|item| pick(item).map(|ix| id(list, ix)))
        .collect()
}

/// `list`'s sections by ID, in order.
fn sections(list: &SessionListing) -> Vec<&str> {
    list.sections
        .iter()
        .map(|section| section.id.as_str())
        .collect()
}

/// The IDs of the lines of `list`'s section `id`; none if it lists none.
fn lines(list: &SessionListing, id: &str) -> Vec<String> {
    list.sections
        .iter()
        .find(|section| section.id == id)
        .map_or_else(Vec::new, |section| {
            section.lines.iter().map(|line| line.id.clone()).collect()
        })
}

/// What heads `list`'s section `id`, if it lists it.
fn header<'a>(list: &'a SessionListing, id: &str) -> Option<&'a SectionHeader> {
    let section = list.sections.iter().find(|section| section.id == id)?;
    section.header.as_ref()
}

fn lead_activity(list: &SessionListing) -> Option<&InboxActivity> {
    items(list).find_map(|item| match item {
        ListItem::Lead { activity, .. } => Some(activity),
        _ => None,
    })
}

fn top(list: &SessionListing) -> Vec<&str> {
    drawn(list, |item| match *item {
        ListItem::Lead { row, .. } | ListItem::Session { row, .. } => Some(row),
        _ => None,
    })
}

/// `agents`' parts, each with what its lines are and its count.
fn part_counts(agents: &AgentsListing) -> Vec<(AgentPart, Vec<&'static str>, u32)> {
    (agents.parts.iter())
        .zip(agent_parts(agents))
        .map(|(part, (_, lines))| {
            let what = lines.into_iter().map(|(what, _)| what).collect();
            (part.part, what, part.count)
        })
        .collect()
}

/// `agents`' parts, each with what its lines are, `ask`, `stream`,
/// `worker` or `agent`, and the session each is of, in order.
fn agent_parts(agents: &AgentsListing) -> Vec<(AgentPart, Vec<(&'static str, &str)>)> {
    let line = |item: &AgentItem| {
        let (what, row) = match *item {
            AgentItem::Ask { row, .. } => ("ask", row),
            AgentItem::Stream { row, .. } => ("stream", row),
            AgentItem::Worker { row, .. } => ("worker", row),
            AgentItem::Agent { row, .. } => ("agent", row),
            AgentItem::Lead { row, .. } => ("lead", row),
        };
        let row = &agents.rows[usize::try_from(row).expect("an index")];
        (what, row.id.as_str())
    };
    agents
        .parts
        .iter()
        .map(|part| {
            let lines = part.lines.iter().map(|shown| line(&shown.item)).collect();
            (part.part, lines)
        })
        .collect()
}

/// Session `session`'s agents, on devbox, as the next list sent finds them
/// with `want` holding.
async fn agents_when(
    client: &Client,
    session: &str,
    what: &str,
    want: impl Fn(&AgentsListing) -> bool,
) -> AgentsListing {
    until(client, what, |event| match event {
        ClientEvent::SessionsChanged { .. } => {
            (client.agents("devbox", session)).filter(|agents| want(agents))
        }
        _ => None,
    })
    .await
}

/// The next list in which `want` holds.
async fn listed(
    client: &Client,
    what: &str,
    want: impl Fn(&SessionListing) -> bool,
) -> SessionListing {
    until(client, what, |event| match event {
        ClientEvent::SessionsChanged { list } if want(&list) => Some(list),
        _ => None,
    })
    .await
}

/// The next question the session asks.
async fn asked(client: &Client) -> rho_mobile_core::InputPrompt {
    until(client, "a request", |event| match event {
        ClientEvent::InputAsked { input, .. } => Some(input),
        _ => None,
    })
    .await
}

/// A daemon's refusal of the background list or the saved-session list
/// leaves the jobs it answered on screen, says the list is stale once, and
/// says current once the next read answers. Covers the connection owner's
/// whole read loop rather than `Freshness` alone: the rows are what the
/// failure must not lose.
#[test]
fn a_failed_list_keeps_rows_then_turns_current() {
    for script in [
        Script {
            tui_job: TuiJob::Running,
            failed_session_lists: 1,
            ..Script::default()
        },
        Script {
            tui_job: TuiJob::Running,
            failed_job_reads: 1,
            jobs: JobLists::PushedWithoutActivity,
            ..Script::default()
        },
    ] {
        let machine = Machine1::start(script);
        let client = Client::new();
        client
            .connect(&machine.machine(TOKEN))
            .expect("a valid machine");
        block_on(async {
            let mut rows = false;
            let mut stale = false;
            until(&client, "rows through the stale read", |event| {
                match event {
                    ClientEvent::SessionsChanged { list } => {
                        rows |= list.rows.iter().any(|row| row.id == TUI_SESSION);
                    }
                    ClientEvent::SessionListState {
                        state: ListState::Stale { .. },
                        ..
                    } => {
                        stale = true;
                    }
                    _ => {}
                }
                (rows && stale).then_some(())
            })
            .await;
            until(&client, "the list current again", |event| match event {
                ClientEvent::SessionListState {
                    state: ListState::Current,
                    ..
                } => Some(()),
                _ => None,
            })
            .await;
            assert!(
                client
                    .sessions()
                    .rows
                    .iter()
                    .any(|row| row.id == TUI_SESSION),
                "the rows stay through the recovery"
            );
        });
    }
}

/// The client connects through the bridge with the token handed in, and
/// lists the machine's sessions as rho-ui's sidebar does, as an inbox: one
/// waiting on a person first, one working by itself after; the quiet ones
/// settled on their own, under a folded shelf.
#[test]
fn connects_and_lists_sessions_as_the_desktop_does() {
    let machine = Machine1::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "s1").await.expect("s1 attaches");
        client
            .prompt("devbox", "s1", "list files", Vec::new(), &PromptKey::new())
            .await
            .expect("the prompt starts a turn");
        let list = listed(&client, "s1 needs you", |list| {
            status(list, "s1") == Some(MarkKind::NeedsYou)
        })
        .await;
        for list in [list, client.sessions()] {
            assert_eq!(status(&list, "s1"), Some(MarkKind::NeedsYou));
            assert_eq!(top(&list), ["s1", TUI_SESSION], "{list:#?}");
            assert_eq!(status(&list, TUI_SESSION), Some(MarkKind::Working));
            assert_eq!(sections(&list), ["sessions", "shelf-settled"], "{list:#?}");
            assert!(
                matches!(
                    header(&list, "shelf-settled"),
                    Some(SectionHeader::Shelf {
                        shelf: Part::Settled,
                        count: 1,
                        fold: ListFold::Closed,
                        ..
                    })
                ),
                "old, quiet since January, settled on its own: {list:#?}"
            );
            assert!(list.rows.iter().any(|row| row.id == "old"));
            assert!(list.rows.iter().all(|row| row.machine == "devbox"));
        }
    });
}

/// Attaching replays a saved session whole, as rho-ui-core's `Timeline`
/// groups it: a row per message, and each turn's thought and tool calls in
/// one work row, which folds once the turn ends, under a summary. Each
/// step shows as the desktop shows it. A replayed turn has the daemon's
/// time.
#[test]
fn replays_a_saved_session_as_rows_and_turns() {
    let machine = Machine1::start(Script {
        replay_turns: 2,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        let (resume, timeline) = replaced(&client, "old").await;
        assert_eq!(resume, Resume::Reset, "a first attach replays it all");
        // "replayed", then two turns: a question, a thought and five tool
        // calls, and the answer.
        assert_eq!(
            shape(&timeline.rows),
            [
                ("agent", 0),
                ("user", 1),
                ("work", 2),
                ("agent", 8),
                ("user", 9),
                ("work", 10),
                ("agent", 16)
            ]
        );
        // The fake's replayed events are 10 s apart from each prompt to
        // its turn's last reply.
        assert_eq!(
            timeline.turns,
            [
                turn((1, 4), Some((2, 3)), 10),
                turn((4, 7), Some((5, 6)), 10)
            ],
            "the answer stays out of the working; the times are the daemon's"
        );
        assert_eq!(timeline.state, TurnState::Idle);

        let TimelineRow::Work(work) = &timeline.rows[2] else {
            panic!("a work row: {:?}", timeline.rows[2]);
        };
        assert_eq!(work.summary.text, "Made 1 edit, ran 1 command, and more");
        assert_eq!(work.summary.lead, Some(Lead::Tool(ToolKind::Edit)));
        assert_eq!(work.worst_ending, None);
        let WorkStep::Thought { entry, line, .. } = &work.steps[0] else {
            panic!("a thought first: {:?}", work.steps[0]);
        };
        assert_eq!((*entry, line.as_str()), (2, "Finding the walker"));
        let tools: Vec<_> = work
            .steps
            .iter()
            .filter_map(|step| match step {
                WorkStep::Tool(tool) => Some(tool),
                WorkStep::Thought { .. } => None,
            })
            .collect();
        let entries: Vec<u32> = tools.iter().map(|tool| tool.entry).collect();
        assert_eq!(entries, [3, 4, 5, 6, 7], "each step keeps its entry");
        let (read, search, command, edit) = (tools[0], tools[1], tools[2], tools[3]);
        assert_eq!(read.line, "read_file(src/0.rs)");
        assert_eq!(read.lead, Lead::Tool(ToolKind::Read));
        assert_eq!(read.facts, [ToolFact::Stat("60 lines".to_owned())]);
        assert_eq!(read.title, None, "a read's line holds it all");
        let ToolBody::Search { lines } = &search.body else {
            panic!("a search's hits: {:?}", search.body);
        };
        assert!(
            lines.iter().any(|line| matches!(
                line,
                SearchLine::Hit { text, matches, .. }
                    if matches.iter().any(|m| text.get(byte(m.start)..byte(m.end)) == Some("pattern"))
            )),
            "a hit marks where the pattern matched: {lines:?}"
        );
        assert_eq!(
            command.line, "python3 - <<'EOF'…",
            "a heredoc's line is cut at its first break"
        );
        assert_eq!(
            command.title.as_deref(),
            Some("python3 - <<'EOF'\nprint(walk(0))\nEOF")
        );
        assert!(command.has_details);
        assert_eq!(
            edit.facts,
            [ToolFact::Changed {
                added: 2,
                removed: 1
            }]
        );
        assert_eq!(edit.diffs.len(), 1, "{:?}", edit.diffs);
        assert!(edit.diffs[0].path.ends_with("src/0.rs"));
        assert!(edit.diffs[0]
            .patch
            .contains("+    out.extend(tree.roots());"));

        assert_eq!(
            client.timeline("devbox", "old").expect("attached"),
            timeline
        );
    });
}

/// A prompt with an image and a text file reaches the daemon with both,
/// and its echo reads them back as attachments.
#[test]
fn a_prompt_carries_an_image_and_a_text_resource() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "s1").await.expect("s1 attaches");
        let attachments = vec![
            OutgoingAttachment::Image {
                bytes: PLOT.to_vec(),
                mime_type: "image/png".to_owned(),
            },
            OutgoingAttachment::Resource {
                uri: "file:///tmp/notes.md?key=a#part".to_owned(),
                text: "# Notes\n".to_owned(),
            },
            OutgoingAttachment::Resource {
                uri: "file:///tmp/private#archive/report.txt".to_owned(),
                text: "Report".to_owned(),
            },
        ];
        client
            .prompt("devbox", "s1", "report", attachments, &PromptKey::new())
            .await
            .expect("the prompt starts a turn");
        idle_reply(&client, "s1").await;

        let timeline = client.timeline("devbox", "s1").expect("attached");
        assert!(timeline.rows.iter().any(|row| matches!(
            row,
            TimelineRow::User { text, files, .. }
                if text == "report" && files.as_slice() == ["notes.md"]
        )));

        // Attaching afresh replays what the daemon received. The replay
        // comes as events after the attach answers.
        let target =
            BridgeTarget::with_token(machine.bridge.address(), TOKEN.parse().expect("a token"));
        let (other, mut events) = Daemon::connect_running(DaemonTarget::Bridge(target))
            .await
            .expect("the other client connects");
        let id = SessionId::from("s1");
        let mut replayed = rho_ui_core::Session::new(id.clone());
        replayed.attached(other.attach(&id, None).await.expect("the replay attaches"));
        let echoed = |replayed: &rho_ui_core::Session| {
            replayed.entries().iter().any(|entry| {
                matches!(entry, rho_ui_core::Entry::User(message) if message.text() == "report")
            })
        };
        let received = smol::future::or(
            async {
                loop {
                    match events.recv().await {
                        Some(DaemonEvent::Update { session, update }) if session == id => {
                            replayed.apply(update);
                            if echoed(&replayed) {
                                break true;
                            }
                        }
                        Some(_) => {}
                        None => break false,
                    }
                }
            },
            async {
                smol::Timer::after(WAIT).await;
                false
            },
        )
        .await;
        assert!(received, "the prompt echoed: {:?}", replayed.entries());
        let entries = replayed.entries();
        let message = entries
            .iter()
            .rev()
            .find_map(|entry| match entry {
                rho_ui_core::Entry::User(message) if message.text() == "report" => Some(message),
                _ => None,
            })
            .expect("the echo found above");
        let [Attachment::Image(image), Attachment::File(file), Attachment::File(_)] =
            message.attachments()
        else {
            panic!("expected an image and two files");
        };
        assert_eq!(image.bytes(), PLOT);
        assert_eq!(image.format(), ImageFormat::Png);
        assert_eq!(file.uri(), "file:///tmp/notes.md?key=a#part");
        assert_eq!(file.text(), Some("# Notes\n"));
    });
}

/// A steer carries attachments to a daemon whose feature says it reads
/// them. One from before the feature refuses them in the client, before a
/// byte goes on the wire.
#[test]
fn a_steer_carries_attachments_where_the_daemon_takes_them() {
    for text_alone in [false, true] {
        let machine = Machine1::start(Script {
            tui_job: TuiJob::Running,
            ..Script::default()
        });
        if text_alone {
            machine.fake.steer_with_text_alone();
        }
        let client = Client::new();
        client
            .connect(&machine.machine(TOKEN))
            .expect("a valid machine");
        block_on(async {
            connected(&client).await;
            assert_eq!(
                client.steers_with_attachments("devbox"),
                !text_alone,
                "the daemon's feature"
            );
            client
                .attach("devbox", TUI_SESSION)
                .await
                .expect("the running session attaches");
            let attachments = vec![OutgoingAttachment::Image {
                bytes: PLOT.to_vec(),
                mime_type: "image/png".to_owned(),
            }];
            let result = client
                .steer(
                    "devbox",
                    TUI_SESSION,
                    "wait",
                    attachments,
                    &PromptKey::new(),
                    None,
                )
                .await;
            if text_alone {
                assert!(
                    matches!(result, Err(ClientError::Unsupported { .. })),
                    "refused before the wire: {result:?}"
                );
                assert!(
                    machine.fake.steers(TUI_SESSION).is_empty(),
                    "nothing reached the daemon"
                );
            } else {
                result.expect("the steer lands");
                let steers = machine.fake.steers(TUI_SESSION);
                let [received] = steers.as_slice() else {
                    panic!("one steer: {steers:?}");
                };
                assert_eq!(received.text(), "wait");
                let [Attachment::Image(image)] = received.attachments() else {
                    panic!("the image: {:?}", received.attachments());
                };
                assert_eq!(image.bytes(), PLOT);
            }
        });
    }
}

/// A runtime that takes text prompts only refuses attachments in the
/// client, before a byte goes on the wire.
#[test]
fn attachments_are_refused_where_the_runtime_takes_text_alone() {
    let machine = Machine1::start(Script::default());
    machine.fake.run_on_claude("s1");
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "s1").await.expect("s1 attaches");
        replaced(&client, "s1").await;
        assert_eq!(
            client.attachments_refused("devbox", "s1").as_deref(),
            Some("Claude Code takes text prompts only.")
        );
        let result = client
            .prompt(
                "devbox",
                "s1",
                "look",
                vec![OutgoingAttachment::Image {
                    bytes: PLOT.to_vec(),
                    mime_type: "image/png".to_owned(),
                }],
                &PromptKey::new(),
            )
            .await;
        assert!(
            matches!(result, Err(ClientError::Unsupported { .. })),
            "refused before the wire: {result:?}"
        );
        assert_eq!(machine.fake.prompts("s1"), 0, "nothing reached the daemon");
    });
}

/// Attachments one message can't carry are refused before the prompt is
/// written, with the daemon's own advice.
#[test]
fn over_limit_attachments_are_refused_before_anything_is_sent() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "s1").await.expect("s1 attaches");
        let attachments = vec![OutgoingAttachment::Image {
            bytes: vec![0; MAX_PROMPT_ATTACHMENT_BYTES / 4 * 3 + 1],
            mime_type: "image/png".to_owned(),
        }];
        let result = client
            .prompt("devbox", "s1", "look", attachments, &PromptKey::new())
            .await;
        let Err(ClientError::InvalidAttachment { message }) = result else {
            panic!("refused before the wire: {result:?}");
        };
        assert!(
            message.contains("send fewer or smaller attachments"),
            "{message}"
        );
        assert_eq!(machine.fake.prompts("s1"), 0, "nothing reached the daemon");
    });
}

/// A prompt runs a turn through an approval: the request comes with Allow
/// once first, the answer lets the tool run, the request resolves, and the
/// reply streams in. The turn runs, then needs you, as its prompt's turn,
/// and once it ends it has the daemon's time.
#[test]
fn prompts_and_answers_an_approval() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "s1").await.expect("s1 attaches");
        let key = PromptKey::new();
        client
            .prompt("devbox", "s1", "list files", Vec::new(), &key)
            .await
            .expect("the prompt starts a turn");
        // Sent again with its key, as after a dropped socket: no second turn.
        client
            .prompt("devbox", "s1", "list files", Vec::new(), &key)
            .await
            .expect("the same turn");
        assert_eq!(machine.fake.prompts("s1"), 1, "one turn for one key");

        let request = asked(&client).await;
        assert_eq!(request.title, "Run `ls`?");
        assert!(request.for_person);
        let InputForm::Choices {
            choices,
            text,
            plan,
        } = &request.form
        else {
            panic!("an approval is answered by choosing: {request:?}");
        };
        assert!(!plan, "a command, not a plan");
        assert_eq!(choices[0].id, "allow-once");
        assert_eq!(choices[0].kind, OptionKind::Accept);
        let text = text.as_ref().expect("a box for the reason to deny");
        assert_eq!(
            text.enter.as_deref(),
            Some("deny"),
            "the reason goes with Deny"
        );
        // The daemon publishes the input request before the turn's waiting state.
        let (timeline, turn) = within("the turn waits on the approval", async {
            loop {
                let timeline = client.timeline("devbox", "s1").expect("attached");
                if let TurnState::NeedsYou { turn } = timeline.state.clone() {
                    break (timeline, turn);
                }
                client.next_event().await;
            }
        })
        .await;
        assert_eq!(timeline.inputs, vec![request.clone()]);
        let prompt = timeline.turns.len() - 1;
        assert!(
            matches!(&timeline.rows[byte(timeline.turns[prompt].rows.start)], TimelineRow::User { text, .. } if text == "list files"),
            "{timeline:?}"
        );
        assert_eq!(turn.index, Some(u32::try_from(prompt).expect("a turn")));
        assert!(turn.since <= std::time::SystemTime::now());

        client
            .answer(
                "devbox",
                "s1",
                request.id,
                InputReply::Choice {
                    id: "allow-once".to_owned(),
                    text: String::new(),
                },
            )
            .await
            .expect("the answer lands");
        until(&client, "the request resolved", |event| match event {
            ClientEvent::InputResolved { input, .. } if input == request.id => Some(()),
            _ => None,
        })
        .await;
        assert_eq!(idle_reply(&client, "s1").await, "you chose allow_once");
        let timeline = client.timeline("devbox", "s1").expect("attached");
        let took = timeline.turns[prompt]
            .took
            .expect("an ended turn has the daemon's time");
        // The fake's events are seconds apart by its clock, not the
        // test's: a turn of a few takes seconds, where a wrong start, as
        // another turn's or none, would read as hours.
        assert!(
            took > Duration::ZERO && took < Duration::from_secs(60),
            "{took:?}"
        );
    });
}

/// Connects `client` to `machine`, attaches `session`, and runs the
/// prompt "list files" to its end, allowing its command. Returns the
/// timeline then.
async fn run_a_turn(client: &Client, machine: &Machine1, session: &str) -> SessionTimeline {
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    connected(client).await;
    client.attach("devbox", session).await.expect("it attaches");
    replaced(client, session).await;
    client
        .prompt(
            "devbox",
            session,
            "list files",
            Vec::new(),
            &PromptKey::new(),
        )
        .await
        .expect("the prompt starts a turn");
    let request = asked(client).await;
    let allow = InputReply::Choice {
        id: "allow-once".to_owned(),
        text: String::new(),
    };
    client
        .answer("devbox", session, request.id, allow)
        .await
        .expect("the answer lands");
    idle_reply(client, session).await;
    client.timeline("devbox", session).expect("attached")
}

async fn joined(client: &Client, before: &SessionTimeline) -> SessionTimeline {
    let page = until(client, "the earlier page", |event| match event {
        ClientEvent::TimelinePrepended { page, .. } => Some(page),
        _ => None,
    })
    .await;
    assert_eq!(before.earlier, Some(page.key), "the page joins this window");
    let mut timeline = before.clone();
    let shift = u32::try_from(page.rows.len()).expect("page fits") - page.replaces;
    timeline.rows.splice(..byte(page.replaces), page.rows);
    for turn in &mut timeline.turns {
        for span in std::iter::once(&mut turn.rows).chain(&mut turn.working) {
            span.start += shift;
            span.end += shift;
        }
        for row in &mut turn.pinned {
            *row += shift;
        }
    }
    timeline.turns.splice(..0, page.turns);
    timeline.earlier = page.earlier;
    timeline.bot_chat = page.bot_chat;
    timeline.state = page.state;
    assert_eq!(
        timeline,
        client.timeline("devbox", "old").expect("attached"),
        "the page and retained suffix reconstruct the full timeline"
    );
    timeline
}

fn assert_previous_rows(before: &SessionTimeline, after: &SessionTimeline) {
    let offset = after.rows.len() - before.rows.len();
    for (ix, (old, new)) in before.rows.iter().zip(&after.rows[offset..]).enumerate() {
        // A page can start partway through a work run. Only its first
        // row can gain steps, and every old step must still match exactly.
        match (ix, old, new) {
            (0, TimelineRow::Work(run), TimelineRow::Work(joined)) if joined.entry < run.entry => {
                let added = byte(run.entry - joined.entry);
                assert_eq!(
                    &joined.steps[added..],
                    run.steps,
                    "the split run's original steps and IDs"
                );
            }
            _ => assert_eq!(old, new, "row {ix}, added {offset} rows"),
        }
    }
}

fn questions(timeline: &SessionTimeline) -> Vec<&str> {
    timeline
        .rows
        .iter()
        .filter_map(|row| match row {
            TimelineRow::User { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn history_opens_at_the_newest_window() {
    let machine = Machine1::start(Script {
        replay_turns: 60,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        let (_, opened) = replaced(&client, "old").await;
        let shown = questions(&opened);
        assert!((1..60).contains(&shown.len()));
        assert_eq!(shown.last(), Some(&"Question 59: what does this do?"));
        assert_eq!(
            questions(&client.timeline("devbox", "old").expect("attached")),
            shown
        );
        let mut timeline = opened;
        let mut pages = 0;
        while let Some(key) = timeline.earlier {
            let before = questions(&timeline).len();
            client
                .load_earlier("devbox", "old", key)
                .await
                .expect("page");
            let next = joined(&client, &timeline).await;
            assert_previous_rows(&timeline, &next);
            assert!(questions(&next).len() > before || next.earlier.is_none());
            client
                .load_earlier("devbox", "old", key)
                .await
                .expect("stale demand");
            assert_eq!(client.timeline("devbox", "old").expect("attached"), next);
            timeline = next;
            pages += 1;
        }
        assert!(pages > 1);
        let all: Vec<_> = (0..60)
            .map(|n| format!("Question {n}: what does this do?"))
            .collect();
        assert_eq!(questions(&timeline), all);
    });
}

#[test]
fn history_retries_once_asked_and_keeps_live_updates() {
    use rho_ui_core::fake_daemon::HistoryPages;
    let machine = Machine1::start(Script {
        replay_turns: 60,
        ..Script::default()
    });
    let client = Arc::new(Client::new());
    client
        .connect(&machine.machine(TOKEN))
        .expect("valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        let (_, opened) = replaced(&client, "old").await;
        let key = opened.earlier.expect("windowed");
        machine.fake.history_pages(HistoryPages::Refused);
        assert!(client.load_earlier("devbox", "old", key).await.is_err());
        assert_eq!(opened, client.timeline("devbox", "old").expect("unchanged"));
        machine.fake.history_pages(HistoryPages::Served);
        machine.fake.hold(Answers::HistoryPages);
        let loading = smol::spawn({
            let client = Arc::clone(&client);
            async move { client.load_earlier("devbox", "old", key).await }
        });
        until_fact("the page is held", || {
            machine.fake.waiting(Answers::HistoryPages) == 1
        })
        .await;
        client
            .load_earlier("devbox", "old", key)
            .await
            .expect("duplicate demand");
        machine.fake.deliver(&SessionId::from("old"), "Delivered.");
        assert_eq!(idle_reply(&client, "old").await, "Delivered.");
        let live = client.timeline("devbox", "old").expect("attached");
        machine.fake.release(Answers::HistoryPages);
        loading.await.expect("retry");
        let joined = joined(&client, &live).await;
        assert_previous_rows(&live, &joined);
        assert!(joined.rows.len() > live.rows.len());
        assert_eq!(joined, client.timeline("devbox", "old").expect("attached"));
    });
}

#[test]
fn ordinary_rows_survive_a_roster_refresh_on_reconnect() {
    ordinary_rows_survive_roster_refresh("devbox");
}

#[test]
fn ordinary_rows_survive_another_machines_roster_while_offline() {
    ordinary_rows_survive_roster_refresh("other");
}

fn ordinary_rows_survive_roster_refresh(refreshing: &str) {
    let machine = Machine1::start(Script {
        bot: rho_ui_core::fake_daemon::BotMethods::Served,
        replay_turns: 1,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("valid machine");
    block_on(async {
        until_fact("first roster and list", || {
            client.messaging("devbox", "old") == rho_mobile_core::Messaging::Direct
        })
        .await;
        client.attach("devbox", "old").await.expect("old attaches");
        let (_, opened) = replaced(&client, "old").await;
        assert!(
            !opened.rows.is_empty() && opened.bot_chat.is_none(),
            "ordinary rows before suspension"
        );
        client.begin_suspend();
        client.suspend().await;
        machine.fake.hold(Answers::BotCalls);
        let other = Machine1::start(Script {
            bot: rho_ui_core::fake_daemon::BotMethods::Served,
            ..Script::default()
        });
        if refreshing == "other" {
            drop(machine.bridge);
            client
                .connect(&Machine {
                    id: refreshing.into(),
                    ..other.machine(TOKEN)
                })
                .expect("second machine");
        }
        client.resume_now();
        until(&client, "the fresh list", |event| match event {
            ClientEvent::TimelineChanged { change, .. } => {
                assert!(
                    change.bot_chat.is_none(),
                    "an ordinary session became a chat: {:?}",
                    change.bot_chat
                );
                None
            }
            ClientEvent::TimelineReplaced { timeline, .. } => {
                assert_eq!(timeline.rows, opened.rows, "reattaching keeps the rows");
                assert!(
                    timeline.bot_chat.is_none(),
                    "reattaching keeps the ordinary transcript"
                );
                None
            }
            ClientEvent::SessionListState {
                machine,
                state: ListState::Current,
            } if machine == refreshing => Some(()),
            _ => None,
        })
        .await;
        let now = client
            .timeline("devbox", "old")
            .expect("session still followed");
        assert_eq!(now.rows, opened.rows, "refreshing the list keeps the rows");
        assert!(now.bot_chat.is_none(), "{:?}", now.bot_chat);
        machine.fake.release(Answers::BotCalls);
    });
}

#[test]
fn history_drops_an_in_flight_page_across_reconnect() {
    let machine = Machine1::start(Script {
        replay_turns: 60,
        ..Script::default()
    });
    let client = Arc::new(Client::new());
    client
        .connect(&machine.machine(TOKEN))
        .expect("valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        let (_, opened) = replaced(&client, "old").await;
        let key = opened.earlier.expect("windowed");
        machine.fake.hold(Answers::HistoryPages);
        let loading = smol::spawn({
            let client = Arc::clone(&client);
            async move { client.load_earlier("devbox", "old", key).await }
        });
        until_fact("the page is held", || {
            machine.fake.waiting(Answers::HistoryPages) == 1
        })
        .await;
        client.begin_suspend();
        client.suspend().await;
        machine.fake.release(Answers::HistoryPages);
        client.resume_now();
        connected(&client).await;
        let (_, resumed) = replaced(&client, "old").await;
        let _ = loading.await;
        assert_eq!(resumed.rows, opened.rows);
        let next = resumed.earlier.expect("still windowed");
        assert_ne!(key, next);
        client
            .load_earlier("devbox", "old", key)
            .await
            .expect("stale demand");
        assert_eq!(resumed, client.timeline("devbox", "old").expect("attached"));
        client
            .load_earlier("devbox", "old", next)
            .await
            .expect("fresh demand");
        let joined = joined(&client, &resumed).await;
        assert!(joined.rows.len() > resumed.rows.len());
        machine.fake.restart();
        let (resume, restarted) = replaced(&client, "old").await;
        assert_eq!(resume, Resume::Reset);
        assert_eq!(
            restarted.rows, joined.rows,
            "replay after the last saved entry retains paged IDs"
        );
    });
}

/// A turn's time is the daemon's, so a client that didn't watch the turn,
/// as one started after the app was quit, shows it as the session
/// replays: the same, to the second the daemon's replay keeps.
#[test]
fn a_turns_time_replays_in_another_client() {
    let machine = Machine1::start(Script::default());
    let took = block_on(async {
        let client = Client::new();
        let timeline = run_a_turn(&client, &machine, "s1").await;
        timeline
            .turns
            .last()
            .and_then(|turn| turn.took)
            .expect("an ended turn has the daemon's time")
    });

    let later = Client::new();
    later
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&later).await;
        later.attach("devbox", "s1").await.expect("s1 attaches");
        let (_, timeline) = replaced(&later, "s1").await;
        let replayed = timeline
            .turns
            .last()
            .and_then(|turn| turn.took)
            .expect("the replayed turn has the daemon's time");
        assert!(
            replayed.abs_diff(took) < Duration::from_secs(1),
            "watched {took:?}, replayed {replayed:?}"
        );
    });
}

/// A session attached while a turn runs shows that turn running, as its
/// newest, timed from when the attach says it began: the fake's turn began
/// 90 s before the attach answered, which is before the timeline arrives.
#[test]
fn a_turn_under_way_at_the_attach_runs_from_its_start() {
    let machine = Machine1::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    machine.fake.ran_for(TUI_SESSION, Duration::from_secs(90));
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client
            .attach("devbox", TUI_SESSION)
            .await
            .expect("the session attaches");
        let (_, timeline) = replaced(&client, TUI_SESSION).await;
        let arrived = std::time::SystemTime::now();
        let TurnState::Running { turn } = &timeline.state else {
            panic!("its turn runs: {:?}", timeline.state);
        };
        let newest = timeline.turns.len().checked_sub(1).expect("a turn");
        assert_eq!(turn.index, Some(u32::try_from(newest).expect("a turn")));
        assert_eq!(timeline.turns[newest].took, None, "it runs on: no time yet");
        let before = arrived
            .duration_since(turn.since)
            .expect("it began before the timeline arrived");
        assert!(
            before >= Duration::from_secs(90) && before < WAIT + Duration::from_secs(90),
            "the fake's turn began 90 s before the attach answered: {before:?}"
        );
    });
}

#[test]
fn stop_cancels_a_running_turn_even_before_its_key_arrives() {
    let machine = Machine1::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    let client = Client::new();
    client.connect(&machine.machine(TOKEN)).expect("connect");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", TUI_SESSION).await.expect("attach");
        let (_, timeline) = replaced(&client, TUI_SESSION).await;
        let TurnState::Running { mut turn } = timeline.state else {
            panic!("expected a running turn");
        };
        turn.key = None;
        client
            .stop("devbox", TUI_SESSION, Some(turn))
            .await
            .expect("stop");
        until(&client, "cancelled", |event| match event {
            ClientEvent::TurnChanged {
                state: TurnState::Cancelled,
                session,
                ..
            } if session == TUI_SESSION => Some(()),
            _ => None,
        })
        .await;
    });
}

/// A daemon that restarted replays the session after its last saved
/// entry (`Reset`): the rows are rebuilt from what it sent again, as they
/// were.
#[test]
fn a_restarted_daemon_rebuilds_the_rows() {
    let machine = Machine1::start(Script {
        replay_turns: 2,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        let (_, before) = replaced(&client, "old").await;

        machine.fake.restart();
        let (resume, after) = replaced(&client, "old").await;
        assert_eq!(resume, Resume::Reset);
        assert_eq!(after.rows, before.rows);
        assert_eq!(after.turns, before.turns);
    });
}

/// A turn the daemon began itself, as to deliver background work's result,
/// opens with a wake, and has the daemon's time once it ends, as a
/// prompt's turn does. A restarted daemon's replay leaves it as it was:
/// the fake resumes after the last saved entry.
#[test]
fn a_wake_turns_time_outlasts_a_restart() {
    let machine = Machine1::start(Script {
        replay_turns: 1,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;
        machine.fake.deliver(&SessionId::from("old"), "Delivered.");
        assert_eq!(idle_reply(&client, "old").await, "Delivered.");
        let before = client.timeline("devbox", "old").expect("attached");
        let woken = before.turns.last().expect("the daemon's turn");
        assert!(
            matches!(
                before.rows[byte(woken.rows.start)],
                TimelineRow::Wake { .. }
            ),
            "{:?}",
            before.rows
        );
        assert!(woken.took.is_some(), "the daemon timed it: {woken:?}");

        machine.fake.restart();
        let (resume, after) = replaced(&client, "old").await;
        assert_eq!(resume, Resume::Reset);
        assert_eq!(after.rows, before.rows);
        assert_eq!(after.turns, before.turns, "the wake's turn keeps its time");
    });
}

/// A model of the fake daemon's: its provider signs in under `OpenAI`, as
/// `rho/provider/list` says, so it takes that logo.
fn fake_model(name: &str) -> HandoffModel {
    HandoffModel {
        name: name.to_owned(),
        logo: Some("openai".to_owned()),
    }
}

/// Waits until row `row` of `s1`, as the app rebuilds it from `shown`, is a
/// handoff of these, whatever its entry.
async fn until_handoff(
    client: &Client,
    shown: &mut Option<Shown>,
    row: usize,
    from: Option<HandoffModel>,
    to: HandoffModel,
    stage: HandoffStage,
) -> HandoffRow {
    until(client, &format!("{stage:?}"), |event| {
        rebuild(shown, "s1", event);
        match shown.as_ref()?.0.get(row)? {
            TimelineRow::Handoff(handoff)
                if (&handoff.from, &handoff.to, &handoff.stage) == (&from, &to, &stage) =>
            {
                Some(handoff.clone())
            }
            _ => None,
        }
    })
    .await
}

/// What a handoff the fake daemon completes comes to.
fn handed_off(mode: Option<HandoffMode>) -> HandoffStage {
    HandoffStage::Done {
        before: COMPACTED.previous_tokens,
        after: COMPACTED.current_tokens,
        mode,
    }
}

/// A model switch that hands off shows while its summary is written, and
/// its row changes in place once it is done, through the events the app
/// draws from. It still shows once later turns finished and folded.
#[test]
fn a_handoff_shows_running_then_done_in_place() {
    let machine = Machine1::start(Script::default());
    let id = SessionId::from("s1");
    block_on(async {
        let client = Client::new();
        let timeline = run_a_turn(&client, &machine, "s1").await;
        // The row after the turn's.
        let row = timeline.rows.len();
        let mut shown = Some((timeline.rows, timeline.turns));
        let (small, large) = (fake_model("Small"), fake_model("Large"));
        machine.fake.hand_off_model_changes(&id);
        machine.fake.script_handoff(&id, NextHandoff::Holds);
        let other = machine.other_client().await;
        let (changed, running) = futures::join!(
            other.set_option(&id, OptionChange::Model(ModelRef::new("fake", "large"))),
            async {
                let running = until_handoff(
                    &client,
                    &mut shown,
                    row,
                    Some(small.clone()),
                    large.clone(),
                    HandoffStage::Running,
                )
                .await;
                machine.fake.finish_handoff(&id);
                running
            }
        );
        changed.expect("the finished handoff switches the model");
        let done = until_handoff(
            &client,
            &mut shown,
            row,
            Some(small),
            large,
            handed_off(None),
        )
        .await;
        assert_eq!(done.entry, running.entry);

        machine.fake.deliver(&id, "Delivered.");
        idle_reply(&client, "s1").await;
        let after = client.timeline("devbox", "s1").expect("attached");
        assert_eq!(after.rows[row], TimelineRow::Handoff(done));
        let row = u32::try_from(row).expect("a row");
        assert!(
            after.turns.iter().all(|turn| {
                let folds = |span: RowSpan| (span.start..span.end).contains(&row);
                !turn.working.is_some_and(folds) || turn.pinned.contains(&row)
            }),
            "{:?}",
            after.turns
        );
    });
}

/// A handoff that fails says why, and which model the session is still on.
#[test]
fn a_failed_handoff_says_why_and_what_the_session_is_still_on() {
    let machine = Machine1::start(Script::default());
    let id = SessionId::from("s1");
    block_on(async {
        let client = Client::new();
        let timeline = run_a_turn(&client, &machine, "s1").await;
        let row = timeline.rows.len();
        let mut shown = Some((timeline.rows, timeline.turns));
        machine.fake.hand_off_model_changes(&id);
        machine
            .fake
            .script_handoff(&id, NextHandoff::Fails("rate limited".to_owned()));
        let other = machine.other_client().await;
        other
            .set_option(&id, OptionChange::Model(ModelRef::new("fake", "huge")))
            .await
            .expect_err("the handoff failed");
        until_handoff(
            &client,
            &mut shown,
            row,
            Some(fake_model("Small")),
            fake_model("Huge"),
            HandoffStage::Failed {
                reason: "rate limited".to_owned(),
                kept: fake_model("Small"),
            },
        )
        .await;
    });
}

/// `/handoff` keeps the model, so its row names it once.
#[test]
fn a_handoff_to_the_same_model_names_it_once() {
    let machine = Machine1::start(Script::default());
    block_on(async {
        let client = Client::new();
        let timeline = run_a_turn(&client, &machine, "s1").await;
        let mut shown = Some((timeline.rows, timeline.turns));
        client
            .prompt("devbox", "s1", "/handoff", Vec::new(), &PromptKey::new())
            .await
            .expect("the prompt starts a turn");
        let handoff = until(&client, "the handoff", |event| {
            rebuild(&mut shown, "s1", event);
            shown.as_ref()?.0.iter().find_map(|row| match row {
                TimelineRow::Handoff(handoff)
                    if handoff.stage == handed_off(None) && handoff.to.logo.is_some() =>
                {
                    Some(handoff.clone())
                }
                _ => None,
            })
        })
        .await;
        assert_eq!((handoff.from, handoff.to), (None, fake_model("Small")));
    });
}

/// A handoff to another runtime names both sides' runtimes, and their
/// models as the machine's picker lists them, since the session's options
/// list only the model it is on, by its ID. A mode the runtime can't run
/// says so.
#[test]
fn a_handoff_to_another_runtime_names_both_and_the_mode_it_changed() {
    let machine = Machine1::start(Script::default());
    let id = SessionId::from("s1");
    block_on(async {
        let client = Client::new();
        let timeline = run_a_turn(&client, &machine, "s1").await;
        let row = timeline.rows.len();
        let mut shown = Some((timeline.rows, timeline.turns));
        machine
            .fake
            .script_handoff(&id, NextHandoff::MovesMode(PermissionMode::Supervised));
        let other = machine.other_client().await;
        other
            .set_option(
                &id,
                OptionChange::Model(ModelRef::new("claude-code", "sonnet")),
            )
            .await
            .expect("the handoff switches the runtime");
        until_handoff(
            &client,
            &mut shown,
            row,
            Some(fake_model("Rho · Small")),
            HandoffModel {
                name: "Claude Code · Sonnet".to_owned(),
                logo: Some("claude".to_owned()),
            },
            handed_off(Some(HandoffMode {
                from: "Auto".to_owned(),
                to: "Supervised".to_owned(),
                runtime: Some("Claude Code".to_owned()),
            })),
        )
        .await;
    });
}

/// A session handed off before the app opened it names both sides as the
/// picker does too, though its handoff comes in the attach's replay.
#[test]
fn a_replayed_handoff_names_both_runtimes() {
    let machine = Machine1::start(Script::default());
    let id = SessionId::from("s1");
    block_on(async {
        let first = Client::new();
        run_a_turn(&first, &machine, "s1").await;
        let other = machine.other_client().await;
        other
            .set_option(
                &id,
                OptionChange::Model(ModelRef::new("claude-code", "sonnet")),
            )
            .await
            .expect("the handoff switches the runtime");

        let client = Client::new();
        client
            .connect(&machine.machine(TOKEN))
            .expect("a valid machine");
        connected(&client).await;
        client.attach("devbox", "s1").await.expect("it attaches");
        let mut shown = None;
        until(&client, "the picker's names", |event| {
            rebuild(&mut shown, "s1", event);
            shown.as_ref()?.0.iter().find_map(|row| match row {
                TimelineRow::Handoff(handoff) => (handoff.from == Some(fake_model("Rho · Small"))
                    && handoff.to.name == "Claude Code · Sonnet")
                    .then_some(()),
                _ => None,
            })
        })
        .await;
    });
}

/// Compacting the context is no handoff: its row counts messages.
#[test]
fn a_compaction_shows_as_one() {
    let machine = Machine1::start(Script::default());
    block_on(async {
        let client = Client::new();
        run_a_turn(&client, &machine, "s1").await;
        client
            .prompt("devbox", "s1", "/compact", Vec::new(), &PromptKey::new())
            .await
            .expect("the prompt starts a turn");
        until(&client, "the compaction", |event| match event {
            ClientEvent::TimelineChanged { change, .. } => {
                change.rows.into_iter().find_map(|row| match row {
                    TimelineRow::Compaction { before, after, .. } => {
                        assert_eq!(
                            (before, after),
                            (COMPACTED.previous_messages, COMPACTED.current_messages)
                        );
                        Some(())
                    }
                    _ => None,
                })
            }
            _ => None,
        })
        .await;
    });
}

/// A session's report to the session that started it reaches the app as
/// rho-ui's rail draws it: one line, its state and the reporting session's
/// title, in its tone, with its body to open; no session id. The card
/// says why rho went on, so the wake under it draws no line of its own.
#[test]
fn a_report_is_one_line_with_its_body() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;
        machine.fake.deliver_messages(
            &SessionId::from("old"),
            &[Delivered::Card(&LEAD_CARDS[1])],
            "Noted.",
        );
        assert_eq!(idle_reply(&client, "old").await, "Noted.");
        let timeline = client.timeline("devbox", "old").expect("attached");
        let reports: Vec<_> = timeline
            .rows
            .iter()
            .filter_map(|row| match row {
                TimelineRow::Notice { lines, detail, .. } => Some((lines, detail)),
                _ => None,
            })
            .collect();
        let [(lines, detail)] = reports.as_slice() else {
            panic!("one report: {:?}", timeline.rows);
        };
        assert_eq!(
            lines.as_slice(),
            [NoticeLine {
                text: "Done · TACO loader".to_owned(),
                urgency: Urgency::Notable,
                tone: NoticeTone::Success,
                is_process: false,
            }]
        );
        assert!(!lines[0].text.contains("w2"), "no session id");
        assert_eq!(
            detail.as_deref(),
            Some("The TACO loader is merged as #4, and CI on `main` is green.")
        );
        let wakes: Vec<bool> = timeline
            .rows
            .iter()
            .filter_map(|row| match row {
                TimelineRow::Wake { explained, .. } => Some(*explained),
                _ => None,
            })
            .collect();
        assert_eq!(
            wakes,
            [true],
            "the card explains the wake: {:?}",
            timeline.rows
        );
    });
}

#[test]
fn messages_to_another_session_are_not_empty_work_rows() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;
        let to = ("other", "Tests");
        machine.fake.deliver_messages(
            &SessionId::from("old"),
            &[
                Delivered::Prompt("Check the build"),
                Delivered::Tell("prompt", to, "Run the tests", Ok(())),
                Delivered::Tell("prompt", to, "Send results", Err("Offline")),
            ],
            "Done",
        );
        idle_reply(&client, "old").await;
        let timeline = client.timeline("devbox", "old").expect("attached");
        assert!(
            !timeline
                .rows
                .iter()
                .any(|row| matches!(row, TimelineRow::Work(work) if work.steps.is_empty())),
            "sent or refused message shows as zero steps"
        );
        let messages: Vec<_> = timeline
            .rows
            .iter()
            .filter_map(|row| match row {
                TimelineRow::Sent {
                    to,
                    text,
                    delivered,
                    ..
                } => Some((to.as_deref(), text.as_str(), *delivered)),
                _ => None,
            })
            .collect();
        assert_eq!(
            messages,
            [
                (Some("other"), "Run the tests", true),
                (Some("other"), "Send results", false)
            ],
            "both attempts keep their recipient, text and delivery state"
        );
    });
}

/// A user message says who wrote it when the person did not: another
/// session, by its id and its title if it had one, or rho, and why, or a
/// sender this client can't name. The person's own says no one.
#[test]
fn a_user_message_says_who_sent_it() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "s1").await.expect("s1 attaches");
        client
            .prompt("devbox", "s1", "report", Vec::new(), &PromptKey::new())
            .await
            .expect("the prompt starts a turn");
        idle_reply(&client, "s1").await;
        let lead = Origin::Session {
            id: SessionId::from("lead"),
            on: None,
            title: Some("Wire-up".to_owned()),
        };
        let untitled = Origin::Session {
            id: SessionId::from("lead"),
            on: None,
            title: None,
        };
        machine.fake.deliver_messages(
            &SessionId::from("s1"),
            &[
                Delivered::Message(lead.clone(), "Merge #12 next."),
                Delivered::Message(untitled.clone(), "Then rebase."),
                Delivered::Message(Origin::Rho(RhoNotice::Restart), "Go on."),
                Delivered::Message(Origin::Rho(RhoNotice::Notification), "It ended."),
                Delivered::Message(Origin::Other, "Hello."),
            ],
            "Noted.",
        );
        assert_eq!(idle_reply(&client, "s1").await, "Noted.");
        let timeline = client.timeline("devbox", "s1").expect("attached");
        let users: Vec<_> = timeline
            .rows
            .iter()
            .filter_map(|row| match row {
                TimelineRow::User { text, origin, .. } => Some((text.as_str(), origin.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            users,
            [
                ("report", None),
                ("Merge #12 next.", Some(lead)),
                ("Then rebase.", Some(untitled)),
                ("Go on.", Some(Origin::Rho(RhoNotice::Restart))),
                ("It ended.", Some(Origin::Rho(RhoNotice::Notification))),
                ("Hello.", Some(Origin::Other)),
            ]
        );
    });
}

/// A request's id is the daemon's own, so two clients following one
/// session name it alike, and the second can answer what the first was
/// shown. Only while the daemon has the session loaded: nothing here keeps
/// an id longer.
#[test]
fn a_requests_id_is_the_daemons_in_every_client() {
    let machine = Machine1::start(Script::default());
    let (first, second) = (Client::new(), Client::new());
    for client in [&first, &second] {
        client
            .connect(&machine.machine(TOKEN))
            .expect("a valid machine");
    }
    block_on(async {
        for client in [&first, &second] {
            connected(client).await;
            client.attach("devbox", "s1").await.expect("s1 attaches");
        }
        first
            .prompt("devbox", "s1", "list files", Vec::new(), &PromptKey::new())
            .await
            .expect("the prompt starts a turn");
        let (seen, also) = (asked(&first).await, asked(&second).await);
        assert_eq!(seen.id, also.id, "one request, one id");
        second
            .answer(
                "devbox",
                "s1",
                seen.id,
                InputReply::Choice {
                    id: "allow-once".to_owned(),
                    text: String::new(),
                },
            )
            .await
            .expect("the other client answers by the first one's id");
        assert_eq!(idle_reply(&first, "s1").await, "you chose allow_once");
        let unknown = second
            .answer("devbox", "s1", seen.id, InputReply::Decline)
            .await;
        assert_eq!(unknown, Err(ClientError::UnknownInput { input: seen.id }));
    });
}

/// Connects `client` to `machine`, attaches session `s1`, and sends
/// `prompt`, whose turn asks something. Returns the request.
async fn ask(client: &Client, machine: &Machine1, prompt: &str) -> rho_mobile_core::InputPrompt {
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    connected(client).await;
    client.attach("devbox", "s1").await.expect("s1 attaches");
    client
        .prompt("devbox", "s1", prompt, Vec::new(), &PromptKey::new())
        .await
        .expect("the prompt starts a turn");
    asked(client).await
}

/// An approval's text box is the reason for its Deny alone: a denial
/// carries what was typed there to the tool.
#[test]
fn a_denial_carries_its_reason() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    block_on(async {
        let request = ask(&client, &machine, "list files").await;
        let InputForm::Choices {
            text: Some(text), ..
        } = &request.form
        else {
            panic!("an approval with a box for the reason: {request:?}");
        };
        let deny = text.enter.clone().expect("the reason goes with one answer");
        client
            .answer(
                "devbox",
                "s1",
                request.id,
                InputReply::Choice {
                    id: deny,
                    text: "too risky".to_owned(),
                },
            )
            .await
            .expect("the denial lands");
        assert_eq!(idle_reply(&client, "s1").await, "you chose deny: too risky");
    });
}

/// A plan approval's text box is feedback that goes with any answer, so
/// it names none, and Keep planning carries it too.
#[test]
fn a_plans_feedback_goes_with_any_answer() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    block_on(async {
        let request = ask(&client, &machine, "plan").await;
        assert!(
            request
                .description
                .as_deref()
                .is_some_and(|text| text.contains("1. Read the parser")),
            "the fake's plan description: {:?}",
            request.description
        );
        let InputForm::Choices {
            choices,
            text: Some(text),
            plan: true,
        } = &request.form
        else {
            panic!("a plan approval with a box for feedback: {request:?}");
        };
        assert_eq!(text.hint, "Feedback (optional)");
        assert_eq!(text.enter, None, "feedback goes with any answer");
        let ids: Vec<&str> = choices.iter().map(|choice| choice.id.as_str()).collect();
        assert_eq!(
            ids,
            ["approve-allow_edits", "approve-auto", "keep-planning"]
        );
        client
            .answer(
                "devbox",
                "s1",
                request.id,
                InputReply::Choice {
                    id: "keep-planning".to_owned(),
                    text: "split step 2".to_owned(),
                },
            )
            .await
            .expect("the answer lands");
        assert_eq!(
            idle_reply(&client, "s1").await,
            "you chose keep_planning: split step 2"
        );
    });
}

/// A request another client answers, as from the desktop, closes here
/// too: the app's card for it goes.
#[test]
fn a_request_answered_elsewhere_closes() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    block_on(async {
        let request = ask(&client, &machine, "list files").await;
        machine.fake.decline_elsewhere("s1");
        until(&client, "the request resolved", |event| match event {
            ClientEvent::InputResolved { input, .. } if input == request.id => Some(()),
            _ => None,
        })
        .await;
        assert_eq!(idle_reply(&client, "s1").await, "you declined");
        let timeline = client.timeline("devbox", "s1").expect("attached");
        assert!(timeline.inputs.is_empty(), "{:?}", timeline.inputs);
    });
}

/// A questionnaire is answered as a form, by question ID; an answer that
/// names a choice the request doesn't offer is refused before it is sent.
#[test]
fn answers_a_questions_form() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "s1").await.expect("s1 attaches");
        client
            .prompt("devbox", "s1", "questions", Vec::new(), &PromptKey::new())
            .await
            .expect("the prompt starts a turn");
        let request = asked(&client).await;
        let InputForm::Questions { questions, .. } = &request.form else {
            panic!("a questionnaire: {request:?}");
        };
        let ids: Vec<&str> = questions.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids, ["lang", "checks"]);
        assert!(questions[0].required && questions[0].takes_text);
        assert!(questions[1].multiple);
        assert_eq!(questions[1].suggested, ["test"]);

        let wrong = client
            .answer(
                "devbox",
                "s1",
                request.id,
                InputReply::Choice {
                    id: "allow-once".to_owned(),
                    text: String::new(),
                },
            )
            .await;
        assert!(wrong.is_err(), "a questionnaire takes no choice");

        let answers = HashMap::from([
            ("lang".to_owned(), vec!["rust".to_owned()]),
            (
                "checks".to_owned(),
                vec!["clippy".to_owned(), "test".to_owned()],
            ),
        ]);
        client
            .answer(
                "devbox",
                "s1",
                request.id,
                InputReply::Questions { answers },
            )
            .await
            .expect("the answers land");
        let reply = idle_reply(&client, "s1").await;
        assert!(reply.starts_with("you answered"), "{reply}");
        assert!(reply.contains("lang=rust"), "{reply}");
        assert!(reply.contains("checks=clippy,test"), "{reply}");
    });
}

/// A session the app follows while its machine is suspended is wanted
/// meanwhile, and attaches when the machine connects again.
#[test]
fn an_offline_attach_follows_on_connect() {
    let machine = Machine1::start(Script {
        replay_turns: 1,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.begin_suspend();
        client.suspend().await;
        until(&client, "suspended", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Suspended,
                ..
            } => Some(()),
            _ => None,
        })
        .await;

        client
            .attach("devbox", "old")
            .await
            .expect("an offline session stays wanted");
        assert_eq!(machine.fake.attaches("old"), 0, "nothing was attached yet");

        client.resume_now();
        connected(&client).await;
        let (resume, _) = replaced(&client, "old").await;
        assert_eq!(resume, Resume::Reset, "the first attach replays whole");
        assert_eq!(machine.fake.attaches("old"), 1);
    });
}

/// A reattach the daemon refuses keeps the session wanted, as the app's
/// reconnect loop did: the next connection tries it again, and one there
/// then follows it.
#[test]
fn a_failed_reattach_stays_wanted_for_the_next_connection() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.begin_suspend();
        client.suspend().await;
        until(&client, "suspended", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Suspended,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        client
            .attach("devbox", "ghost")
            .await
            .expect("an offline session stays wanted");

        client.resume_now();
        connected(&client).await;
        until(&client, "the failed reattach", |event| match event {
            ClientEvent::SessionDetached {
                session,
                reason: DetachReason::Failed { .. },
                ..
            } if session == "ghost" => Some(()),
            _ => None,
        })
        .await;
        assert!(
            client.timeline("devbox", "ghost").is_ok(),
            "the session stayed wanted"
        );

        machine
            .fake
            .save_session("ghost", Path::new("/"), "a ghost");
        client.begin_suspend();
        client.suspend().await;
        client.resume_now();
        connected(&client).await;
        replaced(&client, "ghost").await;
        assert_eq!(
            machine.fake.attaches("ghost"),
            1,
            "the next connection tried it again"
        );
    });
}

/// A prompt whose connection drops after the daemon took it goes again
/// with its key once the session is followed again: one turn starts.
#[test]
fn a_prompt_cut_mid_send_is_resent_once() {
    let machine = Machine1::start(Script::default());
    let client = Arc::new(Client::new());
    let target =
        BridgeTarget::with_token(machine.bridge.address(), TOKEN.parse().expect("a token"))
            .with_heartbeat_clock(machine.bridge.heartbeat_clock());
    client.connect_bridge("devbox", target);
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;

        machine.fake.hold(Answers::Prompts);
        machine.fake.hold(Answers::Attaches);
        let sending = {
            let client = Arc::clone(&client);
            std::thread::spawn(move || {
                block_on(client.prompt(
                    "devbox",
                    "old",
                    "list files",
                    Vec::new(),
                    &PromptKey::new(),
                ))
            })
        };
        until_fact("the prompt is held", || {
            machine.fake.waiting(Answers::Prompts) == 1
        })
        .await;
        machine.bridge.stall();
        until(&client, "a stall", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Stalled,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        machine.fake.release(Answers::Prompts);
        until_fact("the first prompt starts its turn", || {
            machine.fake.prompts("old") == 1
        })
        .await;

        connected(&client).await;
        until_fact("the reattach is held", || {
            machine.fake.waiting(Answers::Attaches) == 1
        })
        .await;
        machine.fake.release(Answers::Attaches);
        until_fact("the resend answers", || sending.is_finished()).await;
        sending
            .join()
            .expect("the prompt thread")
            .expect("the resent prompt answers");
        assert_eq!(
            machine.fake.prompts("old"),
            1,
            "the resend's key started no second turn"
        );
    });
}

/// A message from another session counts no more than it shows in the queue.
#[test]
fn the_queue_counts_only_your_messages() {
    let machine = Machine1::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    let client = Client::new();
    client.connect(&machine.machine(TOKEN)).expect("connect");
    block_on(async {
        connected(&client).await;
        let (other, _events) = Daemon::connect(machine.fake.target())
            .await
            .expect("desktop");
        let id = SessionId::from(TUI_SESSION);
        for text in ["Build passed", "Check the tests", "Report back"] {
            other
                .prompt(&id, &text.into(), &rho_ui_core::PromptKey::generate())
                .await
                .expect("queued");
            if text == "Build passed" {
                let from = rho_ui_core::Origin::Session {
                    id: "build".into(),
                    on: None,
                    title: None,
                };
                machine.fake.queued_by(TUI_SESSION, &from);
            }
        }
        client.attach("devbox", TUI_SESSION).await.expect("attach");
        let (_, timeline) = replaced(&client, TUI_SESSION).await;
        assert_eq!(
            timeline.composing.queued.as_deref(),
            Some("Queued (2): Check the tests")
        );
    });
}

async fn withdraw(fake: &FakeDaemon) {
    let (other, _events) = Daemon::connect(fake.target()).await.expect("second device");
    let id = SessionId::from(TUI_SESSION);
    let mut session = rho_ui_core::Session::new(id.clone());
    session.attached(other.attach(&id, None).await.expect("follow"));
    let waiting = &session.queue().messages[0];
    other
        .remove_queued(&id, &waiting.turn)
        .await
        .expect("take back");
}

/// A staged upload's echo shows the picked name, not a temp name or escaped URI.
#[test]
fn an_uploaded_prompt_shows_the_picked_name() {
    use rho_mobile_core::UploadPart;

    let machine = Machine1::start(Script::default());
    machine.fake.enable_named_uploads();
    let client = Client::new();
    client.connect(&machine.machine(TOKEN)).unwrap();
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "s1").await.unwrap();
        replaced(&client, "s1").await;
        until_fact("the session is writable", || {
            client.session_settings("devbox", "s1").is_some()
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("0");
        std::fs::write(&path, b"fixture").unwrap();
        let part = UploadPart::File {
            path,
            name: "Küste 2.pdf".into(),
        };
        let sent = client
            .upload(
                "devbox",
                "s1",
                "report",
                None,
                vec![part],
                None,
                std::future::pending(),
                |_| {},
                |_| true,
            )
            .await;
        if let Err(rho_mobile_core::UploadError::Refused(reason)) = &sent {
            panic!("unexpected upload refusal: {reason}");
        }
        assert!(sent.is_ok());
        idle_reply(&client, "s1").await;
        let timeline = client.timeline("devbox", "s1").unwrap();
        assert!(timeline.rows.iter().any(|row| matches!(
            row,
            TimelineRow::User { text, files, .. }
                if text == "report" && files.as_slice() == ["Küste 2.pdf"]
        )));
    });
}

/// Right after a reconnect the machine's bots are still being read, and the
/// composer stays open: a file sent then goes, like a text.
#[test]
fn an_upload_right_after_a_reconnect_goes_before_the_roster_is_read() {
    use rho_mobile_core::{Messaging, UploadPart};

    let machine = Machine1::start(Script {
        bot: rho_ui_core::fake_daemon::BotMethods::Served,
        ..Script::default()
    });
    machine.fake.enable_named_uploads();
    let client = Client::new();
    client.connect(&machine.machine(TOKEN)).unwrap();
    block_on(async {
        until_fact("first roster and list", || {
            client.messaging("devbox", "s1") == Messaging::Direct
        })
        .await;
        client.attach("devbox", "s1").await.unwrap();
        replaced(&client, "s1").await;
        client.begin_suspend();
        client.suspend().await;
        machine.fake.hold(Answers::BotCalls);
        client.resume_now();
        replaced(&client, "s1").await;
        assert_eq!(client.messaging("devbox", "s1"), Messaging::Unknown);

        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), b"fixture").unwrap();
        let part = UploadPart::File {
            path: file.path().to_owned(),
            name: "notes.pdf".into(),
        };
        let sent = client
            .upload(
                "devbox",
                "s1",
                "report",
                None,
                vec![part],
                None,
                std::future::pending(),
                |_| {},
                |_| true,
            )
            .await;
        if let Err(rho_mobile_core::UploadError::Refused(reason)) = &sent {
            panic!("the upload was refused: {reason}");
        }
        assert!(sent.is_ok());
        assert_eq!(client.messaging("devbox", "s1"), Messaging::Unknown);
        machine.fake.release(Answers::BotCalls);
    });
}

/// Lose the reply after Rho accepts the file and steer. Only a kept steer
/// has a receipt; neither kind is safe to resend to find out.
#[test]
fn an_uploaded_steer_cut_mid_send_is_only_looked_up_after_reconnect() {
    use rho_mobile_core::{UploadError, UploadPart};

    let dir = tempfile::tempdir().unwrap();
    let paths = ["a", "b"].map(|name| {
        let path = dir.path().join(name);
        std::fs::write(&path, name.as_bytes()).unwrap();
        path
    });
    for answers in [Answers::PromptAnswers, Answers::Steers] {
        let kept = matches!(answers, Answers::PromptAnswers);
        let machine = Machine1::start(Script {
            mesh: rho_ui_core::fake_daemon::MeshMethods::Served,
            ..Script::default()
        });
        if kept {
            machine.fake.enable_named_uploads();
        } else {
            machine.fake.enable_uploads();
            machine.fake.keep_no_steers();
        }
        let client = Client::new();
        client.connect(&machine.machine(TOKEN)).unwrap();
        block_on(async {
            connected(&client).await;
            assert!(client.uploads_files("devbox"));
            client.attach("devbox", "s1").await.unwrap();
            replaced(&client, "s1").await;
            client
                .prompt("devbox", "s1", "flaky", vec![], &PromptKey::new())
                .await
                .unwrap();
            let turn = until(&client, "the first turn starts", |event| match event {
                ClientEvent::TurnChanged {
                    state: TurnState::Running { turn },
                    ..
                } if turn.key.is_some() => Some(turn),
                _ => None,
            })
            .await;
            until_fact("the session is writable", || {
                client.session_settings("devbox", "s1").is_some()
            })
            .await;

            machine.fake.hold(answers);
            let send = client.upload(
                "devbox",
                "s1",
                "wait",
                None,
                paths
                    .each_ref()
                    .map(|path| UploadPart::File {
                        path: path.clone(),
                        name: "coast-guide.pdf".into(),
                    })
                    .into(),
                Some(turn),
                std::future::pending(),
                |_| {},
                |_| true,
            );
            let cut = async {
                until_fact("the reply is held", || machine.fake.waiting(answers) == 1).await;
                assert_eq!(machine.fake.steers("s1").len(), 1);
                client.suspend_now();
                suspended(&client).await;
                machine.fake.release(answers);
            };
            let (result, ()) = within(
                "the interrupted upload",
                smol::future::zip(Box::pin(send), cut),
            )
            .await;
            let Err(UploadError::Uncertain(ticket)) = result else {
                panic!("the reply was lost after acceptance");
            };

            assert_eq!(ticket.queryable(), kept);
            client.resume_now();
            connected(&client).await;
            assert!(!client.upload_known("devbox", "wrong", &ticket).await);
            let known = client.upload_known("devbox", "s1", &ticket).await;
            assert_eq!((known, machine.fake.checked_prompt()), (kept, kept));
            assert_eq!(machine.fake.upload_sessions().len(), 1);
            assert_eq!(machine.fake.uploaded().len(), 2);
            let received = machine.fake.steers("s1");
            let [Attachment::File(first), Attachment::File(second)] = received[0].attachments()
            else {
                panic!("expected two files")
            };
            if kept {
                assert_eq!(first.name(), "coast-guide.pdf");
                assert_eq!(second.name(), "coast-guide.pdf");
                assert!(first.uri().ends_with("/0/coast-guide.pdf"));
                assert!(second.uri().ends_with("/1/coast-guide.pdf"));
            } else {
                assert!(first.uri().ends_with("/0.pdf"));
                assert!(second.uri().ends_with("/1.pdf"));
            }
            assert_eq!(machine.fake.steers("s1").len(), 1);
        });
    }
}

/// An older Rho must not get the message with its file silently dropped.
#[test]
fn a_daemon_without_uploads_gets_neither_file_nor_prompt() {
    use rho_mobile_core::{UploadError, UploadPart};

    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client.connect(&machine.machine(TOKEN)).unwrap();
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "s1").await.unwrap();
        assert!(!client.uploads_files("devbox"));
        let file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        std::fs::write(&file, b"fixture").unwrap();
        let result = client
            .upload(
                "devbox",
                "s1",
                "look",
                None,
                vec![UploadPart::File {
                    path: file.to_path_buf(),
                    name: "notes.bin".into(),
                }],
                None,
                std::future::pending(),
                |_| {},
                |_| true,
            )
            .await;
        assert!(matches!(result, Err(UploadError::Refused(_))));
        assert_eq!(machine.fake.prompts("s1"), 0);
    });
}

/// Losing the answer after staging must not queue a second steer.
#[test]
fn a_steer_cut_mid_send_is_staged_once() {
    for (answers, withdrawn) in [
        (Answers::Steers, false),
        (Answers::PromptAnswers, false),
        (Answers::PromptAnswers, true),
    ] {
        let machine = Machine1::start(Script {
            tui_job: TuiJob::Running,
            ..Script::default()
        });
        machine.fake.enable_uploads();
        if matches!(answers, Answers::Steers) {
            machine.fake.keep_no_steers();
        }
        let client = Arc::new(Client::new());
        client
            .connect(&machine.machine(TOKEN))
            .expect("a valid machine");
        block_on(async {
            connected(&client).await;
            client
                .attach("devbox", TUI_SESSION)
                .await
                .expect("running session attaches");
            let (_, timeline) = replaced(&client, TUI_SESSION).await;
            let TurnState::Running { turn } = timeline.state else {
                panic!("expected a running turn");
            };

            machine.fake.hold(answers);
            let sending = {
                let client = Arc::clone(&client);
                let original = turn.key.clone();
                std::thread::spawn(move || {
                    block_on(client.steer(
                        "devbox",
                        TUI_SESSION,
                        "wait",
                        Vec::new(),
                        &PromptKey::new(),
                        original,
                    ))
                })
            };
            until_fact("the steer is held", || machine.fake.waiting(answers) == 1).await;

            client.suspend_now();
            until(
                &client,
                "suspended without the answer",
                |event| match event {
                    ClientEvent::Connection {
                        state: ConnectionState::Suspended,
                        ..
                    } => Some(()),
                    _ => None,
                },
            )
            .await;
            machine.fake.release(answers);
            if withdrawn {
                withdraw(&machine.fake).await;
            }

            client.resume_now();
            connected(&client).await;
            until_fact("the resend answers", || sending.is_finished()).await;
            let result = sending.join().unwrap();
            if matches!(answers, Answers::PromptAnswers) {
                assert_eq!(machine.fake.steers(TUI_SESSION).len(), 1);
                if withdrawn {
                    assert!(matches!(result, Err(ClientError::Busy { .. })));
                } else {
                    result.expect("Rho still has the message");
                }
                return;
            }
            result.expect("the resent steer answers");
            assert_eq!(machine.fake.steers(TUI_SESSION).len(), 2);
            assert_eq!(machine.fake.unread_steers(TUI_SESSION), 1);

            // A different steer delayed before staging must not reach the next turn.
            client
                .stop("devbox", TUI_SESSION, Some(turn.clone()))
                .await
                .expect("stop");
            client
                .prompt("devbox", TUI_SESSION, "flaky", vec![], &PromptKey::new())
                .await
                .expect("start another turn");
            let delayed = client
                .steer(
                    "devbox",
                    TUI_SESSION,
                    "wait",
                    vec![],
                    &PromptKey::new(),
                    turn.key,
                )
                .await;
            assert!(matches!(delayed, Err(ClientError::Busy { .. })));
            assert_eq!(machine.fake.unread_steers(TUI_SESSION), 0);
        });
    }
}

/// Back can end a follow while the last removal reply is still on the wire.
#[test]
fn reopening_recovers_a_steer_removed_before_disconnect() {
    for (hold, back, desktop, expected) in [
        (Answers::QueueRemovals, true, None, "wait"),
        (Answers::QueueRemovals, true, Some("flaky"), "wait"),
        (Answers::QueueRemovals, true, Some("wait"), "wait"),
        (Answers::QueueRemoveRequests, true, Some("flaky"), ""),
        (Answers::QueueRemoveRequests, false, Some("flaky"), ""),
    ] {
        let machine = Machine1::start(Script {
            tui_job: TuiJob::Running,
            ..Script::default()
        });
        let client = Arc::new(Client::new());
        client
            .connect(&machine.machine(TOKEN))
            .expect("a valid machine");
        block_on(async {
            connected(&client).await;
            client
                .attach("devbox", TUI_SESSION)
                .await
                .expect("running session attaches");
            let (_, timeline) = replaced(&client, TUI_SESSION).await;
            let TurnState::Running { turn } = timeline.state else {
                panic!("expected a running turn");
            };
            client
                .steer(
                    "devbox",
                    TUI_SESSION,
                    "wait",
                    Vec::new(),
                    &PromptKey::new(),
                    turn.key.clone(),
                )
                .await
                .expect("the steer waits");
            machine.fake.hold(hold);
            let stopping = {
                let client = Arc::clone(&client);
                std::thread::spawn(move || block_on(client.stop("devbox", TUI_SESSION, Some(turn))))
            };
            until_fact("removal awaiting acknowledgement", || {
                machine.fake.waiting(hold) == 1
            })
            .await;
            if back {
                client.detach("devbox", TUI_SESSION).await.expect("leave");
            }
            client.suspend_now();
            until(&client, "suspended", |event| {
                matches!(
                    event,
                    ClientEvent::Connection {
                        state: ConnectionState::Suspended,
                        ..
                    }
                )
                .then_some(())
            })
            .await;
            if let Some(text) = desktop {
                let (other, _events) = Daemon::connect(machine.fake.target())
                    .await
                    .expect("desktop");
                let id = SessionId::from(TUI_SESSION);
                other.attach(&id, None).await.expect("desktop opens");
                other
                    .prompt(
                        &id,
                        &Prompt::from(text),
                        &rho_ui_core::PromptKey::generate(),
                    )
                    .await
                    .expect("desktop continues");
                if matches!(hold, Answers::QueueRemoveRequests) {
                    if back {
                        // Finishing the desktop turn starts the message's own turn.
                        machine.fake.finish_retry(&id);
                    } else {
                        machine.fake.read_steer(TUI_SESSION, "wait");
                    }
                }
            }
            machine.fake.release(hold);
            client.resume_now();
            connected(&client).await;
            if back {
                client.attach("devbox", TUI_SESSION).await.expect("reopen");
            }
            let (_, timeline) = replaced(&client, TUI_SESSION).await;
            assert_eq!(timeline.composing.waiting, Vec::<String>::new());
            until_fact("stop returns", || stopping.is_finished()).await;
            assert_eq!(
                stopping.join().unwrap().expect("stop").text,
                expected,
                "desktop={desktop:?} back={back}"
            );
        });
    }
}

/// `suspend_now` closes without waiting for a prompt's answer, as when
/// iOS ends the background time. The cut prompt goes again after resume.
#[test]
fn suspend_now_cuts_an_in_flight_prompt() {
    let machine = Machine1::start(Script::default());
    let client = Arc::new(Client::new());
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;

        machine.fake.hold(Answers::Prompts);
        let sending = {
            let client = Arc::clone(&client);
            std::thread::spawn(move || {
                block_on(client.prompt(
                    "devbox",
                    "old",
                    "list files",
                    Vec::new(),
                    &PromptKey::new(),
                ))
            })
        };
        until_fact("the prompt is held", || {
            machine.fake.waiting(Answers::Prompts) == 1
        })
        .await;

        client.suspend_now();
        until(
            &client,
            "suspended without the answer",
            |event| match event {
                ClientEvent::Connection {
                    state: ConnectionState::Suspended,
                    ..
                } => Some(()),
                _ => None,
            },
        )
        .await;
        machine.fake.release(Answers::Prompts);

        client.resume_now();
        connected(&client).await;
        until_fact("the resend answers", || sending.is_finished()).await;
        sending
            .join()
            .expect("the prompt thread")
            .expect("the resent prompt answers");
        assert_eq!(
            machine.fake.prompts("old"),
            1,
            "the resend's key started no second turn"
        );
    });
}

/// A send to a session nothing follows is tried once only: nothing local
/// owns it whose end could cancel a retry, so a cut doesn't leave one
/// running for later connections.
#[test]
fn a_loose_send_cut_mid_send_is_not_retried() {
    let machine = Machine1::start(Script::default());
    let client = Arc::new(Client::new());
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        machine.fake.hold(Answers::Prompts);
        let sending = {
            let client = Arc::clone(&client);
            std::thread::spawn(move || {
                block_on(client.prompt(
                    "devbox",
                    "old",
                    "list files",
                    Vec::new(),
                    &PromptKey::new(),
                ))
            })
        };
        until_fact("the prompt is held", || {
            machine.fake.waiting(Answers::Prompts) == 1
        })
        .await;

        client.suspend_now();
        until(&client, "suspended", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Suspended,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        client.resume_now();
        connected(&client).await;
        until_fact("the loose send ends", || sending.is_finished()).await;
        let result = sending.join().expect("the prompt thread");
        assert!(
            matches!(result, Err(ClientError::Closed)),
            "the cut send ended rather than retry: {result:?}"
        );
        machine.fake.release(Answers::Prompts);
    });
}

/// `suspend` waits while a prompt's answer is on its way: the connection
/// stays up until the prompt is acked, then closes.
#[test]
fn suspend_waits_for_an_in_flight_prompt() {
    let machine = Machine1::start(Script::default());
    let client = Arc::new(Client::new());
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;

        machine.fake.hold(Answers::Prompts);
        let sending = {
            let client = Arc::clone(&client);
            std::thread::spawn(move || {
                block_on(client.prompt(
                    "devbox",
                    "old",
                    "list files",
                    Vec::new(),
                    &PromptKey::new(),
                ))
            })
        };
        until_fact("the prompt is held", || {
            machine.fake.waiting(Answers::Prompts) == 1
        })
        .await;

        client.begin_suspend();
        let mut suspend = Box::pin(client.suspend());
        assert!(
            suspend.as_mut().now_or_never().is_none(),
            "suspend returned before the prompt was acked"
        );
        assert_eq!(
            machine.fake.followers("old"),
            1,
            "the connection stayed up for the send"
        );

        machine.fake.release(Answers::Prompts);
        until_fact("the prompt answers", || sending.is_finished()).await;
        sending
            .join()
            .expect("the prompt thread")
            .expect("the prompt answers");
        within("the suspend", suspend).await;
        until(&client, "suspended", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Suspended,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        until_fact("the follower closes", || machine.fake.followers("old") == 0).await;
    });
}

/// Resuming while `suspend` still waits for a send leaves the connection
/// up: only one already closing is dialed again.
#[test]
fn a_resume_before_suspend_closes_keeps_the_connection() {
    let machine = Machine1::start(Script::default());
    let client = Arc::new(Client::new());
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;

        machine.fake.hold(Answers::Prompts);
        let sending = {
            let client = Arc::clone(&client);
            std::thread::spawn(move || {
                block_on(client.prompt(
                    "devbox",
                    "old",
                    "list files",
                    Vec::new(),
                    &PromptKey::new(),
                ))
            })
        };
        until_fact("the prompt is held", || {
            machine.fake.waiting(Answers::Prompts) == 1
        })
        .await;

        client.begin_suspend();
        let mut suspend = Box::pin(client.suspend());
        assert!(
            suspend.as_mut().now_or_never().is_none(),
            "suspend returned before the prompt was acked"
        );
        client.resume_now();
        within("the cancelled suspend", suspend).await;
        machine.fake.release(Answers::Prompts);
        until_fact("the prompt answers", || sending.is_finished()).await;
        sending
            .join()
            .expect("the prompt thread")
            .expect("the prompt answers");
        assert_eq!(
            machine.fake.attaches("old"),
            1,
            "the connection stayed up rather than dial again"
        );
    });
}

/// A resume after `begin_suspend` but before the suspend future first runs
/// wins: the future only observes the cancelled hold, rather than starting
/// it again in the foreground.
#[test]
fn a_resume_before_suspend_first_runs_cancels_it() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;

        client.begin_suspend();
        client.resume_now();
        within("the cancelled suspend", client.suspend()).await;
        assert_eq!(
            machine.fake.attaches("old"),
            1,
            "the connection stayed up rather than close and dial again"
        );
        assert_eq!(machine.fake.followers("old"), 1, "the attach stayed up");
    });
}

/// Letting a session go ends a send still waiting for its daemon, rather
/// than leaving it to resend after a reconnect.
#[test]
fn letting_a_session_go_cancels_its_pending_send() {
    let machine = Machine1::start(Script::default());
    let client = Arc::new(Client::new());
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;

        machine.fake.hold(Answers::Prompts);
        let sending = {
            let client = Arc::clone(&client);
            std::thread::spawn(move || {
                block_on(client.prompt(
                    "devbox",
                    "old",
                    "list files",
                    Vec::new(),
                    &PromptKey::new(),
                ))
            })
        };
        until_fact("the prompt is held", || {
            machine.fake.waiting(Answers::Prompts) == 1
        })
        .await;

        client.detach("devbox", "old").await.expect("old detaches");
        until_fact("the send ends", || sending.is_finished()).await;
        let result = sending.join().expect("the prompt thread");
        assert!(
            matches!(result, Err(ClientError::NotAttached { ref session }) if session == "old"),
            "the send ended because the session was let go: {result:?}"
        );
        machine.fake.release(Answers::Prompts);
    });
}

/// Letting a session go while its resend waits for the reattach ends that
/// resend: nothing waits for the connection's attach answer anymore.
#[test]
fn letting_a_session_go_cancels_its_resend() {
    let machine = Machine1::start(Script::default());
    let client = Arc::new(Client::new());
    let target =
        BridgeTarget::with_token(machine.bridge.address(), TOKEN.parse().expect("a token"))
            .with_heartbeat_clock(machine.bridge.heartbeat_clock());
    client.connect_bridge("devbox", target);
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;

        machine.fake.hold(Answers::Prompts);
        machine.fake.hold(Answers::Attaches);
        let sending = {
            let client = Arc::clone(&client);
            std::thread::spawn(move || {
                block_on(client.prompt(
                    "devbox",
                    "old",
                    "list files",
                    Vec::new(),
                    &PromptKey::new(),
                ))
            })
        };
        until_fact("the prompt is held", || {
            machine.fake.waiting(Answers::Prompts) == 1
        })
        .await;
        machine.bridge.stall();
        until(&client, "a stall", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Stalled,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        machine.fake.release(Answers::Prompts);
        until_fact("the first prompt starts its turn", || {
            machine.fake.prompts("old") == 1
        })
        .await;

        connected(&client).await;
        until_fact("the reattach is held", || {
            machine.fake.waiting(Answers::Attaches) == 1
        })
        .await;
        client.detach("devbox", "old").await.expect("old detaches");
        until_fact("the resend ends before the attach answers", || {
            sending.is_finished()
        })
        .await;
        let result = sending.join().expect("the prompt thread");
        assert!(
            matches!(result, Err(ClientError::NotAttached { ref session }) if session == "old"),
            "the resend ended because the session was let go: {result:?}"
        );
        machine.fake.release(Answers::Attaches);
    });
}

/// A session the app left goes on from where it was once the app is back: the
/// daemon sends only what came since. Until then the app can still read what it
/// shows. Only the latest ones are kept.
#[test]
fn a_session_left_lately_resumes_with_tail() {
    let machine = Machine1::start(Script {
        replay_turns: 1,
        ..Script::default()
    });
    let client = Arc::new(Client::new());
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        let (_, before) = replaced(&client, "old").await;
        client.detach("devbox", "old").await.expect("old detaches");
        assert!(client.remembers("devbox", "old"));

        // Left again before the daemon answered.
        machine.fake.hold(Answers::Attaches);
        let attaching = {
            let client = Arc::clone(&client);
            std::thread::spawn(move || block_on(client.attach("devbox", "old")))
        };
        until_fact("the attach is held", || {
            machine.fake.waiting(Answers::Attaches) == 1
        })
        .await;
        client.detach("devbox", "old").await.expect("old detaches");
        assert!(client.remembers("devbox", "old"));
        machine.fake.release(Answers::Attaches);
        until_fact("the attach ends", || attaching.is_finished()).await;
        let _ = attaching.join().expect("the attaching thread");

        machine.fake.deliver(&SessionId::from("old"), "While away");
        client.attach("devbox", "old").await.expect("old attaches");
        let (resume, after) = replaced(&client, "old").await;
        assert_eq!(resume, Resume::Tail);
        assert_eq!(
            machine.fake.tails("old"),
            2,
            "the daemon sent only the tail, both times"
        );
        assert!(after.rows.len() > before.rows.len());
        assert_eq!(after.rows[..before.rows.len()], before.rows);

        client.detach("devbox", "old").await.expect("old detaches");
        for n in 0..8 {
            assert!(client.remembers("devbox", "old"), "{n} left after it");
            let id = format!("later-{n}");
            machine.fake.save_session(&id, Path::new("/tmp"), "Later");
            client.attach("devbox", &id).await.expect("it attaches");
            replaced(&client, &id).await;
            client.detach("devbox", &id).await.expect("it detaches");
        }
        assert!(!client.remembers("devbox", "old"));
    });
}

/// A WebSocket that goes dark stalls on the heartbeat: the client cuts it,
/// dials again, and attaches the open session from its cursor, so the
/// daemon sends only what it missed (`Tail`): its rows stand, and grow as
/// the session carries on.
#[test]
fn a_stalled_socket_redials_and_resumes_with_tail() {
    let machine = Machine1::start(Script {
        replay_turns: 1,
        ..Script::default()
    });
    let client = Client::new();
    let target =
        BridgeTarget::with_token(machine.bridge.address(), TOKEN.parse().expect("a token"))
            .with_heartbeat_clock(machine.bridge.heartbeat_clock());
    client.connect_bridge("devbox", target);
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        let (_, before) = replaced(&client, "old").await;

        machine.bridge.stall();
        until(&client, "a stall", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Stalled,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        until(&client, "reconnecting", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Reconnecting,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        connected(&client).await;
        let (resume, timeline) = replaced(&client, "old").await;
        assert_eq!(resume, Resume::Tail);
        assert_eq!(timeline, before, "nothing was replayed again");
        assert_eq!(
            machine.fake.tails("old"),
            1,
            "the daemon sent only the tail"
        );
        assert_eq!(machine.fake.attaches("old"), 2);

        client
            .prompt("devbox", "old", "list files", Vec::new(), &PromptKey::new())
            .await
            .expect("the session carries on over the fresh socket");
        let request = asked(&client).await;
        client
            .answer(
                "devbox",
                "old",
                request.id,
                InputReply::Choice {
                    id: "deny".to_owned(),
                    text: "not now".to_owned(),
                },
            )
            .await
            .expect("the answer lands");
        assert_eq!(idle_reply(&client, "old").await, "you chose deny: not now");
        let grown = client.timeline("devbox", "old").expect("attached");
        let rows = before.rows.len();
        assert_eq!(grown.rows[..rows], before.rows, "the rows before stand");
        assert_eq!(
            shape(&grown.rows[rows..]),
            [("user", 9), ("work", 10), ("agent", 11)],
            "the prompt, its denied command, and the reply"
        );
        assert_eq!(grown.turns.len(), before.turns.len() + 1);
    });
}

/// A proxy in front of `bridge`, as Tailscale's, and what it does with a
/// connection while the machine behind it is away.
struct Proxy {
    address: String,
    away: Arc<Mutex<Option<Away>>>,
    dials: Arc<AtomicUsize>,
}

#[derive(Clone, Copy, Debug)]
enum Away {
    /// Answers with this HTTP status.
    Status(u16),
    /// Lets the WebSocket open, then closes it before Rho says anything.
    Closes,
}

impl Proxy {
    fn start(bridge: &str) -> Self {
        let port = bridge
            .rsplit(':')
            .next()
            .expect("a port")
            .trim_end_matches("/ws");
        let upstream = format!("127.0.0.1:{port}");
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let proxy = Self {
            address: format!("ws://{}/ws", listener.local_addr().expect("an address")),
            away: Arc::default(),
            dials: Arc::default(),
        };
        let (away, dials) = (Arc::clone(&proxy.away), Arc::clone(&proxy.dials));
        std::thread::spawn(move || {
            for client in listener.incoming() {
                dials.fetch_add(1, Ordering::SeqCst);
                let (away, upstream) = (*away.lock().expect("no panic"), upstream.clone());
                std::thread::spawn(move || relay(&client.expect("a connection"), away, &upstream));
            }
        });
        proxy
    }

    fn dials(&self) -> usize {
        self.dials.load(Ordering::SeqCst)
    }
}

/// Copies one connection both ways, or does as `away` says.
fn relay(mut client: &TcpStream, away: Option<Away>, upstream: &str) {
    if let Some(Away::Status(status)) = away {
        let _ = client.read(&mut [0; 4096]);
        let _ = write!(
            client,
            "HTTP/1.1 {status} Away\r\nContent-Length: 0\r\n\r\n"
        );
        return;
    }
    let server = TcpStream::connect(upstream).expect("the bridge listens");
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let _ = std::io::copy(&mut &*client, &mut &server);
            let _ = server.shutdown(Shutdown::Both);
        });
        if away.is_some() {
            // The bridge's answer to the upgrade, and nothing after it.
            let mut head = Vec::new();
            for byte in BufReader::new(&server).bytes().map_while(Result::ok) {
                head.push(byte);
                if head.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let _ = client.write_all(&head);
        } else {
            let _ = std::io::copy(&mut &server, &mut &*client);
        }
        let _ = client.shutdown(Shutdown::Both);
        let _ = server.shutdown(Shutdown::Both);
    });
}

async fn failure(client: &Client) -> ConnectionFailure {
    until(client, "a failure", |event| match event {
        ClientEvent::Connection {
            state: ConnectionState::Failed { failure },
            ..
        } => Some(failure),
        _ => None,
    })
    .await
}

/// A proxy takes the phone's connection while the machine behind it is
/// away. The phone keeps trying and is back once the machine is.
#[test]
fn a_machine_away_behind_its_proxy_is_dialed_until_it_is_back() {
    for away in [
        Away::Closes,
        Away::Status(502),
        Away::Status(503),
        Away::Status(504),
    ] {
        let machine = Machine1::start(Script::default());
        let proxy = Proxy::start(&machine.bridge.address().to_string());
        let client = Client::new();
        client.set_timing(Duration::from_millis(10), Duration::from_secs(60));
        let at = Machine {
            address: proxy.address.clone(),
            ..machine.machine(TOKEN)
        };
        client.connect(&at).expect("an address");
        block_on(async {
            connected(&client).await;
            *proxy.away.lock().expect("no panic") = Some(away);
            let before = proxy.dials();
            machine.fake.crash();
            until_fact(&format!("more tries while {away:?}"), || {
                proxy.dials() >= before + 3
            })
            .await;
            *proxy.away.lock().expect("no panic") = None;
            connected(&client).await;
        });
    }
}

/// What Rho or its bridge refuses won't change by asking again.
#[test]
fn a_refusal_behind_a_proxy_stops_the_tries() {
    for token in [TOKEN.replace('0', "1"), TOKEN.to_owned()] {
        let machine = Machine1::start(Script::default());
        let proxy = Proxy::start(&machine.bridge.address().to_string());
        let known = token == TOKEN;
        if known {
            machine.fake.speak_newer_protocol();
        }
        let client = Client::new();
        client.set_timing(Duration::from_millis(10), Duration::from_secs(60));
        let at = Machine {
            address: proxy.address.clone(),
            ..machine.machine(&token)
        };
        client.connect(&at).expect("an address");
        block_on(async {
            let failure = failure(&client).await;
            if known {
                assert_eq!(failure, ConnectionFailure::NewerDaemon);
            } else {
                assert!(
                    matches!(failure, ConnectionFailure::Refused(_)),
                    "{failure:?}"
                );
            }
            let dials = proxy.dials();
            smol::Timer::after(Duration::from_millis(200)).await;
            assert_eq!(proxy.dials(), dials);
        });
    }
}

/// The app coming to the foreground redials at once, though the connection
/// looked fine, then reads the session list afresh and attaches the open
/// session again with its cursor.
#[test]
fn resume_now_redials_and_reattaches() {
    let machine = Machine1::start(Script {
        replay_turns: 1,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        current_list(&client, "devbox").await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;

        client.begin_suspend();
        client.suspend().await;
        until(&client, "suspended", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Suspended,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        let lists = machine.fake.job_lists();
        machine
            .fake
            .save_session("fresh", Path::new("/w/tally"), "Saved while suspended");
        client.resume_now();
        connected(&client).await;

        let mut replayed = false;
        let mut listed = false;
        until(&client, "the replay and a fresh list", |event| {
            match event {
                ClientEvent::TimelineReplaced {
                    machine,
                    session,
                    resume,
                    ..
                } if machine == "devbox" && session == "old" => {
                    assert_eq!(resume, Resume::Tail);
                    replayed = true;
                }
                ClientEvent::SessionsChanged { list } => {
                    listed |= list
                        .rows
                        .iter()
                        .any(|row| row.machine == "devbox" && row.id == "fresh");
                }
                _ => {}
            }
            (replayed && listed).then_some(())
        })
        .await;
        assert!(
            machine.fake.job_lists() > lists,
            "the job list was read again"
        );
        assert_eq!(machine.bridge.asked("rho/hello"), 2);
    });
}

/// A token the bridge doesn't know is refused, says so, and isn't dialed
/// again until the app asks.
#[test]
fn a_refused_token_says_so() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    let revoked = TOKEN.replace("0a", "0b");
    client
        .connect(&machine.machine(&revoked))
        .expect("a well-formed machine");
    block_on(async {
        let failure = until(&client, "a refusal", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Failed { failure },
                ..
            } => Some(failure),
            _ => None,
        })
        .await;
        assert_eq!(failure, ConnectionFailure::Refused(BridgeRefusal::Token));
    });
    assert_eq!(machine.bridge.asked("rho/hello"), 0);

    let malformed = Machine {
        token: "rho-ui".to_owned(),
        ..machine.machine(TOKEN)
    };
    assert!(client.connect(&malformed).is_err(), "not a bridge token");
}

/// A `wss://` bridge whose certificate the OS refuses is the user's to
/// fix: the first try says so, and isn't dialed again until the app asks.
#[test]
fn a_refused_certificate_says_so() {
    let server = SelfSigned::start();
    let client = Client::new();
    client.set_timing(Duration::from_millis(100), Duration::from_secs(5));
    client
        .connect(&Machine {
            id: "devbox".to_owned(),
            address: format!("wss://127.0.0.1:{}/ws", server.port),
            token: TOKEN.to_owned(),
        })
        .expect("a valid machine");
    block_on(async {
        let failure = until(&client, "a refusal", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Failed { failure },
                ..
            } => Some(failure),
            _ => None,
        })
        .await;
        assert!(
            matches!(
                &failure,
                ConnectionFailure::Refused(BridgeRefusal::Certificate { host, .. })
                    if host == "127.0.0.1"
            ),
            "{failure:?}"
        );
        // A redial would have dialed again by now.
        smol::Timer::after(Duration::from_millis(300)).await;
    });
    assert_eq!(server.accepted.load(Ordering::SeqCst), 1);
}

/// Showing the first connection error doesn't end the tries. The next
/// answer can still say the token was refused, without a manual retry.
#[test]
fn a_first_connect_keeps_trying_after_showing_the_network_error() {
    use smol::io::{AsyncReadExt as _, AsyncWriteExt as _};

    block_on(async {
        let listener = smol::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let address = listener.local_addr().expect("an address");
        let client = Client::new();
        client.set_timing(Duration::from_millis(10), Duration::from_millis(200));
        client
            .connect(&Machine {
                id: "devbox".to_owned(),
                address: format!("ws://{address}/ws"),
                token: TOKEN.to_owned(),
            })
            .expect("a valid machine");
        let failure = || async {
            until(&client, "the reason", |event| match event {
                ClientEvent::Connection {
                    state: ConnectionState::Failed { failure },
                    ..
                } => Some(failure),
                _ => None,
            })
            .await
        };
        for status in [502, 401] {
            let (mut socket, _) = within("a try", listener.accept())
                .await
                .expect("a connection");
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).await.expect("an upgrade");
                request.push(byte[0]);
            }
            if status == 401 {
                // Keep the retry open across the deadline. Reporting the
                // previous failure must not cancel this request.
                assert!(matches!(failure().await, ConnectionFailure::Failed(_)));
            }
            let response = format!("HTTP/1.1 {status} Error\r\nContent-Length: 0\r\n\r\n");
            socket.write_all(response.as_bytes()).await.expect("answer");
        }
        assert_eq!(
            failure().await,
            ConnectionFailure::Refused(BridgeRefusal::Token)
        );
    });
}

/// Two machines in one client: each connects on its own, and the list
/// holds both machines' sessions, named by machine.
#[test]
fn several_machines_share_one_list() {
    let first = Machine1::start(Script::default());
    let second = Machine1::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&first.machine(TOKEN))
        .expect("a valid machine");
    client
        .connect(&Machine {
            id: "laptop".to_owned(),
            ..second.machine(TOKEN)
        })
        .expect("a valid machine");
    block_on(async {
        let list = listed(&client, "both machines' sessions", |list| {
            list.rows.iter().any(|row| row.machine == "devbox")
                && list.rows.iter().any(|row| row.machine == "laptop")
        })
        .await;
        let working = list.rows.iter().find(|row| row.id == TUI_SESSION);
        assert_eq!(
            working.map(|row| (
                row.machine.as_str(),
                row.status.as_ref().map(|mark| mark.kind)
            )),
            Some(("laptop", Some(MarkKind::Working))),
            "{list:#?}"
        );
        assert_eq!(top(&list), [TUI_SESSION]);

        // Kept to the devbox, the list draws none of the laptop's.
        client.filter(Some("devbox".to_owned()));
        let list = listed(&client, "the devbox's sessions", |list| {
            top(list).is_empty()
        })
        .await;
        assert_eq!(sections(&list), ["shelf-settled"], "{list:#?}");
        assert!(matches!(
            header(&list, "shelf-settled"),
            Some(SectionHeader::Shelf { count: 2, .. })
        ));
    });
    client.remove("laptop");
    let rows = client.sessions().rows;
    assert!(rows.iter().all(|row| row.machine == "devbox"), "{rows:?}");
}

/// A session a lead on one machine started on another, through rho's
/// linked machines, folds under that lead as rho-ui's desktop folds it:
/// the worker's daemon names its starter by the daemon the lead's machine's
/// hello names, not as a session of its own. A move of the family marks
/// each session in its own machine's daemon.
#[test]
fn a_session_started_from_another_machine_folds_under_its_starter() {
    let workstation = Machine1::start(Script::default());
    let mac = Machine1::start(Script::default());
    let workstation_id =
        DaemonId::new("00000000-0000-4000-8000-000000000001").expect("a daemon's id");
    let mac_id = DaemonId::new("00000000-0000-4000-8000-000000000002").expect("a daemon's id");
    (workstation.fake).set_identity(DaemonIdentity::new(workstation_id.clone(), "workstation"));
    mac.fake.set_identity(DaemonIdentity::new(mac_id, "mac"));
    mac.fake.start_from(
        (&workstation_id, "s1"),
        "worker",
        "Build the Swift app",
        Started::Working,
    );
    let client = Client::new();
    client
        .connect(&workstation.machine(TOKEN))
        .expect("a valid machine");
    client
        .connect(&Machine {
            id: "mac".to_owned(),
            ..mac.machine(TOKEN)
        })
        .expect("a valid machine");
    block_on(async {
        let list = listed(&client, "the worker's family", |list| {
            items(list).any(|item| matches!(item, ListItem::Session { activity: Some(activity), .. } if activity.working == 1))
        }).await;
        assert_eq!(lines(&list, "sessions"), ["session-devbox/s1"]);
        let agents = client.agents("devbox", "s1").expect("the starter's agents");
        assert!(agents
            .rows
            .iter()
            .any(|row| row.id == "worker" && row.machine == "mac"));

        client
            .steer(
                "mac",
                "worker",
                "that's enough",
                Vec::new(),
                &PromptKey::new(),
                None,
            )
            .await
            .expect("the steer ends the worker's turn");
        let family_move = |list: &SessionListing| {
            let row = list
                .rows
                .iter()
                .find(|row| (row.machine.as_str(), row.id.as_str()) == ("devbox", "s1"))?;
            (row.moves.iter())
                .find(|step| matches!(step, SessionMove::Settle | SessionMove::Restore))
                .copied()
        };
        let list = listed(&client, "the family at rest", |list| {
            family_move(list).is_some()
        })
        .await;
        let step = family_move(&list).expect("a move of the family");
        client.begin_suspend();
        client.suspend().await;
        mac.fake.hold(Answers::SessionLists);
        client.resume_now();
        current_list(&client, "devbox").await;
        until_fact("worker list held", || {
            mac.fake.waiting(Answers::SessionLists) > 0
        })
        .await;
        let before = workstation.fake.mark("s1");
        assert!(matches!(client.move_session("devbox", "s1", step).await,
            Err(ClientError::NotConnected { machine }) if machine == "mac"));
        assert_eq!(workstation.fake.mark("s1"), before);
        assert_eq!(family_move(&client.sessions()), Some(step));
        mac.fake.release(Answers::SessionLists);
        current_list(&client, "mac").await;
        client
            .move_session("devbox", "s1", step)
            .await
            .expect("each daemon keeps its sessions' marks");
        let (lead, worker) = (workstation.fake.mark("s1"), mac.fake.mark("worker"));
        let kind = |mark: &Option<SessionMark>| mark.as_ref().map(std::mem::discriminant);
        assert!(
            lead.is_some() && kind(&lead) == kind(&worker),
            "the lead {lead:?} and the worker {worker:?} move together"
        );
    });
}

/// A worker only an unpaired machine's daemon heard of is a row of what
/// was last heard, not one that opens: its machine isn't one the app
/// reaches. Covers the row model the list hands Swift; Swift leaves such a
/// row without a link, as rho-ui's desktop gives it no click, and names the
/// machine it runs on as the starting machine does, detached once the two
/// were unlinked.
#[test]
fn a_worker_only_heard_on_an_unpaired_machine_opens_nothing() {
    let machine = Machine1::start(Script::default());
    let mac_id = DaemonId::new("00000000-0000-4000-8000-000000000002").expect("a daemon's id");
    let mac = DaemonIdentity::new(mac_id, "mac");
    machine
        .fake
        .hear_of(&mac, ("worker", "s1"), "Build the Swift app", 1, Some(7));
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        let list = listed(&client, "the heard-only worker", |list| {
            list.rows.iter().any(|row| row.id == "worker")
        })
        .await;
        let row = list
            .rows
            .iter()
            .find(|row| row.id == "worker")
            .expect("the worker's row");
        assert!(row.heard_only, "{row:?}");
        assert!(row.moves.is_empty(), "{row:?}");
        assert_eq!(
            row.heard,
            Some(Heard {
                machine: "mac".to_owned(),
                detached_since: Some(7),
            })
        );
    });
}

/// A session a machine started on another for an outside agent there, such
/// as an MCP client, lists on its own as its machine's daemon lists it,
/// though the starting machine's daemon lists it under the agent's holder:
/// the phone has no line for a holder, under which rho-ui's desktop folds
/// it, so no closed fold hides it. Its row says where it came from: the
/// starting machine, as the app and that machine's daemon name it, and the
/// agent's MCP server token.
#[test]
fn a_session_an_outside_agent_started_lists_on_its_own() {
    let workstation = Machine1::start(Script::default());
    let mac = Machine1::start(Script::default());
    let workstation_id =
        DaemonId::new("00000000-0000-4000-8000-000000000001").expect("a daemon's id");
    let mac_id = DaemonId::new("00000000-0000-4000-8000-000000000002").expect("a daemon's id");
    let mac_identity = DaemonIdentity::new(mac_id, "mac");
    (workstation.fake).set_identity(DaemonIdentity::new(workstation_id.clone(), "workstation"));
    mac.fake.set_identity(mac_identity.clone());
    let grok = MachineStarter::new(workstation_id, Some("grok".to_owned()));
    mac.fake
        .start_for(grok, "w1", "Run the e2e", Started::Working);
    (workstation.fake).hear_of_held(&mac_identity, ("w1", "grok"), "e2e", 18);
    let client = Client::new();
    client
        .connect(&workstation.machine(TOKEN))
        .expect("a valid machine");
    client
        .connect(&Machine {
            id: "mac".to_owned(),
            ..mac.machine(TOKEN)
        })
        .expect("a valid machine");
    block_on(async {
        let origin = |list: &SessionListing| {
            let row = list
                .rows
                .iter()
                .find(|row| (row.machine.as_str(), row.id.as_str()) == ("mac", "w1"))?;
            row.origin.clone().filter(|origin| origin.name.is_some())
        };
        let list = listed(&client, "the agent's session on its own", |list| {
            lines(list, "sessions").contains(&"session-mac/w1".to_owned()) && origin(list).is_some()
        })
        .await;
        assert_eq!(
            origin(&list),
            Some(SessionOrigin {
                machine: "devbox".to_owned(),
                name: Some("workstation".to_owned()),
                via: Some("grok".to_owned()),
            })
        );
    });
}

/// A first connect whose deadline passes while a try's handshake is under
/// way lets that try finish: the deadline bounds starting tries, not one
/// that is getting through. Here it passes before any handshake could.
#[test]
fn a_handshake_under_way_at_the_deadline_connects() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client.set_timing(Duration::from_millis(100), Duration::ZERO);
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        let state = until(&client, "the first connect's end", |event| match event {
            ClientEvent::Connection {
                state: state @ (ConnectionState::Connected | ConnectionState::Failed { .. }),
                ..
            } => Some(state),
            _ => None,
        })
        .await;
        assert_eq!(state, ConnectionState::Connected);
    });
}

/// A daemon from before rho 3.10 pushes nothing of its jobs: the list is
/// read again on a timer, so a turn that starts shows.
#[test]
fn a_daemon_that_pushes_nothing_is_listed_again() {
    let machine = Machine1::start(Script {
        jobs: JobLists::Polled,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        until(&client, "the first list", |event| {
            matches!(event, ClientEvent::SessionsChanged { .. }).then_some(())
        })
        .await;
        client.attach("devbox", "s1").await.expect("s1 attaches");
        client
            .prompt("devbox", "s1", "list files", Vec::new(), &PromptKey::new())
            .await
            .expect("the prompt starts a turn");
        listed(&client, "s1 needs you", |list| {
            status(list, "s1") == Some(MarkKind::NeedsYou)
        })
        .await;
    });
}

/// A screen can go away with a replay queued, or already in Swift but not
/// applied. Neither may reach a new screen even when its attach is refused.
#[test]
fn reopening_waits_for_the_previous_screens_events() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("first attach");
        until_fact("replay queued", || {
            !client
                .timeline("devbox", "old")
                .expect("open")
                .rows
                .is_empty()
        })
        .await;
        // Remove the wire round trip: only the event loop can hold up close.
        client.begin_suspend();
        client.suspend().await;
        let mut closing = std::pin::pin!(client.end_follow("devbox", "old"));
        assert!(futures::poll!(&mut closing).is_pending());
        assert!(client.timeline("devbox", "old").is_err());
        replaced(&client, "old").await;
        // The listener has the replay, but hasn't yet applied it.
        assert!(futures::poll!(&mut closing).is_pending());
        within(
            "the listener passes the old replay",
            smol::future::or(&mut closing, async {
                loop {
                    client.next_event().await;
                }
            }),
        )
        .await;

        client.resume_now();
        connected(&client).await;
        client.attach("devbox", "old").await.expect("reopen");
        replaced(&client, "old").await;
        client.detach("devbox", "old").await.expect("leave old");
        machine
            .other_client()
            .await
            .delete_session(&SessionId::from("old"))
            .await
            .expect("no longer followed");
        client
            .attach("devbox", "old")
            .await
            .expect_err("deleted session refuses the new follow");
    });
}

/// A session that fell behind is attached again; when the daemon refuses
/// that, as for a session deleted meanwhile, the app is told, the session
/// stays wanted for the next connection, and a send on this one fails.
#[test]
fn a_failed_reattach_says_so() {
    let machine = Machine1::start(Script {
        replay_turns: 1,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "old").await.expect("old attaches");
        replaced(&client, "old").await;

        machine.fake.hold(Answers::Attaches);
        machine.fake.fall_behind(&SessionId::from("old"));
        until_fact("the reattach", || {
            machine.fake.waiting(Answers::Attaches) != 0
        })
        .await;
        let other = machine.other_client().await;
        other
            .delete_session(&SessionId::from("old"))
            .await
            .expect("nothing follows old now");
        machine.fake.release(Answers::Attaches);

        let reason = until(&client, "old detached", |event| match event {
            ClientEvent::SessionDetached {
                machine,
                session,
                reason,
            } if machine == "devbox" && session == "old" => Some(reason),
            _ => None,
        })
        .await;
        assert!(
            matches!(&reason, DetachReason::Failed { message } if !message.is_empty()),
            "{reason:?}"
        );
        assert!(
            client.timeline("devbox", "old").is_ok(),
            "old stays wanted for the next connection"
        );
        let refused = within(
            "a prompt whose reattach failed",
            client.prompt("devbox", "old", "list files", Vec::new(), &PromptKey::new()),
        )
        .await;
        assert!(
            matches!(refused, Err(ClientError::NotAttached { .. })),
            "{refused:?}"
        );
        assert_eq!(machine.fake.prompts("old"), 0, "no turn started");
    });
}

/// A session deleted while attached, here a fork whose session another
/// client deleted, tells the app so.
#[test]
fn a_deleted_session_says_so() {
    let machine = Machine1::start(Script {
        replay_turns: 1,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        let other = machine.other_client().await;
        let fork = other
            .fork_session(&SessionId::from("old"))
            .await
            .expect("old forks");
        let fork = fork.id().as_str().to_owned();
        client
            .attach("devbox", &fork)
            .await
            .expect("the fork attaches");
        replaced(&client, &fork).await;

        other
            .delete_session(&SessionId::from("old"))
            .await
            .expect("old, and with it its fork, is deleted");
        let reason = until(&client, "the fork detached", |event| match event {
            ClientEvent::SessionDetached {
                session, reason, ..
            } if session == fork => Some(reason),
            _ => None,
        })
        .await;
        assert_eq!(reason, DetachReason::Deleted);
        assert!(client.timeline("devbox", &fork).is_err());
    });
}

/// A timeline's rows and turns, as the app keeps them.
type Shown = (Vec<TimelineRow>, Vec<Turn>);

/// Applies `event` to `shown`, the timeline of `session` as the events
/// built it.
fn rebuild(shown: &mut Option<Shown>, session: &str, event: ClientEvent) {
    match event {
        ClientEvent::TimelineReplaced {
            session: id,
            timeline,
            ..
        } if id == session => *shown = Some((timeline.rows, timeline.turns)),
        ClientEvent::TimelineChanged {
            session: id,
            change,
            ..
        } if id == session => {
            let (rows, turns) = shown.as_mut().expect("the timeline before its changes");
            let (rows_from, turns_from) = (byte(change.rows_from), byte(change.turns_from));
            assert!(rows_from <= rows.len(), "row {rows_from} of {}", rows.len());
            assert!(
                turns_from <= turns.len(),
                "turn {turns_from} of {}",
                turns.len()
            );
            rows.truncate(rows_from);
            rows.extend(change.rows);
            turns.truncate(turns_from);
            turns.extend(change.turns);
        }
        _ => {}
    }
}

/// The events rebuild the timeline the client holds, though the app
/// attaches from its own thread while the daemon streams the session on
/// the client's: each event goes out in the order of the change it tells.
#[test]
fn events_rebuild_the_timeline_while_it_streams() {
    let machine = Arc::new(Machine1::start(Script {
        replay_turns: 1,
        ..Script::default()
    }));
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(connected(&client));
    for _ in 0..3 {
        let streaming = Arc::clone(&machine);
        let stream = std::thread::spawn(move || {
            for _ in 0..50 {
                streaming.fake.work("old", 1);
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        block_on(async {
            client.attach("devbox", "old").await.expect("old attaches");
            let mut shown: Option<Shown> = None;
            // Until the stream ended and the events caught up with it.
            within("the events catching up", async {
                loop {
                    let next = async { Some(client.next_event().await) };
                    let tick = async {
                        smol::Timer::after(Duration::from_millis(20)).await;
                        None
                    };
                    if let Some(event) = smol::future::or(next, tick).await {
                        rebuild(&mut shown, "old", event);
                    }
                    let held = client.timeline("devbox", "old").expect("attached");
                    if stream.is_finished() && shown == Some((held.rows, held.turns)) {
                        break;
                    }
                }
            })
            .await;
            client.detach("devbox", "old").await.expect("old detaches");
            // What the attach routed before it detached is queued by now.
            while smol::future::poll_once(client.next_event()).await.is_some() {}
        });
        stream.join().expect("the stream ends");
    }
}

/// A discarded response says the entries it streamed are gone, so the app
/// can forget what it fetched for them before another entry takes their
/// place.
#[test]
fn a_discarded_response_marks_its_entries_truncated() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client.attach("devbox", "s1").await.expect("s1 attaches");
        replaced(&client, "s1").await;
        client
            .prompt("devbox", "s1", "flaky", Vec::new(), &PromptKey::new())
            .await
            .expect("the prompt starts a turn");
        let truncated = until(&client, "the discarded entries", |event| match event {
            ClientEvent::TimelineChanged {
                session, change, ..
            } if session == "s1" => change.truncated_entry,
            _ => None,
        })
        .await;
        assert_eq!(truncated, 1, "the user prompt's entry stays");
    });
}

/// A machine removed takes its rows with it for good: its list, read on a
/// timer, writes none after.
#[test]
fn a_removed_machine_lists_nothing_more() {
    let first = Machine1::start(Script::default());
    let second = Machine1::start(Script {
        jobs: JobLists::Polled,
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&first.machine(TOKEN))
        .expect("a valid machine");
    client
        .connect(&Machine {
            id: "laptop".to_owned(),
            ..second.machine(TOKEN)
        })
        .expect("a valid machine");
    let laptop = |list: &SessionListing| list.rows.iter().any(|row| row.machine == "laptop");
    block_on(async {
        listed(&client, "the laptop's sessions", laptop).await;
        client.remove("laptop");
        // The list remove sends, after any sent before it with the laptop's.
        listed(&client, "the list without the laptop", |list| !laptop(list)).await;
        // A read already sent may still land.
        smol::Timer::after(Duration::from_millis(200)).await;
        let lists = second.fake.job_lists();
        // Past a few of the laptop's polls.
        let after = async {
            smol::Timer::after(Duration::from_secs(3)).await;
            None
        };
        let listed = async {
            loop {
                if let ClientEvent::SessionsChanged { list } = client.next_event().await {
                    if laptop(&list) {
                        return Some(list);
                    }
                }
            }
        };
        let listed = smol::future::or(listed, after).await;
        assert_eq!(listed, None, "rows of a removed machine");
        assert_eq!(second.fake.job_lists(), lists, "it isn't read any more");
    });
    assert!(!laptop(&client.sessions()));
}

#[test]
fn a_lead_summarizes_its_workers_and_targets_only_a_sole_requester() {
    let machine = Machine1::start(Script::default());
    let fake = &machine.fake;
    fake.save_lead("lead", Path::new("/leads/ship"), "Ship the phone", &[]);
    fake.start_session("lead", "orch", "Wire the list", Started::Idle);
    fake.set_agent("orch", "orchestrator");
    for worker in ["w1", "w2"] {
        fake.start_session("orch", worker, &format!("Worker {worker}"), Started::Idle);
        fake.set_agent(worker, "pr-worker");
    }
    fake.pose("w1", Pose::Question("Merge #12 first?"));
    fake.save_session("mine", Path::new("/w/a"), "My own session");
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        let list = listed(&client, "the worker's question", |list| {
            lead_activity(list).is_some_and(|a| a.waiting == 1)
        })
        .await;
        assert_eq!(top(&list), ["lead", "mine"], "{list:#?}");
        assert_eq!(sections(&list), ["leads", "sessions", "shelf-settled"]);
        assert!(matches!(
            header(&list, "leads"),
            Some(SectionHeader::Leads {
                count: 1,
                waiting: 1,
                ..
            })
        ));
        assert_eq!(lines(&list, "leads"), ["lead-devbox/lead"]);
        let activity = lead_activity(&list).expect("the lead's activity");
        assert_eq!(
            id(&list, activity.only_request.expect("one requester")),
            "w1"
        );
        assert_eq!(activity.total, 0, "neither worker has linked a PR");
        fake.pose("w2", Pose::Question("Ready to ship?"));
        let both = listed(&client, "both workers waiting", |list| {
            lead_activity(list).is_some_and(|a| a.waiting == 2)
        })
        .await;
        assert_eq!(lead_activity(&both).expect("the lead").only_request, None);
        assert!(
            list.rows.iter().any(|row| row.id == "w2"),
            "listed, not drawn"
        );
    });
}

/// A lead's workstream reads its workers' pull requests as rho-ui's sidebar
/// reads them: how many merged before what it does, and a worker whose agent
/// watches one says Watching. A watch that starts while the app follows the
/// worker comes by its event, not a minute's list.
#[test]
fn pull_requests_mark_workstreams_and_watchers() {
    let machine = Machine1::start(Script::default());
    let fake = &machine.fake;
    fake.save_lead("lead", Path::new("/leads/ship"), "Ship the phone", &[]);
    fake.start_session("lead", "orch", "Wire the list", Started::Idle);
    fake.set_agent("orch", "orchestrator");
    // Both workers link the same failing PR and each has a separate merged PR.
    for (worker, number) in [("w1", 13), ("w2", 14)] {
        fake.start_session("orch", worker, &format!("Worker {worker}"), Started::Idle);
        fake.set_agent(worker, "pr-worker");
        let id = SessionId::from(worker);
        fake.open_pull_request(&id, "https://example.invalid");
        fake.edit_pull_requests(&id, |set| {
            let shared = set.branch_pull_request().expect("the shared PR").clone();
            let mut merged = shared.clone();
            merged.id.number = number;
            let pr = &merged.id;
            merged.url = format!("https://{}/{}/{}/pull/{number}", pr.host, pr.owner, pr.name);
            merged.state = PullRequestState::Merged;
            merged.rollup = PullRequestRollup::Passing;
            for summary in [shared, merged] {
                let mut link = LinkedPullRequest::new(
                    summary.id.clone(),
                    summary.url.clone(),
                    PullRequestLinkOrigin::Agent,
                    1,
                );
                link.summary = Some(summary);
                set.linked.push(link);
            }
        });
    }
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        let list = listed(&client, "the workers' pull requests", |list| {
            lead_activity(list).is_some_and(|a| a.failing > 0)
        })
        .await;
        let activity = lead_activity(&list).expect("the lead's progress");
        assert_eq!(
            (activity.merged, activity.total, activity.failing),
            (2, 3, 1)
        );
        let lead = client.agents("devbox", "lead").expect("the lead's agents");
        let AgentItem::Stream { mark, .. } = &lead.parts[0].lines[0].item else {
            panic!("expected the orchestrator's stream: {lead:#?}");
        };
        assert_eq!(mark.progress.as_deref(), Some("2 of 3 merged"));
        assert_ne!(status(&list, "w2"), Some(MarkKind::Watching));

        client
            .attach("devbox", "w2")
            .await
            .expect("the worker attaches");
        fake.edit_pull_requests(&SessionId::from("w2"), |set| {
            set.linked[0].watched = true;
        });
        listed(&client, "the worker watching", |list| {
            status(list, "w2") == Some(MarkKind::Watching)
        })
        .await;
    });
}

/// Start an idle worker after the saved snapshot so only the job feed
/// names it, as after removing its worktree.
#[test]
fn a_job_only_worker_contributes_its_link_without_a_row() {
    let machine = Machine1::start(Script {
        jobs: JobLists::Polled,
        ..Script::default()
    });
    let fake = &machine.fake;
    fake.save_lead("lead", Path::new("/leads/ship"), "Ship the phone", &[]);
    fake.start_session("lead", "orch", "Wire the list", Started::Idle);
    fake.set_agent("orch", "orchestrator");
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        listed(&client, "the saved snapshot", |list| {
            lead_activity(list).is_some()
        })
        .await;
        fake.start_session("orch", "worker", "Worker", Started::Idle);
        let worker = SessionId::from("worker");
        fake.open_pull_request(&worker, "https://example.invalid");
        fake.edit_pull_requests(&worker, |set| {
            let pr = set.branch_pull_request().expect("the worker's PR").clone();
            let mut link = LinkedPullRequest::new(
                pr.id.clone(),
                pr.url.clone(),
                PullRequestLinkOrigin::Agent,
                1,
            );
            link.summary = Some(pr);
            set.linked.push(link);
        });
        let list = listed(&client, "the job-only worker's failing PR", |list| {
            lead_activity(list).is_some_and(|a| a.total == 1 && a.failing == 1)
        })
        .await;
        assert!(!list.rows.iter().any(|row| row.id == "worker"));

        fake.edit_pull_requests(&worker, |set| {
            set.linked[0].summary.as_mut().expect("the PR").rollup = PullRequestRollup::Passing;
        });
        // A new job changes the PR read set without changing the saved list.
        fake.start_session("orch", "next", "Next worker", Started::Idle);
        let list = listed(&client, "the job-only worker's passing checks", |list| {
            lead_activity(list).is_some_and(|a| a.total == 1 && a.failing == 0)
        })
        .await;
        assert!(!list.rows.iter().any(|row| row.id == "worker"));

        client.suspend_now();
        suspended(&client).await;
        fake.edit_pull_requests(&worker, |set| {
            set.linked[0].summary.as_mut().expect("the PR").state = PullRequestState::Merged;
        });
        client.resume_now();
        listed(&client, "the merge after reconnect", |list| {
            lead_activity(list).is_some_and(|a| a.total == 1 && a.merged == 1)
        })
        .await;
    });
}

/// A session's agents list as rho-ui's desktop Agents tab lists them. A
/// lead's list its tree: the worker's question under Needs you, then the
/// orchestrator as a workstream over both its workers, which the session
/// list never draws. The orchestrator's list its two workers by what they
/// need: the asking one needs you, the one at rest is finished. A lead
/// with no agents has an empty list; a session that started nothing has
/// none.
#[test]
fn agents_list_a_leads_tree_and_an_orchestrators_workers() {
    let machine = Machine1::start(Script::default());
    let fake = &machine.fake;
    fake.save_lead("lone", Path::new("/leads/lone"), "Plan alone", &[]);
    fake.save_lead("lead", Path::new("/leads/ship"), "Ship the phone", &[]);
    fake.start_session("lead", "orch", "Wire the list", Started::Idle);
    fake.set_agent("orch", "orchestrator");
    for worker in ["w1", "w2"] {
        fake.start_session("orch", worker, &format!("Worker {worker}"), Started::Idle);
        fake.set_agent(worker, "pr-worker");
    }
    fake.pose("w1", Pose::Question("Merge #12 first?"));
    fake.save_session("mine", Path::new("/w/a"), "My own session");
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        listed(&client, "the worker's question", |list| {
            lead_activity(list).is_some_and(|a| a.waiting == 1)
        })
        .await;

        let lead = client.agents("devbox", "lead").expect("a lead's agents");
        assert_eq!(lead.count, 1, "the lead started one session");
        let mut parts = agent_parts(&lead);
        assert_eq!(parts.len(), 2, "{lead:#?}");
        // Workers come newest first: which is newer is the fake's to say.
        parts[1].1[1..].sort_unstable();
        assert_eq!(
            parts,
            [
                (AgentPart::NeedsYou, vec![("ask", "w1")]),
                (
                    AgentPart::Workstreams,
                    vec![("stream", "orch"), ("worker", "w1"), ("worker", "w2")]
                ),
            ],
            "{lead:#?}"
        );
        let stream = &lead.parts[1].lines[0].item;
        let AgentItem::Stream {
            kind: StreamKind::Orchestrator,
            mark,
            ..
        } = stream
        else {
            panic!("an orchestrator's workstream: {stream:?}");
        };
        assert_eq!(mark.kind, MarkKind::Idle, "the orchestrator itself rests");
        assert_eq!(mark.word, "", "no own status when resting");
        assert_eq!(
            mark.under,
            Some(UnderMark {
                kind: MarkKind::NeedsYou,
                word: "1 needs you".to_owned(),
            }),
            "a worker of it asks"
        );
        assert_eq!(mark.progress, None, "no linked PRs");
        assert_eq!(lead.parts[1].count, 1, "one workstream, workers aside");

        let orch = client.agents("devbox", "orch").expect("its workers");
        assert_eq!(orch.count, 2);
        assert_eq!(
            agent_parts(&orch),
            [
                (AgentPart::NeedsYou, vec![("agent", "w1")]),
                (AgentPart::Finished, vec![("agent", "w2")]),
            ],
            "{orch:#?}"
        );
        let roles: Vec<ChildRole> = (orch.parts.iter())
            .flat_map(|part| &part.lines)
            .filter_map(|line| match line.item {
                AgentItem::Agent { role, .. } => Some(role),
                _ => None,
            })
            .collect();
        assert_eq!(roles, [ChildRole::Started, ChildRole::Started]);
        let mut titles: Vec<&str> = orch.rows.iter().map(|row| row.title.as_str()).collect();
        titles.sort_unstable();
        assert_eq!(
            titles,
            ["Worker w1", "Worker w2"],
            "the rows its lines point at"
        );

        let lone = client.agents("devbox", "lone").expect("a lead's agents");
        assert_eq!((lone.count, lone.parts.len()), (0, 0), "{lone:#?}");
        assert_eq!(client.agents("devbox", "mine"), None, "it started nothing");
        assert_eq!(client.agents("devbox", "gone"), None, "not listed");
    });
}

/// The daemon says its saved sessions changed in a way no job does, as those
/// of a machine linked with it do: the phone lists them again, once the daemon has rested.
#[test]
fn sessions_changed_with_no_job_are_listed_again() {
    let machine = Machine1::start(Script::default());
    machine.fake.save_session("mine", Path::new("/w/a"), "Mine");
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        let has = |id: &'static str| {
            move |list: &SessionListing| list.rows.iter().any(|row| row.id == id)
        };
        listed(&client, "the first list", has("mine")).await;
        machine
            .fake
            .save_session("theirs", Path::new("/w/b"), "Theirs");
        // A busy daemon says it many times a second.
        let lists = machine.fake.detailed_lists();
        for _ in 0..5 {
            machine.fake.say_sessions_changed();
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(machine.fake.detailed_lists(), lists, "it rests first");
        listed(&client, "the other machine's session", has("theirs")).await;
        std::thread::sleep(REREAD + Duration::from_secs(1));
        assert_eq!(machine.fake.detailed_lists(), lists + 1, "one for all");
    });
}

/// An idle agent isn't finished while one it started works.
#[test]
fn an_agent_over_open_work_is_in_progress() {
    let machine = Machine1::start(Script::default());
    let fake = &machine.fake;
    fake.save_session("mine", Path::new("/w/a"), "My own session");
    fake.start_session("mine", "over", "Plan the port", Started::Idle);
    fake.start_session("over", "under", "Port the parser", Started::Working);
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        listed(&client, "the work under it", |list| {
            status(list, "under") == Some(MarkKind::Working)
        })
        .await;
        let agents = client.agents("devbox", "mine").expect("its agents");
        let [(AgentPart::InProgress, lines)] = &agent_parts(&agents)[..] else {
            panic!("all of it in progress: {agents:#?}");
        };
        assert!(lines.contains(&("agent", "over")), "{lines:?}");
    });
}

/// A followed lead's agents come again as they change, though the list
/// shows no change: with the leads folded, a worker that waits on the
/// person asks something else, which only the lead's agents say. They
/// come once as it is followed, so a read before is read again, and no
/// more once it is not.
#[test]
fn a_followed_sessions_agents_change_though_the_list_does_not() {
    let machine = Machine1::start(Script::default());
    let fake = &machine.fake;
    fake.save_lead("lead", Path::new("/leads/ship"), "Ship the phone", &[]);
    fake.start_session("lead", "orch", "Wire the list", Started::Idle);
    fake.set_agent("orch", "orchestrator");
    fake.start_session("orch", "w1", "Worker w1", Started::Idle);
    fake.set_agent("w1", "pr-worker");
    fake.pose("w1", Pose::Question("Merge #12 first?"));
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    let asks = |list: &SessionListing| lead_activity(list).is_some_and(|a| a.waiting == 1);
    let asked = |agents: &AgentsListing| -> Vec<String> {
        (agents.parts.iter())
            .flat_map(|part| &part.lines)
            .filter_map(|line| match &line.item {
                AgentItem::Ask { question, .. } => Some(question.clone()),
                _ => None,
            })
            .collect()
    };
    block_on(async {
        listed(&client, "the worker's question", asks).await;
        client.toggle(&ListToggle::Leads);
        let folded = listed(&client, "the leads folded", |list| !asks(list)).await;
        client
            .attach("devbox", "lead")
            .await
            .expect("the lead attaches");
        listed(&client, "the list again, the lead followed", |list| {
            *list == folded
        })
        .await;
        let lead = client.agents("devbox", "lead").expect("a lead's agents");
        assert_eq!(asked(&lead), ["Merge #12 first?"]);

        fake.pose("w1", Pose::Question("Rebase onto main first?"));
        agents_when(&client, "lead", "the other question", |agents| {
            asked(agents) == ["Rebase onto main first?"]
        })
        .await;
        assert_eq!(client.sessions(), folded, "the list showed no change");

        client
            .detach("devbox", "lead")
            .await
            .expect("the lead detaches");
        fake.pose("w1", Pose::Question("Squash it first?"));
        within("the third question read", async {
            while client.agents("devbox", "lead").map(|lead| asked(&lead))
                != Some(vec!["Squash it first?".to_owned()])
            {
                smol::Timer::after(Duration::from_millis(20)).await;
            }
        })
        .await;
        // The next list is the search's: none came for the question.
        client.search("first");
        let next = until(&client, "the next list", |event| match event {
            ClientEvent::SessionsChanged { list } => Some(list),
            _ => None,
        })
        .await;
        assert_ne!(next, folded, "a list came for the question");
    });
}

/// A lead's workstream marked Done, and its own subagent once its run is
/// over, land under Finished, which counts both; the subagent works under
/// In progress first.
#[test]
fn a_leads_done_workstreams_and_subagents_finish() {
    let machine = Machine1::start(Script::default());
    let fake = &machine.fake;
    fake.save_lead("lead", Path::new("/leads/ship"), "Ship the phone", &[]);
    fake.start_session("lead", "orch", "Wire the list", Started::Idle);
    fake.set_agent("orch", "orchestrator");
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    let has =
        |part: AgentPart| move |agents: &AgentsListing| agents.parts.iter().any(|p| p.part == part);
    block_on(async {
        listed(&client, "the workstream", |list| {
            list.rows.iter().any(|row| row.id == "orch")
        })
        .await;
        let lead = client.agents("devbox", "lead").expect("a lead's agents");
        assert_eq!(
            part_counts(&lead),
            [(AgentPart::Workstreams, vec!["stream"], 1)]
        );
        // Its daemon tells a follower of the workstream its mark changed.
        for session in ["lead", "orch"] {
            client.attach("devbox", session).await.expect("it attaches");
        }

        fake.set_mark("orch", &NewSessionMark::Done);
        let done = agents_when(
            &client,
            "lead",
            "the workstream done",
            has(AgentPart::Finished),
        )
        .await;
        assert_eq!(
            part_counts(&done),
            [(AgentPart::Finished, vec!["stream"], 1)]
        );

        client
            .prompt("devbox", "lead", "subagent", Vec::new(), &PromptKey::new())
            .await
            .expect("the lead's turn begins");
        let working = agents_when(
            &client,
            "lead",
            "the subagent at work",
            has(AgentPart::InProgress),
        )
        .await;
        assert_eq!(
            part_counts(&working),
            [
                (AgentPart::InProgress, vec!["agent"], 1),
                (AgentPart::Finished, vec!["stream"], 1),
            ],
            "{working:#?}"
        );
        let subagent = &working.parts[0].lines[0].item;
        assert!(
            matches!(
                subagent,
                AgentItem::Agent {
                    role: ChildRole::Delegated,
                    ..
                }
            ),
            "{subagent:?}"
        );
        assert_eq!(working.count, 2, "the workstream and the subagent");

        fake.finish_subagent(&SessionId::from("lead"));
        let finished = agents_when(&client, "lead", "the subagent finished", |agents| {
            !has(AgentPart::InProgress)(agents)
        })
        .await;
        assert_eq!(
            part_counts(&finished),
            [(AgentPart::Finished, vec!["stream", "agent"], 2)],
            "{finished:#?}"
        );
    });
}

/// Has s1 start a subagent, and returns its session's ID as s1's Agents
/// list shows it, where the app opens it from.
async fn start_subagent(client: &Client) -> String {
    client.attach("devbox", "s1").await.expect("s1 attaches");
    client
        .prompt("devbox", "s1", "subagent", Vec::new(), &PromptKey::new())
        .await
        .expect("s1's turn begins");
    let agents = agents_when(client, "s1", "the subagent at work", |agents| {
        agents.parts.iter().any(|p| p.part == AgentPart::InProgress)
    })
    .await;
    let AgentItem::Agent { row, .. } = &agents.parts[0].lines[0].item else {
        panic!("s1's agents: {agents:#?}");
    };
    agents.rows[usize::try_from(*row).expect("a row index")]
        .id
        .clone()
}

/// Returns once the client heard that subagent session `sub`'s run ended,
/// which ended its observe: a steer to it then finds no run to say writes
/// it.
async fn run_ended(client: &Client, sub: &str) {
    within("the observe's end", async {
        while client
            .steer("devbox", sub, "wait", Vec::new(), &PromptKey::new(), None)
            .await
            != Err(ClientError::NotAttached {
                session: sub.to_owned(),
            })
        {
            smol::future::yield_now().await;
        }
    })
    .await;
}

/// The last agent reply of `session`'s timeline once its turn is idle,
/// failing the test if the client lets go of it meanwhile.
async fn idle_reply_followed(client: &Client, session: &str) -> String {
    until(client, "the turn's end", |event| match event {
        ClientEvent::SessionDetached {
            session: id,
            reason,
            ..
        } if id == session => panic!("{session} detached: {reason:?}"),
        ClientEvent::TurnChanged {
            state: TurnState::Idle,
            session: id,
            ..
        } if id == session => Some(()),
        _ => None,
    })
    .await;
    let timeline = client.timeline("devbox", session).expect("followed");
    match timeline.rows.last() {
        Some(TimelineRow::Agent { text, .. }) => text.clone(),
        other => panic!("the timeline ends in {other:?}"),
    }
}

/// A subagent's session opened from its parent's Agents list while its
/// run writes it, which can't be attached to then, is observed, as the
/// desktop opens it: what the run wrote shows, and what it writes comes.
/// It takes nothing meanwhile, as the desktop's takes no message, and is
/// observed on. Its run's end ends the observe, with nothing failed, and
/// nothing attached it.
#[test]
fn a_subagents_session_is_observed_while_its_run_writes_it() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        let sub = start_subagent(&client).await;
        client
            .attach("devbox", &sub)
            .await
            .expect("the subagent's session is followed");
        let (_, timeline) = replaced(&client, &sub).await;
        assert_eq!(client.session_settings("devbox", &sub), None);
        assert!(
            client
                .change_setting(
                    "devbox",
                    &sub,
                    rho_mobile_core::Setting::Mode(PermissionMode::Plan)
                )
                .is_err(),
            "observer cannot change mode"
        );
        assert!(
            timeline.rows.iter().any(
                |row| matches!(row, TimelineRow::Agent { text, .. } if text == "Reading the parser.")
            ),
            "{timeline:#?}"
        );

        let run_writes = Err(ClientError::Busy {
            message: "the subagent's run is writing this session".to_owned(),
        });
        assert_eq!(
            client
                .steer("devbox", &sub, "wait", Vec::new(), &PromptKey::new(), None)
                .await,
            run_writes
        );
        assert_eq!(
            (client.prompt("devbox", &sub, "move", Vec::new(), &PromptKey::new())).await,
            run_writes
        );

        machine.fake.finish_subagent(&SessionId::from("s1"));
        assert_eq!(
            idle_reply_followed(&client, &sub).await,
            "Found the parser."
        );
        assert_eq!(machine.fake.attaches(&sub), 0, "only observed");
        assert_eq!(machine.fake.prompts(&sub), 0);
    });
}

/// A send to a subagent's session whose run ended attaches it first, as
/// the desktop follows a subagent up, then goes: the person writes it
/// from then on.
#[test]
fn a_send_to_a_subagent_whose_run_ended_attaches_it() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        let sub = start_subagent(&client).await;
        client
            .attach("devbox", &sub)
            .await
            .expect("the subagent's session is followed");
        replaced(&client, &sub).await;
        machine.fake.finish_subagent(&SessionId::from("s1"));
        assert_eq!(
            idle_reply_followed(&client, &sub).await,
            "Found the parser."
        );
        run_ended(&client, &sub).await;

        client
            .prompt("devbox", &sub, "move", Vec::new(), &PromptKey::new())
            .await
            .expect("the follow-up's turn begins");
        assert_eq!(idle_reply_followed(&client, &sub).await, "Moved.");
        assert_eq!(machine.fake.attaches(&sub), 1);
        assert_eq!(machine.fake.prompts(&sub), 1);
        assert_eq!(
            client
                .timeline("devbox", &sub)
                .expect("attached")
                .composing
                .writer,
            SessionWriter::Person,
            "the person writes it now"
        );
    });
}

/// A subagent's session the person followed up, which its parent follows
/// up in turn while the phone is away, is observed once it connects again,
/// as it can't be attached to then, rather than failing; and its prompt
/// meanwhile fails in the daemon's words.
#[test]
fn a_followed_up_subagent_its_parent_follows_up_meanwhile_is_observed() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        let sub = start_subagent(&client).await;
        client
            .attach("devbox", &sub)
            .await
            .expect("the subagent's session is followed");
        replaced(&client, &sub).await;
        machine.fake.finish_subagent(&SessionId::from("s1"));
        idle_reply_followed(&client, &sub).await;
        run_ended(&client, &sub).await;
        client
            .prompt("devbox", &sub, "move", Vec::new(), &PromptKey::new())
            .await
            .expect("the follow-up's turn begins");
        idle_reply_followed(&client, &sub).await;

        client.suspend_now();
        until(&client, "suspended", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Suspended,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        until_fact("the daemon saw the disconnect", || {
            machine.fake.followers(&sub) == 0
        })
        .await;
        machine.fake.unload(&SessionId::from(sub.as_str()));
        machine
            .fake
            .follow_up_subagent(&SessionId::from(sub.as_str()));
        client.resume_now();
        let (resume, _) = replaced(&client, &sub).await;
        assert_eq!(
            resume,
            Resume::Rewind,
            "observed from the unloaded session's replay"
        );
        assert_eq!(
            (client.prompt("devbox", &sub, "move", Vec::new(), &PromptKey::new())).await,
            Err(ClientError::Busy {
                message: format!("job job-{sub} is writing session {sub}"),
            })
        );
        assert_eq!(
            client
                .timeline("devbox", &sub)
                .expect("observed")
                .composing
                .writer,
            SessionWriter::Run {
                continuable: true,
                kept: true
            },
            "its parent's run writes it"
        );
        machine
            .fake
            .end_subagent_follow_up(&SessionId::from(sub.as_str()));
        assert_eq!(idle_reply_followed(&client, &sub).await, "Looked further.");
        assert_eq!(machine.fake.attaches(&sub), 1, "the person's follow-up");
    });
}

/// A prompt to a subagent's session given up while the machine is away
/// takes back its attach, which no connection asked for: the next
/// connection observes the session again, and holds nothing of it.
#[test]
fn a_prompt_given_up_offline_leaves_a_subagent_observed() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        let sub = start_subagent(&client).await;
        client
            .attach("devbox", &sub)
            .await
            .expect("the subagent's session is followed");
        replaced(&client, &sub).await;
        machine.fake.finish_subagent(&SessionId::from("s1"));
        idle_reply_followed(&client, &sub).await;
        run_ended(&client, &sub).await;

        client.suspend_now();
        until(&client, "suspended", |event| match event {
            ClientEvent::Connection {
                state: ConnectionState::Suspended,
                ..
            } => Some(()),
            _ => None,
        })
        .await;
        let given_up = client
            .prompt("devbox", &sub, "move", Vec::new(), &PromptKey::new())
            .now_or_never();
        assert!(given_up.is_none(), "it waits for a connection");
        client.resume_now();
        replaced(&client, &sub).await;
        assert_eq!(machine.fake.attaches(&sub), 0, "observed again");
        assert_eq!(machine.fake.prompts(&sub), 0);
    });
}

/// Waits for the connection to close for a suspend.
async fn suspended(client: &Client) {
    until(client, "suspended", |event| match event {
        ClientEvent::Connection {
            state: ConnectionState::Suspended,
            ..
        } => Some(()),
        _ => None,
    })
    .await;
}

/// What the person can send subagent session `sub`, as the next change in
/// which `want` holds says it: its context, say, changes before its run
/// ends.
async fn composing_when(
    client: &Client,
    sub: &str,
    want: impl Fn(&Composing) -> bool,
) -> Composing {
    until(client, "what it takes changed", |event| match event {
        ClientEvent::ComposingChanged {
            session, composing, ..
        } if session == sub && want(&composing) => Some(composing),
        _ => None,
    })
    .await
}

/// While a subagent's run writes its session, the session says it is
/// observed and takes no prompt, with the agent and model the desktop's
/// line names; its run's end says, with no reopening, that it takes one.
#[test]
fn an_observed_subagent_says_it_takes_a_prompt_once_its_run_ends() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        let sub = start_subagent(&client).await;
        client
            .attach("devbox", &sub)
            .await
            .expect("the subagent's session is followed");
        let (_, timeline) = replaced(&client, &sub).await;
        let running = timeline.composing;
        assert_eq!(
            running.writer,
            SessionWriter::Run {
                continuable: true,
                kept: false
            }
        );
        // The fake's subagent runs as "worker" on "Huge · High".
        assert_eq!(running.agent.as_deref(), Some("worker"));
        assert_eq!(running.model.as_deref(), Some("Huge"));
        assert_eq!(running.reasoning.as_deref(), Some("High"));

        machine.fake.finish_subagent(&SessionId::from("s1"));
        let ended = composing_when(&client, &sub, |composing| {
            matches!(composing.writer, SessionWriter::Ended { .. })
        })
        .await;
        assert_eq!(ended.writer, SessionWriter::Ended { continuable: true });
        assert_eq!(
            client.timeline("devbox", &sub).expect("followed").composing,
            ended
        );
    });
}

/// A subagent on a runtime rho can't continue takes no prompt once its
/// run ended, as the desktop offers it no composer.
#[test]
fn a_subagent_rho_cant_continue_takes_no_prompt() {
    let machine = Machine1::start(Script::default());
    machine.fake.start_subagents_on_claude();
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        let sub = start_subagent(&client).await;
        client
            .attach("devbox", &sub)
            .await
            .expect("the subagent's session is followed");
        replaced(&client, &sub).await;
        machine.fake.finish_subagent(&SessionId::from("s1"));
        run_ended(&client, &sub).await;
        let composing = client.timeline("devbox", &sub).expect("followed").composing;
        assert!(
            composing.writer == SessionWriter::Ended { continuable: false },
            "{composing:?}"
        );
        assert!(matches!(
            (client.prompt("devbox", &sub, "move", Vec::new(), &PromptKey::new())).await,
            Err(ClientError::Unsupported { .. })
        ));
        assert_eq!(machine.fake.attaches(&sub), 0);
    });
}

/// A subagent's session observed as the connection closes is observed
/// again on the next, from where it left off, not attached.
#[test]
fn a_reconnect_observes_a_running_subagent_again() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        let sub = start_subagent(&client).await;
        client
            .attach("devbox", &sub)
            .await
            .expect("the subagent's session is followed");
        replaced(&client, &sub).await;

        client.suspend_now();
        suspended(&client).await;
        client.resume_now();
        let (resume, timeline) = replaced(&client, &sub).await;
        assert_eq!(resume, Resume::Tail);
        assert!(matches!(
            timeline.composing.writer,
            SessionWriter::Run { .. }
        ));
        machine.fake.finish_subagent(&SessionId::from("s1"));
        assert_eq!(
            idle_reply_followed(&client, &sub).await,
            "Found the parser."
        );
        assert_eq!(machine.fake.attaches(&sub), 0, "only observed");
    });
}

/// A subagent's session whose run ended isn't followed again on the next
/// connection: what it showed is all there is, until a prompt.
#[test]
fn a_reconnect_leaves_an_ended_subagent_as_it_was() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        let sub = start_subagent(&client).await;
        client
            .attach("devbox", &sub)
            .await
            .expect("the subagent's session is followed");
        replaced(&client, &sub).await;
        machine.fake.finish_subagent(&SessionId::from("s1"));
        run_ended(&client, &sub).await;

        client.suspend_now();
        suspended(&client).await;
        client.resume_now();
        // s1 attaches again as the subagent's session would have been
        // observed again, then a session attached after both: neither
        // finds the subagent's session replayed.
        let mut replays = Vec::new();
        until(&client, "s1 attached again", |event| match event {
            ClientEvent::TimelineReplaced { session, .. } => {
                replays.push(session.clone());
                (session == "s1").then_some(())
            }
            _ => None,
        })
        .await;
        client.attach("devbox", "old").await.expect("old attaches");
        until(&client, "old's replay", |event| match event {
            ClientEvent::TimelineReplaced { session, .. } => {
                replays.push(session.clone());
                (session == "old").then_some(())
            }
            _ => None,
        })
        .await;
        assert!(!replays.contains(&sub), "{replays:?}");
        let composing = client.timeline("devbox", &sub).expect("followed").composing;
        assert!(
            composing.writer == SessionWriter::Ended { continuable: true },
            "{composing:?}"
        );
    });
}

/// A prompt to an ended subagent given up while its attach is on its way,
/// whose connection then closes, leaves the session observed: the next
/// connection observes it, and attaches nothing for no prompt.
#[test]
fn a_join_whose_prompt_went_ends_with_its_connection() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        let sub = start_subagent(&client).await;
        client
            .attach("devbox", &sub)
            .await
            .expect("the subagent's session is followed");
        replaced(&client, &sub).await;
        machine.fake.finish_subagent(&SessionId::from("s1"));
        run_ended(&client, &sub).await;

        machine.fake.hold(Answers::Attaches);
        let given_up = client
            .prompt("devbox", &sub, "move", Vec::new(), &PromptKey::new())
            .now_or_never();
        assert!(given_up.is_none(), "it waits for its attach");
        until_fact("the attach reached the daemon", || {
            machine.fake.waiting(Answers::Attaches) == 1
        })
        .await;
        client.suspend_now();
        suspended(&client).await;
        client.resume_now();
        let (_, timeline) = replaced(&client, &sub).await;
        assert!(
            matches!(
                timeline.composing.writer,
                SessionWriter::Run { .. } | SessionWriter::Ended { .. }
            ),
            "{:?}",
            timeline.composing
        );
        assert_eq!(machine.fake.attaches(&sub), 0);
        assert_eq!(machine.fake.prompts(&sub), 0);
    });
}

/// Quiet sessions settle on their own, under the Settled shelf's header,
/// folded; a tap opens it, and a search keeps to the sessions it matches.
#[test]
fn quiet_sessions_settle_under_a_folded_shelf() {
    let machine = Machine1::start(Script::default());
    machine
        .fake
        .save_session("fresh", Path::new("/w/tally"), "Sort tally ties");
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        let list = listed(&client, "the first list", |list| !top(list).is_empty()).await;
        assert_eq!(top(&list), ["fresh"]);
        let Some(SectionHeader::Shelf {
            label,
            count: 2,
            fold: ListFold::Closed,
            toggle,
            ..
        }) = header(&list, "shelf-settled")
        else {
            panic!("a folded shelf of two: {list:#?}");
        };
        assert_eq!(label, "Settled");
        client.toggle(toggle);
        let list = listed(&client, "the shelf open", |list| {
            items(list).any(|item| matches!(item, ListItem::Shelved { .. }))
        })
        .await;
        let shelved = drawn(&list, |item| match *item {
            ListItem::Shelved { row } => Some(row),
            _ => None,
        });
        assert_eq!(shelved, ["s1", "old"], "newest first");

        client.search("TALLY");
        let list = listed(&client, "the search", |list| top(list) == ["fresh"]).await;
        assert!(
            items(&list).all(|item| !matches!(item, ListItem::Shelved { .. })),
            "{list:#?}"
        );
    });
}

/// The list's folds open and close as the app toggles them: the leads'
/// cards under their header, a family under its starter, and a shelf a
/// page at a time.
#[test]
fn folds_open_and_shelves_page_as_toggled() {
    let machine = Machine1::start(Script {
        past_sessions: 30,
        ..Script::default()
    });
    let fake = &machine.fake;
    fake.save_lead("lead", Path::new("/leads/ship"), "Ship the phone", &[]);
    fake.save_lead("other", Path::new("/leads/cut"), "Cut a release", &[]);
    fake.save_session("mine", Path::new("/w/a"), "My own session");
    fake.start_session("mine", "sub", "Look it up", Started::Idle);
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        let list = listed(&client, "the family", |list| {
            items(list).any(|item| {
                matches!(
                    item,
                    ListItem::Session {
                        activity: Some(_),
                        ..
                    }
                )
            })
        })
        .await;
        let mut leads = lines(&list, "leads");
        leads.sort();
        assert_eq!(leads, ["lead-devbox/lead", "lead-devbox/other"]);
        assert_eq!(lines(&list, "sessions"), ["session-devbox/mine"]);

        let Some(SectionHeader::Leads { toggle, .. }) = header(&list, "leads") else {
            panic!("the leads' header: {list:#?}");
        };
        client.toggle(toggle);
        let list = listed(&client, "the leads folded", |list| {
            lines(list, "leads").is_empty()
        })
        .await;
        assert!(matches!(
            header(&list, "leads"),
            Some(SectionHeader::Leads {
                count: 2,
                fold: ListFold::Closed,
                ..
            })
        ));
        assert_eq!(sections(&list), ["leads", "sessions", "shelf-settled"]);

        // "s1", "old" and the 30 past sessions: a page of them, then the
        // rest a tap away.
        let Some(SectionHeader::Shelf { toggle, .. }) = header(&list, "shelf-settled") else {
            panic!("the Settled shelf's header: {list:#?}");
        };
        client.toggle(toggle);
        let list = listed(&client, "the shelf open", |list| {
            !lines(list, "shelf-settled").is_empty()
        })
        .await;
        let settled = lines(&list, "shelf-settled");
        assert_eq!(settled.len(), 26, "{settled:?}");
        assert_eq!(settled.last().map(String::as_str), Some("more-settled"));
        let more = items(&list).find_map(|item| match item {
            ListItem::More {
                count: 7,
                toggle:
                    toggle @ ListToggle::More {
                        shelf: Part::Settled,
                    },
            } => Some(toggle.clone()),
            _ => None,
        });
        client.toggle(&more.expect("seven more"));
        let list = listed(&client, "the next page", |list| {
            lines(list, "shelf-settled").len() == 32
        })
        .await;
        assert!(!items(&list).any(|item| matches!(item, ListItem::More { .. })));
    });
}

/// A snooze from the phone moves the session to the Snoozed shelf, and its
/// daemon keeps the mark, so every client shows the same; Restore brings
/// it back. Each row offers the moves rho-ui's sidebar offers it.
#[test]
fn a_snooze_shelves_a_session_and_restore_brings_it_back() {
    use SessionMove::{Pin, Restore, Settle};
    let machine = Machine1::start(Script::default());
    machine
        .fake
        .save_session("fresh", Path::new("/w/tally"), "Sort tally ties");
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    let moves = |list: &SessionListing| {
        let row = list.rows.iter().find(|row| row.id == "fresh");
        row.expect("listed").moves.clone()
    };
    let snooze = |snooze| SessionMove::Snooze { snooze };
    block_on(async {
        let list = listed(&client, "the first list", |list| top(list) == ["fresh"]).await;
        assert_eq!(
            moves(&list),
            [
                Pin,
                snooze(Snooze::Hour),
                snooze(Snooze::FourHours),
                snooze(Snooze::Day),
                Settle
            ]
        );

        let undo = client
            .move_with_undo("devbox", "fresh", snooze(Snooze::Hour), None)
            .await
            .expect("the daemon keeps the snooze")
            .expect("undo");
        let mark = machine.fake.mark("fresh");
        assert!(
            matches!(mark, Some(SessionMark::Snoozed { .. })),
            "{mark:?}"
        );
        let list = client.sessions();
        assert!(top(&list).is_empty(), "{list:#?}");
        assert!(matches!(
            header(&list, "shelf-snoozed"),
            Some(SectionHeader::Shelf {
                count: 1,
                fold: ListFold::Closed,
                ..
            })
        ));
        assert_eq!(moves(&list), [Pin, Restore, Settle]);
        let row = list.rows.iter().find(|row| row.id == "fresh");
        assert!(row.is_some_and(|row| row.wakes.is_some()));

        // A different snooze still offers Restore. Undo must leave it alone.
        let Some(SessionMark::Snoozed { until }) = mark else {
            unreachable!()
        };
        let later = until + 3600;
        machine
            .fake
            .set_mark("fresh", &NewSessionMark::Snoozed { until: later });
        // The phone doesn't follow the session, and may have read the list already.
        machine.fake.say_sessions_changed();
        listed(&client, "newer snooze", |list| {
            list.rows
                .iter()
                .any(|r| r.id == "fresh" && r.wakes == i64::try_from(later).ok())
        })
        .await;
        assert!(client
            .move_with_undo("devbox", "fresh", undo.step, Some(undo))
            .await
            .is_err());
        assert_eq!(
            machine.fake.mark("fresh"),
            Some(SessionMark::Snoozed { until: later })
        );
        client
            .move_session("devbox", "fresh", Restore)
            .await
            .expect("the daemon keeps the restore");
        let mark = machine.fake.mark("fresh");
        assert!(matches!(mark, Some(SessionMark::Kept { .. })), "{mark:?}");
        listed(&client, "fresh back", |list| top(list) == ["fresh"]).await;
    });
}

/// A session settled on the desktop while the phone follows it settles on
/// the phone too, though nothing starts or ends a turn: its daemon says
/// its mark changed, and the phone lists the sessions again.
#[test]
fn a_session_settled_elsewhere_settles_here() {
    let machine = Machine1::start(Script::default());
    machine
        .fake
        .save_session("fresh", Path::new("/w/tally"), "Sort tally ties");
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        listed(&client, "the first list", |list| top(list) == ["fresh"]).await;
        client
            .attach("devbox", "fresh")
            .await
            .expect("fresh attaches");
        machine.fake.set_mark("fresh", &NewSessionMark::Done);
        let list = listed(&client, "fresh settled", |list| top(list).is_empty()).await;
        // With "s1" and "old", which settled on their own.
        assert!(
            matches!(
                header(&list, "shelf-settled"),
                Some(SectionHeader::Shelf { count: 3, .. })
            ),
            "{list:#?}"
        );
    });
}

/// A daemon from before session marks refuses a move: the phone says so,
/// and the session goes back where the daemon has it, as its sessions are
/// listed again.
#[test]
fn a_refused_move_puts_the_session_back() {
    let machine = Machine1::start(Script {
        session_lists: SessionLists::Plain,
        ..Script::default()
    });
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    let settled = |list: &SessionListing| lines(list, "shelf-settled").len();
    block_on(async {
        listed(&client, "s1 settled", |list| {
            matches!(
                header(list, "shelf-settled"),
                Some(SectionHeader::Shelf { count: 2, .. })
            )
        })
        .await;
        client.toggle(&ListToggle::Shelf {
            shelf: Part::Settled,
        });
        listed(&client, "the shelf open", |list| settled(list) == 2).await;

        let refused = client
            .move_session("devbox", "s1", SessionMove::Restore)
            .await;
        assert!(refused.is_err(), "{refused:?}");
        listed(&client, "s1 restored at once", |list| top(list) == ["s1"]).await;
        listed(&client, "s1 back on the shelf", |list| {
            settled(list) == 2 && top(list).is_empty()
        })
        .await;
    });
}

/// Waits until `holds`, which the fake daemon answers, failing the test
/// after [`WAIT`].
async fn eventually(what: &str, holds: impl Fn() -> bool) {
    within(what, async {
        while !holds() {
            smol::Timer::after(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// The lists `client` sent and the test hasn't read, once it sends nothing
/// for a moment.
async fn pending_lists(client: &Client) -> Vec<SessionListing> {
    let mut lists = Vec::new();
    loop {
        let quiet = async {
            smol::Timer::after(Duration::from_millis(200)).await;
            None
        };
        match smol::future::or(async { Some(client.next_event().await) }, quiet).await {
            Some(ClientEvent::SessionsChanged { list }) => lists.push(list),
            Some(_) => {}
            None => return lists,
        }
    }
}

/// Putting a session the person hasn't seen since its turn ended on screen
/// clears its Done, here and in its daemon, which keeps it for every
/// client. While the app is in front, a turn that ends on screen shows no
/// Done at all; one that ends while it isn't shows Done until it is again,
/// and one that ends off screen until it is opened.
#[test]
fn a_session_on_screen_is_seen() {
    let machine = Machine1::start(Script::default());
    let fake = &machine.fake;
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    let done = |list: &SessionListing| status(list, "s1") == Some(MarkKind::Done);
    let seen = || {
        let seen = fake.seen("s1");
        seen.turn_ended_at_ms.is_some() && seen.seen_at_ms >= seen.turn_ended_at_ms
    };
    let ended = || fake.seen("s1").turn_ended_at_ms;
    block_on(async {
        connected(&client).await;
        fake.deliver(&SessionId::from("s1"), "Delivered.");
        listed(&client, "s1 done", done).await;

        client.on_screen("devbox", "s1");
        listed(&client, "s1 seen at once", |list| !done(list)).await;
        eventually("the daemon heard", seen).await;

        let before = ended();
        fake.deliver(&SessionId::from("s1"), "Again, in view.");
        eventually("the turn ended in view, and was seen", || {
            ended() != before && seen()
        })
        .await;
        let lists = pending_lists(&client).await;
        assert!(!lists.iter().any(done), "no Done in view: {lists:#?}");

        client.set_focus(Focus::Unfocused);
        fake.deliver(&SessionId::from("s1"), "While away.");
        listed(&client, "s1 done while the app is away", done).await;
        assert!(!seen(), "nobody saw it");
        client.set_focus(Focus::Focused);
        listed(&client, "s1 seen once back", |list| !done(list)).await;
        eventually("the daemon heard again", seen).await;

        client.off_screen();
        fake.deliver(&SessionId::from("s1"), "Out of view.");
        listed(&client, "s1 done again", done).await;
        assert!(!seen(), "nobody saw it");
    });
}

/// What an open session says of itself reaches its row at once: here a
/// title its agent gave it, which no listing brings until the sessions at
/// work change.
#[test]
fn an_open_session_feeds_its_row() {
    let machine = Machine1::start(Script::default());
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    let title = |list: &SessionListing| {
        let row = list.rows.iter().find(|row| row.id == "s1");
        row.map(|row| row.title.clone())
    };
    block_on(async {
        // Listed first, so no listing brings the new title.
        let list = listed(&client, "s1 listed", |list| title(list).is_some()).await;
        assert_ne!(title(&list).as_deref(), Some("Renamed by its agent"));
        client.attach("devbox", "s1").await.expect("s1 attaches");
        replaced(&client, "s1").await;
        machine.fake.retitle("s1", "Renamed by its agent");
        listed(&client, "the row's new title", |list| {
            title(list).as_deref() == Some("Renamed by its agent")
        })
        .await;
    });
}

/// Runs `git` with `args` in `dir`, failing the test if it fails.
fn git(dir: &Path, args: &[&str]) {
    // Not the person's own settings, which may sign commits or run hooks.
    let status = std::process::Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(dir)
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?} in {}", dir.display());
}

/// A session in a linked worktree lists under its project, as its daemon
/// reads the repository, as rho-ui names it: not after the worktree's own
/// folder, which a lead's worker gets. Each connection reads it again.
#[test]
fn a_worktree_session_is_named_by_its_project() {
    let folders = tempfile::tempdir().expect("a folder");
    let project = folders.path().join("tally");
    std::fs::create_dir(&project).expect("the project");
    git(&project, &["init", "--quiet"]);
    git(
        &project,
        &["commit", "--quiet", "--allow-empty", "-m", "first"],
    );
    let worktree = folders.path().join("tally-483fd74f");
    let path = worktree.to_str().expect("a UTF-8 path");
    git(
        &project,
        &["worktree", "add", "--quiet", "-b", "work", path],
    );
    let machine = Machine1::start(Script::default());
    machine.fake.save_session("work", &worktree, "Sort ties");
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    let named = |name: &'static str| {
        move |list: &SessionListing| {
            let row = list.rows.iter().find(|row| row.id == "work");
            row.is_some_and(|row| row.projects == [name])
        }
    };
    block_on(async {
        listed(&client, "the worktree's session, named", named("tally")).await;
        // Each connection asks again, as the desktop does.
        let origin = "git@github.com:owner/renamed.git";
        git(&project, &["remote", "add", "origin", origin]);
        client.begin_suspend();
        client.suspend().await;
        client.resume_now();
        listed(&client, "named by its origin now", named("renamed")).await;
    });
}

/// The picture the reply to "pictures" names, which the test puts in the
/// session's folder: a white square on blue, 640 x 320.
const PLOT: &[u8] = include_bytes!("../src/testing/plot.png");

/// A session's images reach the app as its rows name them, and come
/// whole: an image attached to a prompt, the image a tool call returned,
/// and a file the reply names, read from the session's folder on the
/// machine. A file that isn't there fails as unread, to read again; a
/// link of another kind is refused; and a row's image that is no longer
/// in its entry fails as unread.
#[test]
fn images_reach_the_app_whole() {
    let machine = Machine1::start(Script::default());
    let folder = tempfile::tempdir().expect("a temporary directory");
    std::fs::write(folder.path().join("plot.png"), PLOT).expect("the picture is written");
    machine.fake.save_session("pics", folder.path(), "pictures");
    let client = Client::new();
    client
        .connect(&machine.machine(TOKEN))
        .expect("a valid machine");
    block_on(async {
        connected(&client).await;
        client
            .attach("devbox", "pics")
            .await
            .expect("pics attaches");
        replaced(&client, "pics").await;
        // Another client prompts with an image, as rho-ui's desktop does.
        let other = machine.other_client().await;
        let prompt = pictures_with_uploaded_file();
        other
            .prompt(
                &SessionId::from("pics"),
                &prompt,
                &rho_ui_core::PromptKey::generate(),
            )
            .await
            .expect("the prompt starts a turn");
        let reply = idle_reply(&client, "pics").await;
        assert!(
            reply.contains("](plot.png)"),
            "the reply names the plot: {reply}"
        );
        let timeline = client.timeline("devbox", "pics").expect("attached");
        let fetch = |image: ImageRef| client.image("devbox", "pics", image);

        let (_, attached) = timeline
            .rows
            .iter()
            .find_map(|row| match row {
                TimelineRow::User {
                    entry,
                    images,
                    files,
                    ..
                } if !images.is_empty() => {
                    assert_eq!(files.as_slice(), ["Küste 2.pdf"]);
                    Some((*entry, images.clone()))
                }
                _ => None,
            })
            .expect("the prompt's row names its image");
        assert_eq!(attached.len(), 1, "{attached:?}");
        assert_eq!(fetch(attached[0].clone()).await, Ok(PLOT.to_vec()));

        let read = timeline
            .rows
            .iter()
            .find_map(|row| match row {
                TimelineRow::Work(work) => work.steps.iter().find_map(|step| match step {
                    WorkStep::Tool(tool) if !tool.images.is_empty() => Some(tool.clone()),
                    _ => None,
                }),
                _ => None,
            })
            .expect("read_file's step names the image it returned");
        assert!(read.has_details, "its image opens under its line");
        let returned = fetch(read.images[0].clone()).await.expect("the image");
        assert!(returned.starts_with(b"\x89PNG"), "a PNG");

        let reply_entry = timeline
            .rows
            .iter()
            .rev()
            .find_map(|row| match row {
                TimelineRow::Agent { entry, .. } => Some(*entry),
                _ => None,
            })
            .expect("the reply's row");
        files_fetch_whole(&client, reply_entry, folder.path()).await;
        let moved = match attached[0] {
            ImageRef::Held {
                entry,
                index,
                bytes,
                hash,
            } => ImageRef::Held {
                entry,
                index,
                bytes,
                hash: hash ^ 1,
            },
            ImageRef::File { .. } | ImageRef::Surface { .. } => {
                unreachable!("the prompt's image is held")
            }
        };
        assert!(
            matches!(fetch(moved).await, Err(ImageError::Unread { .. })),
            "another image than the row's"
        );
    });
}

fn pictures_with_uploaded_file() -> Prompt {
    Prompt::new(
        "pictures".to_owned(),
        vec![
            Attachment::Image(Image::new(ImageFormat::Png, PLOT.to_vec())),
            Attachment::File(rho_ui_core::AttachedFile::on_daemon(
                "file:///C:/uploads/K%C3%BCste%202.pdf".into(),
                r"C:\uploads\Küste 2.pdf",
            )),
        ],
    )
}

/// The reply's files read whole from the session's machine: by a relative
/// path and a `file://` URL; a missing one reads as unread, a link of
/// another kind as refused, and one of a session the client doesn't follow
/// as unread.
async fn files_fetch_whole(client: &Client, reply_entry: u32, folder: &Path) {
    let file = |src: &str| ImageRef::File {
        entry: reply_entry,
        src: src.to_owned(),
    };
    let fetch = |image: ImageRef| client.image("devbox", "pics", image);
    assert_eq!(fetch(file("plot.png")).await, Ok(PLOT.to_vec()), "the plot");
    assert_eq!(
        fetch(file(&format!(
            "file://{}",
            folder.join("plot.png").display()
        )))
        .await,
        Ok(PLOT.to_vec()),
        "by its absolute path"
    );
    assert_eq!(
        fetch(file("missing.png")).await,
        Err(ImageError::Unread {
            message: "There's no file there.".to_owned()
        }),
        "a file that isn't there"
    );
    assert_eq!(
        fetch(file("https://example.com/a.png")).await,
        Err(ImageError::Refused {
            message: "Rho shows images from files, not https: links.".to_owned()
        }),
        "a link of another kind"
    );
    assert!(
        matches!(
            client.image("devbox", "s1", file("plot.png")).await,
            Err(ImageError::Unread { .. })
        ),
        "a session that isn't attached"
    );
}

#[test]
fn a_paired_relaunch_lists_sessions_before_pull_requests_answer() {
    let machine = Machine1::start(Script::default());
    let paired = machine.machine(TOKEN);
    block_on(async {
        let first = Client::new();
        first.connect(&paired).expect("connect");
        listed(&first, "first launch", |list| !list.rows.is_empty()).await;
        drop(first);

        machine
            .fake
            .save_lead("new", Path::new("/leads/new"), "New lead", &[]);
        let method = "rho/session/pull_request/list";
        machine.bridge.swallow(method);
        let before = machine.bridge.asked(method);
        let client = Client::new();
        client.connect(&paired).expect("reconnect");
        listed(&client, "live lead without enrichment", |list| {
            list.rows.iter().any(|row| row.id == "new")
        })
        .await;
        until_fact("enrichment requested", || {
            machine.bridge.asked(method) > before
        })
        .await;
        current_list(&client, "devbox").await;
    });
}

async fn current_list(client: &Client, id: &str) {
    until(client, "the snapshot is current", |event| match event {
        ClientEvent::SessionListState {
            machine,
            state: ListState::Current,
        } if machine == id => Some(()),
        _ => None,
    })
    .await;
}

#[test]
fn a_held_snapshot_does_not_hold_other_machines_or_certify_old_rows() {
    let slow = Machine1::start(Script::default());
    let fast = Machine1::start(Script::default());
    let client = Client::new();
    slow.fake.hold(Answers::SessionLists);
    client.connect(&slow.machine(TOKEN)).expect("slow");
    block_on(async {
        until_fact("saved sessions requested", || {
            slow.fake.waiting(Answers::SessionLists) > 0
        })
        .await;
        client
            .connect(&Machine {
                id: "fast".into(),
                ..fast.machine(TOKEN)
            })
            .expect("fast");
        until(&client, "only fast can be current", |event| match event {
            ClientEvent::SessionListState {
                machine,
                state: ListState::Current,
            } => {
                assert_eq!(machine, "fast");
                Some(())
            }
            _ => None,
        })
        .await;
        let list = client.sessions();
        assert!(list.rows.iter().any(|row| row.id == "s1"));
        assert!(list.rows.iter().all(|row| row.machine == "fast"));
        slow.fake.release(Answers::SessionLists);
        current_list(&client, "devbox").await;
        client.remove("fast");
        let initial = client.sessions();
        assert!(initial.rows.iter().any(|row| row.id == "s1"));
        client.begin_suspend();
        client.suspend().await;
        slow.fake.hold(Answers::SessionLists);
        client.resume_now();
        until_fact("foreground read", || {
            slow.fake.waiting(Answers::SessionLists) > 0
        })
        .await;
        assert_eq!(client.sessions().rows, initial.rows);
        assert!(matches!(
            client
                .move_session("devbox", "s1", SessionMove::Restore)
                .await,
            Err(ClientError::NotConnected { .. })
        ));
        slow.fake.release(Answers::SessionLists);
        current_list(&client, "devbox").await;
    });
}

#[test]
fn a_replacement_does_not_inherit_a_queued_snapshot_or_its_readiness() {
    let old = Machine1::start(Script::default());
    old.fake
        .save_lead("private", Path::new("/leads/private"), "Old pairing", &[]);
    let new = Machine1::start(Script::default());
    let client = Client::new();
    client.connect(&old.machine(TOKEN)).expect("old");
    block_on(async {
        until_fact("old rows queued", || {
            client.sessions().rows.iter().any(|row| row.id == "private")
        })
        .await;
        client.remove("devbox");
        new.fake.hold(Answers::SessionLists);
        client.connect(&new.machine(TOKEN)).expect("new");
        until(&client, "removal", |event| {
            matches!(event, ClientEvent::MachineRemoved { .. }).then_some(())
        })
        .await;
        until_fact("new snapshot held", || {
            new.fake.waiting(Answers::SessionLists) > 0
        })
        .await;
        assert_eq!(client.sessions().rows, []);
        client.search("nothing matches this query");
        new.fake.release(Answers::SessionLists);
        current_list(&client, "devbox").await;
        assert_eq!(client.sessions().sections, []);
        client.search("");
        let list = client.sessions();
        assert!(list.rows.iter().any(|row| row.id == "s1"));
        assert!(!list.rows.iter().any(|row| row.id == "private"));
    });
}

#[test]
fn a_connect_replacement_ends_the_old_pairing_at_machine_removed() {
    let old = Machine1::start(Script::default());
    old.fake
        .save_lead("private", Path::new("/leads/private"), "Old pairing", &[]);
    let new = Machine1::start(Script::default());
    let client = Client::new();
    client.connect(&old.machine(TOKEN)).expect("old");
    block_on(async {
        until_fact("old rows queued", || {
            client.sessions().rows.iter().any(|row| row.id == "private")
        })
        .await;
        new.fake.hold(Answers::SessionLists);
        client.connect(&new.machine(TOKEN)).expect("replacement");
        until(&client, "replacement fence", |event| {
            matches!(event, ClientEvent::MachineRemoved { .. }).then_some(())
        })
        .await;
        until_fact("new snapshot held", || {
            new.fake.waiting(Answers::SessionLists) > 0
        })
        .await;
        assert_eq!(client.sessions().rows, []);
        new.fake.release(Answers::SessionLists);
        current_list(&client, "devbox").await;
        let list = client.sessions();
        assert!(list.rows.iter().any(|row| row.id == "s1"));
        assert!(!list.rows.iter().any(|row| row.id == "private"));
    });
}
