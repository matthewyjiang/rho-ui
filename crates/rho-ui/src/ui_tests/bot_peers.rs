//! Several independent bots on the same machine.

use rho_ui_core::fake_daemon::BotMethods;

use super::{
    bot::bot_in_rho,
    bot_machines::{on_discord, open_bots},
    *,
};

pub(super) fn keeper() -> FakeDaemon {
    FakeDaemon::start(Script {
        bot: BotMethods::Multiple,
        ..Script::default()
    })
}

/// A second private bot with the same name opens its own chat. Renaming
/// and deleting it must leave the first chat intact.
#[test]
fn private_bots_are_peers() {
    let local = keeper();
    let first = local.add_bot(bot_in_rho());
    let mut ui = open_bots("bot-peers", &local, &[], StateDb::in_memory());
    ui.wait_until("add another", |window, _, _| is_usable(window, "bot-add"));
    ui.click("bot-add");
    ui.wait_until("name", |window, _, _| is_usable(window, "bot-name"));
    ui.click("bot-name");
    ui.act(|window, cx| window.input("helper", cx));
    ui.click("bot-add-ok");
    ui.wait_until("both", |window, _, _| {
        is_usable(window, "bot-open-local-fake-2") && window.try_find("bot-name").is_none()
    });
    let second = local
        .bots()
        .into_iter()
        .find(|entry| entry.id != first)
        .unwrap()
        .id;
    // Another client gave it a shape this one can’t draw. Renaming must
    // not save the fallback in its place.
    let mut future = local.bot_by_id(&second).unwrap().look.unwrap();
    future.shape = rho_ui_core::LookId::parse("otter").unwrap();
    local.edit_bot_by_id(&second, |bot| {
        bot.as_mut().unwrap().look = Some(future.clone());
    });
    for (page, name) in [
        ((390., 844.), "settings-390"),
        ((1200., 800.), "settings-wide"),
    ] {
        scale_window(&mut ui, 100, page);
        assert!(is_whole(&mut ui, "bot-menu-local-fake-2"));
        shots(&mut ui, name);
    }
    close_dialogs(&mut ui);
    ui.click("bot-local:fake-1");
    ui.wait_for_session("first chat", |session| {
        !session.is_replaying() && session.id().as_str().starts_with("bot-")
    });
    let chat = ui.session().id().clone();
    let survivor = local.bot_by_id(&first).unwrap();
    assert_eq!(survivor.chat.as_ref().unwrap().as_str(), chat.as_str());
    ui.click("bot-local:fake-2");
    ui.wait_for_session("second chat", |session| {
        !session.is_replaying() && *session.id() != chat
    });
    assert_eq!(
        local.bot_by_id(&second).unwrap().chat.unwrap().as_str(),
        ui.session().id().as_str()
    );
    ui.settle();
    shots(&mut ui, "sidebar-wide");
    scale_window(&mut ui, 100, (390., 844.));
    ui.toggle_pane("toggle-sidebar");
    shots(&mut ui, "sidebar-390");
    scale_window(&mut ui, 100, (1200., 800.));
    ui.click("session-menu");
    click_menu_item(&mut ui, "Edit…");
    ui.settle();
    ui.act(|window, cx| window.input("Finch", cx));
    ui.click("bot-add-ok");
    ui.wait_for_label("bot-local:fake-2-title", "Finch");
    assert_eq!(local.bot_by_id(&second).unwrap().look, Some(future));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bots");
    ui.click("bot-menu-local-fake-2");
    click_menu_item(&mut ui, "Delete…");
    ui.wait_until("preview", |window, _, _| is_visible(window, "confirm-kept"));
    ui.click("confirm-ok");
    ui.wait_until("only the first", |window, _, _| {
        is_usable(window, "bot-open-local-fake-1")
            && window.try_find("bot-open-local-fake-2").is_none()
    });
    assert_eq!(local.bot_by_id(&first), Some(survivor));
    assert_eq!(local.bot_by_id(&second), None);
}

