//! A scripted rho daemon for tests: rho-protocol's own server side on a real
//! Unix socket, or named pipe on Windows, with no model behind it.
//! rho-ui-core's daemon tests and rho-ui's headless UI tests both run it.
//!
//! - `rho/session/new` returns "new-1", "new-2", ..., each as the agent
//!   it names, else `default` ([`FakeDaemon::agent`]), on the runtime it
//!   names ([`FakeDaemon::asked_runtime`]), else rho's own loop. On Claude
//!   Code or Antigravity, the session runs as the runtime's built-in agent,
//!   on its models, as `fake_daemon/runtimes.rs` says
//!   ([`FakeDaemon::engine`]); another agent with that runtime is
//!   `InvalidParams`.
//! - `rho/runtime/list` lists rho's own loop, Claude Code with
//!   [`runtimes::CLAUDE_MODELS`], and Antigravity with the models its last
//!   session offered, [`runtimes::ANTIGRAVITY_MODELS`]; with
//!   [`Script::antigravity`] [`runtimes::Antigravity::Missing`], Antigravity is unavailable as
//!   [`runtimes::ANTIGRAVITY_UNAVAILABLE`] says, with no models listed.
//!   Once a test puts Claude Code's adapter in one folder
//!   ([`FakeDaemon::install_claude_code`]), Claude Code is available only
//!   to a request whose environment's PATH names that folder. Once a test
//!   takes the adapter away ([`FakeDaemon::lose_claude_code`]), the list
//!   offers `rho/runtime/install`, which does what [`FakeInstall`] says.
//!   [`FakeDaemon::runtime_lists`] counts the requests. With
//!   [`Script::runtimes`] [`RuntimeMethods::Absent`], the daemon is from
//!   before 3.10: the list answers `MethodNotFound`, `rho/session/new`
//!   ignores the runtime it names and opens on rho's own loop, and
//!   sessions send no `engine` and list none. With
//!   [`RuntimeMethods::BeforeSwitch`], it is from rho 3.10 to 3.16, whose
//!   sessions can't switch runtime. With
//!   [`RuntimeMethods::ClaudeDelegates`], it is rho 3.30, whose sessions on
//!   Claude Code can start sessions.
//! - Every reset replay sends the session's `engine` right after the
//!   choice for the sessions it starts: every capability, each its runtime
//!   can't do with why ([`runtimes::capabilities`]). Rho's own loop can do
//!   everything, as rho 3.17's: a model of Claude Code or Antigravity
//!   hands the session off to that runtime (`fake_daemon/model_handoff.rs`).
//!   Claude Code can switch among its own models alone. A request for something the engine can't do is refused as
//!   `EngineUnsupported`, with [`runtimes::unavailable`]'s reason: the tree
//!   and rewinds, side chats, a prompt with an image, steers, reports,
//!   hook and MCP reloads, and the session changes rho asks a capability
//!   for, a model of another runtime's provider being a switch of runtime.
//!   `rho/session/list_detailed` and search hits name each session's
//!   engine.
//! - `rho/session/fork` returns "fork-1", "fork-2", ...: a saved session
//!   in supervised mode that replays its parent's conversation. The list
//!   leaves forks out, and deleting a session deletes its forks. Forking a fork, a subagent's session or one that
//!   saved nothing is refused as rho refuses it.
//! - `rho/session/list` returns pages of two: new sessions that have had a
//!   prompt, newest first, then "s1" (titled "first") and "old" (untitled).
//!   `rho/session/delete` drops one, and `rho/session/rename` titles one.
//!   `rho/session/list_detailed` pages the same, each with its agent and
//!   the session that started it, which [`FakeDaemon::start_session`]
//!   records, as does that session's job in `rho/job/list`. With
//!   [`Script::session_lists`] [`SessionLists::Plain`], the daemon is from
//!   before `list_detailed`, which answers `MethodNotFound`, as
//!   `rho/session/background/list` does.
//!   [`FakeDaemon::detailed_lists`] counts the `list_detailed` requests.
//!   [`Script::failed_session_lists`] refuses the first lists, and
//!   [`Script::failed_job_reads`] the first background lists, which a
//!   job read makes, with the connection up, for a client's stale list.
//! - `rho/job/list` lists a job for each session, then the runs no session
//!   writes. A `follow` gets `rho/job/changed` as the list changes, as from
//!   rho 3.10, which names `job_changes`, but none for a turn's time alone,
//!   which rho sends every half second; with [`Script::jobs`]
//!   [`JobLists::Polled`] the daemon is from before that, and answers every
//!   list once. [`FakeDaemon::job_lists`] counts the job lists asked for.
//! - `rho/session/search` finds the saved sessions with a user or agent
//!   message that holds every word of the query (see `search.rs`).
//! - `rho/session/mark` saves a session's mark, stamped with the time,
//!   which `rho/session/list_detailed` lists and its followers hear of.
//!   No session starts with a mark. [`FakeDaemon::set_mark`] marks one as
//!   another client, or the daemon itself, would. A daemon from before
//!   `list_detailed` ([`SessionLists::Plain`]) is from before marks too,
//!   and answers `MethodNotFound`.
//! - A session's job stamps when its turn ends and clears that as the next
//!   starts, and `rho/session/seen` records a sight while it is Done, as
//!   rho's do; the job list carries both ([`FakeDaemon::seen`]).
//! - Attaching to "old" replays one agent message, "replayed", then
//!   [`Script::replay_turns`] turns, each a question, a thought, three tool
//!   calls, an edit, and a Markdown answer.
//! - A prompt asks to run `ls`, then answers "you chose" and the answer,
//!   with a denial's reason after a colon. The prompt "fail" is refused.
//!   The prompt "lost"
//!   ([`runtimes::LOST_PROMPT`]) is saved, then its turn fails as its agent
//!   could not resume its conversation ([`runtimes::LOST_CONVERSATION`]).
//! - The prompt "questions" asks [`questions`]: a required single-choice
//!   question that takes the user's own text, and an optional
//!   multiple-choice one that suggests "test". It answers "you answered"
//!   and each question's values, or "you declined"; answers that give the
//!   text "refuse" are refused, leaving the request open. "questions why"
//!   asks the same with a reason, [`QUESTION_REASON`], and "questions why
//!   at length" with a long one, [`QUESTION_REASON_AT_LENGTH`]. "questions
//!   timeout" asks the same with a five-minute timeout whose fallback picks
//!   Rust, with the agent's assumption; holding it drops the timeout, and
//!   [`FakeDaemon::expire_input`] lets the deadline pass. "questions
//!   queued" asks it with the clock queued, as if behind an older request,
//!   until [`FakeDaemon::start_input_clock`] starts it. "questions long"
//!   asks [`long_questions`], too tall for the card at a large UI scale.
//! - The prompt "secret", in a session its opener set up with
//!   `secret_asks: shown`, asks for [`SECRET_NAME`] of MCP server
//!   [`SECRET_SERVER`], as only a rho before 3.16 does, then answers "you
//!   gave the secret" or "you declined". It refuses an empty value, as rho
//!   does, and "refuse"; [`FakeDaemon::asked_secret`] reads what it
//!   stored. In any other session it asks to run `ls`, as any other prompt
//!   does.
//! - The prompt "session secret", in a session its opener set up with
//!   `session_secret_asks: shown`, asks for [`SESSION_SECRET_NAME`] for
//!   the session's commands, and answers as "secret" does. It refuses a
//!   value shorter than rho's 8 characters, as rho does;
//!   [`FakeDaemon::session_secret`] reads what the session got. In any
//!   other session it asks to run `ls`.
//! - The session's commands include `/agent:worker`, which only
//!   orchestration tools list.
//! - The prompt "pictures" reads an image, whose call carries it, and
//!   answers with two images by path, `plot.png` and `missing.png`, from
//!   the session's folder.
//! - The prompt "browse" starts the session's browser and opens
//!   [`BROWSE_URL`] in its first tab, with a `navigate` call that names
//!   the tab. [`FakeDaemon::set_browser`] reports any other browser, and
//!   watches of its tabs stream a page as `fake_daemon/browser.rs` says.
//! - The prompt "move" moves `src/old.rs` to `src/new.rs` with
//!   `apply_patch`, reported as rho reports a move: the source deleted,
//!   the new file, and the move naming both.
//! - A cancel closes the `ls` an approval waits on as cancelled, with its
//!   status alone, as rho's daemon does.
//! - The prompt "plan" asks to carry out a plan, and answers "you chose"
//!   and the answer, with its feedback after a colon.
//! - The prompt "sessions" makes a `sessions` call of each kind a lead
//!   makes, as rho draws them, then answers. Those that acted on one
//!   session name [`WORKER`], titled [`WORKER_TITLE`], which a test starts
//!   first with [`FakeDaemon::start_session`].
//! - The prompt "cards" says it looks, then sends [`CARDS`], then answers:
//!   a run of cards between two replies. "older cards" sends them as a
//!   rho from before typed notifications does: untimed, with nothing
//!   beside them.
//! - Every other event goes out with the time it happened,
//!   `event_time`, which a reset replays to the second, as rho does.
//! - The prompt "report" answers with [`report`], a long reply that
//!   streams in over several events.
//! - The session's activity turns active before the state that starts a
//!   turn, and after the state that ends one says whether work it waits on
//!   still runs: active, or settled. A replay ends with it, as rho's does,
//!   and a reset replays none of the earlier ones, as rho saves none.
//! - The prompt "service" starts a background process `npm run dev` as a
//!   service, which the session doesn't wait on, and answers at once.
//! - The prompt "background" starts a background process, `sleep 30`, and
//!   answers at once, leaving it running. Stopping it, or
//!   [`FakeDaemon::finish_background`], ends it, and the daemon starts a
//!   turn of its own that delivers it as a card and tells the model; that
//!   turn runs until a steer
//!   ends it, and drops the work it delivered from the list as it ends.
//!   `rho/session/processes` lists the session's processes while their
//!   work is listed, and reads what [`FakeDaemon::write_process`] had one
//!   write meanwhile, which the session retains whole; [`FakeDaemon::process_reads`]
//!   counts the reads.
//! - The prompt "subagent" starts a subagent, [`SUBAGENT_TASK`], and
//!   answers at once, leaving it running in a session of its own,
//!   "sub-N", as agent [`SUBAGENT_AGENT`] on [`SUBAGENT_MODEL`], which
//!   can be observed, and attached to only once its run ended, as a
//!   person follows a subagent up. Every other session runs as the
//!   default agent, but for a new one that names its own.
//!   [`FakeDaemon::finish_subagent`] ends its run: the parent shows its
//!   whole result as a card, `subagent_result`, and the parent's daemon
//!   turn tells the model, as for a process; a turn the parent runs reads
//!   it instead, and says what it found.
//! - The prompt "agents" splits the work as a lead does: it starts a
//!   subagent as "subagent" does, and session [`AGENTS_SESSION`] on Claude
//!   Code through a `sessions` call, then answers at once while both work.
//! - [`FakeDaemon::deliver`] runs a turn of the daemon's own to its end,
//!   as rho's daemon does to deliver work that finished while the session
//!   was idle: a card, a read, and a reply.
//!   [`FakeDaemon::deliver_after_compacting`] compacts the context first.
//!   [`FakeDaemon::notice`] sends a plain notice.
//! - [`FakeDaemon::start_workflow`] starts the workflow [`WORKFLOW_NAME`]
//!   in a session. Its two agent nodes are in the job list only: one
//!   queued second in line, one failed with the error [`WORKFLOW_ERROR`].
//! - The prompt "/compact" compacts the context from [`COMPACTED`]'s
//!   before to its after, and answers saying so, as rho does; as with
//!   rho, a reset after the turn replays the compaction alone. The prompt
//!   "/handoff" hands off to the session's model likewise
//!   (`fake_daemon/model_handoff.rs`). The prompt "long" reads a file,
//!   compacts the same automatically, reads it again, and answers.
//! - The prompt "flaky" sets a plan of three steps, one done, one under
//!   way and one to do, then streams half an answer that the provider
//!   discards, and waits 30 s to retry, rate limited. The turn runs on
//!   until [`FakeDaemon::finish_retry`], which retries: every step is done,
//!   and the turn answers "The whole answer".
//! - A session's first prompt that ends in "busy" is refused as busy: the
//!   daemon has just started a turn of its own, which answers and ends at
//!   once. The next one is taken like any prompt. The prompt "deleting" is
//!   refused as busy with no turn under way, as a session being deleted
//!   refuses it.
//! - The prompt "ui" calls the `ui` tool, which shows [`surface::form`] and
//!   waits: the call stays in progress, carrying the surface. An action on
//!   the surface ([`FakeDaemon::surface_actions`] lists them) finishes the
//!   call and the turn answers "you sent" and the event's name; the event
//!   [`surface::REFUSED_EVENT`] is refused instead, as a session refuses
//!   an action on a surface it does not have. The prompt "gallery" shows
//!   [`surface::gallery`] without waiting, and answers at once; "widen"
//!   changes the form so ([`surface::widened`]).
//!   [`FakeDaemon::fall_behind`] detaches a session's clients as fallen
//!   behind.
//! - An attach with a cursor of the daemon's stream gets the events after
//!   it ([`Replay::Tail`]). Each save, as a turn ends or the session
//!   reloads, is a saved entry, which the next event live marks
//!   (`after_entry`), as does the first event after it in a replay; an
//!   attach or observe with an entry the session holds gets a tail from
//!   it, as rho resumes. Any other attach gets the whole session
//!   replayed ([`Replay::Reset`]), which replays the calls with their
//!   surfaces, and, as rho's saved transcripts hold none, the turn starts
//!   and ends only of the latest turn on, and none once the session
//!   reloaded. How each saved turn ended comes after its last event, as
//!   from rho 3.33 (`past_turn_end`). Each run of the daemon, from a restart on, has a stream of
//!   its own, as rho's does, and so does each load of a session after
//!   [`FakeDaemon::unload`].
//! - A prompt sent again with the idempotency key of the session's latest
//!   turn answers with that turn and starts none.
//!   [`FakeDaemon::prompts`] counts the prompts that started a turn.
//! - With [`Script::tui_job`], the session "tui-1" has a turn under way, as
//!   one rho's terminal UI started: it is listed, its job runs, and a steer
//!   is read at once, answered, and ends the turn. The steer "wait" is
//!   never read: it stays queued until withdrawn or the turn is cancelled.
//!   The steer "taken" is too, but the provider has taken it
//!   (`steering_delivered`), so it can't be withdrawn.
//!   The steer "keep going" is read, and the turn runs on unanswered. The
//!   steers "background" and "service" start the background process the
//!   prompt of that name does, before the answer ends the turn. A steer's
//!   attachments join its text in the user message (`steers`).
//! - `rho/session/background/list` lists each session's background work as
//!   its `background` event last said, each item awaited unless it is a
//!   service. `rho/session/background/ended` lists what of it ended, kept
//!   as rho 3.14 keeps it (see `ended.rs`).
//! - Settings are shaped like rho's: four permission modes, three models,
//!   three reasoning levels, and fast mode. A test may list models with five
//!   or seven levels (`FIVE_LEVELS`, `SEVEN_LEVELS`); a switch to a model
//!   without the level in use sets Medium (the fake's own choice). Every
//!   session offers the slash
//!   commands `compact` and `prompt:review` and the skills `pstack` and
//!   `prove-it-works`, then each prompt template written since, once a
//!   read of its commands found it (see `fake_daemon/commands.rs`). A
//!   session adds a directory that is one on this
//!   machine, once, and refuses others as rho does; an add saves the
//!   session, and the list stays sorted. `rho/session/new` takes its
//!   setup's directories as the new session's, unsaved, and refuses one
//!   that is not a directory.
//!   [`FakeDaemon::followers`] counts the clients following a session.
//! - A session keeps the mode and model a client chose for the sessions it
//!   starts, and sends them after its agent in every reset replay and
//!   again whenever they change. It refuses `unknown` as a mode and a model
//!   it doesn't offer, and `auto` without a permission-classifier model
//!   where [`Script::permission_classifier`] lists that setting.
//!   [`FakeDaemon::save_unreadable_started_choice`] gives a session
//!   a saved choice the daemon can't read, under which any model is
//!   refused until a mode replaces it;
//!   [`FakeDaemon::save_unknown_started_mode`] one whose mode it doesn't
//!   know, with a model. A session follows its starter's choice until
//!   it takes its own. Only [`StartedInheritance::Before`] waits for
//!   the turn to end before applying a change.
//! - rho's own settings are three pages. "General" holds
//!   `general.auto_compact` (on/off, on by default), `behavior.permission_mode`
//!   (a choice of auto, plan or supervised) and, under "Models", `model`,
//!   the conversation model, with no default, set to "fake/small" unless
//!   [`Script::conversation_model`] leaves it unset, and
//!   `general.title_model` (a model). "Tools" holds `tools.shell_timeout`
//!   (seconds, 1 to 3600) and `tools.shell` (text). "Agent" holds
//!   `behavior.agent_concurrency`, a number that also takes no cap, unless
//!   [`Script::agent_cap`] makes it rho 3.28's,
//!   [`COMPACT_THRESHOLD`] and [`COMPACT_TARGET`] (percent, 1 to 100), unset
//!   at first, which are what [`Script::compaction`] says then, and, where
//!   [`Script::permission_classifier`] lists it, [`PERMISSION_CLASSIFIER`]
//!   (a model), unset at first. Revisions count the
//!   writes: "r0", "r1", ... A write against an older revision is refused
//!   as a conflict, unless only its own writer wrote since.
//!   [`FakeDaemon::edit_agent_setting`] changes one as a hand edit does,
//!   and [`FakeDaemon::clear_agent_setting`] takes one out.
//! - `rho/model/list` lists the models a session offers, "fake/small",
//!   "fake/large" and "fake/huge", and no Claude Code models.
//!   [`FakeDaemon::set_models`] changes that list, and sends it to each
//!   client that listed, as a sign-in does; sessions keep their models.
//!   With [`ConversationModel::Unchosen`] it lists none until a profile
//!   signs in through it, and `rho/session/new` on rho's own loop answers
//!   `ModelRequired` until the model is set, unless its setup names one,
//!   which any session on rho's own loop opens on (`setup_models`).
//! - `rho/provider/list` offers `OpenAI`, popular, signing in to
//!   [`LOGIN_AUTH`] or [`KEY_AUTH`], then Mistral, with [`OTHER_KEY_AUTH`],
//!   both signing in to `fake`, and Ollama, whose every way in needs its
//!   address first, as rho's does, [`OLLAMA_ADDRESS`] by default, then
//!   ten more, more than a window shows at once, with [`OTHER_KEY_AUTH`]. A
//!   refresh of `ollama` alone lists the models of a local Ollama server
//!   there ([`FakeDaemon::stop_ollama`] stops it).
//! - Sessions run on [`KEY_AUTH`], which takes an API key and is signed in
//!   unless [`Script::signed_out`]; then a session opens only with
//!   `sign_in: later`. [`LOGIN_AUTH`] takes a login, whose prompt follows
//!   at once and which waits for [`FakeDaemon::approve_login`]. The key
//!   [`REFUSED_KEY`] is refused, and [`UNCHECKED_KEY`] saved unchecked. Credentials go to a file store the
//!   config chose. [`KEY_AUTH`] starts with [`SAVED_KEY`] saved;
//!   [`FakeDaemon::set_api_key`] and [`FakeDaemon::key_from_env`] change
//!   that as a hand edit does.
//! - `rho/sync/*` seals saved keys and MCP secrets as `fake_daemon/secrets.rs`
//!   says, with no crypto: each recipient's public key is unique in the
//!   process, so two fakes in one test exchange bundles as two daemons do.
//!   It journals the last sync's writes for `rho/sync/revert`.
//!   `rho/mcp/config/*` reads and writes the `[mcp.servers]` that
//!   [`FakeDaemon::edit_mcp_server`] edits by hand, and `rho/mcp/list`
//!   lists; it starts empty, or as [`Script::mcp_config`] says.
//!   `rho/mcp/secret/delete` deletes what `rho/mcp/secret/set` stored.
//! - `rho/session/mcp` reports three MCP servers for every session: two
//!   connected and one disabled ([`MCP_DOCS`], [`MCP_GITHUB`],
//!   [`MCP_NOTES`]). With [`Script::mcp`] [`McpStartup::Connecting`], the
//!   first is connecting and the second has timed out until
//!   [`FakeDaemon::finish_mcp_startup`].
//!   `rho/session/mcp/catalog`, `.../resource` and `.../complete` answer
//!   for the docs server's prompts and resources, as `fake_daemon/mcp.rs`
//!   lists them; the session's commands include its prompt
//!   `/mcp:docs:search`.
//! - `rho/mcp/list` and `rho/hooks/list` list what its configuration sets
//!   up, as `fake_daemon/configured.rs` says, and
//!   [`FakeDaemon::configured_reads`] the workspace each request named.
//!   [`Script::configured`] makes it a daemon from before them.
//! - `rho/extensions/*` list and change the entries supplied by
//!   [`FakeDaemon::set_extensions`], initially empty.
//! - `rho/plugins/*` list and change the agent plugins it keeps in memory,
//!   as `fake_daemon/plugins.rs` says; [`FakeDaemon::plugins`] lists them
//!   as they are now. [`Script::configured`] makes it a daemon from before
//!   them too.
//! - `rho/agents/*` list the agents it keeps in memory, set their model
//!   overrides and change the user's agent files, as
//!   `fake_daemon/agents.rs` says; [`FakeDaemon::agents`] lists them as
//!   they are now. [`Script::agents`] makes it a daemon from before them.
//! - `rho/daemon/status` reports the upgrade [`FakeDaemon::replace_program`]
//!   set, if any, and what [`FakeDaemon::set_in_progress`] and
//!   [`FakeDaemon::set_clients`] set.
//!   `rho/daemon/restart` restarts in place, as rho does: it counts
//!   ([`FakeDaemon::restarts`]), drops the upgrade, as the restarted daemon
//!   runs the new program, detaches every attached session as restarting,
//!   forgets new sessions no prompt saved, lifts every hold
//!   ([`FakeDaemon::hold`]), and closes every connection; new ones are
//!   served as before. [`FakeDaemon::restart`] restarts it so
//!   as rho does by itself to upgrade, and
//!   [`FakeDaemon::restart_at_next_prompt`] as a prompt arrives, which it
//!   answers `DaemonStopping`, having run nothing. `rho/daemon/stop`
//!   detaches every session as stopping, lifts every hold, and closes
//!   every connection
//!   ([`FakeDaemon::stops`]), and the next connection is served as a daemon
//!   started afresh would be. [`FakeDaemon::attaches`] counts each
//!   session's attaches.
//! - [`FakeDaemon::run_version`] has the daemon say it runs another rho.
//! - [`FakeDaemon::run_another_build`] has the daemon answer every hello
//!   as another build than the client's, until it restarts or stops.
//!   [`FakeDaemon::speak_older_protocol`] has it refuse every hello as a
//!   daemon of an older protocol, until a file appears, as a fake `rho
//!   daemon restart` makes it: the real one replaces the daemon.
//!   [`FakeDaemon::speak_newer_protocol`] has it refuse every hello as a
//!   daemon of a newer protocol from then on.
//! - Every session's origin is `acme/widgets` on github.com, and its
//!   pull requests are those of a workspace in no git repository that
//!   links nothing, until [`FakeDaemon::open_pull_request`] gives its
//!   branch `feature` the pull request `acme/widgets#12` or
//!   [`FakeDaemon::edit_pull_requests`] changes them; each change reaches
//!   its followers as a `pull_requests` event. A link takes a github.com
//!   pull URL, `owner/name#12` or `#12`, and refuses other text as
//!   `InvalidParams`. [`FakeDaemon::pull_request_lists`] and
//!   [`FakeDaemon::pull_request_shows`] say what clients asked. With
//!   [`Script::pull_requests`] [`PullRequestMethods::Unserved`], the
//!   daemon is from before pull requests: every pull request method
//!   answers `MethodNotFound`.
//! - `rho/model/refresh` answers one list for provider `fake` while a
//!   profile is signed in, and the models.dev catalog, until
//!   [`FakeDaemon::answer_model_refresh`] says otherwise; the models
//!   [`FakeDaemon::release_models`] released join the lists then
//!   (`fake_daemon/models.rs`).
//! - `rho/device/*` pair, list and revoke the devices whose tokens the
//!   bridge set up for it takes ([`crate::fake_bridge::FakeBridge::set_up`]),
//!   and register and unregister the caller's own for push, refused as
//!   `NotABridgeDevice` on a connection the bridge didn't open, as
//!   `fake_daemon/devices.rs` says; each is refused as `BridgeNotSetUp`
//!   until a bridge is set up. The hello names `push` unless
//!   [`Script::devices`] is [`DeviceMethods::NoPush`]; with
//!   [`DeviceMethods::Missing`] each answers `MethodNotFound`.
//! - `rho/mesh/*` link this daemon's machine with another fake daemon's,
//!   as `fake_daemon/mesh.rs` says, once [`Script::mesh`] is
//!   [`MeshMethods::Served`]; with [`MeshMethods::JoinOnce`] it vouches
//!   for devices too (`rho/device/vouch`).
//! - `rho/worktree/*` serve the folders a test puts in the worktree
//!   directory (`fake_daemon/worktrees.rs`): only `prune` does if
//!   [`Script::worktrees`] is [`WorktreeMethods::PruneOnly`].
//! - Its triggers (`fake_daemon/triggers.rs`) are those a test puts there
//!   ([`FakeDaemon::put_trigger`]), as the list shows them.
//! - `rho/bot/*` keep a bot that signs in nowhere (`fake_daemon/bot.rs`),
//!   for [`BotMethods::Served`], or a roster for [`BotMethods::Multiple`].
//! - [`FakeDaemon::replaying`] serves sessions a real rho daemon sent, as
//!   [`Recorder`] recorded them, in place of the sessions above, and
//!   reports that daemon's version (`fake_daemon/recorded.rs`).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rho_protocol::{
    display::{
        CodeWindow, DiffRow, DiffRowKind, NotificationCard, NotificationInfo, ToolBody, ToolCard,
        ToolCardStatus, ToolFact, ToolFamily, ToolHeader,
    },
    methods::{
        BackgroundItem, BackgroundStatus, BackgroundWork, Budget, FastModeOptions, IdempotencyKey,
        JobId, JobKind, JobState, JobSummary, MessageId, ModelChoice, ModelOptions, ModelRef,
        PendingUpgrade, PermissionModeOptions, QueuePlace, ReasoningLevel, ReasoningOptions,
        Replay, ReplayWindow, Seq, SessionCommand, SessionId, SessionOptions,
        SessionSurfaceActionParams, SessionWorktree, StartedSessionDefaults, SteerId, StreamId,
        ToolCallId, ToolCallUpdate, ToolOutputDeferral, TurnId,
    },
    serve_connection, subscription_of, AgentRuntime, AnswerStop, BuildId, CardTone, ChildInfo,
    ChildRole, Choice, ClientEnvironment, CommandAudience, CommandKind, CompactionCounts,
    CompactionId, CompactionStatus, CompactionTrigger, ConfigTable, ContentBlock, Cursor,
    DaemonEnding, DaemonEndpoint, DaemonInfo, DefaultAnswer, DefaultStyle, DetachReason, EntryId,
    ErrorCode, InputRequest, McpSecretKind, McpSecretSlot, MessageOrigin, ModelList,
    PermissionMode, PlanEntry, PlanStatus, ProcessStream, ProtocolVersion, Published, Question,
    RefusedConnection, Resolution, RestartCost, RetryReason, RpcError, Selection, ServiceState,
    SessionActivity, SessionAttachAnswer, SessionAttachResponse, SessionEvent, StreamEvent,
    Subscription, ToolContent, ToolKind, ToolStatus, TurnOutcome, VersionFix, VersionMismatch,
    VersionRefusal, PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader},
    runtime::Runtime,
    sync::watch,
};

