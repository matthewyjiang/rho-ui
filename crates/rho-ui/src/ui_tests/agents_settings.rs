//! Settings → Agents: the agents a machine's rho loads for one project, as
//! `rho/agents/list` lists them, and what the page changes of them
//! (`fake_daemon/agents.rs`).

use rho_ui_core::{
    agent_settings::ModelSelection,
    fake_daemon::{AgentMethods, ClaudeCode, ConversationModel},
    AgentInfo, ReasoningLevel,
};

use super::configured::{retype, reveal, scroll_page, wait_gone, End};
use super::*;

/// Opens Settings → Agents, for `project` if one is given.
fn open_agents(ui: &mut Harness, project: Option<&str>) {
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.smooth_scroll = SmoothScroll::Off;
        settings.apply(cx);
    });
    open_settings(ui);
    open_settings_page(ui, "Agents");
    click_label(ui, "Your agents");
    ui.wait_until("the agents", |window, _, _| {
        is_visible(window, "agent-def-new")
    });
    if let Some(project) = project {
        ui.click("configured-project");
        ui.act(|window, cx| window.input(project, cx));
        ui.act(|window, cx| window.press("enter", cx));
        ui.wait_until("the project's agents", |window, _, _| {
            window.try_find("agent-def-deployer/edit").is_some()
        });
    }
}

/// Agent `id`, as the daemon now lists it for no project.
fn listed(ui: &Harness, id: &str) -> Option<AgentInfo> {
    ui.fake()
        .agents(None)
        .into_iter()
        .find(|agent| agent.id == id)
}

fn fake_model(model: &str) -> ModelSelection {
    ModelSelection::Rho {
        provider: "fake".to_owned(),
        model: model.to_owned(),
    }
}

/// Opens agent `id`'s model picker, and clicks its row `choice` once
/// listed: a model's name, or `default` for the row that clears it. The
/// picker offers what rho takes: the clearing row unless the agent needs
/// a model of its own, and Claude Code's models only where it may run on
/// them.
fn pick(ui: &mut Harness, id: &str, choice: &str, shot: Option<&str>) {
    let picker: &'static str = format!("agent-def-{id}/model").leak();
    reveal(ui, picker);
    ui.click(picker);
    let row = match choice {
        "default" => "model-started-default".to_owned(),
        model => format!("model-{model}"),
    };
    ui.wait_until(&format!("{choice} listed"), |window, _, _| {
        is_visible(window, row.clone())
    });
    let agent = listed(ui, id).expect("a listed agent");
    ui.act(|window, _| {
        let listed = |row: &'static str| window.try_find(row).is_some();
        assert_eq!(
            (
                listed("model-started-default"),
                listed("model-claude-code/default")
            ),
            (!agent.requires_own_model, agent.accepts_claude_cli),
            "{id}'s choices"
        );
    });
    if let Some(shot) = shot {
        // Past the menu's entrance.
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.shot(shot);
    }
    ui.act(|window, cx| window.click(row, cx));
}

/// Whether agent `id`'s picker shows `label`.
fn shows(id: &str, label: &'static str) -> impl Fn(&Window, &App, &RhoApp) -> bool {
    let picker = format!("agent-def-{id}/model");
    move |window, _, _| {
        window
            .try_find(picker.clone())
            .is_some_and(|picker| picker.label().is_some_and(|said| said.ends_with(label)))
    }
}

/// The page groups the agents as `/agents` does, the project's first.
/// An internal agent's picker saves its model at once, keeps the
/// override's reasoning level, and clears it to the conversation's
/// model; one that needs a model of its own offers no clearing, and
/// Claude Code's models where it may run on them.
#[test]
fn agents_list_by_section_and_an_override_saves_at_once() {
    let daemon = FakeDaemon::start(Script::default());
    daemon.set_agent_override(
        "compaction",
        fake_model("small"),
        Some(ReasoningLevel::High),
    );
    let target = daemon.target();
    let mut ui = Harness::open(
        "agents-settings",
        target,
        Some(daemon),
        Projects::of(["/w/a"]),
    );
    open_agents(&mut ui, Some("/w/a"));
    ui.shot("agents");
    // The project's file, then the user's, then a shared one.
    ui.act(|window, _| {
        let top = |id: &'static str| window.find(id).bounds().origin.y;
        let tops = [
            top("agent-def-deployer/edit"),
            top("agent-def-reviewer/edit"),
            top("agent-def-researcher/view"),
        ];
        assert!(tops.is_sorted(), "sections in /agents' order: {tops:?}");
    });
    scroll_page(&mut ui, End::Bottom);
    ui.shot("agents-end");

    ui.wait_until("compaction's override", shows("compaction", "Small"));
    pick(&mut ui, "compaction", "fake/large", Some("agents-model"));
    // The pick shows while it saves, not the override it replaces.
    ui.act(|window, _| {
        let picker = window.find("agent-def-compaction/model");
        assert_eq!(
            picker.label(),
            Some("compaction model: Large"),
            "the pick, while it saves"
        );
    });
    ui.wait_until("Large picked", shows("compaction", "Large"));
    // It opens on what is set, which Enter keeps.
    ui.click("agent-def-compaction/model");
    ui.settle();
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    ui.act(|window, _| {
        let picker = window.find("agent-def-compaction/model");
        assert_eq!(picker.label(), Some("compaction model: Large"));
    });
    ui.wait_for_daemon("the override saved", |fake| {
        fake.agents(None)
            .iter()
            .find(|agent| agent.id == "compaction")
            .and_then(|agent| agent.model_override.clone())
            .is_some_and(|set| {
                set.model == fake_model("large")
                    && set.reasoning.and_then(ReasoningLevel::from_wire)
                        == Some(ReasoningLevel::High)
            })
    });

    pick(&mut ui, "compaction", "default", None);
    ui.wait_until("cleared", shows("compaction", "Conversation model"));
    ui.wait_for_daemon("the override cleared", |fake| {
        fake.agents(None)
            .iter()
            .any(|agent| agent.id == "compaction" && agent.model_override.is_none())
    });

    pick(&mut ui, "advisor", "fake/small", None);
    ui.wait_for_daemon("the advisor's model", |fake| {
        fake.agents(None).iter().any(|agent| {
            agent.id == "advisor"
                && agent.model_override.as_ref().map(|set| &set.model) == Some(&fake_model("small"))
        })
    });
}