const APPROVAL: &str = "bot-channel-work-approval-c-agents-local-fake-1";
const POSTS: &str = "bot-channel-post-approval-c-agents-local-fake-1";
const WEB: &str = "bot-channel-web-access-c-agents-local-fake-1";
const SHELL: &str = "bot-channel-shell-access-c-agents-local-fake-1";
/// Of the first bot's #agents: opens its page.
pub(super) const CHANNEL: &str = "bot-channel-row-c-agents-local-fake-1";

pub(super) fn approval_bot() -> rho_ui_core::Bot {
    let mut bot = on_discord("Robin");
    let discord = bot.discord.as_mut().unwrap();
    let channel = &mut discord.channels[0];
    let approval = rho_ui_core::BotApprovalSetting::new(true, "original".into());
    channel.work_approval = Some(approval.clone());
    channel.post_approval = Some(approval);
    channel.web_access = Some(false);
    channel.shell_access = Some(false);
    channel
        .can_read
        .push(rho_ui_core::BotFolder::new("/w/shop".into(), None));
    let mut other = channel.clone();
    other.id = "c-other".into();
    other.name = "other".into();
    discord.channels.push(other);
    bot
}

/// Each switch changes its own setting of this channel of this bot, not who
/// may ask or the folders they can use. Reopening reads the saved value from
/// Rho.
#[test]
fn a_channels_switches_belong_to_one_bot_and_channel() {
    let local = keeper();
    let original = approval_bot();
    let first = local.add_bot(original.clone());
    let second = local.add_bot(original.clone());
    let mut ui = open_bots("work-approval", &local, &[], StateDb::in_memory());
    ui.wait_until("first bot", |window, _, _| is_usable(window, CHANNEL));
    ui.click(CHANNEL);
    for (switch, on) in [
        (APPROVAL, true),
        (POSTS, true),
        (WEB, false),
        (SHELL, false),
    ] {
        ui.wait_until(switch, |window, _, _| {
            is_usable(window, switch) && window.find(switch).checked() == Some(on)
        });
        if [WEB, SHELL].contains(&switch) {
            // Nothing changes until what it lets others do is agreed to.
            ui.click(switch);
            ui.click("confirm-cancel");
            ui.cx.advance_clock(Duration::from_secs(1));
            ui.settle();
            ui.act(|window, _| assert_eq!(window.find(switch).checked(), Some(false)));
            ui.click(switch);
            ui.settle();
            for (size, page) in [((390., 844.), "390"), ((1200., 1000.), "wide")] {
                scale_window(&mut ui, 100, size);
                shots(
                    &mut ui,
                    &format!("{}-{page}", if switch == WEB { "web" } else { "shell" }),
                );
            }
            ui.click("confirm-ok");
            // The question fades out.
            ui.cx.advance_clock(Duration::from_secs(1));
            ui.settle();
        } else {
            ui.click(switch);
        }
        ui.wait_until("switched", |window, _, _| {
            is_usable(window, switch) && window.find(switch).checked() == Some(!on)
        });
    }
    assert_eq!(local.bot_by_id(&second), Some(original.clone()));
    let mut changed = local.bot_by_id(&first).unwrap();
    let channel = &mut changed.discord.as_mut().unwrap().channels[0];
    for setting in [&mut channel.work_approval, &mut channel.post_approval] {
        let setting = setting.as_mut().unwrap();
        assert!(!setting.required);
        assert_ne!(setting.revision, "original");
        *setting = rho_ui_core::BotApprovalSetting::new(true, "original".into());
    }
    assert_eq!(channel.web_access.replace(false), Some(true));
    assert_eq!(channel.shell_access.replace(false), Some(true));
    assert_eq!(changed, original);
    drop(ui);
    let mut ui = open_bots("work-approval-reopened", &local, &[], StateDb::in_memory());
    ui.wait_until("reconnected", |window, _, _| is_usable(window, CHANNEL));
    ui.click(CHANNEL);
    ui.wait_until("still off", |window, _, _| {
        is_usable(window, APPROVAL) && window.find(APPROVAL).checked() == Some(false)
    });
    ui.click(APPROVAL);
    ui.wait_until("required again", |window, _, _| {
        is_usable(window, APPROVAL) && window.find(APPROVAL).checked() == Some(true)
    });
    for (size, name) in [
        ((390., 1100.), "approval-390"),
        ((1200., 1000.), "approval-wide"),
    ] {
        scale_window(&mut ui, 100, size);
        assert!(is_whole(&mut ui, SHELL));
        shots(&mut ui, name);
    }
}