use crate::{
    agent_settings::SettingValue, DaemonTarget, HookTrust, SessionId as UiSessionId, SessionMark,
    BEDROCK,
};

mod auth;
pub mod bedrock;
mod bot;
mod browser;
mod cards;
mod children;
mod commands;
pub use commands::{CommandRefresh, UNREAD_COMMANDS};
mod origins;
pub use children::{AGENTS_SESSION, AGENTS_SESSION_TITLE};
mod agents;
mod compact;
mod config;
mod config_files;
mod configured;
mod deferral;
mod devices;
mod ended;
mod past_ends;
pub use ended::{AWAY_PROCESS, LOST_PROCESS};
pub mod export;
mod extensions;
mod forge;
mod git;
mod global_files;
mod history;
mod hold;
mod hook_trust;
mod hooks_files;
mod host;
mod limits;
mod listener;
mod mcp;
mod mcp_login;
mod mcp_probe;
mod mcp_serve;
mod mesh;
mod model_handoff;
mod models;
mod plugins;
mod poses;
mod processes;
mod provider_setup;
pub use provider_setup::{BARE_ADDRESS, SERVER_ADDRESS};
mod pull_requests;
mod recorded;
mod reports;
pub mod runtime_logins;
mod runtime_options;
pub mod runtimes;
mod search;
mod secrets;
mod service;
mod usage;
pub use rho_protocol::UpdateMethod;
pub use service::StreamPart;
mod sessions;
mod shared;
mod shell;
mod skills;
pub use skills::{SkillMethods, SkillPlace};
mod queue;
mod started;
mod steers;
mod suggestion;
pub mod surface;
mod tally;
mod tree;
mod triggers;
mod update;
mod uploads;
mod worktrees;

pub use agents::AgentMethods;
use auth::FakeAuth;
pub use auth::{
    KEY_AUTH, LOGIN_AUTH, LOGIN_CODE, LOGIN_URL, OTHER_KEY_AUTH, REFUSED_KEY, SAVED_KEY,
    UNCHECKED_KEY,
};
pub use bot::{BotMethods, REFUSED_BOT_TOKEN};
pub use browser::{BrowserCall, SeenWatch, BROWSE_TITLE, BROWSE_URL, PAGE_HEADER};
pub use cards::{
    FakeCard, FakeSubject, ANSWERED, CARDS, HOOKS_OFF, REMINDED, REPORTED, WORK_STARTED,
};
use config::FakeConfig;
pub use config::{AgentCap, Compaction, PermissionClassifier, PERMISSION_CLASSIFIER};
use config_files::FakeConfigFiles;
use configured::FakeConfigured;
pub use configured::{
    ConfiguredList, ConfiguredMethods, ConfiguredRead, McpConfigSeed, INVALID_HOOKS_WORKSPACE,
    MCP_NOTES_SECRET,
};
pub use deferral::ToolOutputs;
pub use devices::DeviceMethods;
pub use forge::{Acted, FakeChanges};
pub use global_files::{GlobalFiles, OtherWriter};
pub use history::HistoryPages;
use history::SavedStart;
pub use hold::Answers;
use hold::Holds;
use hooks_files::{FakeHooksFiles, Whose};
pub use host::{
    GuestInstalls, HostMethods, NEWEST_PACK, OLDER_RHO, REFUSED_PACK, RHO_WITHOUT_FORGES,
    RHO_WITHOUT_SHELL, RHO_WITHOUT_WRITE,
};
use listener::Listener;
use mcp::FakeMcp;
pub use mcp::{
    McpFault, McpStartup, MCP_CHANGELOG, MCP_DOCS, MCP_GITHUB, MCP_GITHUB_SECRET, MCP_INTRO,
    MCP_INTRO_TEXT, MCP_NOTES, MCP_QUERIES, MCP_REFUSED_SECRET, MCP_SEARCH, MCP_USER,
};
pub use mcp_login::{MCP_AUTHORIZE_URL, MCP_SIGN_IN_URL};
pub use mcp_probe::{Probed, PROBE_TOOLS};
pub use mcp_serve::delivered_at;
pub use mesh::{GrantCall, MeshMethods};
pub use model_handoff::{NextHandoff, HANDOFF_SUMMARY, NOTHING_TO_HAND_OFF};
pub use models::OLLAMA_ADDRESS;
pub use origins::{Delivered, LEAD_CARDS};
use plugins::FakePlugins;
pub use plugins::TRUSTED_PLUGINS_WORKSPACE;
pub use poses::{FakeControl, Pose};
use processes::FakeProcesses;
use pull_requests::FakePullRequests;
pub use pull_requests::{PullRequestMethods, PULL_REQUEST_BODY, WIDGETS_HEAD};
pub use recorded::{RecordedChange, RecordedSession, RecordedTurn, Recorder, Recording};
use reports::FakeReports;
pub use reports::{ProjectHooks, ReportMethod};
pub use rho_protocol::{LimitsReadParams, LimitsScope, LimitsSection, LimitsSectionId};
pub use rho_protocol::{UsageHistoryReadResponse, UsagePeriod, UsageProvider, UsageSeries};
pub use runtime_options::{started_reason, DevinOptions, DEVIN_PLATFORM, DEVIN_RHO_OPTIONS};
use runtimes::ClaudeAdapter;
pub use runtimes::{Antigravity, ClaudeCode, FakeInstall, RuntimeMethods};
use secrets::FakeSecrets;
pub use secrets::StoredSecretCopies;
use service::Fake;
pub use sessions::{WORKER, WORKER_TITLE};
use shared::FakeShared;
pub use shared::{FileTrouble, SharedSettings, COMPACT_TARGET, COMPACT_THRESHOLD};
use started::{HeldChange, StartedChoice};
pub use started::{StartedInheritance, StartedRuntimes};
pub use tree::{tree_handoff, tree_start, tree_turn, TreeChange, TreeReads};
pub use triggers::TriggerMethods;
pub use update::{FakeCheck, FakeUpdate};
pub use worktrees::WorktreeMethods;

/// The session [`Script::tui_job`] runs.
pub const TUI_SESSION: &str = "tui-1";

/// The task of the subagent the prompt "subagent" starts: its title in
/// the parent's background work, and its session's first message.
pub const SUBAGENT_TASK: &str = "Read the parser";

/// What the subagent [`SUBAGENT_TASK`] runs on, as its session's model and
/// reasoning say: not its parent's.
pub const SUBAGENT_MODEL: &str = "Huge · High";

/// The agent the subagent [`SUBAGENT_TASK`] runs as.
pub const SUBAGENT_AGENT: &str = "worker";

/// The name of the workflow [`FakeDaemon::start_workflow`] starts.
pub const WORKFLOW_NAME: &str = "review";

/// Why the workflow [`WORKFLOW_NAME`]'s second agent node failed.
pub const WORKFLOW_ERROR: &str = "provider refused the request";

/// The whole result the subagent [`SUBAGENT_TASK`] returns, in Markdown:
/// as long as an explorer's report, with headings, a list and code.
fn subagent_result() -> String {
    let parts = (1..=6).map(|n| {
        format!("\n## {n}. Part {n}\n\n- `src/parse.rs:{n}0`\n\n```rust\nfn part_{n}() {{}}\n```\n")
    });
    std::iter::once("Conclusion: the parser lives in `src/parse.rs`.\n".to_owned())
        .chain(parts)
        .collect()
}

/// The questionnaire the prompt "questions" asks.
pub fn questions() -> Vec<Question> {
    let choice = |value: &str, label: &str| Choice {
        value: value.to_owned(),
        label: label.to_owned(),
        description: None,
    };
    let described = |value: &str, label: &str, description: &str| Choice {
        description: Some(description.to_owned()),
        ..choice(value, label)
    };
    vec![
        Question {
            id: "lang".to_owned(),
            prompt: "Which language should the tool use?".to_owned(),
            header: Some("Language".to_owned()),
            // Rust's description is too long for one line of any window.
            choices: vec![
                described(
                    "rust",
                    "Rust",
                    &"What the rest of the repo is written in, so it shares the lints, \
                      the build and the release. "
                        .repeat(4),
                ),
                described("go", "Go", "Quicker to build."),
            ],
            selection: Selection::One,
            allow_other: true,
            help: None,
            default: None,
            required: true,
        },
        Question {
            id: "checks".to_owned(),
            prompt: "Which checks should run?".to_owned(),
            header: Some("Checks".to_owned()),
            choices: vec![
                choice("fmt", "Format"),
                choice("clippy", "Clippy"),
                choice("test", "Tests"),
            ],
            selection: Selection::Many,
            allow_other: false,
            help: Some("Pick any.".to_owned()),
            default: Some(DefaultAnswer {
                values: vec!["test".to_owned()],
                style: DefaultStyle::Selected,
            }),
            required: false,
        },
    ]
}

/// The questionnaire the prompt "questions long" asks: three questions,
/// each with help, eight choices and a box for the user's own text, the
/// last one's box under its eighth choice. A question this long is taller
/// than the card has room for at a large UI scale.
pub fn long_questions() -> Vec<Question> {
    let question = |id: &str, prompt: &str, selection, required| Question {
        id: id.to_owned(),
        prompt: prompt.to_owned(),
        header: None,
        choices: (1..=8)
            .map(|n| Choice {
                value: format!("{id}-{n}"),
                label: format!("Option {n}"),
                description: Some(format!(
                    "What option {n} of {id} means for the work, in a line or two."
                )),
            })
            .collect(),
        selection,
        allow_other: true,
        help: Some("Pick what fits best, or write your own below.".to_owned()),
        default: None,
        required,
    };
    vec![
        question(
            "scope",
            "How far should the change go?",
            Selection::One,
            true,
        ),
        question("checks", "Which checks should run?", Selection::Many, false),
        question("owner", "Who should review it?", Selection::One, true),
    ]
}

/// The MCP server whose secret the prompt "secret" asks the user for, as
/// a rho before 3.16 asks.
pub const SECRET_SERVER: &str = "github";

/// The variable [`SECRET_SERVER`] reads the secret the prompt "secret" asks
/// for as.
pub const SECRET_NAME: &str = "GITHUB_TOKEN";

/// The variable the prompt "session secret" asks for, for the session's
/// commands.
pub const SESSION_SECRET_NAME: &str = "EXA_KEY";

/// Why the agent asks [`questions`], for the prompt "questions why": one
/// line of Markdown.
pub const QUESTION_REASON: &str =
    "The repo has no linter yet, so this picks what `rho-lint` is written in and what CI runs.";

/// Why the agent asks [`questions`], for the prompt "questions why at
/// length": a design in Markdown, as an agent puts in a reason, too tall
/// for the card to show whole.
pub const QUESTION_REASON_AT_LENGTH: &str = "## Where things stand\n\n\
     The repo has no linter yet. Reviews catch the same three mistakes every week: \
     unused imports, `unwrap` in library code, and tests that sleep instead of waiting \
     on a signal.\n\n\
     ## The plan\n\n\
     1. Add a `rho-lint` crate under `tools/`, with one rule per mistake.\n\
     2. Run it in CI beside the checks you pick, failing the build on any finding.\n\
     3. Fix what it finds on main in one sweep, so nobody inherits a red build.\n\n\
     ```toml\n[workspace]\nmembers = [\"crates/*\", \"tools/rho-lint\"]\n```\n\n\
     ## Why the language matters\n\n\
     Written in Rust, it shares the workspace's lints, build and release, and parses \
     with `syn`. Written in Go, it builds quicker, but it needs a second toolchain in \
     CI and on every machine that runs it.\n\n\
     ## What the checks cost\n\n\
     Format and Clippy take under a minute together. Tests take about eight, so \
     running them on every push doubles the queue on a busy day.";

/// The plan the prompt "plan" asks to carry out, in Markdown, with a type
/// and a comment that HTML would hide.
const PLAN: &str = "## Split the parser\n\n\
     The parser reads and checks rules in one pass, so **every new check** touches \
     `parse.rs`.\n\n\
     1. Read the parser\n\
     2. Split it in two: `parse.rs` reads, `check.rs` checks\n\
     3. Return Vec<Rule> <!-- and nothing else -->";

/// The line `rho daemon start --json` prints, from rho 3.9 on, for a
/// daemon someone uses that speaks an older protocol than the rho that
/// started it, which speaks the client's, saying a restart costs `cost`:
/// for a fake `rho` on a remote machine to print, as [`FakeDaemon`] refuses
/// a hello from [`FakeDaemon::speak_older_protocol`] on.
///
/// # Panics
///
/// If the client's protocol were 0.0, which no older one precedes.
#[must_use]
pub fn refused_start(cost: RestartCost) -> String {
    let mismatch = VersionMismatch {
        restart: Some(cost),
        ..VersionMismatch::between(OLDER_PROTOCOL, PROTOCOL_VERSION)
            .expect("rho-ui speaks a protocol newer than 0.0")
    };
    json!({"outcome": "refused", "mismatch": mismatch}).to_string()
}

/// Writes the program `text` to `path`, runnable, from a child process,
/// for tests that stand in a fake `rho` or the like. A handle written through
/// this process would leak into the processes other tests spawn meanwhile,
/// until they exec, and running the file then fails with "Text file busy"
/// (ETXTBSY). So does writing to a program that is running, so the new one
/// is written beside `path` and renamed over it.
///
/// # Panics
///
/// If `sh` can't run or fails to write the file.
pub fn write_program(path: &Path, text: &str) {
    let status = std::process::Command::new("sh")
        .args([
            "-c",
            r#"new=$2.$$
printf '%s' "$1" > "$new" && chmod 755 "$new" && mv -f "$new" "$2" && exit
rm -f "$new"
exit 1"#,
            "sh",
            text,
        ])
        .arg(path)
        .status()
        .expect("sh runs");
    assert!(status.success(), "writing {} failed", path.display());
}

/// Where rho's daemon of the rho home `rho_home` listens when
/// `XDG_RUNTIME_DIR` is unset: a Unix socket, or on Windows a named pipe.
/// Makes the home and the daemon's runtime directory if missing.
fn endpoint_of(rho_home: &Path) -> PathBuf {
    std::fs::create_dir_all(rho_home).expect("the fake daemon makes its rho home");
    #[expect(
        clippy::disallowed_methods,
        reason = "rho names its daemon after the rho home as std resolves it, prefix and all"
    )]
    let canonical = std::fs::canonicalize(rho_home).expect("the rho home resolves");
    let endpoint = DaemonEndpoint::locate(&canonical, None).expect("a short rho home");
    std::fs::create_dir_all(&endpoint.runtime_dir).expect("the daemon's runtime directory");
    endpoint.socket
}

/// What the fake daemon holds when it starts.
#[derive(Clone, Copy, Debug, Default)]
pub struct Script {
    /// Conversation downloads.
    pub exports: export::Exports,
    /// Advertise guest management. `None` models an earlier daemon. `Err`
    /// is why sharing can't start until its rho home has a guest pack.
    pub guest: Option<Result<(), &'static str>>,
    /// Whether it downloads that pack itself, or is from before that.
    pub guest_installs: GuestInstalls,
    /// Turns that attaching to "old" replays after its one message.
    pub replay_turns: usize,
    /// Whether [`TUI_SESSION`] exists, with a turn under way.
    pub tui_job: TuiJob,
    /// Which of "old"'s replies are one paragraph over 4 KiB, which GPUI
    /// Kit parses off the UI thread.
    pub long_replies: LongReplies,
    /// How many more saved sessions, `past-0` and on, each an hour older
    /// than the last and older than "old", to fill long lists.
    pub past_sessions: usize,
    /// Whether the daemon lists sessions with the session that started
    /// each, or is from before that.
    pub session_lists: SessionLists,
    /// Whether [`KEY_AUTH`], which every session runs on, starts signed
    /// out, so a session opens only with `sign_in: later`.
    pub signed_out: bool,
    /// Whether the daemon serves pull requests, or is from before them.
    pub pull_requests: PullRequestMethods,
    /// Whether the daemon serves session reports, or is from before them.
    pub reports: ReportMethod,
    /// Whether the sessions' MCP servers are still starting.
    pub mcp: McpStartup,
    /// Whether the daemon lists its configured MCP servers and hooks, or
    /// is from before that.
    pub configured: ConfiguredMethods,
    /// Which MCP servers its `config.toml` starts with.
    pub mcp_config: McpConfigSeed,
    /// Whether an MCP server's stored secrets copy with it, or the daemon
    /// is from before that.
    pub stored_secret_copies: StoredSecretCopies,
    /// Whether "old"'s replay ends with [`CARDS`] and a reply, as rho saved
    /// them.
    pub old_cards: bool,
    /// Whether "old" ends with a turn whose image and diff rho defers.
    pub old_outputs: OldOutputs,
    /// Whether the daemon pushes what changes in its job list, or is from
    /// before that.
    pub jobs: JobLists,
    /// Whether the daemon runs sessions on Claude Code and Antigravity as
    /// well as rho's own loop, or is from before that.
    pub runtimes: RuntimeMethods,
    /// Whether the daemon's machine has Claude Code's adapter.
    pub claude_code: ClaudeCode,
    /// Whether the daemon's machine has agy.
    pub antigravity: Antigravity,
    /// What the daemon knows of Devin's options, and whether it is rho
    /// 3.18's.
    pub devin: DevinOptions,
    /// Whether a client can choose the runtime of the sessions a session
    /// starts, or only their model, on rho's own loop.
    pub started_runtimes: StartedRuntimes,
    /// Whether a session follows its starter's choice live.
    pub started_inheritance: StartedInheritance,
    /// Whether rho has its conversation model, or needs setting up.
    pub conversation_model: ConversationModel,
    /// Whether rho's cap on concurrent agents can be turned off, or the
    /// daemon is from before that.
    pub agent_cap: AgentCap,
    /// What the two compaction percentages are while they are unset.
    pub compaction: Compaction,
    /// Whether rho's settings list the permission classifier's model, which
    /// Auto then needs.
    pub permission_classifier: PermissionClassifier,
    /// The permission mode rho's settings default to, instead of Auto.
    pub default_mode: Option<&'static str>,
    /// How many `rho/provider/list` requests fail before one answers, as
    /// when the daemon's config won't load.
    pub failed_provider_lists: usize,
    /// How many saved-session lists (`rho/session/list` and
    /// `list_detailed`, each page one) the daemon refuses before it
    /// answers one, as when it can't read its sessions; the connection
    /// stays up.
    pub failed_session_lists: usize,
    /// How many reads of the sessions' background work
    /// (`rho/session/background/list`) the daemon refuses before it
    /// answers one; the connection stays up. Each fails a client's job
    /// read ([`crate::Daemon::jobs`], [`crate::JobFeed::refresh`]), all
    /// but a follow's first answer: rho-protocol's `rho/job/list` can't
    /// answer an error. None fail on a daemon from before the background
    /// list ([`SessionLists::Plain`]), nor while its jobs say that every
    /// session at rest is settled ([`JobLists::Pushed`]).
    pub failed_job_reads: usize,
    /// Whether the daemon serves host calls and terminals, or is from
    /// before rho 3.12 or 3.11.
    pub host: HostMethods,
    /// Whether the daemon serves paired devices, or is from before them,
    /// as it is too with a [`Self::host`] from before rho 3.12.
    pub devices: DeviceMethods,
    /// Whether the daemon lists agents and edits their files, or is from
    /// before that.
    pub agents: AgentMethods,
    /// Which global instructions, prompt templates and per-model prompts the
    /// user has, or whether the daemon is from before it served them.
    pub global_files: GlobalFiles,
    /// Whether the daemon lists skills and changes the user's, or is from
    /// before that.
    pub skills: SkillMethods,
    /// Whether the daemon links machines, or is from before that.
    pub mesh: MeshMethods,
    /// Whether the daemon can keep its settings the same as other machines',
    /// or is from before that.
    pub shared_settings: SharedSettings,
    /// Whether the daemon reads a session's commands again, or is from
    /// before that, or fails each read.
    pub command_refresh: CommandRefresh,
    /// Whether the daemon lists and deletes the folders of its worktree
    /// directory, or only prunes them.
    pub worktrees: WorktreeMethods,
    /// Whether the daemon keeps triggers, or is from before them.
    pub triggers: TriggerMethods,
    /// Whether the daemon keeps a bot.
    pub bot: BotMethods,
    /// A Rho that saves looks but cannot keep a Discord picture.
    pub without_bot_pictures: bool,
}

/// [`Script::long_replies`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LongReplies {
    /// Each is a few lines.
    #[default]
    None,
    /// One more, after the replayed turns.
    Last,
    /// Each turn's answer.
    Answers,
}

/// Whether "old" ends with a turn of big tool output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OldOutputs {
    /// Its turns' output is all small.
    #[default]
    Small,
    /// It ends with a turn whose read and edit carry an image and a diff
    /// rho defers at 16 KiB, for a client that asks it to.
    Big,
    /// It ends with a turn whose read carries an 18 MB image, more than
    /// one answer to `rho/session/tool_output` can carry.
    Huge,
}