/// One of the user's agent files opens as text: rho's refusal of text
/// that defines no valid agent shows in the dialog and writes nothing,
/// and the fixed text saves. Delete… deletes the file once the user
/// confirms, and the built-in agent it shadowed shows in its place, saying
/// so. Another's file opens read-only.
#[test]
fn an_agent_file_is_edited_as_text_and_deleted() {
    let mut ui = Harness::start("agents-settings-file", Script::default());
    open_agents(&mut ui, None);
    let before = ui.fake().agent_text("reviewer", None).expect("a file");

    reveal(&mut ui, "agent-def-reviewer/edit");
    ui.click("agent-def-reviewer/edit");
    ui.wait_until("the file's text", |window, _, _| {
        window.find("agent-def-file-save").disabled() != Some(true)
    });
    let broken = before.replace("description: Reviews a diff for bugs.\n", "");
    retype(&mut ui, "agent-def-file-text", &broken);
    ui.click("agent-def-file-save");
    ui.wait_until("why rho refused it", |window, _, _| {
        is_visible(window, "agent-def-file-said")
    });
    shot_dialog(&mut ui, "Save", "agents-file-refused");
    assert_eq!(ui.fake().agent_text("reviewer", None), Some(before.clone()));

    let fixed = before.replace("bugs", "races");
    retype(&mut ui, "agent-def-file-text", &fixed);
    ui.click("agent-def-file-save");
    wait_gone(&mut ui, "agent-def-file");
    assert_eq!(ui.fake().agent_text("reviewer", None), Some(fixed));

    reveal(&mut ui, "agent-def-researcher/view");
    ui.click("agent-def-researcher/view");
    ui.wait_until("the shared file's text", |window, _, _| {
        window.try_find("agent-def-file-said").is_none()
            && is_visible(window, "agent-def-file-text")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("agents-file-view");
    ui.act(|window, _| {
        assert!(
            window.try_find("agent-def-file-save").is_none(),
            "a shared agent's file has no Save"
        );
    });
    ui.act(|window, cx| window.press("escape", cx));
    wait_gone(&mut ui, "agent-def-file");

    reveal(&mut ui, "agent-def-reviewer/menu");
    ui.click("agent-def-reviewer/menu");
    click_label(&mut ui, "Delete…");
    shot_dialog(&mut ui, "Delete", "agents-delete");
    click_label(&mut ui, "Delete");
    ui.wait_until("the file's row gone", |window, _, _| {
        window.try_find("agent-def-reviewer/edit").is_none()
    });
    reveal(&mut ui, "agent-def-reviewer/view");
    ui.act(|window, _| {
        let note = window.find("agent-def-reviewer/details-shown-0");
        assert_eq!(
            note.label(),
            Some("The built-in agent of this name applies now."),
            "the built-in reviewer in its place says so"
        );
    });
    assert_eq!(
        listed(&ui, "reviewer").map(|agent| agent.origin),
        Some(rho_ui_core::AgentOrigin::BuiltIn),
        "the file is deleted"
    );
}

/// What New agent… sends.
const CREATE: &str = "/agents create";

/// New agent… closes Settings and starts a session in the project shown
/// whose first message is `/agents create`, which rho runs as the guided
/// creator.
#[test]
fn new_agent_starts_the_creator_in_the_project() {
    let daemon = FakeDaemon::start(Script::default());
    let target = daemon.target();
    let mut ui = Harness::open(
        "agents-settings-new",
        target,
        Some(daemon),
        Projects::of(["/w/a"]),
    );
    open_agents(&mut ui, Some("/w/a"));
    ui.click("agent-def-new");
    ui.wait_until("the creator's session", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let session = view.read(cx).session();
            matches!(session.entries().first(), Some(Entry::User(user)) if user.text() == CREATE)
        })
    });
    let session = ui.session().id().clone();
    assert_eq!(ui.fake().cwd(session.as_str()), Some(PathBuf::from("/w/a")));
    wait_gone(&mut ui, "settings-view");
}