/// A held opt-out cannot turn approval off after Discord is relinked.
#[test]
fn a_relinked_channel_refuses_a_pending_opt_out() {
    let local = keeper();
    let id = local.add_bot(approval_bot());
    let mut ui = open_bots("work-approval-relink", &local, &[], StateDb::in_memory());
    ui.wait_until("first bot", |window, _, _| is_usable(window, CHANNEL));
    ui.click(CHANNEL);
    ui.wait_until("switch", |window, _, _| is_usable(window, APPROVAL));
    local.hold(Answers::BotCalls);
    ui.click(APPROVAL);
    ui.wait_until("still required while waiting", |window, _, _| {
        is_visible(window, APPROVAL)
            && !is_usable(window, APPROVAL)
            && window.find(APPROVAL).checked() == Some(true)
    });
    local.edit_bot_by_id(&id, |bot| {
        let discord = bot.as_mut().unwrap().discord.as_mut().unwrap();
        discord.channels[0].work_approval = Some(rho_ui_core::BotApprovalSetting::new(
            true,
            "relinked".into(),
        ));
    });
    ui.wait_until("new link", |window, _, _| is_usable(window, APPROVAL));
    local.release(Answers::BotCalls);
    ui.wait_until("refusal", |window, _, _| {
        window.try_find("notice-words").is_some()
    });
    ui.act(|window, _| assert_eq!(window.find(APPROVAL).checked(), Some(true)));
    let discord = local.bot_by_id(&id).unwrap().discord.unwrap();
    assert!(discord.channels[0].work_approval.as_ref().unwrap().required);
    local.edit_bot_by_id(&id, |bot| {
        let channel = &mut bot.as_mut().unwrap().discord.as_mut().unwrap().channels[0];
        channel.work_approval = None;
        channel.post_approval = None;
        channel.web_access = None;
        channel.shell_access = None;
    });
    ui.wait_until("no switch an older Rho lacks", |window, _, _| {
        is_usable(window, "bot-level-c-agents-u-john-local-fake-1")
            && [APPROVAL, POSTS, WEB, SHELL]
                .iter()
                .all(|switch| window.try_find(*switch).is_none())
            && window.try_find(bot_lead::LEAD).is_none()
    });
}

/// Disconnecting takes one bot off Discord, after it said what goes. The bot
/// stays, so it can be added there again, and so does its peer.
#[test]
fn disconnecting_discord_keeps_the_bot() {
    let local = keeper();
    let first = local.add_bot(on_discord("Robin"));
    let second = local.add_bot(on_discord("Robin"));
    let mut ui = open_bots("bot-disconnect", &local, &[], StateDb::in_memory());
    let menu = "bot-menu-local-fake-1";
    ui.wait_until("the menu", |window, _, _| is_usable(window, menu));
    ui.click(menu);
    ui.settle();
    shots(&mut ui, "menu-wide");
    click_menu_item(&mut ui, "Disconnect Discord…");
    ui.wait_until("the question", |window, _, _| {
        is_visible(window, "confirm-kept")
    });
    ui.settle();
    let seen = ui.labels_seen();
    assert!(
        seen.contains("Its Discord token") && !seen.contains("Its memory"),
        "what goes: {seen}"
    );
    for (size, name) in [((390., 844.), "ask-390"), ((1200., 800.), "ask-wide")] {
        scale_window(&mut ui, 100, size);
        shots(&mut ui, name);
    }
    ui.click("confirm-ok");
    ui.wait_until("off Discord", |window, _, _| {
        is_usable(window, "bot-add-discord-local-fake-1")
    });
    let mut left = on_discord("Robin");
    left.discord = None;
    assert_eq!(local.bot_by_id(&first), Some(left));
    assert_eq!(local.bot_by_id(&second), Some(on_discord("Robin")));
}