/// Whether the fake daemon's rho has a conversation model, the agent
/// setting `model`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConversationModel {
    /// `model` is "fake/small".
    #[default]
    Chosen,
    /// As a rho no one has set up yet: `model` is unset, and the daemon
    /// lists no models until a profile signs in.
    Unchosen,
}

/// Whether the fake daemon follows its job list for a client that asks
/// (`job_changes`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum JobLists {
    /// It names `job_changes`, and pushes changes to a list a client
    /// follows. A session's job says its activity.
    #[default]
    Pushed,
    /// As a daemon from before a job said that: it pushes the rest.
    PushedWithoutActivity,
    /// As a daemon from before rho 3.10: it answers every list once, so a
    /// client polls.
    Polled,
}

/// Whether the fake daemon serves `rho/session/list_detailed`, and with it
/// `rho/session/mark`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionLists {
    /// It serves `list_detailed` as well as `list`.
    #[default]
    Detailed,
    /// As a daemon from before the user's order: it ignores the places of
    /// pinned sessions and bots, and doesn't say when a session was made.
    Unordered,
    /// As a daemon from before `list_detailed`: it serves `list` alone, and
    /// `list_detailed` and `mark` answer `MethodNotFound`.
    Plain,
}

/// What a session [`FakeDaemon::start_session`] starts is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Started {
    /// Its first turn ended.
    Idle,
    /// Its first turn runs, until a steer ends it.
    Working,
}

/// Whether the fake daemon runs a turn some other client started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TuiJob {
    /// No such session.
    #[default]
    Absent,
    /// [`TUI_SESSION`] is saved and its turn runs.
    Running,
}

/// A running fake daemon. Dropping it stops it, and removes its rho home
/// and the directory of its socket.
#[derive(Debug)]
pub struct FakeDaemon {
    socket: PathBuf,
    service: Arc<Fake>,
    /// Its rho home.
    _dir: tempfile::TempDir,
    _runtime: Runtime,
}

/// An MCP server's secret as a test gives it: its kind, name and value.
pub type McpSecretValue<'a> = (McpSecretKind, &'a str, &'a str);

/// An MCP server's secret as a test reads it back: its kind, name and value.
pub type McpSecretOwned = (McpSecretKind, String, String);

