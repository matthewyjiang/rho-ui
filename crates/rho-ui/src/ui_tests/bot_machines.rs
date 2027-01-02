//! Settings → Bot with several machines: the bot shows wherever it lives,
//! is added where its person says, and reads folders of the machines linked
//! with its own.

use rho_ui_core::{
    fake_daemon::{BotMethods, FakeCard, FakeSubject, MeshMethods, WORK_STARTED},
    AwayReason, Bot, BotAccount, BotChannel, BotConnection, BotDiscord, BotFace, BotLevel,
    BotServer, DaemonIdentity, Folders, Grant, LinkState,
};

use super::{
    bot::{bot_in_rho, pick},
    *,
};

/// A daemon that keeps bots and links machines.
pub(super) fn keeper() -> FakeDaemon {
    FakeDaemon::start(Script {
        bot: BotMethods::Served,
        mesh: MeshMethods::Served,
        ..Script::default()
    })
}

/// A bot that answers in #agents.
pub(super) fn on_discord(name: &str) -> Bot {
    let server = BotServer::new("s-lab", "Lunar Lab");
    let mut discord = BotDiscord::new("app", name, "https://discord.com/x");
    discord.connection = BotConnection::Connected;
    discord.servers = vec![server.clone()];
    let folder = "/rho/bot/agents".into();
    let mut channel = BotChannel::new("c-agents", "agents", server, folder);
    let mut owner = BotAccount::new("u-matt", "matt", BotLevel::Work);
    owner.owner = true;
    channel.accounts = vec![owner, BotAccount::new("u-john", "john", BotLevel::Ask)];
    discord.channels = vec![channel];
    Bot::new(name, BotFace::Chat, None, Some(discord))
}