/// Permission changes in the same Discord channel remain local to one
/// bot even while Rho is slow and that bot disappears before answering.
#[test]
fn a_pending_level_never_moves_to_the_surviving_bot() {
    let local = keeper();
    let first = local.add_bot(on_discord("Robin"));
    let second = local.add_bot(on_discord("Robin"));
    let mut ui = open_bots("bot-level-peers", &local, &[], StateDb::in_memory());
    let theirs = "bot-channel-row-c-agents-local-fake-2";
    ui.wait_until("both channels", |window, _, _| {
        is_usable(window, CHANNEL) && is_usable(window, theirs)
    });
    ui.click(theirs);
    ui.click("bot-channel-add-folder-c-agents-local-fake-2");
    bot::pick(&mut ui, "/w/shop");
    ui.wait_until("the second bot can read it", |window, _, _| {
        is_visible(window, "bot-folder-/w/shop-local-fake-2")
    });
    let level = "bot-level-c-agents-u-john-local-fake-2";
    local.hold(Answers::BotCalls);
    ui.click(level);
    click_menu_item(&mut ui, "No access: Ignored");
    ui.wait_until("it waiting", |window, _, _| !is_usable(window, level));
    local.edit_bot_by_id(&second, |bot| *bot = None);
    local.release(Answers::BotCalls);
    ui.wait_until("the refusal", |window, _, _| {
        window.try_find("notice-words").is_some()
    });
    ui.wait_until("its page gone with it", |window, _, _| {
        is_usable(window, CHANNEL) && window.try_find(theirs).is_none()
    });
    assert_eq!(local.bot_by_id(&first), Some(on_discord("Robin")));
}

/// What is on a channel's page is found from any page, and leads to the
/// page of the channel that has it, whose way back is to the channels.
#[test]
fn a_search_for_a_channels_setting_opens_its_page() {
    let local = keeper();
    let mut bot = approval_bot();
    let channels = &mut bot.discord.as_mut().unwrap().channels;
    // An older Rho has no shell access; one is enough to tell them apart.
    channels[0].shell_access = None;
    local.add_bot(bot);
    let mut ui = open_bots("bot-channel-search", &local, &[], StateDb::in_memory());
    let (agents, other) = (CHANNEL, "bot-channel-row-c-other-local-fake-1");
    ui.wait_until("both", |window, _, _| {
        is_usable(window, agents) && is_usable(window, other)
    });
    shots(&mut ui, "list-wide");
    open_settings_page(&mut ui, "General");
    for (words, found) in [("shell access", [false, true]), ("can read", [true, true])] {
        search_settings(&mut ui, words);
        open_settings_page(&mut ui, "Bots");
        ui.wait_until(words, |window, _, _| {
            [agents, other].map(|row| is_visible(window, row)) == found
        });
    }
    search_settings(&mut ui, "shell access");
    shots(&mut ui, "found");
    ui.click(other);
    ui.wait_until("its setting", |window, _, _| {
        window
            .try_find("bot-channel-shell-access-c-other-local-fake-1")
            .is_some()
            && window.try_find(other).is_none()
    });
    ui.click("settings-back");
    ui.wait_until("every channel", |window, _, _| {
        is_usable(window, agents) && is_usable(window, other)
    });
    scale_window(&mut ui, 100, (390., 844.));
    shots(&mut ui, "list-390");
}