impl FakeDaemon {
    /// Starts a daemon holding `script`, listening where rho's daemon of a
    /// rho home of its own, a temporary directory, would.
    ///
    /// # Panics
    ///
    /// If the OS refuses a temporary directory, a socket in it, or a
    /// thread: a test cannot go on without them.
    pub fn start(script: Script) -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory for the fake daemon");
        let socket = endpoint_of(dir.path());
        let mut state = State::new(script);
        // Its own rho home, with a home beside its files.
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).expect("the fake daemon makes its home");
        state.host.home = home;
        state.host.rho_home = dir.path().to_path_buf();
        Self::serve(state, socket, dir)
    }

    fn serve(state: State, socket: PathBuf, dir: tempfile::TempDir) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_io()
            .enable_time()
            .build()
            .expect("a runtime for the fake daemon");
        let mut listener = {
            let _guard = runtime.enter();
            Listener::bind(&socket).expect("the fake daemon binds its socket")
        };
        let service = Arc::new(Fake {
            jobs: tokio::sync::watch::Sender::new(Arc::new(service::built_jobs(&state))),
            state: Mutex::new(state),
            restarted: tokio::sync::watch::Sender::new(0),
            closed: tokio::sync::watch::Sender::new(()),
            crashed: tokio::sync::watch::Sender::new(()),
            sessions_changed: tokio::sync::watch::Sender::new(()),
        });
        let serving = Arc::clone(&service);
        runtime.spawn(async move {
            while let Ok(stream) = listener.accept().await {
                let service = Arc::clone(&serving);
                tokio::spawn(async move {
                    if service.lock().turned_away() {
                        return;
                    }
                    let (greeting, version) = {
                        let mut state = service.lock();
                        (state.greet(), state.version.clone())
                    };
                    let build = match greeting {
                        Greeting::Refuse(mismatch) => {
                            refuse(stream, mismatch, &service).await;
                            return;
                        }
                        Greeting::Serve(build) => build,
                    };
                    let info = DaemonInfo {
                        version,
                        pid: std::process::id(),
                        build,
                    };
                    // Runs until the client leaves, or the daemon restarts,
                    // stops or crashes.
                    let mut closed = service.closed.subscribe();
                    let close = async move {
                        let _ = closed.changed().await;
                    };
                    let mut crashed = service.crashed.subscribe();
                    tokio::select! {
                        _ = serve_connection(stream, &info, service, close) => {}
                        _ = crashed.changed() => {}
                    }
                });
            }
        });
        Self {
            socket,
            service,
            _dir: dir,
            _runtime: runtime,
        }
    }

    /// How a client reaches this daemon.
    pub fn target(&self) -> DaemonTarget {
        DaemonTarget::Socket(self.socket.clone())
    }

    /// Where it listens: its Unix socket, or on Windows its named pipe.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Makes its machine's rho home `rho_home`, as its host calls answer
    /// it: where leads and scratch sessions keep their folders, and an
    /// empty clone folder setting names `projects` in.
    pub fn set_rho_home(&self, rho_home: &Path) {
        self.service.lock().host.rho_home = rho_home.to_path_buf();
    }

    /// Makes its machine's system `os`, as `rho/host/info` answers it.
    pub fn set_os(&self, os: &str) {
        os.clone_into(&mut self.service.lock().host.os);
    }

    /// Makes its machine's home `home`, as its host calls answer it: what
    /// `~` names there.
    pub fn set_home(&self, home: &Path) {
        self.service.lock().host.home = home.to_path_buf();
    }

    /// Makes `environment` what a login shell on its machine starts with,
    /// as `rho/host/info` answers it.
    pub fn set_login_environment(&self, environment: ClientEnvironment) {
        self.service.lock().host.login_environment = environment;
    }

    /// Has it take what a shell opened from now on prints only once the
    /// shell exited, as a daemon too slow to take any of it before. For a
    /// shell that prints a few lines: one that fills its terminal waits
    /// for room, and never exits.
    pub fn take_shell_output_after_exit(&self) {
        self.service.lock().host.shells.take_output = shell::TakeOutput::AfterExit;
    }

    /// Has its terminals run `program`, which `sh` is until then.
    pub fn set_shell(&self, program: &Path) {
        self.service.lock().host.shells.program = program.to_path_buf();
    }

    /// Refuses the next `inputs` to its terminals as full, as rho does
    /// while a shell holds 12 MiB of input it hasn't read.
    pub fn refuse_shell_input(&self, inputs: usize) {
        self.service.lock().host.shells.refuse_input = inputs;
    }

    /// How many of its terminals' shells run: those it started that
    /// neither exited nor were hung up on.
    pub fn running_shells(&self) -> usize {
        self.service.lock().host.shells.running()
    }

    /// Makes `forges` those it lists, with those of its `forges` table
    /// ([`Self::edit_config_table`]): until then github.com's alone,
    /// without its `gh`.
    pub fn set_forges(&self, forges: Vec<rho_protocol::ListedForge>) {
        self.service.lock().host.forge.forges = forges;
    }

    /// How many times its forges were listed.
    pub fn forge_lists(&self) -> usize {
        self.service.lock().host.forge.lists
    }

    /// What was done to pull requests, oldest first.
    pub fn pull_request_actions(&self) -> Vec<Acted> {
        self.service.lock().host.forge.acted.clone()
    }

    /// Makes `changes` what pull request `id` changes, read at the head its
    /// detail has when a client asks. Until then reading them fails.
    pub fn set_changes(&self, id: rho_protocol::PullRequestId, changes: FakeChanges) {
        self.service.lock().host.forge.changes.insert(id, changes);
    }

    /// Makes `artifacts` those of pull request `id`. Until then reading them
    /// fails, as on a host without them.
    pub fn set_artifacts(
        &self,
        id: rho_protocol::PullRequestId,
        artifacts: Vec<rho_protocol::PullRequestArtifact>,
    ) {
        let forge = &mut self.service.lock().host.forge;
        forge.artifacts.insert(id, artifacts);
    }

    /// Each pull request whose changes clients asked for, oldest first.
    pub fn changes_asked(&self) -> Vec<rho_protocol::PullRequestId> {
        self.service.lock().host.forge.changes_asked.clone()
    }

    /// Whether auth profile `auth` has credentials.
    pub fn signed_in(&self, auth: &str) -> bool {
        self.service.lock().auth.is_signed_in(auth)
    }

    /// The provider approves the login under way, which then succeeds.
    ///
    /// # Panics
    ///
    /// If no login is under way.
    pub fn approve_login(&self) {
        let mut state = self.service.lock();
        if state.auth.approve() == bedrock::AWS_LOGIN {
            state.aws_signed_in();
        }
        state.signed_in();
    }

    /// Starts a login in another client, as rho's terminal UI does: a
    /// login asked for here is refused as busy until
    /// [`Self::end_login_elsewhere`].
    pub fn login_elsewhere(&self) {
        self.service.lock().auth.login_elsewhere();
    }

    /// The login [`Self::login_elsewhere`] started is cancelled.
    pub fn end_login_elsewhere(&self) {
        self.service.lock().auth.end_login_elsewhere();
    }

    /// Signs [`LOGIN_AUTH`] in, as a login finished earlier would have.
    pub fn sign_in_login(&self) {
        self.service.lock().auth.sign_in_login();
    }

    /// Saves `key` for auth profile `auth`, signing it in, or with `None`
    /// deletes its credential, signing it out, as a hand edit of the
    /// credential store does.
    pub fn set_api_key(&self, auth: &str, key: Option<&str>) {
        self.service
            .lock()
            .auth
            .set_key(auth, key.map(str::to_owned));
    }

    /// The API key saved for `auth` now: none for a key that comes from
    /// the environment, or a login.
    pub fn api_key(&self, auth: &str) -> Option<String> {
        self.service.lock().auth.saved_key(auth).map(str::to_owned)
    }

    /// From now on `auth`'s key comes from an environment variable of the
    /// daemon: it is signed in with no key saved, so an export reports it
    /// missing.
    pub fn key_from_env(&self, auth: &str) {
        self.service.lock().auth.key_from_env(auth);
    }

    /// Puts MCP server `identity` under `[mcp.servers]` as `value` with
    /// its secrets, each a `(kind, name, value)`, or removes it when
    /// `None`, as a hand edit of `config.toml` does: a write against the
    /// revision before it is refused.
    pub fn edit_mcp_server(&self, identity: &str, server: Option<(Value, &[McpSecretValue<'_>])>) {
        let server = server.map(|(value, secrets)| {
            let secrets = secrets
                .iter()
                .map(|&(kind, name, secret)| (McpSecretSlot::new(kind, name), secret.to_owned()))
                .collect();
            (value, secrets)
        });
        self.service
            .lock()
            .secrets
            .edit_mcp_server(identity, server);
    }

    /// MCP server `identity` of `[mcp.servers]` now: its value, and its
    /// secrets, each a `(kind, name, value)`.
    pub fn mcp_server(&self, identity: &str) -> Option<(Value, Vec<McpSecretOwned>)> {
        let (value, secrets) = self.service.lock().secrets.mcp_server(identity)?;
        let secrets = secrets
            .into_iter()
            .map(|(slot, secret)| (slot.kind, slot.name, secret))
            .collect();
        Some((value, secrets))
    }

    /// Stores `value` as the secret MCP server `server` reads as `name`, or
    /// deletes it when `None`, as `rho mcp secret` does.
    pub fn store_secret(&self, server: &str, name: &str, value: Option<&str>) {
        self.service
            .lock()
            .secrets
            .store(server, name, value.map(str::to_owned));
    }

    /// Refuses the next `rho/sync/export` that names a stored secret as
    /// stale, as an edit to another server as it was asked does.
    pub fn stale_next_stored_export(&self) {
        self.service.lock().secrets.stale_export = true;
    }

    /// Makes the next `rho/mcp/config/set` with stored secrets fail half
    /// way, as a credential store that stops working does: the secrets it
    /// replaces are gone but from the sync journal, and the servers are as
    /// they were.
    pub fn strand_next_mcp_set(&self) {
        self.service.lock().secrets.strand_set = true;
    }

    /// The value of variable `name` in the environment the latest
    /// `rho/session/new` carried, which rho makes the session's whole
    /// process environment.
    pub fn new_session_var(&self, name: &str) -> Option<String> {
        let state = self.service.lock();
        let (_, value) = state
            .new_session_environment
            .iter()
            .flat_map(ClientEnvironment::iter)
            .find(|(set, _)| *set == name)?;
        Some(value.to_owned())
    }

    /// How many open requests clients have held ([`rho_protocol::SESSION_HOLD`]).
    pub fn session_holds(&self) -> usize {
        self.service.lock().session_holds
    }

    /// The MCP servers `rho/mcp/probe` tested, in order.
    pub fn probes(&self) -> Vec<Probed> {
        self.service.lock().probes.clone()
    }

    /// The secret MCP server `server` reads as `name`, as the daemon
    /// stored it, the way rho does in its credential store: given in answer
    /// to a secret ask, or with `rho/mcp/secret/set`.
    pub fn asked_secret(&self, server: &str, name: &str) -> Option<String> {
        let state = self.service.lock();
        let slot = (server.to_owned(), name.to_owned());
        state.secrets.stored.get(&slot).cloned()
    }

    /// The last value the person gave session `id` as `name`, in answer to
    /// a session secret ask. rho gives it to the session's commands only
    /// until the turn ends; the fake keeps it for tests to read.
    ///
    /// # Panics
    ///
    /// Panics if the daemon has no session `id`.
    pub fn session_secret(&self, id: &str, name: &str) -> Option<String> {
        let state = self.service.lock();
        let session = state.sessions.get(id).expect("the session is open");
        session.secrets.get(name).cloned()
    }

    /// Declines session `id`'s open request as another client would, and
    /// the turn goes on.
    ///
    /// # Panics
    ///
    /// Panics if the session has no open request.
    pub fn decline_elsewhere(&self, id: &str) {
        let mut state = self.service.lock();
        let session = state.sessions.get_mut(id).expect("the session is open");
        let turn = session.turn.as_mut().expect("a turn waits on a request");
        let request = turn.input.take().expect("a request is open");
        let (tool, turn_id) = (turn.tool.clone(), turn.id.clone());
        let declined = rho_protocol::InputAnswer::Decline;
        session.go_on((&request, Resolution::Answered, &declined), &tool, &turn_id);
    }

    /// Has the daemon find rho `version` installed over its program,
    /// waiting for `waiting_for` things to end before it upgrades.
    pub fn replace_program(&self, version: &str, waiting_for: u64) {
        self.service.lock().upgrade = Some(PendingUpgrade {
            version: version.to_owned(),
            waiting_for,
        });
    }

    /// How many times the daemon restarted.
    pub fn restarts(&self) -> usize {
        *self.service.restarted.borrow()
    }

    /// How many times a client asked the daemon to stop.
    pub fn stops(&self) -> usize {
        self.service.lock().stops
    }

    /// How many things `rho/daemon/status` says stopping or restarting
    /// the daemon would cut short.
    pub fn set_in_progress(&self, in_progress: u64) {
        self.service.lock().in_progress = in_progress;
    }

    /// How many other clients `rho/daemon/status` says stopping or
    /// restarting the daemon would disconnect; `None`, as at first, leaves
    /// them out, as a daemon older than rho 3.9 does.
    pub fn set_clients(&self, clients: Option<u64>) {
        self.service.lock().clients = clients;
    }

    /// The state of its service `rho/daemon/status` names; `None`, as at
    /// first, leaves it out, as a daemon older than rho 3.38 does.
    pub fn set_service(&self, service: Option<ServiceState>) {
        self.service.lock().service = service;
    }

    /// Has the daemon answer each hello as another build than the
    /// client's, saying a restart costs `cost`, until it restarts or
    /// stops: then it runs the client's build. Connections open before
    /// heard nothing of it.
    pub fn run_another_build(&self, cost: RestartCost) {
        self.service.lock().skew = Some(cost);
    }

    /// Has the daemon say it runs rho `version` in each hello, from now on.
    pub fn run_version(&self, version: &str) {
        version.clone_into(&mut self.service.lock().version);
    }

    /// Has the daemon refuse each hello as a daemon of an older protocol
    /// would, saying a restart costs `cost`, until the file `replaced`
    /// exists: a fake `rho daemon restart` makes it, as the real one
    /// replaces the daemon with the rho installed. Then it serves hellos
    /// again.
    pub fn speak_older_protocol(&self, cost: RestartCost, replaced: &Path) {
        self.service.lock().older = Some(Older {
            cost,
            replaced: replaced.to_owned(),
        });
    }

    /// Has the daemon refuse each hello from now on as a daemon of a newer
    /// protocol than the client's would, as after rho was updated to a
    /// release rho-ui doesn't speak yet: only a newer client connects.
    pub fn speak_newer_protocol(&self) {
        self.service.lock().newer = true;
    }

    /// Has the daemon close its next `connections` before their hello, as
    /// a client finds a daemon that restarts but isn't listening yet.
    pub fn turn_away(&self, connections: usize) {
        self.service.lock().turn_away = connections;
    }

    /// Has the daemon close connections without saying how it ends, as a
    /// rho from before 3.8 does.
    pub fn say_nothing_of_how_it_ends(&self) {
        self.service.lock().says_how_it_ends = false;
    }

    /// Has the daemon name no session that holds a question, nor say when
    /// one moves, as a rho from before 3.12 does: it gives a question only
    /// to the session that started the asking one, and
    /// [`Self::move_question`] to the person says so in the job list alone.
    pub fn name_no_holders(&self) {
        self.service.lock().holders = Holders::Unnamed;
    }

    /// Stops the daemon, as `rho daemon stop` in a terminal does: every
    /// connection closes, told so. The fake keeps listening, as the next
    /// client to start the daemon would find it.
    pub fn stop(&self) {
        self.service.stop_now();
    }

    /// Ends the daemon for another to take its place, as `rho update`
    /// does once it installed rho at another path: every connection
    /// closes, told so.
    pub fn replace(&self) {
        self.service.end(DaemonEnding::Replace);
    }

    /// Closes every connection without a word, as a daemon that crashed
    /// does; it answers the next one as it did.
    pub fn crash(&self) {
        self.service.crash();
    }

    /// How many connections the daemon has yet to turn away.
    pub fn turning_away(&self) -> usize {
        self.service.lock().turn_away
    }

    /// How many hellos the daemon refused for its protocol.
    pub fn refusals(&self) -> usize {
        self.service.lock().refusals
    }

    /// How many hellos the daemon accepted: one per connection.
    pub fn hellos(&self) -> usize {
        self.service.lock().hellos
    }

    /// How many `rho/session/list_detailed` requests the daemon got, each
    /// page and each refusal one.
    pub fn detailed_lists(&self) -> usize {
        self.service.lock().detailed_lists
    }

    /// The folders each `rho/git/repos` asked for.
    pub fn repo_reads(&self) -> Vec<Vec<String>> {
        self.service.lock().repo_reads.clone()
    }

    /// How many `rho/session/background/list` requests the daemon got, each
    /// refusal one.
    pub fn background_lists(&self) -> usize {
        self.service.lock().background_lists
    }

    /// Tells the clients that follow the jobs that the saved sessions
    /// changed (`rho/session/remote_changed`).
    pub fn say_sessions_changed(&self) {
        self.service.sessions_changed.send_replace(());
    }

    /// Lists `count` saved sessions a page from now on, for a test of what
    /// more than one page does. Rho's own page holds 1,000.
    pub fn page_sessions_by(&self, count: usize) {
        self.service.lock().sessions_page = count;
    }

    /// Has a list's first page name saved sessions `top` of later pages, as
    /// those a client needs to place the others.
    pub fn list_with_top(&self, top: &[&str]) {
        self.service.lock().top = top.iter().map(|&id| id.to_owned()).collect();
    }

    /// Refuses the next `count` lists of the saved sessions, as
    /// [`Script::failed_session_lists`] does the first ones.
    pub fn fail_session_lists(&self, count: usize) {
        self.service.lock().failed_session_lists = count;
    }

    /// How many job lists the daemon answered (`rho/job/list`), followed
    /// or not.
    pub fn job_lists(&self) -> usize {
        self.service.lock().job_lists
    }

    /// Restarts the daemon in place, as rho does by itself once the
    /// upgrade it waits for has nothing to cut short.
    pub fn restart(&self) {
        self.service.restart_now();
    }

    /// Has the daemon restart as the next prompt arrives, before the
    /// prompt's turn starts, so it answers `DaemonStopping`.
    pub fn restart_at_next_prompt(&self) {
        self.service.lock().restart_at_prompt = true;
    }

    /// How many prompts started a turn in session `id`; one sent again
    /// with its key counts once.
    pub fn prompts(&self, id: &str) -> usize {
        self.service
            .lock()
            .sessions
            .get(id)
            .map_or(0, |session| session.prompts)
    }

    /// Whether the daemon has session `id`, saved or loaded.
    pub fn has_session(&self, id: &str) -> bool {
        self.service.lock().sessions.contains_key(id)
    }

    /// How many times clients attached to session `id`.
    pub fn attaches(&self, id: &str) -> usize {
        self.service
            .lock()
            .sessions
            .get(id)
            .map_or(0, |session| session.attaches)
    }

    /// Refuses attaches to session `id` as busy, until
    /// [`Self::take_attaches`].
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn refuse_attaches(&self, id: &UiSessionId) {
        self.service.lock().session_mut(id).refused_attaches = Some(0);
    }

    /// Takes attaches to session `id` again.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn take_attaches(&self, id: &UiSessionId) {
        self.service.lock().session_mut(id).refused_attaches = None;
    }

    /// How many attaches to session `id` the daemon refused since
    /// [`Self::refuse_attaches`].
    pub fn refused_attaches(&self, id: &str) -> usize {
        self.service
            .lock()
            .sessions
            .get(id)
            .and_then(|session| session.refused_attaches)
            .unwrap_or(0)
    }

    /// How many times a client following session `id` again got only the
    /// events after its cursor ([`Replay::Tail`]), not the whole session.
    pub fn tails(&self, id: &str) -> usize {
        self.service
            .lock()
            .sessions
            .get(id)
            .map_or(0, |session| session.tails)
    }

    /// How many times a client following session `id` again got only the
    /// events after its last saved entry, not the whole session.
    pub fn resumes(&self, id: &str) -> usize {
        self.service
            .lock()
            .sessions
            .get(id)
            .map_or(0, |session| session.resumes)
    }

    /// How many clients follow session `id` now, attached or observing:
    /// a detach, or a client that leaves, ends its following.
    pub fn followers(&self, id: &str) -> usize {
        self.service.lock().sessions.get(id).map_or(0, |session| {
            session
                .publishers
                .iter()
                .filter(|publisher| !publisher.is_gone())
                .count()
        })
    }

    /// Whether `rho/session/history` answers, or fails as when the daemon
    /// can't read the session's file.
    pub fn history_pages(&self, pages: HistoryPages) {
        self.service.lock().on_demand.history = pages;
    }

    /// Has session `id` open at its call `call`, with what came before as
    /// older history, however many bytes that leaves in the window.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`, or that has no call `call`: the
    /// test has a bug.
    pub fn open_from(&self, id: &str, call: &str) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(id)
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        let call = ToolCallId::new(call);
        let has_call = (session.history.iter()).any(|sent| history::is_call(sent, &call));
        assert!(has_call, "session {id} has no call {call:?}");
        session.opens_from = Some(call);
    }

    /// The title session `id` has saved, if it has one.
    pub fn title(&self, id: &str) -> Option<String> {
        self.service.lock().sessions.get(id)?.title.clone()
    }

    /// The agent session `id` runs as: the one it was opened as, else
    /// `default`.
    pub fn agent(&self, id: &str) -> Option<String> {
        Some(self.service.lock().sessions.get(id)?.agent.clone())
    }

    /// The workspace session `id` runs in.
    pub fn cwd(&self, id: &str) -> Option<PathBuf> {
        Some(self.service.lock().sessions.get(id)?.cwd.clone())
    }

    /// Lets the deadline pass on session `id`'s open question, as the
    /// daemon does when nobody answered or held it: it answers with the
    /// question's fallback, and the turn goes on with it.
    ///
    /// # Panics
    ///
    /// Panics if the session has no open request with a timeout.
    pub fn expire_input(&self, id: &str) {
        let mut state = self.service.lock();
        let session = state.sessions.get_mut(id).expect("the session is open");
        let turn = session.turn.as_mut().expect("a turn waits on a question");
        let request = turn.input.take().expect("a request is open");
        let (tool, turn_id) = (turn.tool.clone(), turn.id.clone());
        let timeout = request.timeout.clone().expect("the request has a deadline");
        let timed_out = (&request, Resolution::TimedOut, &timeout.answer);
        session.go_on(timed_out, &tool, &turn_id);
    }

    /// Starts the queued clock of session `id`'s open question, as the
    /// daemon does once the requests before it close: it now runs its whole
    /// timeout.
    ///
    /// # Panics
    ///
    /// Panics if the session has no open request with a queued timeout.
    pub fn start_input_clock(&self, id: &str) {
        let mut state = self.service.lock();
        let session = state.sessions.get_mut(id).expect("the session is open");
        let turn = session.turn.as_mut().expect("a turn waits on a question");
        let request = turn.input.as_mut().expect("a request is open");
        let timeout = request
            .timeout
            .as_mut()
            .expect("the request has a deadline");
        assert!(timeout.queued, "the clock starts once, from queued");
        let deadline_ms = service::question_deadline_ms();
        timeout.start(deadline_ms);
        let id = request.id;
        session.publish(SessionEvent::InputTimeoutStarted { id, deadline_ms });
    }

    /// The directories session `id`'s tools reach besides its workspace,
    /// sorted, as rho keeps them.
    pub fn added_dirs(&self, id: &str) -> Option<Vec<PathBuf>> {
        Some(
            self.service
                .lock()
                .sessions
                .get(id)?
                .settings
                .added_dirs
                .clone(),
        )
    }

    /// Saves session `id` in workspace `cwd`, titled `title`, with one
    /// message and its reply: a saved session in a folder of the test's.
    pub fn save_session(&self, id: &str, cwd: &Path, title: &str) {
        self.save_as(id, cwd, title, Vec::new(), |_| {});
    }

    /// [`Self::save_session`], with its folder taken ([`Self::take_folder`])
    /// and a turn under way: no list has it, and no client hears of it at rest
    /// first.
    pub fn save_unlisted_at_work(&self, id: &str, cwd: &Path, title: &str) {
        self.take_folder(id);
        self.save_at_work(id, cwd, title, None);
    }

    /// [`Self::save_session`], as a fork of session `of` with a turn under
    /// way: no list ever has it, and a client can open it.
    pub fn save_fork_at_work(&self, id: &str, of: &str, cwd: &Path, title: &str) {
        self.save_at_work(id, cwd, title, Some(of));
    }

    fn save_at_work(&self, id: &str, cwd: &Path, title: &str, fork_of: Option<&str>) {
        let turn = self.service.lock().next_turn();
        self.save_as(id, cwd, title, Vec::new(), |session| {
            session.fork_of = fork_of.map(str::to_owned);
            session.turn = Some(turn);
            session.state(JobState::Running);
        });
    }

    /// [`Self::save_session`], its message with a picture.
    fn save_session_with_picture(&self, id: &str, cwd: &Path, title: &str) {
        let picture = ContentBlock::Image {
            mime_type: "image/png".to_owned(),
            data: TOOL_IMAGE.to_owned(),
        };
        self.save_as(id, cwd, title, vec![picture], |_| {});
    }

    /// Saves lead `id` as [`Self::save_session`] does, running as
    /// [`crate::LEAD_AGENT`] and working in `projects`, its added
    /// directories, which rho keeps sorted.
    pub fn save_lead(&self, id: &str, cwd: &Path, title: &str, projects: &[PathBuf]) {
        self.save_as(id, cwd, title, Vec::new(), |lead| {
            crate::LEAD_AGENT.clone_into(&mut lead.agent);
            lead.settings.added_dirs = projects.to_vec();
            lead.settings.added_dirs.sort();
        });
    }

    /// [`Self::save_session`], with `attached` to its message and the
    /// session changed by `edit` first.
    fn save_as(
        &self,
        id: &str,
        cwd: &Path,
        title: &str,
        attached: Vec<ContentBlock>,
        edit: impl FnOnce(&mut FakeSession),
    ) {
        let mut state = self.service.lock();
        let date = state.next_date();
        let mut session = FakeSession::new(&cwd.to_string_lossy(), Some(title), date);
        edit(&mut session);
        let mut content = vec![ContentBlock::Text {
            text: title.to_owned(),
        }];
        content.extend(attached);
        session.publish(SessionEvent::UserMessage {
            message: MessageId::new(format!("{id}-u1")),
            content,
            steer: None,
        });
        session.say(&format!("{id}-m1"), "Done.");
        state.sessions.insert(id.to_owned(), session);
    }

    /// Has session `parent` start session `id` through session control, as
    /// rho's `sessions` tool does: saved now in `parent`'s workspace,
    /// titled `title`, and doing what `started` says. The list and its job
    /// name `parent` as the session that started it.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `parent`: the test has a bug.
    pub fn start_session(&self, parent: &str, id: &str, title: &str, started: Started) {
        self.service
            .lock()
            .start_session(Some(parent), id, title, started);
    }

    /// [`Self::start_session`], in a worktree the daemon adds of the
    /// repository `parent` works in, as the `sessions` tool's `new` with
    /// `worktree: true` does. Returns the worktree's directory, where the
    /// session works.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `parent`: the test has a bug.
    pub fn start_session_in_worktree(
        &self,
        parent: &str,
        id: &str,
        title: &str,
        started: Started,
    ) -> PathBuf {
        let mut state = self.service.lock();
        let session = state.start_session(Some(parent), id, title, started);
        let worktree = service::worktree_of(&session.cwd, id);
        session.cwd.clone_from(&worktree.path);
        session.worktree = Some(worktree);
        session.cwd.clone()
    }

    /// Puts a git checkout at `dir`, which the test's disk hasn't, on the
    /// daemon's machine, as on another machine: its git reads say it is
    /// its own project, on `main`, with `origin` at `origin_url`.
    pub fn add_repo(&self, dir: &Path, origin_url: &str) {
        self.add_checkout(dir, dir, git::branch("main"), Some(origin_url));
    }

    /// [`Self::add_repo`], with `head` checked out, of the repository whose
    /// main checkout is `project`, with or without an `origin`; put there
    /// again, as it is now.
    pub fn add_checkout(
        &self,
        dir: &Path,
        project: &Path,
        head: rho_protocol::GitHead,
        origin: Option<&str>,
    ) {
        let mut state = self.service.lock();
        state.repos.retain(|known| known.dir != dir);
        state.repos.push(git::Checkout {
            dir: dir.to_path_buf(),
            project: project.to_path_buf(),
            head,
            origin_url: origin.map(str::to_owned),
        });
    }

    /// Runs `rounds` of [`Script::replay_turns`]' tool calls in session
    /// `id`'s turn, each saved as it ends, as a long turn does.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn work(&self, id: &str, rounds: usize) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(id)
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        for n in 0..rounds {
            tool_calls(session, n);
        }
    }

    /// Ends session `id`'s turn with a batch of `reads` parallel calls, as
    /// rho replays one whose results came apart from their
    /// calls: every call opens, then each result follows without naming its
    /// call, saved as it comes. The turn's cancel stops the last.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn read_in_parallel(&self, id: &str, reads: usize) {
        self.call_in_parallel(id, reads, None);
    }

    /// [`Self::read_in_parallel`] with call `post` a bot's that sent `text`.
    ///
    /// # Panics
    ///
    /// As [`Self::read_in_parallel`].
    pub fn post_in_parallel(&self, id: &str, reads: usize, post: usize, text: &str) {
        self.call_in_parallel(id, reads, Some((post, text)));
    }

    fn call_in_parallel(&self, id: &str, reads: usize, post: Option<(usize, &str)>) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(id)
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        let call = |n: usize| ToolCallId::new(format!("read-{n}"));
        let shown = |n: usize, status| {
            let path = format!("src/part_{n}.rs");
            let header = ToolHeader::call("read_file", Some(path));
            card(status, ToolFamily::FileCommand, header)
        };
        let posts = |n: usize| post.filter(|(at, _)| *at == n).map(|(_, text)| text);
        for n in 0..reads {
            if posts(n).is_some() {
                session.publish(SessionEvent::tool_call(ToolCallUpdate {
                    id: call(n),
                    title: Some("message_channel".to_owned()),
                    kind: Some(ToolKind::Other),
                    status: Some(ToolStatus::InProgress),
                    raw_input: None,
                    content: None,
                    locations: None,
                    display: None,
                }));
                continue;
            }
            session.tool(
                &call(n),
                (&format!("read_file(src/part_{n}.rs)"), ToolKind::Read),
                ToolStatus::InProgress,
                Vec::new(),
                shown(n, ToolStatus::InProgress),
            );
        }
        for n in 0..reads.saturating_sub(1) {
            session.publish(SessionEvent::tool_call(ToolCallUpdate {
                id: call(n),
                title: None,
                kind: None,
                status: Some(ToolStatus::Completed),
                raw_input: posts(n).map(|text| serde_json::json!({ "text": text })),
                content: Some(vec![text(&"let part = whole.split();\n".repeat(40))]),
                locations: None,
                display: (posts(n).is_none()).then(|| shown(n, ToolStatus::Completed).into()),
            }));
            let _ = session.save();
        }
        session.cancelled(&call(reads.saturating_sub(1)));
        session.end_turn(TurnOutcome::Cancelled, JobState::Cancelled);
    }

    /// Prompts session `id` with `prompt` as the session that started it
    /// does through session control: rho gives that session a question its
    /// turn asks ([`rho_protocol::InputRequest::held_by`]).
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`, or it refuses the prompt: the
    /// test has a bug.
    pub fn prompt_from_starter(&self, id: &str, prompt: &str) {
        let params = rho_protocol::SessionPromptParams {
            session: SessionId::new(id),
            content: vec![ContentBlock::Text {
                text: prompt.to_owned(),
            }],
            timeout_ms: None,
            environment: ClientEnvironment::default(),
            grant: None,
            idempotency_key: None,
            author: rho_protocol::PromptAuthor::Person,
        };
        service::start_prompt(&mut self.service.lock(), &params, Prompter::Starter, None)
            .expect("the fake daemon runs the prompt");
    }

    /// Moves the question open in session `id`'s turn to session `held_by`,
    /// or with `None` to the person, as rho does once its holder's turn
    /// ends without answering it: up to the session the holder reports to,
    /// else to the person. The job list says, and from rho 3.12 on the
    /// session's stream too (`InputHolderChanged`); see
    /// [`Self::name_no_holders`].
    ///
    /// # Panics
    ///
    /// If session `id` has no open request, or a daemon before 3.12 is to
    /// move it to another session: the test has a bug.
    pub fn move_question(&self, id: &str, held_by: Option<&str>) {
        let mut state = self.service.lock();
        let names_holders = state.holders == Holders::Named;
        assert!(
            names_holders || held_by.is_none(),
            "rho before 3.12 moves a question only to the person"
        );
        let session = state.sessions.get_mut(id).expect("a session of the test's");
        let request = session.turn.as_mut().and_then(|turn| turn.input.as_mut());
        let request = request.expect("an open request");
        let held_by = held_by.map(SessionId::new);
        request.set_held_by(held_by.clone());
        let id = request.id;
        if names_holders {
            session.publish(SessionEvent::InputHolderChanged { id, held_by });
        }
    }

    /// Gives session `id` a saved choice for the sessions it starts that
    /// the daemon can't read, as one a newer rho saved: the next reset
    /// replay reports its mode as `unknown`.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn save_unreadable_started_choice(&self, id: &UiSessionId) {
        self.save_started_choice(id, StartedChoice::Unreadable);
    }

    /// Gives session `id` a saved choice for the sessions it starts whose
    /// mode the daemon doesn't know, as one a newer rho saved, with the
    /// model `fake/large`: the next reset replay reports its mode as
    /// `unknown`, with the model, and a model change is taken.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn save_unknown_started_mode(&self, id: &UiSessionId) {
        let chosen = StartedSessionDefaults {
            permission_mode: Some(PermissionMode::Unknown),
            runtime: None,
            model: Some(model("large")),
            reasoning: None,
        };
        self.save_started_choice(id, StartedChoice::Chosen(chosen));
    }

    /// Gives session `id` a saved choice for the sessions it starts: on
    /// `runtime`, on its default model. Open followers see it live.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`: the test has a bug.
    pub fn save_started_runtime(&self, id: &UiSessionId, runtime: crate::Runtime) {
        let chosen = StartedSessionDefaults {
            permission_mode: None,
            runtime: Some(runtime.to_wire()),
            model: None,
            reasoning: None,
        };
        self.save_started_choice(id, StartedChoice::Chosen(chosen));
    }

    fn save_started_choice(&self, id: &UiSessionId, choice: StartedChoice) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(id.as_str())
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        session.keep_started(choice);
        state.update_followers(id.as_str());
    }

    /// When session `id`'s last turn ended and a person last saw it since,
    /// as its job says; empty for a session it doesn't have.
    pub fn seen(&self, id: &str) -> rho_protocol::SessionSeen {
        let state = self.service.lock();
        state
            .sessions
            .get(id)
            .map_or_default(|session| session.seen)
    }

    /// How many times clients said a person saw session `id`, Done or not.
    pub fn sights(&self, id: &str) -> usize {
        self.service
            .lock()
            .sessions
            .get(id)
            .map_or(0, |session| session.sights)
    }

    /// The mark session `id` has saved, if it has one.
    pub fn mark(&self, id: &str) -> Option<SessionMark> {
        let mark = self.service.lock().sessions.get(id)?.mark.clone()?;
        SessionMark::from_wire(&mark)
    }

    /// Where session `id` was put among the others, if it was.
    pub fn place(&self, id: &str) -> Option<rho_protocol::Place> {
        self.service.lock().sessions.get(id)?.place.clone()
    }

    /// Pins session `id`, if it is saved, at `place` among the pinned ones, as
    /// the user did before a test.
    pub fn pin_at(&self, id: &str, place: rho_protocol::Place) {
        let mut state = self.service.lock();
        let at = state.mark_time();
        if let Some(session) = state.sessions.get_mut(id) {
            session.remark(Some(rho_protocol::SessionMark::Pinned { at }), Some(place));
        }
    }

    /// Saves `mark` as session `id`'s, stamped with the time, as another
    /// client or the daemon itself does, and tells the session's followers.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`, or doesn't know the mark's kind.
    pub fn set_mark(&self, id: &str, mark: &rho_protocol::NewSessionMark) {
        let mut state = self.service.lock();
        let at = state.mark_time();
        let session = state
            .sessions
            .get_mut(id)
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        let mark = SessionMark::stamp(mark, at).expect("a mark the fake daemon knows");
        session.remark(Some(mark), None);
    }

    /// How many worktrees the daemon has added for new sessions.
    pub fn worktrees(&self) -> usize {
        self.service.lock().worktrees
    }

    /// The value of agent setting `key` now: `None` for one that is unset
    /// or that the fake doesn't have.
    pub fn agent_setting(&self, key: &str) -> Option<SettingValue> {
        self.service.lock().config.value(key)
    }

    /// Sets agent setting `key` to `value` as a hand edit of `config.toml`
    /// does: no client wrote it, so a client's write against the revision
    /// before it is refused, and every client that read the settings hears
    /// of it.
    pub fn edit_agent_setting(&self, key: &str, value: SettingValue) {
        self.service.lock().config.edit(key, value);
    }

    /// Takes agent setting `key` out of `config.toml` as a hand edit does.
    pub fn clear_agent_setting(&self, key: &str) {
        self.service.lock().config.clear(key);
    }

    /// Has `config.toml` not load, for a setting and why, as after a hand
    /// edit rho can't use, or load again: rho goes on with what it had, and
    /// every client that read the settings hears of it.
    pub fn set_config_error(&self, error: Option<(&str, &str)>) {
        self.service.lock().config.set_error(error);
    }

    /// Moves rho's settings' revision with no value changed, as a hand
    /// edit of a key the values don't carry does, such as an agent model's
    /// auth profile: clients hear only the new revision.
    pub fn move_agent_settings_revision(&self) {
        self.service.lock().config.move_revision();
    }

    /// How many times rho's settings were written, whether by a client or by
    /// hand.
    pub fn agent_settings_writes(&self) -> usize {
        self.service.lock().config.writes()
    }

    /// How many times a client read rho's settings.
    pub fn agent_settings_reads(&self) -> usize {
        self.service.lock().config.reads()
    }

    /// Puts entry `key` of `table` as `value`, or removes it when `None`,
    /// as a hand edit of `config.toml` does: a write against the table's
    /// revision before it is refused.
    pub fn edit_config_table(&self, table: ConfigTable, key: &str, value: Option<Value>) {
        self.service
            .lock()
            .config_files
            .edit_table(table, key, value);
    }

    /// Entry `key` of `table` now, if it has it.
    pub fn config_table_entry(&self, table: ConfigTable, key: &str) -> Option<Value> {
        self.service.lock().config_files.entry(table, key)
    }

    /// Makes `config.toml` unreadable, as a hand edit that isn't TOML does:
    /// reading a table fails, saying `why`.
    pub fn break_config_file(&self, why: &str) {
        self.service.lock().config_files.unreadable = Some(why.to_owned());
    }

    /// How many writes of its tables landed, each all its changes at once.
    pub fn config_table_writes(&self) -> usize {
        self.service.lock().config_files.writes
    }

    /// Has an observe of a session at work say what it runs without, as an
    /// attach does and an earlier rho's observe doesn't.
    pub fn tell_observers_of_missing_hooks(&self) {
        self.service.lock().hooks_files.observers = hooks_files::Observers::Told;
    }

    /// Replaces the user's hooks file with `text`, or deletes it when
    /// `None`, as a hand edit does. A hook whose program is under
    /// `/nonexistent/` makes a write of the file fail, until
    /// [`Self::add_hook_programs`].
    pub fn edit_hooks_file(&self, text: Option<&str>) {
        self.service
            .lock()
            .hooks_files
            .edit_user(text.map(str::to_owned));
    }

    /// Puts the programs under `/nonexistent/` in place, so a hooks file
    /// that runs them writes.
    pub fn add_hook_programs(&self) {
        self.service.lock().hooks_files.add_programs();
    }

    /// The user's hooks file now.
    pub fn hooks_file(&self) -> Option<String> {
        self.service.lock().hooks_files.user()
    }

    /// Replaces the hooks file of the project in `workspace` with `text`,
    /// or deletes it when `None`, as a hand edit does.
    pub fn edit_project_hooks_file(&self, workspace: &Path, text: Option<&str>) {
        *self
            .service
            .lock()
            .hooks_files
            .text(Whose::Project(workspace)) = text.map(str::to_owned);
    }

    /// The hooks file of the project in `workspace` now.
    pub fn project_hooks_file(&self, workspace: &Path) -> Option<String> {
        self.service.lock().hooks_files.project(workspace)
    }

    /// Lists `models`, each a `(model, label)` of provider `fake`, as the
    /// models a model setting may take, as a sign-in to another provider
    /// changes them: every client that read them hears of it.
    pub fn set_models(&self, models: &[(&str, &str)]) {
        self.service
            .lock()
            .models
            .send_replace(Arc::new(model_list(models)));
    }

    /// Ends `session`'s oldest running background process by itself, with
    /// exit code `code`, as `sleep` exiting does; the daemon then starts a
    /// turn of its own to tell the model.
    ///
    /// # Panics
    ///
    /// If the session runs no background process: the test has a bug.
    pub fn finish_background(&self, session: &UiSessionId, code: i32) {
        let mut state = self.service.lock();
        let turn = state.next_turn();
        let session = state.session_mut(session);
        let (result, told) = session.end_background(code);
        if session.turn.is_none() {
            session.wake(turn, &result, &told);
        }
    }

    /// Has `session`'s oldest running background process exit with exit
    /// code `code`, as [`Self::finish_background`] does, but starts no
    /// turn, as when the session holds its results: no job changes.
    ///
    /// # Panics
    ///
    /// If the session runs no background process: the test has a bug.
    pub fn finish_background_held(&self, session: &UiSessionId, code: i32) {
        self.service
            .lock()
            .session_mut(session)
            .end_background(code);
    }

    /// Has `session`'s oldest running background process write `text` to
    /// `stream`, as one chunk of its output.
    ///
    /// # Panics
    ///
    /// If the session runs no background process: the test has a bug.
    pub fn write_process(&self, session: &UiSessionId, stream: ProcessStream, text: &str) {
        self.with_running_process(session, |processes, id| {
            processes.write(id, stream, text);
        });
    }

    /// Has `session`'s oldest running background process have run for
    /// `ran` so far, and last written `quiet` ago, its clock standing still
    /// from then on.
    ///
    /// # Panics
    ///
    /// If the session runs no background process: the test has a bug.
    pub fn age_process(&self, session: &UiSessionId, ran: Duration, quiet: Duration) {
        self.with_running_process(session, |processes, id| processes.age(id, ran, quiet));
    }

    /// Runs `act` on `session`'s processes with the ID of its oldest
    /// running one.
    fn with_running_process(
        &self,
        session: &UiSessionId,
        act: impl FnOnce(&mut FakeProcesses, &str),
    ) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(session.as_str())
            .unwrap_or_else(|| panic!("the fake daemon has no session {session}"));
        let id = session
            .background
            .iter()
            .find_map(|work| match &work.item {
                BackgroundItem::Process { id } if work.status.is_running() => Some(id.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("session runs no background process"));
        act(&mut session.processes, &id);
    }

    /// How many `rho/session/processes` requests the daemon got.
    pub fn process_reads(&self) -> usize {
        self.service.lock().process_reads
    }

    /// Runs a turn of the daemon's own in `session` to its end, as rho's
    /// daemon does to deliver work that finished while the session was
    /// idle: the result's card, a read, and the reply `reply`.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`, or it runs a turn: the test
    /// has a bug.
    pub fn deliver(&self, session: &UiSessionId, reply: &str) {
        self.deliver_in(session, reply, ContextFill::Fits);
    }

    /// Sends `session` a plain notice saying `text`, as rho's daemon does
    /// to tell the user something outside the conversation.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`: the test has a bug.
    pub fn notice(&self, session: &UiSessionId, text: &str) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(session.as_str())
            .unwrap_or_else(|| panic!("the fake daemon has no session {session}"));
        session.publish(SessionEvent::Notice {
            text: text.to_owned(),
        });
    }

    /// [`Self::deliver`], but the session's context is full: rho compacts
    /// it automatically before the turn's first boundary delivers the
    /// result's card, so the compaction comes first.
    ///
    /// # Panics
    ///
    /// As [`Self::deliver`].
    pub fn deliver_after_compacting(&self, session: &UiSessionId, reply: &str) {
        self.deliver_in(session, reply, ContextFill::Full);
    }

    fn deliver_in(&self, session: &UiSessionId, reply: &str, context: ContextFill) {
        let mut state = self.service.lock();
        let turn = state.next_turn();
        let session = state
            .sessions
            .get_mut(session.as_str())
            .unwrap_or_else(|| panic!("the fake daemon has no session {session}"));
        assert!(
            session.turn.is_none(),
            "the daemon wakes only an idle session"
        );
        session.deliver(turn, reply, context);
    }

    /// Starts the workflow [`WORKFLOW_NAME`] in `session`, as the
    /// session's background work, with its two agent nodes in the job
    /// list: one queued second in line, and one failed with
    /// [`WORKFLOW_ERROR`].
    ///
    /// # Panics
    ///
    /// If the daemon has no session `session`: the test has a bug.
    pub fn start_workflow(&self, session: &UiSessionId) {
        let mut state = self.service.lock();
        let run = format!("wf-{}", state.extra_jobs.len());
        let parent = state
            .sessions
            .get_mut(session.as_str())
            .unwrap_or_else(|| panic!("the fake daemon has no session {session}"));
        parent.background.push(BackgroundWork {
            item: BackgroundItem::Workflow { run: run.clone() },
            title: WORKFLOW_NAME.to_owned(),
            status: BackgroundStatus::Running,
            exit_code: None,
        });
        parent.report_background();
        let cwd = parent.cwd.clone();
        let job = |id: String, kind, state, parent: String| JobSummary {
            id: JobId::new(id),
            kind,
            state,
            workspace: cwd.clone(),
            parent: Some(JobId::new(parent)),
            parent_address: None,
            started_by_machine: None,
            bot_channel: None,
            grant: None,
            grant_limit: None,
            session: None,
            run: None,
            workflow_run: None,
            result_pending: false,
            created_at: 0,
            updated_at: 0,
            error: None,
            queue: None,
            title: None,
            agent: None,
            engine: None,
            live: None,
            worktree: None,
            worktree_stale: false,
            // Its agent nodes; a drive is no session's child.
            child: (kind == JobKind::Subagent).then(|| ChildInfo::new(ChildRole::WorkflowNode)),
            seen: rho_protocol::SessionSeen::default(),
            prompted_by: None,
            waiting: None,
        };
        let drive = format!("job-{run}");
        let workflow = JobSummary {
            workflow_run: Some(run.clone()),
            ..job(
                drive.clone(),
                JobKind::Workflow,
                JobState::Running,
                format!("job-{session}"),
            )
        };
        let queued = JobSummary {
            run: Some(format!("{run}-a")),
            queue: Some(QueuePlace {
                budget: Budget::AgentConcurrency,
                limit: 10,
                position: 2,
            }),
            ..job(
                format!("{drive}-a"),
                JobKind::Subagent,
                JobState::Queued,
                drive.clone(),
            )
        };
        let failed = JobSummary {
            run: Some(format!("{run}-b")),
            error: Some(WORKFLOW_ERROR.to_owned()),
            ..job(
                format!("{drive}-b"),
                JobKind::Subagent,
                JobState::Failed,
                drive,
            )
        };
        state.extra_jobs.extend([workflow, queued, failed]);
    }

    /// Retries the request the prompt "flaky" left waiting, and answers.
    ///
    /// # Panics
    ///
    /// If `session` runs no turn: the test has a bug.
    pub fn finish_retry(&self, session: &UiSessionId) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(session.as_str())
            .unwrap_or_else(|| panic!("the fake daemon has no session {session}"));
        let turn = session.turn.as_ref().map_or_else(
            || panic!("session runs no turn to retry"),
            |turn| turn.id.clone(),
        );
        session.publish(SessionEvent::ProviderRequest);
        session.plan([PlanStatus::Completed; 3]);
        session.answer(&format!("m-{turn}-2"), "The whole answer");
    }

    /// Every action clients sent `session` with
    /// `rho/session/surface_action`, the refused ones too, oldest first.
    pub fn surface_actions(&self, session: &UiSessionId) -> Vec<SessionSurfaceActionParams> {
        self.service
            .lock()
            .sessions
            .get(session.as_str())
            .map_or_default(|session| session.surface_actions.clone())
    }

    /// Has `session`'s events so far say no time, as an earlier rho's do.
    ///
    /// # Panics
    ///
    /// If the daemon has no such session: the test has a bug.
    pub fn forget_times(&self, session: &UiSessionId) {
        let mut state = self.service.lock();
        for sent in &mut state.session_mut(session).history {
            sent.at = None;
        }
    }

    /// Unloads `session`, as rho's daemon does a while after nothing follows
    /// it: it loads again in a stream of its own, so attaching with a
    /// cursor from before replays all of it.
    ///
    /// # Panics
    ///
    /// If a client still follows it, which keeps rho's loaded.
    pub fn unload(&self, session: &UiSessionId) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(session.as_str())
            .expect("the session to unload exists");
        let followers = session.publishers.iter().filter(|p| !p.is_gone()).count();
        assert_eq!(followers, 0, "a followed session stays loaded");
        session.stream_generation += 1;
        session.reload();
    }

    /// When `session`'s notification card `card`, one of [`CARDS`], went
    /// out live, in Unix milliseconds: a reset replays it to the second.
    pub fn card_time(&self, session: &UiSessionId, card: &str) -> Option<u64> {
        let state = self.service.lock();
        let sent = state
            .sessions
            .get(session.as_str())?
            .history
            .iter()
            .find(|sent| {
                sent.notification
                    .as_ref()
                    .is_some_and(|info| info.id.as_str() == card)
            })?;
        sent.at
    }

    /// Detaches every client of `session` as fallen behind, as rho's
    /// daemon does to one that left too many events unread. Attaching
    /// again replays the session.
    pub fn fall_behind(&self, session: &UiSessionId) {
        let mut state = self.service.lock();
        if let Some(session) = state.sessions.get_mut(session.as_str()) {
            session.fall_behind();
        }
    }

    /// Detaches every client of `session` as [`Self::fall_behind`] does, and
    /// sends the next one that attaches a reset, as rho does once it no
    /// longer holds the entry the client asks to resume after.
    pub fn fall_behind_for_good(&self, session: &UiSessionId) {
        let mut state = self.service.lock();
        if let Some(session) = state.sessions.get_mut(session.as_str()) {
            session.places = Places::Forgotten;
            session.fall_behind();
        }
    }

    /// Has session `id`'s turn wait for a slot in the agent budget, which
    /// lets 10 run at once, `position` in line, as rho queues a session past
    /// the budget, before its turn starts or mid-turn.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`, or it runs no turn: the test has
    /// a bug.
    pub fn queue_session(&self, id: &str, position: u32) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(id)
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        assert!(session.turn.is_some(), "only a turn queues");
        session.queue = Some(QueuePlace {
            budget: Budget::AgentConcurrency,
            limit: 10,
            position,
        });
        session.state(JobState::Queued);
    }

    /// Gives session `id`'s queued turn its slot: it runs.
    ///
    /// # Panics
    ///
    /// If the daemon has no session `id`, or it isn't queued: the test has
    /// a bug.
    pub fn admit_session(&self, id: &str) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(id)
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        assert!(session.queue.is_some(), "{id} isn't queued");
        session.state(JobState::Running);
    }

    /// Titles session `id` `title`, as rho titles a subagent's run once it
    /// names itself: its listing says it from then on, and the call that
    /// started it keeps what it showed then.
    ///
    /// # Panics
    ///
    /// If the fake daemon has no session `id`.
    pub fn retitle(&self, id: &str, title: &str) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(id)
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        session.title = Some(title.to_owned());
        session.publish(SessionEvent::TitleChanged {
            title: title.to_owned(),
        });
    }

    /// Takes saved session `id`'s folder away, as with its drive: rho
    /// leaves the session out of its lists, and keeps it and its job.
    pub fn take_folder(&self, id: &str) {
        self.service.lock().folderless.insert(id.to_owned());
    }

    /// Gives back the folder [`Self::take_folder`] took: rho lists the
    /// session again.
    pub fn return_folder(&self, id: &str) {
        self.service.lock().folderless.remove(id);
    }

    /// Stops listing subagent `id`'s run in the job list, as rho does some
    /// time after the run ended.
    ///
    /// # Panics
    ///
    /// If the daemon has no subagent session `id`, or its run goes on: the
    /// test has a bug.
    pub fn unlist_subagent(&self, id: &str) {
        let mut state = self.service.lock();
        let session = state
            .sessions
            .get_mut(id)
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"));
        assert!(
            session.subagent && !session.state.in_progress(),
            "only an ended run is unlisted"
        );
        state.unlisted.insert(id.to_owned());
    }

    /// Ends `session`'s oldest running subagent: its own session answers
    /// and ends its run, which detaches whoever observes it, and the
    /// daemon starts a turn of its own in `session` to tell the model.
    ///
    /// # Panics
    ///
    /// If the session runs no subagent: the test has a bug.
    pub fn finish_subagent(&self, session: &UiSessionId) {
        let mut state = self.service.lock();
        let turn = state.next_turn();
        let parent = state
            .sessions
            .get_mut(session.as_str())
            .unwrap_or_else(|| panic!("the fake daemon has no session {session}"));
        let work = parent
            .background
            .iter_mut()
            .find(|work| {
                work.status == BackgroundStatus::Running
                    && matches!(work.item, BackgroundItem::Subagent { .. })
            })
            .unwrap_or_else(|| panic!("session runs no subagent to finish"));
        work.status = BackgroundStatus::Completed;
        let BackgroundItem::Subagent {
            run,
            session: Some(child),
        } = work.item.clone()
        else {
            panic!("the fake's subagents open their session as they start");
        };
        parent.report_background();
        let result = children::result_card(&run, child.as_str(), &subagent_result());
        if parent.turn.is_none() {
            parent.wake(turn, &result, "The subagent found the parser.");
        } else {
            // The running turn reads it at its next boundary, and answers.
            parent.publish_card(&result);
            parent.say("m-sub-told", "The subagent found the parser.");
        }
        let child = state
            .sessions
            .get_mut(child.as_str())
            .expect("a subagent's session outlives its run");
        child.end_run("sub-m2", "Found the parser.");
    }
}