/// Settings on its Bot page, on "workstation" at `local` and each of the
/// `others`, by name, which is away without its daemon. Both have the
/// projects `/w/shop` and `/w/docs`.
pub(super) fn open_bots(
    name: &'static str,
    local: &FakeDaemon,
    others: &[(&'static str, Option<&FakeDaemon>)],
    state: StateDb,
) -> Harness {
    let mut settings = Settings::default();
    settings.local_label = "workstation".into();
    let mut projects = Projects::default();
    let mut remote_sockets = Vec::new();
    let mut machines = vec![MachineId::local()];
    for (host, daemon) in others {
        settings.machines.push(RemoteMachine::new(host));
        machines.push(MachineId::remote(host));
        let socket = match daemon.map(FakeDaemon::target) {
            Some(DaemonTarget::Socket(socket)) => socket,
            Some(_) => panic!("a fake daemon listens on a socket"),
            None => "/nowhere/rho.sock".into(),
        };
        remote_sockets.push(((*host).to_owned(), socket));
    }
    for machine in machines {
        for path in ["/w/shop", "/w/docs"] {
            projects.add(Place::new(machine.clone(), path));
        }
    }
    let machines = Machines {
        projects,
        settings,
        remote_sockets,
        ..Machines::default()
    };
    let mut ui = Harness::open_on(name, local.target(), None, machines, state);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bots");
    ui
}

/// The id in a folder's elements: its machine, if a linked one, and path.
fn on(daemon: &FakeDaemon, path: &str) -> String {
    format!("{}:{path}", daemon.daemon_id())
}

/// Waits until `folder`'s row says why it can't be used.
fn wait_unusable(ui: &mut Harness, folder: &str, why: &str) {
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    let row = SharedString::from(format!("bot-folder-{folder}-unusable"));
    ui.wait_until(why, |window, _, _| {
        label_of(window, row.clone()).as_deref() == Some(why)
    });
}

/// One list offers the folders of the bot's machine and of those linked with
/// it, and what is added is on the machine shown, not the one of the same
/// path here. What can't be used stays, says why, isn't offered again, and
/// can still be taken off.
#[test]
fn a_linked_machines_folder_is_added_and_taken_off() {
    let (local, node0) = (keeper(), keeper());
    local.link_with(&node0);
    local.edit_bot(|bot| *bot = Some(on_discord("helper")));
    let others = [("node0", Some(&node0))];
    let mut ui = open_bots("bot-folders", &local, &others, StateDb::in_memory());
    let theirs = on(&node0, "/w/shop");
    ui.wait_until("the channel", |window, _, _| {
        is_usable(window, "bot-channel-row-c-agents")
    });
    ui.click("bot-channel-row-c-agents");
    for id in ["/w/shop", &theirs] {
        ui.wait_until("the button", |window, _, _| {
            is_usable(window, "bot-channel-add-folder-c-agents")
        });
        ui.click("bot-channel-add-folder-c-agents");
        pick(&mut ui, id);
        ui.settle();
    }
    let machine = SharedString::from(format!("bot-folder-{theirs}-machine"));
    ui.wait_until("whose it is", |window, _, _| {
        label_of(window, machine.clone()).as_deref() == Some("node0")
    });
    let folders = |daemon: &FakeDaemon| {
        let discord = daemon.bot().expect("a bot").discord.expect("on Discord");
        let folders = discord.channels[0].can_read.iter().map(|folder| {
            let on = folder.machine.as_ref().map(|on| on.id.clone());
            (on, folder.path.clone())
        });
        folders.collect::<Vec<_>>()
    };
    let (here, there) = (PathBuf::from("/w/shop"), PathBuf::from("/w/shop"));
    let its = (Some(node0.daemon_id()), there);
    assert_eq!(folders(&local), [(None, here.clone()), its]);

    let no_sessions = Grant {
        sessions: false,
        ..Grant::default()
    };
    let elsewhere = Grant {
        folders: Folders::Only(vec!["/w/docs".into()]),
        ..Grant::default()
    };
    node0.allow(&local, &elsewhere);
    wait_unusable(&mut ui, &theirs, "Not allowed by its link");
    node0.allow(&local, &no_sessions);
    wait_unusable(&mut ui, &theirs, "Its link allows no sessions");
    ui.click("bot-channel-add-folder-c-agents");
    let of = |path: &str| SharedString::from(format!("bot-pick-{path}"));
    ui.wait_until("what is left here", |window, _, _| {
        is_visible(window, of("/w/docs"))
    });
    let offered = of(&on(&node0, "/w/docs"));
    ui.act(|window, cx| {
        assert!(window.try_find(offered).is_none());
        window.press("escape", cx);
    });
    ui.settle();
    node0.allow(&local, &Grant::default());
    let away = LinkState::Unreachable { since: 0 };
    local.set_link(&node0, &away, None);
    wait_unusable(&mut ui, &theirs, "Not connected");
    for (version, why) in [
        ("999.0.0", "Update Rho on workstation"),
        ("0.0.1", "Needs a newer Rho there"),
    ] {
        let version = version.to_owned();
        local.set_link(&node0, &LinkState::NeedsUpdate { version }, None);
        wait_unusable(&mut ui, &theirs, why);
    }
    let remove = SharedString::from(format!("bot-unread-{theirs}"));
    ui.act(|window, cx| window.click(remove, cx));
    ui.wait_until("it is gone", |window, _, _| {
        window.try_find(machine.clone()).is_none()
    });
    assert_eq!(folders(&local), [(None, here)]);
}

/// A Rho from before linked machines' folders would drop the machine and
/// let the bot read its own folder at that path.
#[test]
fn an_older_rho_is_offered_its_own_folders_alone() {
    let local = FakeDaemon::start(Script {
        bot: BotMethods::Alone,
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    let node0 = keeper();
    local.link_with(&node0);
    local.edit_bot(|bot| *bot = Some(on_discord("helper")));
    let others = [("node0", Some(&node0))];
    let mut ui = open_bots("bot-folders-old", &local, &others, StateDb::in_memory());
    ui.wait_until("the channel", |window, _, _| {
        is_usable(window, "bot-channel-row-c-agents")
    });
    // By when it knows the links.
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    ui.settle();
    ui.click("bot-channel-row-c-agents");
    ui.settle();
    ui.click("bot-channel-add-folder-c-agents");
    let of = |path: &str| SharedString::from(format!("bot-pick-{path}"));
    ui.wait_until("its own", |window, _, _| is_visible(window, of("/w/shop")));
    let theirs = of(&on(&node0, "/w/shop"));
    ui.act(|window, _| assert!(window.try_find(theirs).is_none()));
}

/// A machine that supports multiple bots needn't wait to learn whether
/// another machine already has the first one.
#[test]
fn new_bot_uses_a_ready_machine_while_another_reads_its_bots() {
    let (local, remote) = (bot_peers::keeper(), keeper());
    remote.hold(Answers::BotCalls);
    let mut ui = open_bots(
        "bot-reading",
        &local,
        &[("lab", Some(&remote))],
        StateDb::in_memory(),
    );
    ui.wait_until("Lab's list pending and local ready", |window, _, _| {
        remote.waiting(Answers::BotCalls) > 0 && is_usable(window, "bot-add")
    });
    close_dialogs(&mut ui);
    ui.choose_new("Bot");
    ui.wait_for_label("bot-machine", "workstation");
    ui.click("bot-name");
    ui.act(|window, cx| window.input("helper", cx));
    ui.click("bot-add-ok");
    ui.wait_until("the local bot", |window, _, _| {
        is_visible(window, "bot-local:fake-1")
    });
    assert_eq!(local.bots().len(), 1);
    remote.release(Answers::BotCalls);
}

#[test]
fn a_ready_machine_does_not_hide_a_failed_bot_list() {
    let remote = FakeDaemon::start(Script {
        bot: BotMethods::Refused,
        ..Script::default()
    });
    let local = bot_peers::keeper();
    let mut ui = open_bots(
        "bot-list-refused",
        &local,
        &[("lab", Some(&remote))],
        StateDb::in_memory(),
    );
    ui.wait_until("the failed list beside Add bot", |window, _, _| {
        is_usable(window, "bot-add")
            && label_of(window, "bot-list-status")
                .is_some_and(|why| why.contains("The bot's file can't be read."))
    });
    ui.click("bot-add");
    ui.wait_for_label("bot-machine", "workstation");
    close_dialogs(&mut ui);

    // Nothing else asks it again while it stays connected.
    remote.edit_bot(|bot| *bot = Some(bot_in_rho()));
    remote.serve_bot();
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bots");
    ui.click("bot-refresh");
    ui.wait_for_label("bot-on", "lab");
    ui.act(|window, _| assert!(!is_visible(window, "bot-refresh")));
}

/// With several machines the dialog names the one that will keep the bot,
/// and adds it to the one chosen. Another's shows below it.
#[test]
fn a_bot_is_added_on_the_machine_chosen() {
    let (local, node0) = (keeper(), keeper());
    let others = [("node0", Some(&node0))];
    let mut ui = open_bots("bot-where", &local, &others, StateDb::in_memory());
    ui.wait_until("the button", |window, _, _| is_usable(window, "bot-add"));
    ui.click("bot-add");
    ui.wait_for_label("bot-machine", "Machine: workstation");
    ui.click("bot-machine");
    click_menu_item(&mut ui, "node0");
    ui.wait_for_label("bot-machine", "Machine: node0");
    ui.click("bot-name");
    ui.act(|window, cx| window.input("helper", cx));
    ui.click("bot-add-ok");
    ui.wait_for_label("bot-on", "node0");
    assert_eq!(node0.bot().expect("its bot").name, "helper");
    assert_eq!(local.bot(), None);
    ui.act(|window, _| assert!(window.try_find("bot-add").is_none()));

    local.edit_bot(|bot| *bot = Some(Bot::new("second", BotFace::Cat, None, None)));
    ui.wait_until("both", |window, _, _| {
        ["helper", "second"].iter().all(|name| {
            !window
                .find_all_by_label(&format!("Message {name}"))
                .is_empty()
        })
    });
}

/// A bot whose machine is away as Rho UI starts still shows, with why, and
/// no second one is offered. Once that machine says it has none, one is.
#[test]
fn a_bot_whose_machine_is_away_is_remembered() {
    let (local, node0) = (keeper(), keeper());
    node0.edit_bot(|bot| *bot = Some(bot_in_rho()));
    let state = StateDb::in_memory();
    let here = [("node0", Some(&node0))];
    let mut ui = open_bots("bot-away", &local, &here, state.clone());
    ui.wait_for_label("bot-on", "node0");
    drop(ui);

    let mut ui = open_bots("bot-away", &local, &[("node0", None)], state.clone());
    ui.wait_for_label("bot-away", "Not connected");
    ui.act(|window, _| {
        assert_eq!(label_of(window, "bot-row").as_deref(), Some("helper"));
        assert!(window.try_find("bot-add").is_none());
        assert!(window.try_find("bot-menu").is_none());
    });
    drop(ui);

    node0.edit_bot(|bot| *bot = None);
    let mut ui = open_bots("bot-away", &local, &here, state);
    ui.wait_until("one to add", |window, _, _| is_usable(window, "bot-add"));
}

/// The question before a channel is removed or the bot deleted names all that
/// goes with just that, as its Rho says, and nothing goes without a yes.
#[test]
fn deleting_a_bot_names_what_goes() {
    let local = keeper();
    let mut bot = on_discord("helper");
    let discord = bot.discord.as_mut().expect("on Discord");
    discord.channels[0].session = Some(SessionId::from("c1").into());
    local.edit_bot(|now| *now = Some(bot));
    let mut ui = open_bots("bot-delete", &local, &[], StateDb::in_memory());
    let ask = |ui: &mut Harness, menu: &'static str, item: &str| {
        ui.wait_until("the menu", |window, _, _| is_usable(window, menu));
        ui.click(menu);
        click_menu_item(ui, item);
        ui.wait_until("the question", |window, _, _| {
            is_visible(window, "confirm-kept")
        });
        ui.settle();
    };
    let files = "2 files in its folder: papers.csv, notes.md";
    let says = |ui: &mut Harness, line: &str| {
        let seen = ui.labels_seen();
        assert!(seen.contains(&format!("{line:?}")), "{line} in {seen}");
    };
    ask(&mut ui, "bot-menu", "Delete…");
    says(&mut ui, "Its Rho chat and 1 channel conversation");
    says(&mut ui, files);
    ui.click("confirm-cancel");
    ui.settle();
    assert!(local.bot().is_some());

    ui.click("bot-channel-row-c-agents");
    ask(&mut ui, "bot-channel-menu-c-agents", "Remove…");
    says(&mut ui, "1 channel conversation");
    says(&mut ui, "Who has access");
    says(&mut ui, files);
    ui.click("confirm-ok");
    ui.wait_until("the channel gone, and its page", |window, _, _| {
        window.try_find("bot-channel-row-c-agents").is_none() && is_usable(window, "bot-menu")
    });
    ui.settle();
    assert!(local.bot().is_some());

    ask(&mut ui, "bot-menu", "Delete…");
    ui.click("confirm-ok");
    ui.wait_until("none", |window, _, _| is_usable(window, "bot-add"));
    assert_eq!(local.bot(), None);
}

/// While something removed can't be deleted, the page says why, and offers
/// nothing that Rho would refuse until then.
#[test]
fn an_unfinished_delete_says_why_and_adds_nothing() {
    let (local, node0) = (keeper(), keeper());
    local.edit_bot(|bot| *bot = Some(on_discord("helper")));
    let others = [("node0", Some(&node0))];
    let mut ui = open_bots("bot-held", &local, &others, StateDb::in_memory());
    let why = "The credential store is locked.";
    let held = |ui: &mut Harness, add: &'static str| {
        ui.wait_until("why", |window, _, _| {
            let said = label_of(window, "bot-not-deleted-local");
            said.is_some_and(|said| said.ends_with(why)) && !is_usable(window, add)
        });
    };
    local.hold_bot_removal(Some(why));
    held(&mut ui, "bot-add-channel");
    local.edit_bot(|bot| *bot = None);
    // Another machine can still have one, and then the line stays.
    let said = "Not all deleted yet on workstation: The credential store is locked.";
    ui.wait_for_label("bot-not-deleted-local", said);
    ui.act(|window, _| assert!(is_usable(window, "bot-add")));
    node0.edit_bot(|bot| *bot = Some(bot_in_rho()));
    ui.wait_for_label("bot-on", "node0");
    ui.wait_for_label("bot-not-deleted-local", said);
    node0.edit_bot(|bot| *bot = None);
    node0.hold_bot_removal(Some(why));
    held(&mut ui, "bot-add");
    node0.hold_bot_removal(None);
    local.hold_bot_removal(None);
    ui.wait_until("that all is", |window, _, _| {
        window.try_find("bot-not-deleted-local").is_none() && is_usable(window, "bot-add")
    });
}

/// Work on a linked machine opens there, and not while that is away.
#[test]
fn work_on_a_linked_machine_opens_while_that_is_connected() {
    let (local, node0) = (keeper(), keeper());
    local.edit_bot(|bot| *bot = Some(bot_in_rho()));
    node0.save_session("work", Path::new("/w/shop"), "Fix the entries.");
    let others = [("node0", Some(&node0))];
    let mut ui = open_bots("bot-work-there", &local, &others, StateDb::in_memory());
    close_dialogs(&mut ui);
    ui.click("bot-local");
    ui.wait_for_session("the chat", |session| !session.is_replaying());
    let chat = ui.session().id().clone();
    let on = node0.daemon_id().to_string().leak();
    let subject = FakeSubject::BotApproval("work", Some(on));
    let started = FakeCard {
        subject,
        ..WORK_STARTED
    };
    local.send_card(&chat, &started);
    let shown = |ui: &mut Harness, why: &str, away: bool| {
        ui.wait_until(why, |window, _, _| {
            let open = window.find_all_by_label("Open session");
            !open.is_empty() && window.find_all_by_label("Not connected").is_empty() != away
        });
    };
    shown(&mut ui, "the way to the work", false);
    click_label(&mut ui, "Open session");
    ui.wait_for_session("the work", |session| session.id().as_str() == "work");

    ui.click("bot-local");
    shown(&mut ui, "the way to the work again", false);
    node0.stop();
    shown(&mut ui, "that its machine is away", true);
    click_label(&mut ui, "Open session");
    ui.settle();
    assert_eq!(ui.session().id(), &chat);
}

/// With two machines, every session's row names its own, a lead's too, and
/// a session that starts on either changes no other row. A bot's row never
/// does: its chat's title bar has it. The row still says that its machine
/// is asleep.
#[test]
fn sessions_name_their_machine_in_the_list_and_a_bot_in_its_chat() {
    const LONG: &str = "Keep the reader's place while a long transcript loads its older turns";
    let (local, node0) = (keeper(), keeper());
    node0.edit_bot(|bot| *bot = Some(bot_in_rho()));
    let projects = ["/w/shop", "/w/docs"].map(PathBuf::from);
    let folder = Path::new("/rho/leads/release");
    node0.save_lead("lead", folder, "Ship the release", &projects);
    for daemon in [&local, &node0] {
        daemon.save_session("work", Path::new("/w/shop"), LONG);
    }
    keep(&local, &["work"]);
    keep(&node0, &["work", "lead"]);
    let others = [("node0", Some(&node0))];
    let mut ui = open_bots("bot-labels", &local, &others, StateDb::in_memory());
    close_dialogs(&mut ui);
    let rows = [
        ("session-local-work-machine", Some("workstation")),
        ("session-node0-work-machine", Some("node0")),
        ("session-node0-lead-machine", Some("node0")),
        ("bot-node0-machine", None),
    ];
    ui.wait_until("every row", |window, _, _| {
        is_visible(window, "session-local-work")
            && is_visible(window, "session-node0-work")
            && is_visible(window, "session-node0-lead")
            && is_visible(window, "bot-node0")
    });
    ui.click("bot-node0");
    ui.wait_for_session("the chat", |session| !session.is_replaying());
    ui.settle();
    shots(&mut ui, "wide");
    let named = |ui: &mut Harness, when: &str| {
        for (id, machine) in rows {
            assert_eq!(ui.label(id).as_deref(), machine, "{id} {when}");
        }
    };
    named(&mut ui, "at first");
    assert_eq!(ui.label("title-machine").as_deref(), Some("node0"));

    for (daemon, row) in [(&local, "session-local-new"), (&node0, "session-node0-new")] {
        daemon.save_session("new", Path::new("/w/docs"), "Fix the entries");
        keep(daemon, &["new"]);
        daemon.say_sessions_changed();
        ui.cx.advance_clock(Duration::from_secs(60));
        ui.wait_until(row, |window, _, _| is_visible(window, row));
        named(&mut ui, row);
    }

    scale_window(&mut ui, 100, narrow_window::PHONE);
    shots(&mut ui, "chat-390");
    ui.toggle_pane("toggle-sidebar");
    shots(&mut ui, "sidebar-390");

    let asleep = LinkState::Asleep {
        since: 1,
        reason: AwayReason::Sleep,
    };
    let identity = DaemonIdentity::new(node0.daemon_id(), "node0");
    local.set_links(vec![(identity, asleep)]);
    node0.stop();
    ui.cx.advance_clock(crate::app::LINKS_POLL);
    ui.wait_until("the bot, its machine asleep", |window, _, _| {
        is_visible(window, "bot-node0-asleep")
    });
    scale_window(&mut ui, 100, (1200., 800.));
    shots(&mut ui, "asleep");
}