/// A Discord channel id alone cannot make an old conversation writable.
#[test]
fn a_channel_needs_one_matching_session_owner() {
    let local = keeper();
    let first = local.add_bot(on_discord("Robin"));
    let second = local.add_bot(on_discord("Finch"));
    let mut ui = open_bots("bot-seat-peers", &local, &[], StateDb::in_memory());
    bot::open_session_of(&mut ui, "c-agents-local-fake-2");
    ui.settle();
    ui.wait_until("Finch answers", |window, _, _| {
        is_visible(window, "title-bot") && is_usable(window, "open-in-discord")
    });
    let channel = local
        .bot_by_id(&second)
        .unwrap()
        .discord
        .unwrap()
        .channels
        .remove(0);
    assert_eq!(
        channel.session.as_ref().unwrap().as_str(),
        ui.session().id().as_str()
    );
    let id = ui.session().id().clone();
    ui.click("bot-local:fake-1");
    ui.wait_for_session("the other bot", |session| {
        *session.id() != id && !session.is_replaying()
    });
    local.pose(
        id.as_str(),
        rho_ui_core::fake_daemon::Pose::Approval("cargo test"),
    );
    ui.wait_for_label("bot-local:fake-2-status", "1 needs you");
    assert_ne!(
        ui.label("bot-local:fake-1-status").as_deref(),
        Some("1 needs you")
    );
    ui.click("bot-local:fake-2-status");
    ui.wait_for_session("the matching approval", |session| *session.id() == id);
    ui.wait_until("the request", |window, _, _| {
        is_usable(window, "approval-deny")
    });
    ui.click("approval-deny");
    ui.wait_for_session("denied", |session| !session.state().is_busy());
    let claim = |owner, session| {
        local.edit_bot_by_id(owner, |bot| {
            bot.as_mut().unwrap().discord.as_mut().unwrap().channels[0].session = session;
        });
    };
    claim(&first, channel.session);
    ui.wait_until("ambiguous", |window, _, _| {
        is_visible(window, "channel-over")
            && !is_usable(window, "composer-attach")
            && !is_usable(window, "open-in-discord")
    });
    claim(&second, None);
    ui.settle();
    ui.act(|window, _| {
        assert!(
            is_visible(window, "channel-over")
                && !is_usable(window, "composer-attach")
                && !is_usable(window, "open-in-discord")
        );
    });
    claim(&first, None);
    ui.settle();
    ui.act(|window, _| {
        assert!(
            is_visible(window, "channel-over")
                && !is_usable(window, "composer-attach")
                && !is_usable(window, "open-in-discord")
        );
    });
}

/// A legacy daemon cannot take a selector. Never reuse a dialog opened
/// for its former bot when a replacement arrives on the same connection.
#[test]
fn a_legacy_rename_expires_when_the_bot_changes() {
    let local = bot_machines::keeper();
    local.edit_bot(|bot| *bot = Some(bot_in_rho()));
    let mut ui = open_bots("bot-replaced", &local, &[], StateDb::in_memory());
    ui.wait_until("the bot", |window, _, _| is_usable(window, "bot-menu"));
    ui.click("bot-menu");
    click_menu_item(&mut ui, "Rename…");
    ui.settle();
    ui.act(|window, cx| window.input("Finch", cx));
    local.edit_bot(|bot| *bot = Some(on_discord("Robin")));
    ui.wait_for_label("bot-row", "Robin");
    ui.click("bot-add-ok");
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "bot-name-line")));
    assert_eq!(local.bot(), Some(on_discord("Robin")));
}