/// A result rho's daemon delivers to a session as a card.
pub(crate) struct Card {
    title: String,
    text: String,
    tone: CardTone,
    /// What it is about, as a typed notification says.
    about: Option<Box<NotificationInfo>>,
    /// The card as rho's TUI draws it, when it is a notification.
    display: Option<Box<NotificationCard>>,
}

impl Card {
    pub(crate) fn new(title: &str, text: &str, tone: CardTone) -> Self {
        Self {
            title: title.to_owned(),
            text: text.to_owned(),
            tone,
            about: None,
            display: None,
        }
    }

    fn event(&self) -> SessionEvent {
        SessionEvent::Card {
            title: self.title.clone(),
            markdown: self.text.clone(),
            plain: self.text.clone(),
            tone: self.tone,
            display: self.display.clone(),
        }
    }
}

/// How many live events a client may leave unread before it is detached:
/// rho's own daemon allows 4096. A scripted turn publishes under ten, and a
/// replay does not count, so a test that reaches this has stopped reading;
/// the fake then panics, naming the number, since no test expects the
/// detach.
const BACKLOG: usize = 4096;

/// When a session's first event happened, as the fake says: 09:00 UTC on
/// 1 January 2026. A test knows when each event happened
/// ([`event_time`]).
const CLOCK_START_MS: u64 = 1_767_258_000_000;

/// How long after a session's event its next happened: not whole seconds,
/// so the time a reset replays, which keeps the seconds alone, isn't the
/// time the event went out live with.
const EVENT_EVERY_MS: u64 = 1_500;

/// When a reset replays an event of a session ([`FakeSession::replayed`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Replayed {
    /// It is a saved row.
    Always,
    /// Only after the session's last save, as rho saves no row for it.
    Unsaved,
    Never,
}

/// What a reset replays of a session, in parts ([`FakeSession::saved_replay`]).
struct SavedReplay {
    /// The agent and the choice for the sessions it starts, which no saved
    /// transcript holds.
    state: Vec<StreamEvent>,
    /// The saved conversation, then what came since its last save.
    conversation: Vec<StreamEvent>,
    /// The newest save, when no event of `conversation` follows it: it
    /// marks whatever comes after.
    unmarked: Option<EntryId>,
}

/// When a session's event `seq` happened, in Unix milliseconds, as it
/// went out live and as a tail replays it.
fn event_time(seq: u64) -> u64 {
    CLOCK_START_MS + seq * EVENT_EVERY_MS
}

/// The saved entry a session's save after its first `saved` events marks
/// ([`FakeSession::saves`]).
fn saved_entry(saved: usize) -> EntryId {
    EntryId::new(format!("e{saved}"))
}

/// What an event goes out with beside it.
enum Stamp {
    /// Its time, and for a notification card, what the card is about.
    Timed(Option<Box<NotificationInfo>>),
    /// Nothing, as from a rho from before event times.
    Untimed,
    /// The time a real daemon sent it at, and what a card is about, as
    /// [`FakeDaemon::replaying`] replays a recording.
    Recorded(Option<u64>, Option<Box<NotificationInfo>>),
}

const MODELS: [(&str, &str); 3] = [("small", "Small"), ("large", "Large"), ("huge", "Huge")];

fn model(name: &str) -> ModelRef {
    ModelRef {
        provider: "fake".to_owned(),
        model: name.to_owned(),
    }
}

/// A model, `(model, label)`, that offers five reasoning levels, Low to
/// Max, as Claude's largest do. A test lists it with
/// [`FakeDaemon::add_models`].
pub const FIVE_LEVELS: (&str, &str) = ("five-levels", "Five Levels");

/// A model, as [`FIVE_LEVELS`], that offers all seven reasoning levels.
pub const SEVEN_LEVELS: (&str, &str) = ("seven-levels", "Seven Levels");

/// The reasoning levels `model` offers: Low, Medium and High, but on
/// [`FIVE_LEVELS`] and [`SEVEN_LEVELS`].
fn reasoning_levels(model: &ModelRef) -> Vec<ReasoningLevel> {
    use ReasoningLevel::{High, Low, Max, Medium, Minimal, Off, Xhigh};
    match model.model.as_str() {
        name if name == FIVE_LEVELS.0 => vec![Low, Medium, High, Xhigh, Max],
        name if name == SEVEN_LEVELS.0 => vec![Off, Minimal, Low, Medium, High, Xhigh, Max],
        _ => vec![Low, Medium, High],
    }
}

/// `models`, each a `(model, label)` of provider `fake`, as a session and
/// a model setting list them.
fn model_choices(models: &[(&str, &str)]) -> Vec<ModelChoice> {
    models
        .iter()
        .map(|(name, label)| {
            let model = model(name);
            ModelChoice {
                reasoning: Some(reasoning_levels(&model)),
                model,
                label: (*label).to_owned(),
            }
        })
        .collect()
}

/// The models a daemon lists first: none until its user chooses one.
fn first_models(conversation: ConversationModel) -> ModelList {
    match conversation {
        ConversationModel::Chosen => model_list(&MODELS),
        ConversationModel::Unchosen => model_list(&[]),
    }
}

/// `models` as `rho/model/list` answers, with Claude Code's own default,
/// which only an agent that may run on Claude Code offers: the fake's
/// model settings run on rho alone.
fn model_list(models: &[(&str, &str)]) -> ModelList {
    ModelList {
        models: model_choices(models),
        claude_cli: vec![rho_protocol::ClaudeCliModel {
            model: None,
            label: "claude-code/default".to_owned(),
            detail: "Claude Code's own default".to_owned(),
        }],
    }
}

/// A session's settings, as `rho/session/configure` changes them.
#[derive(Clone, Debug)]
struct Settings {
    /// What runs the session's turns: rho's own loop, unless
    /// [`FakeSession::run_on`] put it on an agent's runtime, whose
    /// options [`runtimes::agent_options`] reports.
    engine: AgentRuntime,
    mode: PermissionMode,
    model: ModelRef,
    reasoning: ReasoningLevel,
    fast: bool,
    added_dirs: Vec<PathBuf>,
    /// A recorded session's options, which [`Self::options`] reports in
    /// place of its own ([`FakeDaemon::replaying`]).
    recorded: Option<Box<SessionOptions>>,
    /// Models a refresh of the model lists found since the session
    /// loaded ([`FakeDaemon::release_models`]), after [`MODELS`].
    released: Vec<ModelChoice>,
    /// The prompt templates the session's last read of its command files
    /// found ([`FakeDaemon::write_template`]).
    templates: Vec<String>,
    /// The options its agent opens it with, on an agent's runtime.
    runtime_options: BTreeMap<String, String>,
    /// Whether a turn's prompt reached its agent, which fixes its options.
    agent_started: bool,
}

impl Settings {
    fn new() -> Self {
        Self {
            engine: AgentRuntime::Rho,
            mode: PermissionMode::Auto,
            model: model("small"),
            reasoning: ReasoningLevel::Medium,
            fast: false,
            added_dirs: Vec::new(),
            recorded: None,
            released: Vec::new(),
            templates: Vec::new(),
            runtime_options: BTreeMap::new(),
            agent_started: false,
        }
    }

    /// Adds `path` where it sorts, as rho does: refuses one that is not a
    /// directory, or that the session reaches already.
    fn add_directory(&mut self, path: PathBuf) -> Result<(), RpcError> {
        if !path.is_dir() {
            return Err(not_a_directory(&path));
        }
        match self.added_dirs.binary_search(&path) {
            Ok(_) => Err(RpcError::new(
                ErrorCode::InvalidParams,
                format!("the session already reaches {}", path.display()),
            )),
            Err(ix) => {
                self.added_dirs.insert(ix, path);
                Ok(())
            }
        }
    }

    /// The settings of a session `rho/session/new` opens with `dirs`, as
    /// rho takes them: sorted, a repeat folded in, and one that is not a
    /// directory refused.
    fn opened_with(dirs: Vec<PathBuf>) -> Result<Self, RpcError> {
        if let Some(path) = dirs.iter().find(|path| !path.is_dir()) {
            return Err(not_a_directory(path));
        }
        let mut settings = Self::new();
        settings.added_dirs = dirs;
        settings.added_dirs.sort();
        settings.added_dirs.dedup();
        Ok(settings)
    }

    /// rho's own models, as the session has heard of them.
    fn rho_models(&self) -> Vec<ModelChoice> {
        model_choices(&MODELS)
            .into_iter()
            .chain(self.released.iter().cloned())
            .collect()
    }

    fn options(&self) -> SessionOptions {
        if let Some(recorded) = &self.recorded {
            return SessionOptions::clone(recorded);
        }
        if self.engine != AgentRuntime::Rho {
            return runtimes::agent_options(self);
        }
        SessionOptions {
            model: ModelOptions {
                current: self.model.clone(),
                auth: if self.model.provider == BEDROCK {
                    bedrock::AWS_LOGIN
                } else {
                    KEY_AUTH
                }
                .to_owned(),
                available: self.rho_models(),
            },
            reasoning: Some(ReasoningOptions {
                current: self.reasoning,
                available: reasoning_levels(&self.model),
            }),
            fast_mode: Some(FastModeOptions { enabled: self.fast }),
            permission_mode: PermissionModeOptions {
                current: self.mode,
                available: vec![
                    PermissionMode::Auto,
                    PermissionMode::Plan,
                    PermissionMode::AllowEdits,
                    PermissionMode::Supervised,
                ],
            },
            commands: vec![
                SessionCommand {
                    name: "compact".to_owned(),
                    kind: CommandKind::Slash,
                    description: "Compact".to_owned(),
                    audience: CommandAudience::Everyone,
                    input_hint: Some("[instructions]".to_owned()),
                },
                SessionCommand {
                    name: "handoff".to_owned(),
                    kind: CommandKind::Slash,
                    description: "Start over from a full summary on the current model".to_owned(),
                    audience: CommandAudience::Everyone,
                    input_hint: Some("[focus]".to_owned()),
                },
                SessionCommand {
                    name: format!("mcp:{MCP_DOCS}:{MCP_SEARCH}"),
                    kind: CommandKind::Slash,
                    description: "Search the docs".to_owned(),
                    audience: CommandAudience::Everyone,
                    input_hint: Some("<query>".to_owned()),
                },
                SessionCommand {
                    name: "prompt:review".to_owned(),
                    kind: CommandKind::Slash,
                    description: "Review the change".to_owned(),
                    audience: CommandAudience::Everyone,
                    input_hint: None,
                },
                SessionCommand {
                    name: "pstack".to_owned(),
                    kind: CommandKind::Skill,
                    description: "Route engineering work".to_owned(),
                    audience: CommandAudience::Everyone,
                    input_hint: None,
                },
                SessionCommand {
                    name: "prove-it-works".to_owned(),
                    kind: CommandKind::Skill,
                    description: "Verify through the real path".to_owned(),
                    audience: CommandAudience::Everyone,
                    input_hint: None,
                },
                SessionCommand {
                    name: format!("agent:{SUBAGENT_AGENT}"),
                    kind: CommandKind::Slash,
                    description: "Run the worker agent as a child session".to_owned(),
                    audience: CommandAudience::Orchestration,
                    input_hint: Some("<task>".to_owned()),
                },
            ]
            .into_iter()
            .chain(commands::template_commands(&self.templates))
            .collect(),
            added_dirs: self.added_dirs.clone(),
        }
    }
}

/// rho's refusal of `path` as a directory a session reaches.
fn not_a_directory(path: &Path) -> RpcError {
    RpcError::new(
        ErrorCode::InvalidParams,
        format!("{} is not a directory", path.display()),
    )
}

/// Who prompts a session's turn: rho gives the session that started it
/// the questions of a turn it prompted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Prompter {
    /// A person, through a client.
    Person,
    /// The session that started it, through session control.
    Starter,
}

/// The turn a session runs.
#[derive(Debug)]
struct Turn {
    /// Counts the daemon's turns, so it also names the turn's one request.
    number: u64,
    id: TurnId,
    tool: ToolCallId,
    /// The approval it waits on, if it asked.
    input: Option<InputRequest>,
    /// Steers it accepted and has not read.
    queued: Vec<SteerId>,
    /// Those of [`Self::queued`] the provider took, which can't be
    /// withdrawn.
    delivered: Vec<SteerId>,
    began: Instant,
    /// How long it had run by then: [`FakeDaemon::ran_for`].
    ran: Duration,
}

impl Turn {
    /// How long the turn has run, as the daemon reports it: it grows from
    /// one answer to the next.
    fn elapsed_ms(&self) -> u64 {
        u64::try_from((self.ran + self.began.elapsed()).as_millis()).unwrap_or(u64::MAX)
    }
}

/// Which secret asks a session's opener shows, as its setup says.
#[derive(Clone, Copy, Debug, Default)]
struct SecretAsksShown {
    /// For an MCP server: [`rho_protocol::Ask::Secret`].
    mcp: bool,
    /// For the session's commands: [`rho_protocol::Ask::SessionSecret`].
    session: bool,
}

impl SecretAsksShown {
    fn of(setup: &rho_protocol::SessionSetup) -> Self {
        let shown = rho_protocol::SecretAsks::Shown;
        Self {
            mcp: setup.secret_asks == shown,
            session: setup.session_secret_asks == shown,
        }
    }
}

/// Whether a session still holds the places in it that clients ask to
/// follow after.
#[derive(Debug)]
enum Places {
    Held,
    /// Not the next one asked for, which gets a reset.
    Forgotten,
}

impl Places {
    /// Of what an attach asks to follow after, what the session holds.
    fn known<'a>(
        &mut self,
        after: Option<&'a Cursor>,
        after_entry: Option<&'a EntryId>,
    ) -> (Option<&'a Cursor>, Option<&'a EntryId>) {
        match std::mem::replace(self, Self::Held) {
            Self::Held => (after, after_entry),
            Self::Forgotten => (None, None),
        }
    }
}

/// What a restart did to a session's turn under way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TurnAtRestart {
    /// Nothing: none ran, or a client attached since.
    Kept,
    /// Cut it short. It goes on once a client attaches, and rho lists it as
    /// interrupted until then.
    CutShort,
}