/// `/agents create` is rho's own command: where new sessions start on an
/// agent, as rho has no model, it never goes to that agent, but waits in a
/// draft on rho, whose setup offers the providers alone.
#[test]
fn new_agent_never_starts_on_a_remembered_agent() {
    let daemon = FakeDaemon::start(Script {
        conversation_model: ConversationModel::Unchosen,
        claude_code: ClaudeCode::Installed,
        ..Script::default()
    });
    let target = daemon.target();
    let state = StateDb::in_memory();
    state.set(Key::SetupAgents, "local\tclaude-code");
    let machines = Machines {
        projects: Projects::of(["/w/a"]),
        ..Machines::default()
    };
    let name = "agents-settings-new-refused";
    let mut ui = Harness::open_on(name, target, Some(daemon), machines, state);
    open_agents(&mut ui, Some("/w/a"));
    ui.click("agent-def-new");
    ui.wait_until("the draft refused", |window, cx, app| {
        is_visible(window, "draft-open-setup")
            && app
                .draft()
                .is_some_and(|draft| draft.read(cx).composer_prompt(cx).text() == CREATE)
    });
    wait_gone(&mut ui, "settings-view");
    ui.click("draft-open-setup");
    ui.wait_until("the providers", |window, _, _| {
        is_visible(window, "onboarding-provider-0")
    });
    ui.act(|window, _| assert!(!is_visible(window, "onboarding-agent-claude-code")));
}

/// In a git project, the creator runs in the project's checkout, where
/// the Agents page reads a project's agents, even when drafts start in
/// a new worktree.
#[test]
fn new_agent_starts_in_the_checkout_not_a_new_worktree() {
    let dir = std::env::temp_dir().join(format!("rho-ui-agents-new-{}", std::process::id()));
    let (main, _) = crate::repo::fake_worktree(&dir);
    let main_row: &'static str = format!("project-local:{}", main.display()).leak();
    let daemon = FakeDaemon::start(Script::default());
    let mut ui = Harness::open(
        "agents-settings-worktree",
        daemon.target(),
        Some(daemon),
        Projects::of([main.clone()]),
    );
    ui.wait_until("the sidebar", |window, _, _| is_visible(window, "new"));
    ui.choose_new("Session");
    ui.wait_until("the project", |window, _, _| is_visible(window, main_row));
    ui.click(main_row);
    ui.click("project-checkout");
    click_label(&mut ui, "New worktree");
    ui.wait_until(
        "New worktree chosen",
        in_checkout(&main, Checkout::NewWorktree),
    );

    // The page reads for the draft's project.
    open_agents(&mut ui, None);
    ui.wait_until("the project's agents", |window, _, _| {
        window.try_find("agent-def-deployer/edit").is_some()
    });
    ui.click("agent-def-new");
    ui.wait_until("the creator's session", |_, cx, app| {
        app.active_session().is_some_and(|view| {
            let session = view.read(cx).session();
            matches!(session.entries().first(), Some(Entry::User(user)) if user.text() == CREATE)
        })
    });
    let session = ui.session().id().clone();
    assert_eq!(ui.fake().cwd(session.as_str()), Some(main));
    assert_eq!(ui.fake().worktrees(), 0, "no worktree for the creator");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A rho from before agents says so in one quiet line, not as a failure.
#[test]
fn an_older_rho_is_too_old_to_list_agents() {
    let script = Script {
        agents: AgentMethods::Missing,
        ..Script::default()
    };
    let mut ui = Harness::start("agents-settings-old", script);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Agents");
    click_label(&mut ui, "Your agents");
    ui.wait_until("the too-old line", |window, _, _| {
        is_visible(window, "configured-too-old")
    });
}

/// A setting's model list has its field's edges, hangs under it where a few
/// rows fit, and is no higher than what a search leaves.
#[test]
fn a_model_list_fits_its_field_and_its_rows() {
    let daemon = FakeDaemon::start(Script::default());
    let target = daemon.target();
    let projects = Projects::of(["/w/a"]);
    let mut ui = Harness::open("agents-model-list", target, Some(daemon), projects);
    open_agents(&mut ui, None);
    let field = "agent-def-compaction/model";
    super::configured::reveal(&mut ui, field);
    ui.click(field);
    ui.settle();
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.settle();
    let button = ui.bounds_of(field);
    let list = ui.bounds_of("model-field-list");
    assert!(list.top() > button.bottom(), "{list:?} is over {button:?}");
    // The list's surface has the same padding at both edges.
    let (left, right) = (list.left() - button.left(), button.right() - list.right());
    assert!(left > px(0.) && (left - right).abs() < px(1.), "{list:?}");

    ui.act(|window, cx| window.input("large", cx));
    ui.settle();
    let searched = ui.bounds_of("model-field-list");
    assert_eq!(searched.top(), list.top());
    assert!(searched.size.height < list.size.height, "{searched:?}");
}