/// A menu belongs to the legacy bot that opened it, even if a new bot
/// occupies the same unopened chat row before Rename is clicked.
#[test]
fn a_held_sidebar_menu_cannot_rename_a_replacement() {
    let local = bot_machines::keeper();
    local.edit_bot(|bot| *bot = Some(bot_in_rho()));
    let mut ui = open_bots("bot-menu-replaced", &local, &[], StateDb::in_memory());
    close_dialogs(&mut ui);
    ui.wait_for_label("bot-local-title", "helper");
    ui.act(|window, cx| window.right_click("bot-local", cx));
    ui.settle();
    local.edit_bot(|bot| *bot = Some(on_discord("Robin")));
    ui.wait_for_label("bot-local-title", "Robin");
    click_menu_item(&mut ui, "Rename…");
    ui.settle();
    ui.act(|window, _| assert!(window.try_find("bot-name").is_none()));
}

/// Saving a look shouldn't put back the old name after another client renamed the bot.
#[test]
fn a_look_follows_its_bot_through_a_rename() {
    let local = keeper();
    let id = local.add_bot(bot_in_rho());
    let mut ui = open_bots("bot-look", &local, &[], StateDb::in_memory());
    ui.wait_until("edit", |window, _, _| {
        is_usable(window, "bot-edit-local-fake-1")
    });
    ui.click("bot-edit-local-fake-1");
    ui.wait_until("shapes", |window, _, _| {
        is_usable(window, "look-shape-bear")
    });
    ui.click("look-shape-bear");
    local.edit_bot_by_id(&id, |bot| bot.as_mut().unwrap().name = "Pip".into());
    ui.wait_for_label("bot-local:fake-1-title", "Pip");
    ui.settle();
    ui.click("bot-add-ok");
    ui.settle();
    ui.wait_until("saved", |window, _, _| {
        window.try_find("bot-name").is_none()
    });
    let bot = local.bot_by_id(&id).unwrap();
    assert_eq!(bot.name, "Pip");
    assert_eq!(bot.look.unwrap().shape.as_str(), "bear");
}

#[test]
fn saving_a_picture_does_not_imply_consent_to_replace_one() {
    let local = keeper();
    let id = local.add_bot(on_discord("Robin"));
    let mut ui = open_bots("bot-picture", &local, &[], StateDb::in_memory());
    let upload = "bot-discord-picture";
    let edit = |ui: &mut Harness| {
        ui.wait_until("edit", |w, _, _| is_usable(w, "bot-edit-local-fake-1"));
        ui.click("bot-edit-local-fake-1");
        ui.wait_until("picture", |w, _, _| is_usable(w, upload));
        ui.act(|w, _| assert_eq!(w.find(upload).checked(), Some(false)));
    };
    let save = |ui: &mut Harness| {
        ui.click("bot-add-ok");
        ui.wait_until("saved", |w, _, _| w.try_find("bot-name").is_none());
    };
    edit(&mut ui);
    ui.act(|w, cx| w.input("Finch", cx));
    save(&mut ui);
    assert_eq!(local.bot_picture(), (None, false));
    assert_eq!(local.bot_by_id(&id).unwrap().name, "Finch");

    edit(&mut ui);
    ui.click("look-shape-bear");
    ui.act(|w, _| assert_eq!(w.find(upload).checked(), Some(true)));
    ui.click(upload);
    ui.click("look-body-blue");
    ui.act(|w, _| assert_eq!(w.find(upload).checked(), Some(false)));
    save(&mut ui);
    let (picture, replace) = local.bot_picture();
    assert!(!replace);
    let picture = picture.unwrap();
    let png = image::load_from_memory(picture.as_bytes())
        .unwrap()
        .to_rgba8();
    assert_eq!(png.dimensions(), (256, 256));
    let look = crate::bot_face::Portrait::from(&local.bot_by_id(&id).unwrap()).look();
    assert_eq!(look.shape, rho_ui_mascot::Shape::Bear);
    let inset = image::imageops::crop_imm(&png, 12, 12, 232, 232).to_image();
    assert!(inset.into_raw() == rho_ui_mascot::still(&look, 232).rgba);

    edit(&mut ui);
    ui.click(upload);
    save(&mut ui);
    assert_eq!(local.bot_picture(), (Some(picture), true));
}