#[derive(Debug)]
struct FakeSession {
    cwd: PathBuf,
    title: Option<String>,
    /// Unix seconds, for the list's order.
    updated_at: u64,
    /// Unix seconds.
    created_at: u64,
    /// When its job's state last changed, in Unix seconds, as rho dates a
    /// job; `None` until it does, when `updated_at` stands in.
    state_changed: Option<u64>,
    /// What `rho/session/mark` saved; a fork starts with none.
    mark: Option<rho_protocol::SessionMark>,
    /// Where the mark, a pin, puts it among the pinned ones, if it says.
    place: Option<rho_protocol::Place>,
    /// Listed by `rho/session/list`: a new session is once it has a prompt
    /// or an added directory.
    saved: bool,
    /// The id of the agent it runs as, which a reset replay starts with.
    agent: String,
    settings: Settings,
    /// Which secret asks its opener shows: rho gives the agent its
    /// `request_secret` tool (before 3.16, `mcp_request_secret`) only
    /// where it does.
    secret_asks: SecretAsksShown,
    /// What the bot asks in its chat, which no turn waits on.
    bot_asks: Vec<(InputRequest, String)>,
    /// The secrets the person gave it, by name, kept past the turn.
    secrets: BTreeMap<String, String>,
    /// What a client chose for the sessions it starts, kept apart from its
    /// own settings.
    started: StartedChoice,
    /// Whose choice this session follows or overrides, if any.
    started_source: Option<rho_protocol::StartedSessionsSource>,
    /// Changes to `started` sent while a turn ran, waiting for its end.
    held_started: Vec<HeldChange>,
    state: JobState,
    /// When its last turn ended and a client said a person saw it since, as
    /// its job says: stamped as rho's are ([`Self::publish_as`],
    /// `rho/session/seen`).
    seen: rho_protocol::SessionSeen,
    /// How many `rho/session/seen` it got.
    sights: usize,
    /// Who is behind its turn, as its job says; `None` until
    /// [`FakeDaemon::set_prompted_by`] says, as a daemon before rho 3.28.
    prompted_by: Option<rho_protocol::PromptedBy>,
    /// Where its turn waits for a slot while queued, as the job list says.
    queue: Option<QueuePlace>,
    /// The worktree of its own the job list says it works in.
    worktree: Option<SessionWorktree>,
    turn: Option<Turn>,
    /// Every event so far, as it was published, which an attach replays:
    /// the `n`th has seq `n`.
    history: Vec<StreamEvent>,
    /// How many of `history`'s events the session's saved transcript
    /// holds: those before the latest turn's end, as rho saves a turn just
    /// before it says the turn ended, or all of them once it reloaded. A
    /// reset replays the turn starts and ends after them alone.
    saved_events: usize,
    /// How each saved turn ended, oldest first.
    past_ends: Vec<past_ends::PastEnd>,
    /// Where each save left `saved_events`, oldest first: the saved
    /// entries it marks in its stream, one per save, as `e{n}`. rho marks
    /// one per saved row; a client can't tell, as it compares none.
    saves: Vec<usize>,
    /// The call a windowed reset starts at, if not where the window's bytes
    /// put it ([`FakeDaemon::open_from`]).
    opens_from: Option<ToolCallId>,
    /// The save the next event published marks: the latest turn's, until
    /// an event marks it.
    mark_next: Option<EntryId>,
    /// The messages rho shows but saves no row for, as a `/compact` turn's
    /// prompt and reply: a reset replays them only before their turn saves.
    unreplayed: Vec<MessageId>,
    publishers: Vec<deferral::Follower>,
    /// How many times clients attached to it.
    attaches: usize,
    /// How many it refused, while it refuses them
    /// ([`FakeDaemon::refuse_attaches`]).
    refused_attaches: Option<usize>,
    /// Whether it trusts its project's hooks: as the request that opened
    /// it, or reopened it after a restart, did; `None` until one does.
    hook_trust: Option<HookTrust>,
    /// The hooks it runs without, as of when it loaded them: as an attach
    /// opened it, or at its last reload.
    missing_hooks: Vec<rho_protocol::methods::MissingHook>,
    at_restart: TurnAtRestart,
    /// How many of those got only the events after their cursor.
    tails: usize,
    /// How many got the events after their last saved entry.
    resumes: usize,
    places: Places,
    /// How many prompts started a turn.
    prompts: usize,
    /// The idempotency key of the prompt that started the latest turn, and
    /// that turn.
    last_prompt: Option<(IdempotencyKey, TurnId)>,
    prompt_receipts: BTreeMap<IdempotencyKey, TurnId>,
    staged: BTreeMap<IdempotencyKey, SteerId>,
    live_seq: u64,
    /// A new stream starts on unload or a scripted change of branch.
    stream_generation: u64,
    /// Background work, as the last background event listed it.
    background: Vec<BackgroundWork>,
    /// The processes of [`Self::background`] started as services, which
    /// the session doesn't wait on.
    services: Vec<String>,
    /// What its background processes wrote.
    processes: FakeProcesses,
    /// Its background work that ended; see `ended.rs`.
    ended: ended::FakeEnded,
    /// Whether a prompt that ends in "busy" was already refused.
    refused_busy: bool,
    /// A subagent's session, which its run writes: observed, and attached
    /// to only once the run ended.
    subagent: bool,
    /// The jobs rho lists for it.
    jobs: children::SessionJobs,
    /// For a fork, the session it forked.
    fork_of: Option<String>,
    /// The session that started it through session control
    /// ([`FakeDaemon::start_session`]).
    parent: Option<String>,
    /// The session of another machine that started it
    /// ([`FakeDaemon::start_from`]).
    parent_address: Option<rho_protocol::SessionAddress>,
    /// The machine that started it for an outside agent there
    /// ([`FakeDaemon::start_for`]).
    started_by_machine: Option<rho_protocol::MachineStarter>,
    /// The owner of a multi-bot conversation, even after a channel rotates.
    bot_id: Option<rho_protocol::BotId>,
    /// The channel it answers in as the bot, by its id.
    bot_channel: Option<String>,
    /// The actions clients sent on its surfaces.
    surface_actions: Vec<SessionSurfaceActionParams>,
    /// Whether its model changes hand off, and how.
    model_handoffs: model_handoff::ModelHandoffs,
    /// Its conversation tree, once a test set one.
    tree: tree::FakeTree,
    /// Its browser, as its latest `browser` event said, once it has one.
    browser: Option<rho_protocol::SessionBrowser>,
    /// The next message it suggests, while it does.
    suggestion: Option<String>,
    /// The messages that wait for its turn to end.
    messages: queue::FakeQueue,
}

impl FakeSession {
    /// Its first user message, which rho lists an untitled session by.
    pub(super) fn first_user_message(&self) -> Option<String> {
        self.history.iter().find_map(|sent| match &sent.event {
            SessionEvent::UserMessage { content, .. } => {
                content.iter().find_map(|block| match block {
                    ContentBlock::Text { text } => Some(text.clone()),
                    _ => None,
                })
            }
            _ => None,
        })
    }

    /// Refuses what rho's daemon does between turns only, of a session it
    /// has loaded: here, one some client follows, but for a subagent's that
    /// its run writes.
    fn between_turns(&self) -> Result<(), RpcError> {
        let is_runs = self.jobs.is_run() && self.turn.is_some();
        if is_runs || !self.publishers.iter().any(|client| !client.is_gone()) {
            return Err(RpcError::new(
                ErrorCode::SessionNotLoaded,
                "the daemon has not loaded the session; attach to it first",
            ));
        }
        if self.turn.is_some() {
            return Err(RpcError::new(
                ErrorCode::SessionBusy,
                "the session is in a turn; ask again once it ends",
            ));
        }
        Ok(())
    }

    /// Detaches every client as fallen behind; attaching again replays the
    /// session.
    fn fall_behind(&mut self) {
        for publisher in self.publishers.drain(..) {
            publisher.close(DetachReason::Lagged);
        }
    }

    fn new(cwd: &str, title: Option<&str>, updated_at: u64) -> Self {
        Self {
            cwd: PathBuf::from(cwd),
            title: title.map(str::to_owned),
            updated_at,
            created_at: updated_at,
            state_changed: None,
            mark: None,
            place: None,
            saved: true,
            agent: "default".to_owned(),
            settings: Settings::new(),
            secret_asks: SecretAsksShown::default(),
            bot_asks: Vec::new(),
            secrets: BTreeMap::new(),
            started: StartedChoice::Chosen(StartedSessionDefaults::default()),
            started_source: None,
            held_started: Vec::new(),
            state: JobState::Idle,
            seen: rho_protocol::SessionSeen::default(),
            sights: 0,
            prompted_by: None,
            queue: None,
            worktree: None,
            turn: None,
            history: Vec::new(),
            saved_events: 0,
            past_ends: Vec::new(),
            saves: Vec::new(),
            mark_next: None,
            unreplayed: Vec::new(),
            publishers: Vec::new(),
            attaches: 0,
            refused_attaches: None,
            hook_trust: None,
            missing_hooks: Vec::new(),
            at_restart: TurnAtRestart::Kept,
            opens_from: None,
            tails: 0,
            resumes: 0,
            places: Places::Held,
            prompts: 0,
            last_prompt: None,
            prompt_receipts: BTreeMap::new(),
            staged: BTreeMap::new(),
            live_seq: 0,
            stream_generation: 0,
            background: Vec::new(),
            services: Vec::new(),
            processes: FakeProcesses::default(),
            ended: ended::FakeEnded::default(),
            refused_busy: false,
            subagent: false,
            jobs: children::SessionJobs::default(),
            fork_of: None,
            parent: None,
            parent_address: None,
            started_by_machine: None,
            bot_id: None,
            bot_channel: None,
            surface_actions: Vec::new(),
            model_handoffs: model_handoff::ModelHandoffs::default(),
            tree: tree::FakeTree::default(),
            browser: None,
            suggestion: None,
            messages: queue::FakeQueue::default(),
        }
    }

    /// A fork of `self`: its conversation, in supervised mode, as
    /// `rho/session/fork` opens one. The tests fork only between turns.
    fn fork(&self, parent: &str) -> Self {
        let mut fork = Self::new(
            &self.cwd.to_string_lossy(),
            self.title.as_deref(),
            self.updated_at,
        );
        fork.history.clone_from(&self.history);
        fork.saves.clone_from(&self.saves);
        fork.past_ends.clone_from(&self.past_ends);
        // rho opens a fork from its file, which marks no turns.
        let _ = fork.save();
        fork.unreplayed.clone_from(&self.unreplayed);
        fork.agent.clone_from(&self.agent);
        fork.started.clone_from(&self.started);
        fork.settings.model = self.settings.model.clone();
        fork.settings.reasoning = self.settings.reasoning;
        fork.settings.mode = PermissionMode::Supervised;
        fork.fork_of = Some(parent.to_owned());
        fork
    }

    /// The session of a subagent in `cwd` whose run, `turn`, is under way
    /// on [`SUBAGENT_TASK`], with [`SUBAGENT_MODEL`].
    fn subagent(cwd: &Path, turn: Turn) -> Self {
        let mut session = Self::new(&cwd.to_string_lossy(), Some(SUBAGENT_TASK), 0);
        session.saved = false;
        session.subagent = true;
        session.jobs = children::SessionJobs::of_a_run();
        SUBAGENT_AGENT.clone_into(&mut session.agent);
        session.settings.model = model("huge");
        session.settings.reasoning = ReasoningLevel::High;
        session.turn = Some(turn);
        session.state(JobState::Running);
        session.publish(user_message("sub-u1", SUBAGENT_TASK));
        session.say("sub-m1", "Reading the parser.");
        session
    }

    /// Follows the session from here, in the daemon's `stream`: the events
    /// after `after`, if it is a place in that stream, or else, after saved
    /// entry `after_entry`, what a reset sends from the event that marks
    /// it, or else what the session holds now; then what it publishes until
    /// the client leaves.
    fn follow(
        &mut self,
        stream: StreamId,
        after: Option<&Cursor>,
        after_entry: Option<&EntryId>,
        (window, deferral): (Option<&ReplayWindow>, Option<ToolOutputDeferral>),
        runtimes: RuntimeMethods,
    ) -> (SessionAttachAnswer, deferral::Follower, Subscription) {
        let thin = |sent| deferral::thinned(sent, deferral.as_ref());
        let (after, after_entry) = self.places.known(after, after_entry);
        let tail = after
            .filter(|after| after.stream == stream && after.seq.0 <= self.live_seq)
            .map(|after| after.seq.0);
        let mut resumed_after = None;
        let mut earlier = None;
        let (replay, mut replayed, unmarked) = if let Some(after) = tail {
            self.tails += 1;
            (
                Replay::Tail,
                self.tail(after).into_iter().map(thin).collect(),
                None,
            )
        } else {
            let SavedReplay {
                mut state,
                conversation,
                unmarked,
            } = self.saved_replay();
            // After the agent, unless the daemon is from before `runtimes`:
            // what runs the session, and its agent's options, which no
            // saved transcript holds.
            for (ix, event) in self.runtime_events(runtimes).into_iter().enumerate() {
                state.insert(1 + ix, StreamEvent::new(Seq(0), event));
            }
            // A window counts what is sent: deferred items as their
            // placeholders.
            let conversation: Vec<StreamEvent> = conversation.into_iter().map(thin).collect();
            let window = window.map(|window| (window, self.opens_from.as_ref()));
            let start = history::saved_start(&conversation, unmarked.as_ref(), after_entry, window);
            let (replay, at) = match start {
                SavedStart::After(entry, at) => {
                    self.resumes += 1;
                    resumed_after = Some(entry);
                    (Replay::Tail, at)
                }
                SavedStart::Reset { at, left_out } => {
                    earlier = left_out;
                    (Replay::Reset, at)
                }
            };
            let mut replayed: Vec<StreamEvent> = state
                .into_iter()
                .chain(conversation.into_iter().skip(at))
                .collect();
            // As the daemon numbers a reset's replay: 0 for all but the last.
            let last = replayed.len().saturating_sub(1);
            for (ix, sent) in replayed.iter_mut().enumerate() {
                sent.seq = Seq(if ix == last { self.live_seq } else { 0 });
            }
            let next = replayed.len();
            (replay, replayed, unmarked.map(|entry| (entry, next)))
        };
        // A replay ends with the session's activity, under the stream's
        // last seq, as rho's does; a subagent's stream sends none.
        let ends_with_activity = matches!(
            replayed.last(),
            Some(StreamEvent {
                event: SessionEvent::Activity { .. },
                ..
            })
        );
        // The browser and the suggestion as they are now, just before the
        // trailing activity, as rho replays them, in a tail too.
        for event in self.standing() {
            let at = replayed.len() - usize::from(ends_with_activity);
            replayed.insert(at, StreamEvent::new(Seq(0), event));
        }
        if !self.subagent && !ends_with_activity {
            let activity = SessionEvent::Activity {
                state: self.activity(),
            };
            replayed.push(StreamEvent::new(Seq(self.live_seq), activity));
        }
        if let Some((entry, next)) = unmarked {
            if let Some(sent) = replayed.get_mut(next) {
                sent.after_entry = Some(entry);
            }
        }
        let response = SessionAttachResponse {
            stream,
            workspace: self.cwd.clone(),
            replay,
            replay_events: u64::try_from(replayed.len()).unwrap_or(u64::MAX),
            state: self.state,
            turn: self.turn.as_ref().map(|turn| turn.id.clone()),
            turn_elapsed_ms: self.turn.as_ref().map(Turn::elapsed_ms),
            inputs: self.inputs(),
            title: self.title.clone(),
            options: self.settings.options(),
            background: self.background.clone(),
        };
        let mut answer =
            SessionAttachAnswer::new(response).with_missing(self.missing_hooks.clone());
        if !self.messages.is_empty() {
            answer = answer.with_queue(self.messages.to_wire());
        }
        if let Some(entry) = resumed_after {
            answer = answer.with_resumed_after(entry);
        }
        if let Some(entry) = earlier {
            answer = answer.with_earlier(entry);
        }
        let (publisher, subscription) = subscription_of(BACKLOG, replayed);
        let follower = deferral::Follower::new(publisher, deferral);
        (answer, follower, subscription)
    }

    /// Its open requests: its turn's, and what the bot asks.
    fn inputs(&self) -> Vec<InputRequest> {
        let of_turn = self.turn.iter().filter_map(|turn| turn.input.as_ref());
        let of_bot = self.bot_asks.iter().map(|(request, _)| request);
        of_turn.chain(of_bot).cloned().collect()
    }

    /// The events after seq `after`, as they were published: the `n`th
    /// event published has seq `n`.
    fn tail(&self, after: u64) -> Vec<StreamEvent> {
        debug_assert_eq!(
            u64::try_from(self.history.len()).ok(),
            Some(self.live_seq),
            "every event published is in the history, in order"
        );
        let skip = usize::try_from(after).expect("a seq the fake published fits in usize");
        self.history[skip..].to_vec()
    }

    /// The whole session, as a reset replays it, after the agent it runs
    /// as and the choice for the sessions it starts, which no saved
    /// transcript holds. It leaves out background events, as rho's saved
    /// transcripts hold none (rho replays them only for a turn in
    /// progress, which the fake doesn't keep apart): the attach response
    /// lists the work as it is now, without work whose result the model
    /// has. Nor do they hold pull requests, which a client asks for,
    /// marks, which the list reports, or changes to the choice for started
    /// sessions. Nor does it mark steers, or name a browser call's tab or
    /// element, as rho's doesn't. Nor do they hold
    /// turn starts or ends, a compaction's start, or provider requests and
    /// retries: rho replays those only after its last save, which leaves
    /// the latest turn's end, until a restart or an unload. Nor, once saved,
    /// does it hold the messages rho saves no row for ([`Self::unreplayed`]).
    /// A saved event keeps its time to the second, as rho's file does, and
    /// the agent and the choice have none.
    ///
    /// Each saved event that follows a save marks it, as rho marks its
    /// saved entries ([`Self::saves`]); a subagent's stream marks none, as
    /// its run saves no transcript rho resumes.
    fn saved_replay(&self) -> SavedReplay {
        let mut saves = self
            .saves
            .iter()
            .copied()
            .filter(|_| !self.subagent)
            .peekable();
        let agent = SessionEvent::Agent {
            id: self.agent.clone(),
        };
        let started = SessionEvent::StartedSessionDefaults(self.started.reported());
        let history = self
            .history
            .iter()
            .enumerate()
            .filter(|(ix, sent)| match self.replayed(sent) {
                Replayed::Always => true,
                // Lost with the daemon that ran the turn.
                Replayed::Unsaved => {
                    *ix >= self.saved_events && self.at_restart == TurnAtRestart::Kept
                }
                Replayed::Never => false,
            })
            .map(|(ix, sent)| {
                let mut sent = sent.clone();
                let mut newest = None;
                while let Some(save) = saves.next_if(|save| *save <= ix) {
                    newest = Some(save);
                }
                sent.after_entry = newest.map(saved_entry);
                if ix < self.saved_events {
                    sent.at = sent.at.map(|at| at / 1000 * 1000);
                }
                match &mut sent.event {
                    SessionEvent::UserMessage { steer, .. } => *steer = None,
                    // rho sends a browser call's tab and element live only.
                    SessionEvent::ToolCall(update) => {
                        if let Some(content) = &mut update.content {
                            content.retain(|item| {
                                !matches!(
                                    item,
                                    ToolContent::Browser { .. } | ToolContent::BrowserElement(_)
                                )
                            });
                        }
                    }
                    _ => {}
                }
                (ix, sent)
            });
        let source = self
            .started_source
            .clone()
            .map(SessionEvent::StartedSessionsSource);
        let state = std::iter::once(agent)
            .chain(source)
            .chain([started])
            .map(|event| StreamEvent::new(Seq(0), event))
            .collect();
        let conversation = past_ends::told(history, &self.past_ends);
        SavedReplay {
            state,
            conversation,
            unmarked: saves.last().map(saved_entry),
        }
    }

    /// When a reset replays `sent`.
    fn replayed(&self, sent: &StreamEvent) -> Replayed {
        match &sent.event {
            SessionEvent::State { .. }
            | SessionEvent::TurnEnded { .. }
            | SessionEvent::Compaction {
                status:
                    CompactionStatus::Started { .. }
                    | CompactionStatus::Failed { .. }
                    | CompactionStatus::Cancelled,
                ..
            }
            | SessionEvent::ProviderRequest
            | SessionEvent::ResponseDiscarded
            | SessionEvent::ProviderRetry { .. } => Replayed::Unsaved,
            SessionEvent::UserMessage { message, .. }
            | SessionEvent::AgentMessageChunk { message, .. }
                if self.unreplayed.contains(message) =>
            {
                Replayed::Unsaved
            }
            // rho saves a handoff once it completes, and replays it once,
            // with its summary.
            SessionEvent::Handoff {
                compaction,
                handoff,
            } if handoff.summary.is_none() || !self.completed(compaction) => Replayed::Unsaved,
            SessionEvent::Background { .. }
            | SessionEvent::Activity { .. }
            | SessionEvent::PullRequests { .. }
            | SessionEvent::StartedSessionDefaults(_)
            | SessionEvent::StartedSessionsSource(_)
            | SessionEvent::Engine { .. }
            | SessionEvent::Browser { .. }
            | SessionEvent::Suggestion { .. }
            | SessionEvent::MarkChanged { .. } => Replayed::Never,
            _ => Replayed::Always,
        }
    }

    /// [`Self::saved_replay`] whole.
    fn transcript(&self) -> Vec<StreamEvent> {
        let SavedReplay {
            mut state,
            conversation,
            ..
        } = self.saved_replay();
        state.extend(conversation);
        state
    }

    /// Loads the session again, as rho's daemon does from its file after a
    /// restart or an unload: at rest, it has saved every turn, and its
    /// replay holds no turn starts or ends at all.
    fn reload(&mut self) {
        self.jobs.unload();
        self.at_restart = if self.turn.is_some() && !self.jobs.is_run() {
            TurnAtRestart::CutShort
        } else {
            TurnAtRestart::Kept
        };
        // The next request to open it says anew.
        self.hook_trust = None;
        // rho's load saves, and marks the next event live.
        self.mark_next = match self.turn {
            None if !self.subagent => self.save(),
            _ => None,
        };
    }

    /// Saves every event so far, as rho saves a turn as it ends or the
    /// session as it loads ([`Self::saves`]).
    /// A save that saved no row, as a `/compact` turn's, names the same
    /// entry as the one before. Returns the newest entry, once there is
    /// one.
    fn save(&mut self) -> Option<EntryId> {
        let since = self.saves.last().copied().unwrap_or(0);
        let rows = self.history[since..]
            .iter()
            .any(|sent| self.replayed(sent) == Replayed::Always);
        self.saved_events = self.history.len();
        if rows {
            self.saves.push(self.saved_events);
        }
        self.saves.last().copied().map(saved_entry)
    }

    /// Saves every event so far, and marks the next event published with
    /// the newest saved entry, as rho marks the first event after a save;
    /// a subagent's stream marks none.
    fn save_and_mark(&mut self) {
        let saved = self.save();
        if !self.subagent {
            self.mark_next = saved;
        }
    }

    /// Saves `mark` in place of the session's own, and `place` if it has one,
    /// and tells its followers if that changed it, as rho does.
    fn remark(
        &mut self,
        mark: Option<rho_protocol::SessionMark>,
        place: Option<rho_protocol::Place>,
    ) {
        let place = place.or_else(|| self.place.clone());
        if self.mark != mark || self.place != place {
            self.mark.clone_from(&mark);
            self.place = place;
            self.publish(SessionEvent::MarkChanged { mark });
        }
    }

    /// Records `event` and sends it to every attached client, with the
    /// time it happened ([`event_time`]).
    fn publish(&mut self, event: SessionEvent) {
        self.publish_as(event, Stamp::Timed(None), None);
    }

    /// Records result `card` and sends it to every attached client, with
    /// what it is about when it says.
    fn publish_card(&mut self, card: &Card) {
        self.publish_as(card.event(), Stamp::Timed(card.about.clone()), None);
    }

    /// Records notification card `card` and sends it to every attached
    /// client, as `sender` does.
    fn notify(&mut self, card: &FakeCard, sender: cards::Sender) {
        let stamp = match sender {
            cards::Sender::Typed => Stamp::Timed(Some(card.info())),
            cards::Sender::Older => Stamp::Untimed,
        };
        self.publish_as(card.event(), stamp, None);
    }

    /// Records `event`, stamped as `stamp` says and, for a user message the
    /// person did not write, with its `origin`, and sends it to every
    /// attached client.
    fn publish_as(&mut self, event: SessionEvent, stamp: Stamp, origin: Option<MessageOrigin>) {
        self.publish_with(event, stamp, origin, None);
    }

    fn publish_with(
        &mut self,
        event: SessionEvent,
        stamp: Stamp,
        origin: Option<MessageOrigin>,
        about: Option<Box<rho_protocol::PromptAbout>>,
    ) {
        if let SessionEvent::State { state, .. } = &event {
            // As rho's daemon does, a session's turn that ends stamps its
            // end, and one that starts or queues clears both times; a
            // subagent's job keeps none.
            if !self.jobs.is_run() && state.in_progress() != self.state.in_progress() {
                self.seen = if state.in_progress() {
                    rho_protocol::SessionSeen::default()
                } else {
                    rho_protocol::SessionSeen::new(Some(service::unix_ms(SystemTime::now())), None)
                };
            }
            if *state != self.state {
                let now = service::unix_ms(SystemTime::now()) / 1000;
                self.state_changed = Some(self.jobs.after_resting(now));
            }
            self.state = *state;
            // Only a queued job has a place in line.
            if *state != JobState::Queued {
                self.queue = None;
            }
        }
        self.live_seq += 1;
        let mut sent = StreamEvent::new(Seq(self.live_seq), event);
        // The first event after a turn's save marks it, as rho's does.
        sent.after_entry = self.mark_next.take();
        sent.origin = origin;
        sent.about = about;
        match stamp {
            Stamp::Timed(notification) => {
                sent.at = Some(event_time(self.live_seq));
                sent.notification = notification;
            }
            Stamp::Recorded(at, notification) => {
                sent.at = at;
                sent.notification = notification;
            }
            Stamp::Untimed => {}
        }
        self.publishers.retain(|publisher| {
            match publisher.try_publish_event(sent.clone()) {
                Ok(()) => true,
                // The client detached or left.
                Err(Published::Gone) => false,
                Err(Published::Lagged) => panic!(
                    "a fake daemon client fell {BACKLOG} events behind at seq {}",
                    self.live_seq
                ),
            }
        });
        self.history.push(sent);
    }

    /// Publishes the job's `state`; one that starts a turn comes after the
    /// session's activity turns active, as rho sends them.
    fn state(&mut self, state: JobState) {
        if state.in_progress() && !self.state.in_progress() {
            self.suggest(None);
            self.publish(SessionEvent::Activity {
                state: SessionActivity::Active,
            });
        }
        let turn = self.turn.as_ref().map(|turn| turn.id.clone());
        self.publish(SessionEvent::State { state, turn });
    }

    /// Its browser and the message it suggests, as their events say them.
    fn standing(&self) -> impl Iterator<Item = SessionEvent> {
        let browser = self.browser.clone().map(|browser| SessionEvent::Browser {
            browser: Box::new(browser),
        });
        let suggestion = self.suggestion.clone();
        let suggestion = suggestion.map(|text| SessionEvent::Suggestion { text: Some(text) });
        browser.into_iter().chain(suggestion)
    }

    fn say(&mut self, message: &str, text: &str) {
        self.publish(SessionEvent::AgentMessageChunk {
            message: MessageId::new(message),
            text: text.to_owned(),
        });
    }

    /// Publishes tool call `id` as a rho 3 daemon does: its title, kind and
    /// status, `content` as the model read it, and `card`, what rho's
    /// terminal UI draws for it.
    fn tool(
        &mut self,
        id: &ToolCallId,
        (title, kind): (&str, ToolKind),
        status: ToolStatus,
        content: Vec<ToolContent>,
        card: ToolCard,
    ) {
        self.publish(SessionEvent::tool_call(ToolCallUpdate {
            id: id.clone(),
            title: Some(title.to_owned()),
            kind: Some(kind),
            status: Some(status),
            raw_input: None,
            content: (!content.is_empty()).then_some(content),
            locations: None,
            display: Some(card.into()),
        }));
    }

    /// Sets the plan of the prompt "flaky", its steps at `statuses`.
    fn plan(&mut self, statuses: [PlanStatus; 3]) {
        let steps = ["Read the parser", "Split it in two", "Run the tests"];
        self.publish(SessionEvent::Plan {
            entries: steps
                .iter()
                .zip(statuses)
                .map(|(step, status)| PlanEntry {
                    content: (*step).to_owned(),
                    status,
                })
                .collect(),
        });
    }

    /// Runs the turn of the prompt "long", one whose context fills: a read,
    /// an automatic compaction, another read, and an answer.
    fn long(&mut self, turn: Turn, echo: SessionEvent) {
        let id = turn.id.clone();
        self.turn = Some(turn);
        self.state(JobState::Running);
        self.publish(echo);
        let read = |session: &mut Self, n: u8| {
            session.tool(
                &ToolCallId::new(format!("r-{id}-{n}")),
                ("read_file(src/lib.rs)", ToolKind::Read),
                ToolStatus::Completed,
                vec![text("fn main() {}")],
                card(
                    ToolStatus::Completed,
                    ToolFamily::FileCommand,
                    ToolHeader::call("read_file", Some("src/lib.rs".to_owned())),
                ),
            );
        };
        read(self, 1);
        self.compacted(&format!("c-{id}"), CompactionTrigger::Automatic);
        read(self, 2);
        self.answer(&format!("m-{id}"), "Read it twice.");
    }

    /// Compaction `id`, started by `trigger`, from [`COMPACTED`]'s before
    /// to its after.
    fn compacted(&mut self, id: &str, trigger: CompactionTrigger) {
        let id = CompactionId::new(id);
        self.publish(SessionEvent::Compaction {
            id: id.clone(),
            status: CompactionStatus::Started {
                trigger: Some(trigger),
            },
        });
        self.publish(SessionEvent::Compaction {
            id,
            status: CompactionStatus::Completed { counts: COMPACTED },
        });
    }

    /// Starts the turn of the prompt "flaky": the provider discards what
    /// it streamed, and the turn waits to retry.
    fn flaky(&mut self, turn: Turn, echo: SessionEvent) {
        let id = turn.id.clone();
        self.turn = Some(turn);
        self.state(JobState::Running);
        self.publish(echo);
        self.plan([
            PlanStatus::Completed,
            PlanStatus::InProgress,
            PlanStatus::Pending,
        ]);
        self.publish(SessionEvent::ProviderRequest);
        self.say(&format!("m-{id}-1"), "Half an ans");
        self.publish(SessionEvent::ResponseDiscarded);
        self.publish(SessionEvent::ProviderRetry {
            reason: RetryReason::RateLimit,
            retry_after_ms: Some(30_000),
        });
    }

    /// Tells clients the session's background work as it is now.
    fn report_background(&mut self) {
        self.processes.sync(&self.background);
        self.ended.record(&self.background);
        self.publish(SessionEvent::Background {
            work: self.background.clone(),
        });
    }

    /// Starts a background process `sleep 30` with ID `id`.
    /// Ends the oldest running background process with exit code `code`,
    /// and says so: the card that tells the model, and what it says.
    ///
    /// # Panics
    ///
    /// If the session runs no background process: the test has a bug.
    fn end_background(&mut self, code: i32) -> (Card, String) {
        let process = self
            .background
            .iter_mut()
            .find(|work| work.status == BackgroundStatus::Running)
            .unwrap_or_else(|| panic!("session runs no background process to finish"));
        process.status = BackgroundStatus::Completed;
        process.exit_code = Some(code);
        let told = format!("`{}` exited with {code}.", process.title);
        let result = Card::new(
            &format!("Completed · {}", process.title),
            &told,
            CardTone::Success,
        );
        self.report_background();
        (result, told)
    }

    fn start_background(&mut self, id: String) {
        self.start_process(id, "sleep 30");
    }

    /// Starts a background process `npm run dev` with ID `id` as a
    /// service, which the session doesn't wait on.
    fn start_service(&mut self, id: String) {
        self.services.push(id.clone());
        self.start_process(id, "npm run dev");
    }

    /// Starts background process `command` with ID `id`.
    fn start_process(&mut self, id: String, command: &str) {
        self.processes.start(&id, command);
        self.background.push(BackgroundWork {
            item: BackgroundItem::Process { id },
            title: command.to_owned(),
            status: BackgroundStatus::Running,
            exit_code: None,
        });
        self.report_background();
    }

    /// Whether the session waits on `item`: all of its work but a service.
    fn awaits(&self, item: &BackgroundItem) -> bool {
        !matches!(item, BackgroundItem::Process { id } if self.services.contains(id))
    }

    /// Whether the session is settled: no turn runs, and no work it waits
    /// on does.
    fn activity(&self) -> SessionActivity {
        let waits = self
            .background
            .iter()
            .any(|work| work.status.is_running() && self.awaits(&work.item));
        if self.turn.is_some() || waits {
            SessionActivity::Active
        } else {
            SessionActivity::Settled
        }
    }

    /// Starts subagent run `run`, [`SUBAGENT_TASK`], writing session `child`.
    fn start_subagent(&mut self, run: String, child: &str) {
        self.background.push(BackgroundWork {
            item: BackgroundItem::Subagent {
                run,
                session: Some(SessionId::new(child)),
            },
            title: SUBAGENT_TASK.to_owned(),
            status: BackgroundStatus::Running,
            exit_code: None,
        });
        self.report_background();
    }

    /// Starts `turn`, one of the daemon's own, as rho's daemon does; its
    /// first boundary delivers the result that woke it as a card, which
    /// the caller sends. Returns the turn's id.
    fn begin_own_turn(&mut self, turn: Turn) -> TurnId {
        // A prompt's key names only the session's latest turn.
        self.last_prompt = None;
        let id = turn.id.clone();
        self.turn = Some(turn);
        self.state(JobState::Running);
        id
    }

    /// Starts `turn`, one of the daemon's own that tells the model `told`
    /// about background work that ended. It runs until a steer ends it.
    fn wake(&mut self, turn: Turn, result: &Card, told: &str) {
        let id = self.begin_own_turn(turn);
        self.publish_card(result);
        self.publish(SessionEvent::ThoughtChunk {
            message: MessageId::new(format!("th-{id}")),
            text: "Reading what ended.".to_owned(),
        });
        self.say(&format!("m-{id}"), told);
    }

    /// Runs `turn`, one of the daemon's own, to its end: its first boundary
    /// delivers a worker's result as a card, then the model reads a file
    /// and answers `reply`.
    fn deliver(&mut self, turn: Turn, reply: &str, context: ContextFill) {
        let result = Card::new(
            "Completed · worker",
            "The worker finished.",
            CardTone::Success,
        );
        let id = self.begin_own_turn(turn);
        // rho compacts a full context before the step's boundary input.
        if context == ContextFill::Full {
            self.compacted(&format!("c-{id}"), CompactionTrigger::Automatic);
        }
        self.publish(result.event());
        let read = card(
            ToolStatus::Completed,
            ToolFamily::FileCommand,
            ToolHeader::call("read_file", Some("notes.md".to_owned())),
        );
        self.tool(
            &ToolCallId::new(format!("read-{id}")),
            ("read_file(notes.md)", ToolKind::Read),
            ToolStatus::Completed,
            vec![text("The worker's notes.")],
            read,
        );
        self.answer(&format!("m-{id}"), reply);
    }

    /// Ends the running turn with `outcome`. The model had the results of
    /// background work that ended, which leaves the list as the turn is
    /// saved, before it ends, as in rho.
    fn end_turn(&mut self, outcome: TurnOutcome, state: JobState) {
        let Some(turn) = self.turn.take() else {
            return;
        };
        self.save_turn(&turn, &outcome);
        let completed = matches!(outcome, TurnOutcome::Answered { .. });
        let listed = self.background.len();
        self.background.retain(|work| work.status.is_running());
        if self.background.len() != listed {
            self.report_background();
        }
        self.publish(SessionEvent::TurnEnded {
            turn: turn.id.clone(),
            outcome,
        });
        self.publish(SessionEvent::State {
            state,
            turn: Some(turn.id),
        });
        self.publish(SessionEvent::Activity {
            state: self.activity(),
        });
        self.apply_held_started();
        self.run_waiting_handoffs();
        if completed {
            self.run_queued();
        } else {
            self.hold_queued();
        }
    }

    /// Reads an image with `read_file`, whose card is text and whose
    /// content carries the image, as a rho 3 daemon's does.
    fn read_image(&mut self, id: &str) {
        let read = card(
            ToolStatus::Completed,
            ToolFamily::FileCommand,
            ToolHeader::call("read_file", Some("plot.png".to_owned())),
        );
        self.tool(
            &ToolCallId::new(id),
            ("read_file(plot.png)", ToolKind::Read),
            ToolStatus::Completed,
            vec![
                text("image/png image (173 bytes)"),
                ToolContent::Image {
                    mime_type: "image/png".to_owned(),
                    data: TOOL_IMAGE.to_owned(),
                },
            ],
            read,
        );
    }

    /// The prompt "paths"'s calls: `read_file` of `src/fold.rs`, as call
    /// `id`, and an edit of `src/transcript.rs`.
    fn read_and_edit(&mut self, id: &str) {
        let read = card(
            ToolStatus::Completed,
            ToolFamily::FileCommand,
            ToolHeader::call("read_file", Some("src/fold.rs".to_owned())),
        )
        .with_facts(vec![ToolFact::Count {
            label: "lines".to_owned(),
            value: 60,
            detail: None,
        }]);
        self.tool(
            &ToolCallId::new(id),
            ("read_file(src/fold.rs)", ToolKind::Read),
            ToolStatus::Completed,
            vec![text("fn main() {}")],
            read,
        );
        let edit = card(
            ToolStatus::Completed,
            ToolFamily::FileDiff,
            ToolHeader::call("edit", Some("src/transcript.rs".to_owned())),
        )
        .with_facts(vec![ToolFact::DiffStat {
            added: 12,
            removed: 3,
            path: None,
        }]);
        self.tool(
            &ToolCallId::new(format!("{id}-edit")),
            ("edit(src/transcript.rs)", ToolKind::Edit),
            ToolStatus::Completed,
            vec![text("Edited src/transcript.rs")],
            edit,
        );
    }

    /// Closes call `id` as a cancel of its turn does: with its status
    /// alone, so it keeps its last card, as rho's daemon sends it.
    fn cancelled(&mut self, id: &ToolCallId) {
        self.publish(SessionEvent::tool_call(ToolCallUpdate {
            id: id.clone(),
            title: None,
            kind: None,
            status: Some(ToolStatus::Cancelled),
            raw_input: None,
            content: None,
            locations: None,
            display: None,
        }));
    }

    /// The prompt "move"'s `apply_patch` call `id`: it moves `src/old.rs`
    /// to `src/new.rs` and edits a line, reported as rho's daemon does, as
    /// the source's deletion, the new file, and the move naming both.
    fn move_file(&mut self, id: &str) {
        let (from, to) = (self.cwd.join("src/old.rs"), self.cwd.join("src/new.rs"));
        let (old, new) = (
            "pub fn greet() {\n    println!(\"hello\");\n}\n",
            "pub fn greet() {\n    println!(\"hello, moved\");\n}\n",
        );
        let moved = card(
            ToolStatus::Completed,
            ToolFamily::FileDiff,
            ToolHeader::call("apply_patch", Some("2 files".to_owned())),
        )
        .with_facts(vec![ToolFact::DiffStat {
            added: 1,
            removed: 1,
            path: None,
        }]);
        self.tool(
            &ToolCallId::new(id),
            ("apply_patch(src/old.rs → src/new.rs)", ToolKind::Edit),
            ToolStatus::Completed,
            vec![
                text("Success. Updated the following files:\nM src/new.rs"),
                ToolContent::Diff {
                    path: from.clone(),
                    old_text: Some(old.to_owned()),
                    new_text: String::new(),
                    deleted: true,
                },
                ToolContent::Diff {
                    path: to.clone(),
                    old_text: None,
                    new_text: new.to_owned(),
                    deleted: false,
                },
                ToolContent::Moved { from, path: to },
            ],
            moved,
        );
    }

    /// Publishes `ui` call `id` in `status`, carrying the `messages` that
    /// show `surface`, as every update of a real daemon's call does.
    fn ui(
        &mut self,
        id: &ToolCallId,
        status: ToolStatus,
        surface: &str,
        messages: Vec<Value>,
        answer: Option<Value>,
    ) {
        let header = ToolHeader::call("ui", Some(surface.to_owned()));
        let mut content = vec![ToolContent::Surface {
            surface: surface.to_owned(),
            messages,
        }];
        if status == ToolStatus::Completed {
            let result = answer.unwrap_or_else(|| json!({"surfaceId": surface}));
            content.insert(0, text(&result.to_string()));
        }
        self.tool(
            id,
            (&format!("ui({surface})"), ToolKind::Other),
            status,
            content,
            card(status, ToolFamily::Form, header),
        );
    }

    /// Finishes the turn as answered with `text`.
    fn answer(&mut self, message: &str, text: &str) {
        self.say(message, text);
        self.answered(text, AnswerStop::EndTurn);
    }

    /// Finishes the turn as answered with `text`, which is ASCII and
    /// streams in [`STREAM_CHUNK`] bytes at a time.
    fn stream_answer(&mut self, message: &str, text: &str) {
        for chunk in text.as_bytes().chunks(STREAM_CHUNK) {
            let chunk = std::str::from_utf8(chunk).expect("a streamed reply is ASCII");
            self.say(message, chunk);
        }
        self.answered(text, AnswerStop::EndTurn);
    }

    /// Ends the turn, whose reply `text` is already said; `stop` is why it
    /// stopped.
    fn answered(&mut self, text: &str, stop: AnswerStop) {
        self.publish(SessionEvent::Usage {
            used_tokens: 2500,
            window_tokens: Some(10_000),
            cost_usd_micros: Some(10_000),
        });
        self.end_turn(
            TurnOutcome::Answered {
                text: text.to_owned(),
                stop,
            },
            JobState::Completed,
        );
    }
}

/// The image the prompt "pictures" reads: a 96x48 PNG, base64.
const TOOL_IMAGE: &str = "iVBORw0KGgoAAAANSUhEUgAAAGAAAAAwCAIAAABhdOiYAAAAdElEQVR42u3aMQ0AIRAAQSCIeQlooUIBYlCAHGS9AkpCQmbbK0gmdx3xqytoX0IACBAgQIAAvVreDVZvp98uY9ogJwYIkAABAgQIECBAgAQIECBAgAABAiRAgAABAgQIECBAAgQI0L2ij+Q2CBAgQIAAvdoPYAgF9XG26YoAAAAASUVORK5CYII=";

fn text(text: &str) -> ToolContent {
    ToolContent::Text {
        text: text.to_owned(),
    }
}

/// The card of a call that is in `status`, headed `header`.
fn card(status: ToolStatus, family: ToolFamily, header: ToolHeader) -> ToolCard {
    let status = match status {
        ToolStatus::Completed => ToolCardStatus::Ok,
        ToolStatus::Failed => ToolCardStatus::Error,
        _ => ToolCardStatus::Running,
    };
    ToolCard::new(status, family, header)
}

/// The card of shell command `command`, which printed `output` once done.
/// The time as the fake daemon's clock says, in Unix seconds.
fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is past 1970")
        .as_secs()
}

fn shell_card(command: &str, status: ToolStatus, output: Option<&str>) -> ToolCard {
    let header = ToolHeader::shell("$", Some(command.to_owned()));
    let mut card = card(status, ToolFamily::FileCommand, header);
    card.push_fact(ToolFact::Timeout { seconds: None });
    if let Some(output) = output {
        card.push_fact(ToolFact::Exit {
            code: 0,
            duration_ms: Some(100),
        });
        card.body = ToolBody::Lines(output.lines().map(str::to_owned).collect());
    }
    card
}

/// What a shell call's content holds for the model: its output, wrapped.
fn shell_output(output: &str) -> ToolContent {
    text(&format!("stdout:\n{output}\n\ntime: 0.1s"))
}

fn user_message(id: &str, text: &str) -> SessionEvent {
    SessionEvent::UserMessage {
        message: MessageId::new(id),
        content: vec![ContentBlock::Text {
            text: text.to_owned(),
        }],
        steer: None,
    }
}

/// How much of a streamed reply one event carries, in bytes: less than a
/// line of [`report`]'s prose, so its lines arrive unfinished.
const STREAM_CHUNK: usize = 53;

/// Whether a session's context fits, or must be compacted before the
/// next model request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContextFill {
    Fits,
    Full,
}

/// The context before and after the prompt "/compact" compacts it.
pub const COMPACTED: CompactionCounts = CompactionCounts {
    previous_messages: 263,
    current_messages: 65,
    previous_tokens: 247_276,
    current_tokens: 54_798,
    cost_usd_micros: None,
};

/// The reply to the prompt "report", 6.4 KiB: sections of a heading, a
/// paragraph, a list, a code block that holds a blank line, and a table.
pub fn report() -> String {
    let sentence = "The walker visits each node once, and reports the ones it could not reach. ";
    let sections: Vec<String> = (0..6)
        .map(|n| {
            format!(
                "## Section {n}\n\n{}\n\n- first of {n}\n- second of {n}\n\n\
                 ```rust\nfn section_{n}() {{\n    let found = walk(&tree);\n\n    report(found);\n}}\n```\n\n\
                 | Node | Reached |\n| --- | --- |\n| `a{n}` | yes |\n| `b{n}` | no |\n\n",
                sentence.repeat(12)
            )
        })
        .collect();
    sections.concat()
}

/// The sessions a fake daemon starts with: "s1", "old", and the
/// `past_sessions` of `script`, each an hour older than the one before.
fn seeded_sessions(script: &Script) -> BTreeMap<String, FakeSession> {
    let mut sessions = BTreeMap::new();
    sessions.insert(
        "s1".to_owned(),
        FakeSession::new("/w/a", Some("first"), 1_767_312_000),
    );
    sessions.insert("old".to_owned(), old_session(script));
    let mut updated = 1_767_225_600;
    for n in 0..script.past_sessions {
        updated -= 3600;
        let title = format!("past {n}");
        sessions.insert(
            format!("past-{n}"),
            FakeSession::new("/w/b", Some(&title), updated),
        );
    }
    sessions
}

/// Session "old", as `script` has it, all of it saved as rho loads it
/// from its file.
fn old_session(script: &Script) -> FakeSession {
    let mut old = FakeSession::new("/w/b", None, 1_767_225_600);
    replay(&mut old, script);
    if script.long_replies == LongReplies::Last {
        old.say("long", &long_paragraph());
    }
    if script.old_cards {
        old.say_cards("old-cards", cards::Sender::Typed);
        old.say("old-cards", "One test fails; the rest is good news.");
    }
    match script.old_outputs {
        OldOutputs::Small => {}
        OldOutputs::Big => deferral::big_outputs(&mut old),
        OldOutputs::Huge => deferral::huge_output(&mut old),
    }
    old.reload();
    old
}

/// Over 4 KiB in one paragraph: rho-ui draws a reply of several blocks in
/// parts, each parsed as a text of its own.
fn long_paragraph() -> String {
    let sentences: Vec<String> = (0..60)
        .map(|n| format!("Sentence {n} of a long reply, which says a good deal about very little, and then says it again."))
        .collect();
    sentences.join(" ")
}

/// The replayed turns of "old", as a saved conversation holds them: rho
/// saves each row as it ends, a message or a tool's result, as an entry
/// of its own, so a window or a page of history can start mid-turn.
fn replay(session: &mut FakeSession, script: &Script) {
    session.say("m0", "replayed");
    for n in 0..script.replay_turns {
        session.publish(user_message(
            &format!("u{n}"),
            &format!("Question {n}: what does this do?"),
        ));
        let _ = session.save();
        session.publish(SessionEvent::ThoughtChunk {
            message: MessageId::new(format!("th{n}")),
            text: format!(
                "**Finding the walker**\n\nThe **tree** walk for {n} is probably in \
                 [src/{n}.rs](https://example.com/walk/{n})."
            ),
        });
        tool_calls(session, n);
        let items: Vec<String> = (0..6)
            .map(|i| format!("- item {i} with `code` and *emphasis*"))
            .collect();
        let answer = if script.long_replies == LongReplies::Answers {
            long_paragraph()
        } else {
            format!(
                "## Answer {n}\n\nThis **function** walks the `tree` and returns a list:\n\n{}\n\n```rust\nfn main() {{\n    println!(\"hi\");\n}}\n```\n",
                items.join("\n")
            )
        };
        session.say(&format!("r{n}"), &answer);
        let _ = session.save();
    }
}

/// Turn `n`'s run of tool calls, as agents make them: a read, a search, a
/// command and an edit, each saved as it ends.
fn tool_calls(session: &mut FakeSession, n: usize) {
    let matches: Vec<String> = (0..60).map(|i| format!("src/{n}.rs:{i}: match")).collect();
    let found = matches.join("\n");
    let read = card(
        ToolStatus::Completed,
        ToolFamily::FileCommand,
        ToolHeader::call("read_file", Some(format!("src/{n}.rs"))),
    )
    .with_facts(vec![ToolFact::Count {
        label: "lines".to_owned(),
        value: 60,
        detail: None,
    }]);
    session.tool(
        &ToolCallId::new(format!("t{n}-0")),
        (&format!("read_file(src/{n}.rs)"), ToolKind::Read),
        ToolStatus::Completed,
        vec![text(&found)],
        read,
    );
    let _ = session.save();
    let search = card(
        ToolStatus::Completed,
        ToolFamily::FileCommand,
        ToolHeader::call("grep", Some(format!("pattern, src/{n}.rs"))),
    )
    .with_facts(vec![ToolFact::Count {
        label: "matches".to_owned(),
        value: 60,
        detail: Some("in 2 files".to_owned()),
    }])
    .with_body(ToolBody::Search {
        pattern: "pattern".to_owned(),
        literal: false,
        case_sensitive: true,
        lines: grep_lines(n),
    });
    session.tool(
        &ToolCallId::new(format!("t{n}-1")),
        (&format!("grep(pattern, src/{n}.rs)"), ToolKind::Search),
        ToolStatus::Completed,
        vec![text(&grep_lines(n).join("\n"))],
        search,
    );
    let _ = session.save();
    // A heredoc, so the command runs over several lines.
    let command = format!("python3 - <<'EOF'\nprint(walk({n}))\nEOF");
    session.tool(
        &ToolCallId::new(format!("t{n}-2")),
        (&command, ToolKind::Execute),
        ToolStatus::Completed,
        vec![shell_output(&found)],
        shell_card(&command, ToolStatus::Completed, Some(&found)),
    );
    let _ = session.save();
    let edited = card(
        ToolStatus::Completed,
        ToolFamily::FileDiff,
        ToolHeader::call("str_replace", Some(format!("src/{n}.rs"))),
    )
    .with_facts(vec![ToolFact::DiffStat {
        added: 2,
        removed: 1,
        path: None,
    }])
    .with_body(ToolBody::Diff(vec![
        DiffRow::new(
            DiffRowKind::Context,
            Some(1),
            "fn walk(tree: &Tree) -> Vec<Node> {",
        ),
        DiffRow::new(DiffRowKind::Removed, Some(2), "    let mut out = vec![];"),
        DiffRow::new(
            DiffRowKind::Added,
            Some(2),
            "    let mut out = Vec::with_capacity(tree.len());",
        ),
        DiffRow::new(DiffRowKind::Added, Some(3), "    out.extend(tree.roots());"),
        DiffRow::new(DiffRowKind::Context, Some(4), "    out"),
        DiffRow::new(DiffRowKind::Context, Some(5), "}"),
    ]));
    session.tool(
        &ToolCallId::new(format!("t{n}-edit")),
        (&format!("str_replace(src/{n}.rs)"), ToolKind::Edit),
        ToolStatus::Completed,
        // The receipt the model read: what changed, then the file. As rho
        // replays it, the changed lines are in the card alone.
        vec![text(&format!(
            "edited src/{n}.rs; replaced 1 occurrence(s)\n\nsrc/{n}.rs\n1:fn walk(tree: &Tree) -> Vec<Node> {{"
        ))],
        edited,
    );
    let _ = session.save();
    // A script, which rho's card shows as code.
    let script = format!("for path in glob(\"src/{n}/*.rs\"):\n    print(read_file(path)[:80])");
    let scripted = card(
        ToolStatus::Completed,
        ToolFamily::Default,
        ToolHeader::call("codemode", Some("2 calls".to_owned())),
    )
    .with_body(ToolBody::Code {
        language: "python".to_owned(),
        window: CodeWindow::Head,
        lines: script.lines().map(str::to_owned).collect(),
    });
    session.tool(
        &ToolCallId::new(format!("t{n}-script")),
        ("codemode", ToolKind::Other),
        ToolStatus::Completed,
        vec![text("fn walk(tree: &Tree) -> Vec<Node> {")],
        scripted,
    );
    let _ = session.save();
}

/// What rho's grep prints for turn `n`'s search, as its card carries it: each
/// file, then `N | text` for each line that matched, then how many.
fn grep_lines(n: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for file in [format!("src/{n}.rs"), format!("src/{n}/walk.rs")] {
        lines.push(file);
        lines.extend(
            (1..=30).map(|line| format!("{line} |     let found = pattern(tree, {line});")),
        );
    }
    lines.extend([String::new(), "60 matches in 2 files".to_owned()]);
    lines
}

/// What clients fetch on demand, history pages and deferred tool output:
/// how the fake answers, and how often it was asked.
#[derive(Debug)]
struct OnDemand {
    /// When `rho/session/tree` answers ([`FakeDaemon::tree_reads`]).
    tree: TreeReads,
    /// Whether `rho/session/history` answers ([`FakeDaemon::history_pages`]).
    history: HistoryPages,
    /// How `rho/session/tool_output` answers ([`FakeDaemon::tool_outputs`]).
    outputs: ToolOutputs,
    /// How many `rho/session/tool_output` requests came.
    output_reads: usize,
}

impl Default for OnDemand {
    fn default() -> Self {
        Self {
            tree: TreeReads::BetweenTurns,
            history: HistoryPages::Served,
            outputs: ToolOutputs::Served,
            output_reads: 0,
        }
    }
}

/// Whether the fake daemon names the session that holds a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Holders {
    /// It names it, and says when a question moves, as rho does from 3.12
    /// on.
    Named,
    /// It says only that the starter holds a question, and a move back to
    /// the person only in the job list, as rho before 3.12 does.
    Unnamed,
}

#[derive(Debug)]
struct State {
    guest: Option<rho_protocol::GuestStatusResponse>,
    exports: export::Exports,
    pending_export: Option<(rho_protocol::SessionExportBeginParams, export::Reply)>,
    delete_gate: Option<(
        tokio::sync::oneshot::Sender<()>,
        tokio::sync::oneshot::Receiver<()>,
    )>,
    sessions: BTreeMap<String, FakeSession>,
    /// The subagents' sessions rho leaves out of its lists, some time after
    /// their run ended.
    unlisted: BTreeSet<String>,
    /// The saved sessions whose folder is gone.
    folderless: BTreeSet<String>,
    /// Whether it serves `rho/session/list_detailed`.
    session_lists: SessionLists,
    /// How many saved sessions a page of a list has.
    sessions_page: usize,
    /// What the first of a list's pages names of the others.
    top: BTreeSet<String>,
    /// How many `rho/session/list_detailed` requests it got, each page and
    /// each refusal one.
    detailed_lists: usize,
    repo_reads: Vec<Vec<String>>,
    background_lists: usize,
    /// How many `rho/session/processes` requests it got.
    process_reads: usize,
    /// Whether it follows its job list for a client that asks.
    job_pushes: JobLists,
    /// How many job lists it answered, followed or not.
    job_lists: usize,
    /// Whether it runs sessions on other runtimes than rho's own loop.
    runtimes: RuntimeMethods,
    /// Whether its machine has agy.
    antigravity: Antigravity,
    /// What it knows of Devin's options, and whether it is rho 3.18.
    devin: DevinOptions,
    /// The mode the latest `rho/session/new` asked for, if it asked.
    asked_mode: Option<PermissionMode>,
    /// Where its machine has Claude Code's adapter.
    claude_adapter: ClaudeAdapter,
    agent_logins: runtime_logins::FakeAgentLogins,
    bedrock: bedrock::FakeBedrock,
    /// Whether it takes a runtime for the sessions a session starts.
    started_runtimes: StartedRuntimes,
    started_inheritance: StartedInheritance,
    /// How many `rho/runtime/list` requests it got, each refusal one.
    runtime_lists: usize,
    path_refreshes: usize,
    /// The runtime the latest `rho/session/new` named, if it named one.
    asked_runtime: Option<AgentRuntime>,
    /// The runtime the subagents it starts run on, if not rho's own loop.
    subagent_engine: Option<AgentRuntime>,
    /// How many of each the daemon has made, for their IDs.
    new_sessions: u64,
    forks: u64,
    /// What a test has it refuse.
    told_to_refuse: runtime_options::Refusals,
    /// How many sessions asked for a new worktree.
    worktrees: usize,
    /// Its worktree directory.
    worktree_dir: worktrees::Directory,
    /// Its machine's triggers.
    triggers: triggers::FakeTriggers,
    /// The machine's bot.
    bot: bot::FakeBot,
    /// The checkouts [`FakeDaemon::add_repo`] put on its machine.
    repos: Vec<git::Checkout>,
    /// How many requests clients held.
    session_holds: usize,
    /// The MCP servers `rho/mcp/probe` tested, in order.
    probes: Vec<Probed>,
    /// The write of an MCP server or its secret to fail, by how many are
    /// made before it.
    mcp_fault: Option<(usize, McpFault)>,
    /// The upgrade `rho/daemon/status` reports.
    upgrade: Option<PendingUpgrade>,
    /// What `rho/daemon/status` says stopping or restarting would cut short.
    in_progress: u64,
    /// The other clients `rho/daemon/status` counts, if it counts them.
    clients: Option<u64>,
    /// The state of its service `rho/daemon/status` names, if it does.
    service: Option<ServiceState>,
    /// While the daemon answers hellos as another build, what it says a
    /// restart costs.
    skew: Option<RestartCost>,
    /// While the daemon refuses hellos as older than its clients.
    older: Option<Older>,
    /// Whether it refuses hellos as newer than its clients.
    newer: bool,
    /// How many `rho/provider/list` requests have yet to fail.
    failed_provider_lists: usize,
    /// How many saved-session lists have yet to fail.
    failed_session_lists: usize,
    /// How many `rho/session/background/list` requests have yet to fail.
    failed_job_reads: usize,
    /// How many of the next connections it closes before their hello, as
    /// a restarting daemon not listening yet looks to a client.
    turn_away: usize,
    /// Whether it says how it ends before it closes a connection
    /// ([`rho_protocol::DaemonFeature::StoppingNotice`]), as rho does from
    /// 3.8 on.
    says_how_it_ends: bool,
    /// Whether it keeps each session's ended background work
    /// (`ended_background`); see `ended.rs`.
    ended_work: ended::EndedWork,
    /// Whether it names the session that holds a question and says when
    /// it moves ([`rho_protocol::DaemonFeature::HeldQuestions`]).
    holders: Holders,
    /// How it ended last, which each connection it closed was told.
    ending: Option<DaemonEnding>,
    /// How many hellos it refused for their protocol.
    refusals: usize,
    /// How many hellos it accepted.
    hellos: usize,
    stops: usize,
    /// The environment the latest `rho/session/new` carried.
    new_session_environment: Option<ClientEnvironment>,
    turns: u64,
    steers: steers::FakeSteers,
    uploads: Option<uploads::Uploads>,
    /// Jobs of runs no session writes, listed after the sessions' own.
    extra_jobs: Vec<JobSummary>,
    /// rho's own settings.
    config: FakeConfig,
    /// The `config.toml` tables.
    config_files: FakeConfigFiles,
    /// The user's hooks file and each project's.
    hooks_files: FakeHooksFiles,
    /// The global instructions, prompt templates and per-model prompts.
    global_files: global_files::FakeGlobalFiles,
    /// Rho's, the user's and the plugins' skills.
    skills: skills::FakeSkills,
    /// The live sync recipients, `[mcp.servers]` and how each was last
    /// seen started, and the sync journal.
    secrets: FakeSecrets,
    /// The models a model setting may take, which every client that read
    /// them follows.
    models: watch::Sender<Arc<ModelList>>,
    /// What `rho/model/refresh` finds and answers.
    model_refresh: models::FakeModelRefresh,
    limits: limits::Limits,
    usage: usage::History,
    auth: FakeAuth,
    pull_requests: FakePullRequests,
    browsers: browser::FakeBrowsers,
    /// Its machine, for host calls.
    host: host::FakeHost,
    reports: FakeReports,
    mcp: FakeMcp,
    /// The answers a test holds; see [`FakeDaemon::hold`].
    answer_holds: Holds,
    /// How history pages and deferred output are answered.
    on_demand: OnDemand,
    configured: FakeConfigured,
    extensions: extensions::FakeExtensions,
    plugins: FakePlugins,
    agents: agents::FakeAgents,
    /// The prompt template files, and how a read of them is answered.
    commands: commands::FakeCommands,
    /// The devices paired with its machine's bridge.
    devices: devices::FakeDevices,
    /// Which machine it is, and what it knows of the others it is linked
    /// with.
    mesh: mesh::FakeMesh,
    /// The settings it shares with them.
    shared: FakeShared,
    /// What it says of its machine's `rho mcp serve`; `None` for a daemon
    /// from before `rho/mcp/get`.
    mcp_serve: Option<rho_protocol::McpGetResponse>,
    /// Restart as the next prompt arrives; see
    /// [`FakeDaemon::restart_at_next_prompt`].
    restart_at_prompt: bool,
    /// The version its hello reports: a recording's
    /// ([`FakeDaemon::replaying`]), else 9.9.9, or [`OLDER_RHO`] for one
    /// without host calls.
    version: String,
}

/// A daemon of an older protocol than its clients', until it is replaced.
#[derive(Debug)]
struct Older {
    /// What its refusals say a restart costs.
    cost: RestartCost,
    /// The file whose appearance replaces it.
    replaced: PathBuf,
}

impl Older {
    fn is_replaced(&self) -> bool {
        self.replaced.exists()
    }
}

/// A protocol older than any rho-ui speaks.
const OLDER_PROTOCOL: ProtocolVersion = ProtocolVersion::new(0, 0);

/// How the daemon answers a new connection's hello.
enum Greeting {
    /// Refused for its protocol, as this mismatch says.
    Refuse(VersionMismatch),
    /// Accepted, as a daemon of this build.
    Serve(BuildId),
}

/// Reads the hello on `stream` and refuses it for `mismatch`, as
/// rho-protocol's own server does a client of another protocol; its server
/// speaks only [`PROTOCOL_VERSION`], so this writes the refusal itself.
/// Counts it in `service`'s refusals.
///
/// A person's frontend declaring `answer`, refused by an older daemon,
/// keeps a connection that serves updating it ([`update::serve_refused`]),
/// as rho 3.11 keeps one, and by a newer one that knows releases.
async fn refuse(stream: impl AsyncRead + AsyncWrite, mismatch: VersionMismatch, service: &Fake) {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut lines = BufReader::new(reader).lines();
    let Ok(Some(hello)) = lines.next_line().await else {
        return;
    };
    service.lock().refusals += 1;
    let hello = serde_json::from_str::<Value>(&hello).unwrap_or(Value::Null);
    let id = hello.get("id").cloned().unwrap_or(Value::Null);
    let params = hello.get("params");
    let answers = params
        .and_then(|params| params.get("capabilities"))
        .and_then(Value::as_array)
        .is_some_and(|capabilities| capabilities.contains(&Value::from("answer")));
    let frontend = params.and_then(|params| params.get("role")) == Some(&Value::from("frontend"));
    let (checks, releases) = {
        let state = service.lock();
        (state.host.check.is_some(), state.host.releases.is_some())
    };
    let older = mismatch.fix == VersionFix::RestartDaemon;
    let serves = (older || releases) && frontend && answers;
    let refusal = VersionRefusal::new(
        mismatch,
        serves.then(|| {
            RefusedConnection::new(true, false)
                .with_update_check(checks)
                .with_release_channels(releases)
        }),
    );
    let data = serde_json::to_value(refusal).expect("a refusal is JSON");
    let error = RpcError::new(ErrorCode::VersionMismatch, mismatch.to_string()).with_data(data);
    let mut answer = json!({ "jsonrpc": "2.0", "id": id, "error": error }).to_string();
    answer.push('\n');
    if writer.write_all(answer.as_bytes()).await.is_ok() && serves {
        update::serve_refused(lines, writer, service).await;
        return;
    }
    let _ = writer.shutdown().await;
}

impl State {
    /// A profile signed in through the daemon: a rho that listed no
    /// models, as one set up afresh, lists them now.
    fn signed_in(&mut self) {
        if self.models.borrow().models.is_empty() {
            self.models.send_replace(Arc::new(model_list(&MODELS)));
        }
    }

    /// Session `id`.
    ///
    /// # Panics
    ///
    /// If the daemon has no such session: the test has a bug.
    fn session_mut(&mut self, id: &UiSessionId) -> &mut FakeSession {
        self.sessions
            .get_mut(id.as_str())
            .unwrap_or_else(|| panic!("the fake daemon has no session {id}"))
    }

    /// Whether a new connection is closed unanswered, counting it off
    /// [`Self::turn_away`].
    fn turned_away(&mut self) -> bool {
        let away = self.turn_away > 0;
        self.turn_away = self.turn_away.saturating_sub(1);
        away
    }

    /// How to answer a new connection's hello: refused while the daemon is
    /// newer than its clients, or older and not yet replaced, else served
    /// as another build or this one.
    fn greet(&mut self) -> Greeting {
        if self.older.as_ref().is_some_and(Older::is_replaced) {
            self.older = None;
        }
        if self.newer {
            let newer = ProtocolVersion::new(PROTOCOL_VERSION.major + 1, 0);
            return Greeting::Refuse(
                VersionMismatch::between(newer, PROTOCOL_VERSION)
                    .expect("another major is never compatible"),
            );
        }
        match (&self.older, self.skew) {
            (Some(older), _) => Greeting::Refuse(VersionMismatch {
                restart: Some(older.cost),
                ..VersionMismatch::between(OLDER_PROTOCOL, PROTOCOL_VERSION)
                    .expect("rho-ui speaks a protocol newer than 0.0")
            }),
            (None, Some(_)) => Greeting::Serve(BuildId::new("another-build")),
            (None, None) => Greeting::Serve(BuildId::of_this_crate()),
        }
    }

    fn new(script: Script) -> Self {
        let bot = bot::FakeBot::new(&script);
        let mut state = Self {
            guest: script.guest.map(host::guest_status),
            exports: script.exports,
            pending_export: None,
            delete_gate: None,
            sessions: seeded_sessions(&script),
            unlisted: BTreeSet::new(),
            folderless: BTreeSet::new(),
            session_lists: script.session_lists,
            sessions_page: 1000,
            top: BTreeSet::new(),
            detailed_lists: 0,
            repo_reads: Vec::new(),
            background_lists: 0,
            process_reads: 0,
            job_pushes: script.jobs,
            job_lists: 0,
            runtimes: script.runtimes,
            antigravity: script.antigravity,
            devin: script.devin,
            asked_mode: None,
            claude_adapter: script.claude_code.adapter(),
            agent_logins: runtime_logins::FakeAgentLogins::default(),
            bedrock: bedrock::FakeBedrock::default(),
            started_runtimes: script.started_runtimes,
            started_inheritance: script.started_inheritance,
            runtime_lists: 0,
            path_refreshes: 0,
            asked_runtime: None,
            subagent_engine: None,
            new_sessions: 0,
            forks: 0,
            told_to_refuse: runtime_options::Refusals::default(),
            worktrees: 0,
            worktree_dir: worktrees::Directory::new(script.worktrees),
            triggers: triggers::FakeTriggers::new(script.triggers),
            bot,
            repos: Vec::new(),
            session_holds: 0,
            probes: Vec::new(),
            mcp_fault: None,
            upgrade: None,
            in_progress: 0,
            clients: None,
            service: None,
            skew: None,
            older: None,
            newer: false,
            turn_away: 0,
            says_how_it_ends: true,
            ended_work: ended::EndedWork::Kept,
            holders: Holders::Named,
            ending: None,
            refusals: 0,
            hellos: 0,
            stops: 0,
            new_session_environment: None,
            turns: 0,
            steers: steers::FakeSteers::default(),
            uploads: None,
            extra_jobs: Vec::new(),
            config: FakeConfig::new(&script),
            failed_provider_lists: script.failed_provider_lists,
            failed_session_lists: script.failed_session_lists,
            failed_job_reads: script.failed_job_reads,
            config_files: FakeConfigFiles::default(),
            hooks_files: FakeHooksFiles::default(),
            global_files: global_files::FakeGlobalFiles::new(&script),
            skills: skills::FakeSkills::new(&script),
            secrets: FakeSecrets::new(script.mcp_config, script.stored_secret_copies),
            models: watch::Sender::new(Arc::new(first_models(script.conversation_model))),
            model_refresh: models::FakeModelRefresh::default(),
            limits: limits::Limits::default(),
            usage: usage::History::default(),
            auth: FakeAuth::new(&script),
            pull_requests: FakePullRequests::new(script.pull_requests),
            browsers: browser::FakeBrowsers::default(),
            host: host::FakeHost::new(&script),
            reports: FakeReports::new(script.reports),
            mcp: FakeMcp::new(&script),
            answer_holds: Holds::default(),
            on_demand: OnDemand::default(),
            configured: FakeConfigured::new(&script),
            extensions: extensions::FakeExtensions::default(),
            plugins: FakePlugins::new(&script),
            agents: agents::FakeAgents::new(&script),
            commands: commands::FakeCommands::new(&script),
            devices: devices::FakeDevices::new(script.devices, script.host),
            mesh: mesh::FakeMesh::new(script.mesh),
            shared: FakeShared::new(script.shared_settings),
            mcp_serve: None,
            restart_at_prompt: false,
            version: script.host.version().to_owned(),
        };
        if script.tui_job == TuiJob::Running {
            state.run_tui_turn();
        }
        state
    }

    /// Adds the session a TUI has open, with its turn under way.
    fn run_tui_turn(&mut self) {
        let mut session = FakeSession::new("/w/a", Some("from the tui"), 1_767_398_400);
        session.turn = Some(self.next_turn());
        session.state(JobState::Running);
        session.publish(user_message("tui-u1", "refactor the parser"));
        session.say("tui-m1", "Reading the parser.");
        self.sessions.insert(TUI_SESSION.to_owned(), session);
    }

    /// The date of a session that saves something now: the time, as a
    /// daemon's clock says, and after every session's date, so sessions
    /// saved within one second keep their order.
    fn next_date(&self) -> u64 {
        let newest = self.sessions.values().map(|session| session.updated_at);
        let now = unix_now();
        newest.max().map_or(now, |newest| now.max(newest + 1))
    }

    /// Whether it keeps the user's order of sessions and bots.
    fn keeps_order(&self) -> bool {
        self.session_lists == SessionLists::Detailed
    }

    /// The time a mark set now is stamped with: the time, as a daemon's
    /// clock says, and no earlier than any session's date, which
    /// [`Self::next_date`] can put past the time. A daemon stamps both on
    /// one clock, so a mark is never older than a save made before it.
    fn mark_time(&self) -> u64 {
        let newest = self.sessions.values().map(|session| session.updated_at);
        newest.fold(unix_now(), u64::max)
    }

    /// The checkouts its git reads answer for that aren't on disk.
    fn known(&self) -> git::Known {
        git::Known {
            worktrees: self
                .sessions
                .values()
                .filter_map(|session| session.worktree.clone())
                .collect(),
            checkouts: self.repos.clone(),
        }
    }

    /// A remote starter has no local parent. Its child opens in s1's
    /// workspace without inheriting s1's choice.
    fn start_session(
        &mut self,
        parent: Option<&str>,
        id: &str,
        title: &str,
        started: Started,
    ) -> &mut FakeSession {
        let date = self.next_date();
        let workspace = parent.unwrap_or("s1");
        let owner = self
            .sessions
            .get(workspace)
            .unwrap_or_else(|| panic!("the fake daemon has no session {workspace}"));
        let mut session = FakeSession::new(&owner.cwd.to_string_lossy(), Some(title), date);
        if let Some(parent) = parent {
            session.parent = Some(parent.to_owned());
            session.started.clone_from(&owner.started);
            if self.started_inheritance == StartedInheritance::Live {
                session.started_source = Some(owner.source_for_child(parent));
            }
        }
        if started == Started::Working {
            session.turn = Some(self.next_turn());
            session.state(JobState::Running);
        }
        session.publish(user_message(&format!("{id}-u1"), title));
        if started == Started::Idle {
            session.say(&format!("{id}-m1"), "Started.");
        }
        self.sessions.insert(id.to_owned(), session);
        self.sessions.get_mut(id).expect("the session just started")
    }

    fn next_turn(&mut self) -> Turn {
        self.turns += 1;
        Turn {
            number: self.turns,
            id: TurnId::new(format!("turn-{}", self.turns)),
            tool: ToolCallId::new(format!("tool-{}", self.turns)),
            input: None,
            queued: Vec::new(),
            delivered: Vec::new(),
            began: Instant::now(),
            ran: Duration::ZERO,
        }
    }

    fn session(&mut self, id: &SessionId) -> Result<&mut FakeSession, RpcError> {
        self.sessions
            .get_mut(id.as_str())
            .ok_or_else(|| RpcError::new(ErrorCode::SessionNotFound, format!("no session {id}")))
    }
}

// Linux alone: macOS and Windows have other rules for a running program.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::{
        io::{Read as _, Write as _},
        process::{Command, Stdio},
    };

    /// Tests put another fake `rho` where the app may still run the last.
    #[test]
    fn a_running_program_is_written_over() {
        let dir = tempfile::tempdir().expect("a folder");
        // Not a script, which is only busy while it starts.
        let program = dir.path().join("cat");
        let copied = Command::new("cp").arg("/bin/cat").arg(&program).status();
        assert!(copied.is_ok_and(|copied| copied.success()), "cp");
        let mut running = Command::new(&program)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the old program runs");

        super::write_program(&program, "#!/bin/sh\necho new\n");

        let next = Command::new(&program).output().expect("the new one runs");
        assert_eq!(next.stdout, b"new\n");
        let mut input = running.stdin.take().expect("its input");
        input.write_all(b"old").expect("the old one still reads");
        drop(input);
        let mut said = String::new();
        let mut output = running.stdout.take().expect("its output");
        output.read_to_string(&mut said).expect("its answer");
        assert_eq!(said, "old");
        assert!(running.wait().expect("it ends").success());
    }
}
