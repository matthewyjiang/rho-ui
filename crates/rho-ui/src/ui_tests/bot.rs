//! Settings → Bot: the machine's bot as its daemon pushes it, and what is
//! asked of it; and the session that answers in one of its channels.

use rho_ui_core::{
    fake_daemon::{
        BotMethods, Delivered, FakeCard, MeshMethods, NextHandoff, Pose, StreamPart, ANSWERED,
        CARDS, REFUSED_BOT_TOKEN, REMINDED, WORK_STARTED,
    },
    Asked, Bot, BotAccount, BotChannel, BotDiscord, BotFace, BotFolder, BotLevel, BotServer,
    DiscordMessage, HandoffState, Origin, RhoNotice,
};

use super::{
    handoff,
    history::{hover, tap},
    main_sessions::told,
    *,
};
use crate::keys::AsPage;

const TOKEN: &str = "a-token";

/// Settings on its Bot page, on a machine with no bot.
pub(super) fn open_page(name: &'static str) -> Harness {
    let script = Script {
        bot: BotMethods::Served,
        // Names the daemon, so the app reopens its last session.
        mesh: MeshMethods::Served,
        ..Script::default()
    };
    let mut ui = Harness::start(name, script);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bots");
    ui
}

/// Settings on its Bot page, for a bot that answers in `channels`.
fn open_bot(name: &'static str, channels: &[&str]) -> Harness {
    let mut ui = open_page(name);
    ui.fake().edit_bot(|bot| *bot = Some(bot_in_rho()));
    put_on_discord(&mut ui, TOKEN);
    ui.wait_until("it on Discord", |window, _, _| {
        is_visible(window, "bot-add-channel")
    });
    for (ix, channel) in channels.iter().enumerate() {
        if ix > 0 {
            ui.click("settings-back");
        }
        ui.click("bot-add-channel");
        pick(&mut ui, channel);
        let menu = SharedString::from(format!("bot-channel-menu-{channel}"));
        ui.wait_until("the channel's page", |window, _, _| {
            is_visible(window, menu.clone())
        });
        ui.settle();
    }
    ui
}

/// Opens the session of a channel, whose elements' ids end in `channel`,
/// from its page in Settings.
pub(super) fn open_session_of(ui: &mut Harness, channel: &str) {
    let [row, menu] =
        ["row", "menu"].map(|part| SharedString::from(format!("bot-channel-{part}-{channel}")));
    ui.wait_until("the channel", |window, _, _| {
        is_visible(window, row.clone()) || is_visible(window, menu.clone())
    });
    ui.act(|window, cx| {
        if window.try_find(menu.clone()).is_none() {
            window.click(row.clone(), cx);
        }
    });
    ui.wait_until("its page", |window, _, _| is_usable(window, menu.clone()));
    ui.act(|window, cx| window.click(menu.clone(), cx));
    click_menu_item(ui, "Open session");
}

/// A bot that lives in Rho alone.
pub(super) fn bot_in_rho() -> Bot {
    Bot::new("helper", BotFace::Cat, None, None)
}

/// Sends `token` from the dialog that puts the bot on Discord.
fn put_on_discord(ui: &mut Harness, token: &str) {
    if ui.label("bot-token").is_none() {
        ui.wait_until("the bot", |window, _, _| {
            is_usable(window, "bot-add-discord")
        });
        ui.click("bot-add-discord");
    }
    ui.wait_until("the token's box", |window, _, _| {
        is_usable(window, "bot-token")
    });
    ui.click("bot-token");
    ui.act(|window, cx| window.input(token, cx));
    ui.click("bot-token-save");
}

/// Adds the one offered as `id`.
pub(super) fn pick(ui: &mut Harness, id: &str) {
    let row = SharedString::from(format!("bot-pick-{id}"));
    ui.wait_until("what to add", |window, _, _| {
        is_visible(window, row.clone())
    });
    ui.act(|window, cx| window.click(row.clone(), cx));
}

/// Its private chat, opened from Settings.
pub(super) fn open_chat(name: &'static str) -> (Harness, SessionId) {
    open_chat_from(open_page(name))
}

/// Its private chat, opened from `ui`, Settings on the Bot page.
pub(super) fn open_chat_from(mut ui: Harness) -> (Harness, SessionId) {
    ui.fake().edit_bot(|bot| *bot = Some(bot_in_rho()));
    ui.wait_until("the bot", |window, _, _| is_usable(window, "bot-open"));
    ui.click("bot-open");
    ui.settle();
    ui.wait_for_session("the chat", |session| !session.is_replaying());
    let id = ui.session().id().clone();
    (ui, id)
}

/// At this width the reply used to reserve three lines and draw four.
#[test]
fn the_private_chat_keeps_the_last_line_inside_the_reply() {
    let (mut ui, id) = open_chat("bot-wrap");
    let reply = "Check the [guide](https://example.org) before running `cargo test`. \
                 You can choose a single test by name or run all the tests in a package. \
                 Use `--release` to run them with optimizations enabled. The output will \
                 include a summary of the results.";
    ui.fake().deliver_messages(
        &id,
        &[
            Delivered::Prompt("How?"),
            Delivered::Post("", reply, Ok(())),
        ],
        "Done",
    );
    ui.wait_until("delivery", |w, _, _| is_visible(w, "post-1"));
    scale_window(&mut ui, 100, (966., 960.));
    let row = ui.bounds_of("post-1");
    ui.act(|window, _| {
        let texts = gpui_kit::base::test_support::texts(window);
        let last = texts
            .iter()
            .find(|t| t.text().ends_with("results."))
            .expect("last line");
        assert!(
            last.visible() && last.bounds().bottom() <= row.bottom(),
            "{:?} in {row:?}",
            last.bounds()
        );
    });
}

pub(super) fn show_details(ui: &mut Harness) {
    ui.click("session-menu");
    click_menu_item(ui, "Show details");
    ui.settle();
}

/// The bot on Discord.
fn bot(fake: &FakeDaemon) -> BotDiscord {
    let bot = fake.bot().expect("the bot");
    bot.discord.expect("it is on Discord")
}

/// Changes the bot on Discord, as Discord or another client does.
fn edit(fake: &FakeDaemon, change: impl FnOnce(&mut BotDiscord)) {
    fake.edit_bot(|bot| {
        let bot = bot.as_mut().expect("the bot");
        change(bot.discord.as_mut().expect("it is on Discord"));
    });
}

/// The levels in the bot's first channel, by account id.
fn levels(fake: &FakeDaemon) -> Vec<(String, BotLevel)> {
    let accounts = bot(fake).channels.remove(0).accounts;
    accounts
        .into_iter()
        .map(|account| (account.id, account.level))
        .collect()
}

/// A bot is added with a name and a face alone, and is there at once. Then
/// its token puts it on Discord: one refused says why and leaves its box
/// empty for another, and the box never says it to a screen reader.
#[test]
fn a_bot_is_added_and_then_put_on_discord() {
    let mut ui = open_page("bot-add");
    ui.click("bot-add");
    ui.wait_until("the name's box", |window, _, _| {
        is_usable(window, "bot-name")
    });
    ui.act(|window, _| assert!(window.try_find("bot-token").is_none()));
    ui.click("bot-add-ok");
    ui.wait_until("that it needs a name", |window, _, _| {
        is_visible(window, "bot-name-line")
    });
    ui.click("bot-face-Cat");
    ui.click("bot-name");
    ui.act(|window, cx| window.input(" helper ", cx));
    ui.click("bot-add-ok");
    ui.wait_until("the bot, and the dialog gone", |window, _, _| {
        label_of(window, "bot-status").as_deref() == Some("Not on Discord")
            && window.try_find("bot-name").is_none()
            && window.try_find("bot-add-channel").is_none()
    });
    assert_eq!(ui.fake().bot(), Some(bot_in_rho()));

    ui.click("bot-add-discord");
    ui.wait_until("the terms", |window, _, _| is_visible(window, "bot-duties"));
    put_on_discord(&mut ui, REFUSED_BOT_TOKEN);
    ui.wait_until("why not", |window, _, _| {
        is_visible(window, "bot-token-line") && is_usable(window, "bot-token-save")
    });
    assert_eq!(ui.fake().bot(), Some(bot_in_rho()));
    assert!(!ui.labels_seen().contains(REFUSED_BOT_TOKEN));
    // Only the new one is sent, so the box was empty.
    put_on_discord(&mut ui, TOKEN);
    ui.wait_until("it on Discord", |window, _, _| {
        is_usable(window, "bot-add-channel")
            && window.try_find("bot-status").is_none()
            && window.try_find("bot-token").is_none()
    });
    assert_eq!(ui.fake().bot().expect("the bot").name, "helper");
    // Whose terms it runs under was said already.
    ui.click("bot-menu");
    click_menu_item(&mut ui, "Replace token…");
    ui.wait_until("the token's box", |window, _, _| {
        is_usable(window, "bot-token")
    });
    ui.act(|window, _| assert!(window.try_find("bot-duties").is_none()));
}

/// Of two accounts with one name, the one picked gets the level. A level
/// refused goes back to what it was, and says so; one another client sets
/// shows. Once both have one, their ids tell them apart.
#[test]
fn a_level_is_the_picked_accounts_and_as_the_daemon_has_it() {
    let mut ui = open_bot("bot-levels", &["c-agents"]);
    // The channel was just added, so its page is open.
    ui.click("bot-channel-add-account-c-agents");
    pick(&mut ui, "u-alex-2");
    let level = "bot-level-c-agents-u-alex-2";
    ui.wait_until("the second alex", |window, _, _| is_usable(window, level));
    let owner = ("u-matt".to_owned(), BotLevel::Work);
    let alex = |level| ("u-alex-2".to_owned(), level);
    assert_eq!(levels(ui.fake()), [owner.clone(), alex(BotLevel::Ask)]);

    let asks = ui.label(level);
    ui.fake().hold(Answers::BotCalls);
    ui.click(level);
    click_menu_item(&mut ui, "No access: Ignored");
    ui.wait_until("the level asked for", |window, _, _| {
        !is_usable(window, level) && label_of(window, level) != asks
    });
    // Discord lost the channel meanwhile, so the daemon says no.
    let channels = bot(ui.fake()).channels;
    edit(ui.fake(), |bot| bot.channels.clear());
    ui.fake().release(Answers::BotCalls);
    ui.wait_until("that it failed", |window, _, _| {
        window.try_find("notice-words").is_some()
    });
    edit(ui.fake(), |bot| bot.channels = channels);
    // Its page closed as the channel went.
    ui.click("bot-channel-row-c-agents");
    ui.wait_until("the level it had", |window, _, _| {
        is_usable(window, level) && label_of(window, level) == asks
    });

    edit(ui.fake(), |bot| {
        let channel = &mut bot.channels[0];
        let other = BotAccount::new("u-alex", "alex", BotLevel::Ask);
        channel.accounts.push(other);
    });
    ui.wait_until("what another client changed", |window, _, _| {
        is_visible(window, "bot-level-c-agents-u-alex")
    });
    let label = ui.label(level).expect("its label");
    assert!(label.contains("u-alex-2"), "told from the other: {label}");
    ui.click(level);
    click_menu_item(&mut ui, "Can start work: Answers, and work you approve");
    ui.wait_until("the level given", |window, _, _| {
        is_usable(window, level)
            && label_of(window, level).is_some_and(|label| label.ends_with("Can start work"))
    });
    assert_eq!(levels(ui.fake())[1], alex(BotLevel::Work));
    ui.click(level);
    click_menu_item(&mut ui, "No access: Ignored");
    ui.wait_until("its row gone", |window, _, _| {
        window.try_find(level).is_none()
    });
    let other = ("u-alex".to_owned(), BotLevel::Ask);
    assert_eq!(levels(ui.fake()), [owner, other]);
}

/// A channel's name opens the session that answers there, which has no row of
/// its own but the bot's, and which names who wrote on Discord as another
/// than the person. Back goes to the bot's chat, also before that was ever
/// opened. Once someone new gets access another session answers, and this one
/// can only be read, or deleted from the Settled shelf.
#[test]
fn a_channels_session_opens_and_is_over_once_another_takes_its_place() {
    let mut ui = open_bot("bot-session", &["c-agents"]);
    open_session_of(&mut ui, "c-agents");
    // Settings fades out.
    ui.settle();
    ui.wait_until("the bot's session", |window, _, _| {
        window.try_find("settings-view").is_none() && is_visible(window, "title-bot")
    });
    let id = ui.session().id().clone();
    let row = SharedString::from(format!("session-local-{id}"));
    ui.act(|window, _| assert!(window.try_find(row.clone()).is_none()));
    ui.fake().deliver_messages(
        &id,
        &[Delivered::Message(
            from_discord("alex", &[("alex", "is it merged?", false)]),
            "[Rho] Account 1 wrote:",
        )],
        "Yes.",
    );
    ui.wait_until("who wrote", |window, _, _| {
        !window.find_all_by_label("alex: is it merged?").is_empty()
    });
    ui.click("title-back");
    ui.wait_for_session("the chat", |session| {
        *session.id() != id && !session.is_replaying()
    });
    assert_eq!(
        ui.fake().bot().and_then(|bot| bot.chat),
        Some(ui.session().id().clone().into())
    );
    // Its Agents tab lists the channel, which is never finished.
    ui.act(|window, cx| window.right_click("bot-local", cx));
    click_menu_item(&mut ui, "Open Agents");
    ui.settle();
    let listed = SharedString::from(format!("agents-item-local-{id}"));
    ui.wait_until("its channel", |window, _, _| {
        is_visible(window, listed.clone()) && window.try_find("agents-finished").is_none()
    });
    // What it asks is reached from the bot's row.
    ui.click("session-local-s1");
    ui.wait_for_session("another session", |session| session.id().as_str() == "s1");
    ui.fake().pose(id.as_str(), Pose::Question("Start work?"));
    ui.wait_until("that the bot needs the person", |window, _, _| {
        label_of(window, "bot-local-status").as_deref() == Some("1 needs you")
    });
    ui.act(|window, _| assert!(window.try_find(row.clone()).is_none()));
    ui.click("bot-local-status");
    ui.wait_for_session("the one that asks", |session| *session.id() == id);
    click_label(&mut ui, "Decline");
    ui.wait_for_session("the declined turn", |session| !session.state().is_busy());
    ui.fake().pose(id.as_str(), Pose::Question("Try again?"));
    ui.wait_until("the question", |window, _, _| {
        !window.find_all_by_label("Decline").is_empty()
    });
    scale_window(&mut ui, 100, (390., 220.));
    assert!(is_whole(&mut ui, "composer-stop"));
    ui.act(|window, _| {
        assert!(is_visible(window, "input-card-body"));
        assert!(window.try_find("questions-toggle").is_none());
    });
    ui.click("composer-stop");
    ui.wait_for_session("the stopped turn", |session| !session.state().is_busy());
    scale_window(&mut ui, 100, (1200., 800.));
    ui.wait_until("the channel after the question", |window, _, _| {
        is_usable(window, "open-in-discord") && window.try_find("composer-stop").is_none()
    });

    edit(ui.fake(), |bot| bot.channels[0].session = None);
    ui.wait_until("it is over", |window, _, _| {
        is_visible(window, "channel-over") && is_visible(window, "toggle-settled")
    });
    ui.click("toggle-settled");
    ui.wait_until("the old session", |window, _, _| {
        label_of(window, row.clone()).is_some_and(|label| label.starts_with("#agents, "))
    });
    shots(&mut ui, "settled");
    ui.act(|window, cx| window.right_click(row.clone(), cx));
    ui.settle();
    assert!(
        !ui.labels_seen().contains("Restore"),
        "nothing continues it"
    );
    click_label(&mut ui, "Delete…");
    click_label(&mut ui, "Delete");
    ui.wait_until("it is deleted", |window, _, _| {
        window.try_find(row.clone()).is_none()
    });
}

/// A channel where the bot misses a permission says which, on its page and
/// among the others.
#[test]
fn a_channel_says_what_the_bot_needs_there() {
    let mut ui = open_bot("bot-lacks", &["c-agents"]);
    edit(ui.fake(), |bot| {
        bot.channels[0].lacks = Some("Read Message History".to_owned());
    });
    let needs = "Needs Read Message History";
    ui.wait_for_label("bot-channel-trouble-c-agents", needs);
    shots(&mut ui, "page");
    ui.click("settings-back");
    ui.wait_until("the same among the channels", |window, _, _| {
        label_of(window, "bot-channel-row-c-agents").is_some_and(|label| label.ends_with(needs))
    });
    shots(&mut ui, "row");
}

/// A daemon that is slow to say which session answers in a channel doesn't
/// take the user from what they opened meanwhile.
#[test]
fn a_late_channel_leaves_what_was_opened_since() {
    let mut ui = open_bot("bot-late", &["c-agents"]);
    ui.fake().hold(Answers::BotCalls);
    open_session_of(&mut ui, "c-agents");
    ui.wait_for_daemon("the ask", |fake| fake.waiting(Answers::BotCalls) == 1);
    ui.settle();
    ui.click("session-local-s1");
    ui.wait_for_session("another session", |session| session.id().as_str() == "s1");
    ui.fake().release(Answers::BotCalls);
    ui.wait_for_daemon("its session", |fake| {
        bot(fake).channels[0].session.is_some()
    });
    ui.settle();
    assert_eq!(ui.session().id().as_str(), "s1");
}

/// A daemon can list a channel before it answers that it is added. Its page
/// opens once, and leaving it is not undone while the answer is out.
#[test]
fn the_page_of_an_added_channel_opens_once() {
    let mut ui = open_bot("bot-added-once", &["c-agents"]);
    ui.click("settings-back");
    ui.click("bot-add-channel");
    ui.wait_until("what to add", |window, _, _| {
        is_visible(window, "bot-pick-c-papers")
    });
    ui.fake().hold(Answers::BotCalls);
    pick(&mut ui, "c-papers");
    ui.wait_for_daemon("the ask", |fake| fake.waiting(Answers::BotCalls) == 1);
    edit(ui.fake(), |bot| {
        let mut added = bot.channels[0].clone();
        added.id = "c-papers".into();
        added.name = "papers".into();
        bot.channels.push(added);
    });
    ui.wait_until("its page", |window, _, _| {
        is_usable(window, "bot-channel-menu-c-papers")
    });
    ui.click("settings-back");
    edit(ui.fake(), |bot| bot.channels[0].name = "robots".into());
    ui.wait_until("the channels, as they are now", |window, _, _| {
        label_of(window, "bot-channel-row-c-agents").is_some_and(|row| row.contains("robots"))
    });
    ui.fake().release(Answers::BotCalls);
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "bot-channel-row-c-papers")));
}

/// Only the private chat takes messages. Even a long channel name leaves
/// room to open the right channel in Discord.
#[test]
fn a_channel_opens_in_discord_instead_of_sending_to_the_bot() {
    let mut ui = open_bot("bot-long-channel", &["c-agents"]);
    edit(ui.fake(), |bot| {
        bot.channels[0].name = "retargeting-".repeat(8);
    });
    open_session_of(&mut ui, "c-agents");
    ui.settle();
    ui.wait_until("the bot's session", |window, _, _| {
        window.try_find("settings-view").is_none() && is_visible(window, "title-bot")
    });
    let pages = [
        ((390., 844.), "phone"),
        ((410., 149.), "strip"),
        ((1200., 800.), "desktop"),
    ];
    for (page, name) in pages {
        scale_window(&mut ui, 100, page);
        shots(&mut ui, name);
        assert!(is_whole(&mut ui, "open-in-discord"), "{name}");
        ui.act(|window, _| assert!(window.try_find("composer-send").is_none()));
    }
    let channel = ui.session().id().clone();
    ui.send("test");
    ui.click("open-in-discord");
    assert_eq!(
        ui.handed.take(),
        [crate::desktop::Handed::Page(
            "https://discord.com/channels/s-lab/c-agents".to_owned()
        )]
    );
    ui.click("title-back");
    ui.wait_for_session("the chat", |session| {
        *session.id() != channel && !session.is_replaying()
    });
    let chat = ui.session().id().clone();
    ui.send("private");
    ui.wait_for_daemon("the private message", |fake| {
        fake.prompts(chat.as_str()) == 1
    });
    assert_eq!(ui.fake().prompts(channel.as_str()), 0);
}

/// The owner moves a channel off a model that can't answer: the session's
/// own controls are there without the message box, and the handoff shows,
/// also with details hidden, until it is done or offers Retry. Nothing
/// typed there is sent. One that is over has no model to pick.
#[test]
fn a_channels_model_changes_without_a_message_box() {
    let mut ui = open_bot("bot-channel-model", &["c-agents"]);
    open_session_of(&mut ui, "c-agents");
    ui.settle();
    ui.wait_until("the bot's session", |window, _, _| {
        window.try_find("settings-view").is_none() && is_visible(window, "title-bot")
    });
    let id = ui.session().id().clone();
    let asked = [Delivered::Message(
        from_discord("alex", &[("alex", "is it merged?", false)]),
        "[Rho] Account 1 wrote:",
    )];
    ui.fake().deliver_messages(&id, &asked, "Yes.");
    ui.wait_for_session("the reply", |session| {
        !session.state().is_busy() && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    for (page, name) in [((390., 844.), "phone"), ((1200., 800.), "desktop")] {
        scale_window(&mut ui, 100, page);
        shots(&mut ui, name);
        for control in ["open-in-discord", "composer-usage", "config-panel"] {
            assert!(is_whole(&mut ui, control), "{control} on {name}");
        }
        ui.act(|window, _| {
            for gone in ["composer", "composer-send", "config-mode"] {
                assert!(window.try_find(gone).is_none(), "{gone} on {name}");
            }
        });
    }

    ui.fake().hand_off_model_changes(&id);
    ui.fake().script_handoff(&id, NextHandoff::Holds);
    handoff::pick(&mut ui, "large");
    ui.wait_for_session("the handoff to run", |session| {
        matches!(handoff::handoffs(session)[..], [(_, HandoffState::Running)])
    });
    let notice = |ui: &mut Harness| {
        let (ix, _) = *handoff::handoffs(&ui.session()).last().expect("a handoff");
        SharedString::from(format!("handoff-{ix}"))
    };
    let running = notice(&mut ui);
    ui.wait_until("that it hands off", |window, _, _| {
        is_visible(window, running.clone())
    });
    shots(&mut ui, "handing-off");
    let ended = ui.bounds_of("ending-0");
    ui.act(|window, _| {
        let handoff = window.find(running.clone()).bounds();
        assert!(ended.bottom() <= handoff.top(), "the turn ended before it");
    });
    ui.fake().finish_handoff(&id);
    ui.wait_for_session("the new model", |session| {
        handoff::runs_on(session, "large")
    });

    ui.fake().deliver_messages(&id, &asked, "Still yes.");
    ui.wait_for_session("another reply", |session| {
        !session.state().is_busy() && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let fails = NextHandoff::Fails("out of quota".to_owned());
    ui.fake().script_handoff(&id, fails);
    handoff::pick(&mut ui, "huge");
    ui.wait_for_session("the handoff to fail", |session| {
        matches!(
            handoff::handoffs(session).last(),
            Some((_, HandoffState::Failed(_)))
        )
    });
    let retry = SharedString::from(format!("{}-retry", notice(&mut ui)));
    ui.wait_until("Retry", |window, _, _| is_usable(window, retry.clone()));
    shots(&mut ui, "failed");
    ui.act(|window, cx| window.click(retry.clone(), cx));
    ui.wait_for_session("the retried handoff", |session| {
        handoff::runs_on(session, "huge")
    });

    ui.send("test");
    ui.settle();
    assert_eq!(ui.fake().prompts(id.as_str()), 0);

    edit(ui.fake(), |bot| bot.channels[0].server.id.clear());
    ui.wait_until("no link, and its model", |window, _, _| {
        window.try_find("open-in-discord").is_none() && is_usable(window, "config-panel")
    });
    edit(ui.fake(), |bot| bot.channels[0].session = None);
    ui.wait_until("it is over", |window, _, _| {
        is_visible(window, "channel-over") && !is_usable(window, "config-panel")
    });
    shots(&mut ui, "over");
}

/// Rho can identify the channel after someone started a message, even
/// while the channel has no usable Discord destination.
#[test]
fn a_late_channel_never_sends_the_draft() {
    for (name, wait, sent) in [
        ("bot-late-draft", Answers::Configures, 0),
        ("bot-late-held", Answers::PromptAnswers, 1),
    ] {
        let mut ui = open_bot(name, &["c-agents"]);
        close_dialogs(&mut ui);
        ui.click("session-local-s1");
        ui.wait_for_session("the session", |session| {
            session.id().as_str() == "s1" && !session.is_replaying()
        });
        ui.fake().hold(wait);
        if matches!(wait, Answers::Configures) {
            ui.click("config-panel");
            ui.click("config-reasoning-high");
            ui.wait_for_daemon("the settings change", |fake| {
                fake.waiting(Answers::Configures) == 1
            });
            ui.send("waiting");
        } else {
            ui.send("report");
            ui.wait_for_daemon("the first prompt", |fake| fake.prompts("s1") == 1);
            ui.type_in("waiting");
            ui.act(|window, cx| window.press("enter", cx));
            assert!(ui.session().held().is_some());
        }
        ui.type_in("test");
        ui.paste(pasted_png(4, 3, [200, 40, 40, 255]));
        ui.wait_until("the attachment", |window, _, _| {
            composer_attachments(window).len() == 1
        });
        edit(ui.fake(), |bot| {
            let channel = &mut bot.channels[0];
            channel.session = Some(SessionId::from("s1").into());
            channel.server.id.clear();
        });
        ui.wait_until("the bot's session", |window, _, _| {
            is_visible(window, "title-bot")
        });
        ui.act(|window, cx| {
            assert!(window.try_find("composer").is_none());
            assert!(window.try_find("open-in-discord").is_none());
            assert_eq!(composer_attachments(window).len(), 1);
            window.press("enter", cx);
        });
        ui.fake().release(wait);
        ui.wait_until("the unsent message warning", |window, _, _| {
            is_visible(window, "session-error")
        });
        ui.wait_for_label("channel-draft", "waiting\n\ntest");
        ui.click("copy-channel-draft");
        let copied = ui
            .cx
            .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some("waiting\n\ntest"));
        assert_eq!(ui.fake().prompts("s1"), sent);
    }
}

/// A channel's session stays the bot's while its machine is away.
#[test]
fn a_channels_session_keeps_its_bot_through_a_lost_connection() {
    let mut ui = open_bot("bot-lost", &["c-agents"]);
    open_session_of(&mut ui, "c-agents");
    ui.settle();
    ui.wait_until("the bot's session", |window, _, _| {
        is_visible(window, "title-bot")
    });
    ui.wait_for_session("it", |session| !session.is_replaying());
    assert!(is_whole(&mut ui, "open-in-discord"));
    ui.fake().crash();
    ui.wait_until("the crash", |window, _, _| {
        is_visible(window, "retry-local")
    });
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "title-bot")));
    assert!(is_whole(&mut ui, "open-in-discord"));
}

/// "2 need you" leads to the Agents tab of the bot's chat, which lists both,
/// also when that chat was never opened.
#[test]
fn channels_that_ask_are_listed_in_a_chat_not_opened_yet() {
    let mut ui = open_bot("bot-asks", &["c-agents", "c-papers"]);
    let mut asks = |channel: &str| {
        open_session_of(&mut ui, channel);
        ui.settle();
        ui.wait_until("the channel's session", |window, _, _| {
            window.try_find("settings-view").is_none() && is_visible(window, "title-bot")
        });
        let id = ui.session().id().clone();
        ui.click("session-local-s1");
        ui.wait_for_session("another session", |session| session.id().as_str() == "s1");
        ui.fake().pose(id.as_str(), Pose::Question("Start work?"));
        open_settings(&mut ui);
        open_settings_page(&mut ui, "Bots");
        id
    };
    let ids = ["c-papers", "c-agents"].map(&mut asks);
    close_dialogs(&mut ui);
    ui.wait_for_label("bot-local-status", "2 need you");
    ui.click("bot-local-status");
    ui.wait_for_session("the chat", |session| {
        session.id().as_str() != "s1" && !ids.contains(session.id())
    });
    ui.settle();
    ui.wait_until("both channels", |window, _, _| {
        let row = |id| SharedString::from(format!("agents-item-local-{id}"));
        ids.iter().all(|id| is_visible(window, row(id)))
    });
}

/// Every row of a list is as tall while its name fits, its control in its
/// middle and inside it, whatever the row holds. A longer name wraps.
#[test]
fn the_rows_of_a_channels_lists_are_all_as_tall() {
    let long = "a name as long as Discord lets one be";
    let mut ui = open_bot("bot-rows", &["c-agents"]);
    edit(ui.fake(), |bot| {
        let channel = &mut bot.channels[0];
        for (id, name) in [
            ("900000000000000012", "john"),
            ("900000000000000977", "john"),
            ("900000000000003012", long),
            ("900000000000004012", long),
            ("900000000000000005", "helper"),
        ] {
            let mut account = BotAccount::new(id, name, BotLevel::Ask);
            account.bot = name == "helper";
            channel.accounts.push(account);
        }
        let path = format!("/work/{}", "deep/".repeat(30));
        channel.can_read = vec![
            BotFolder::new("/w/a".into(), None),
            BotFolder::new(path.into(), None),
            BotFolder::new("/leads/r".into(), Some("Release 2.4".into())),
        ];
    });
    ui.wait_until("the rows", |window, _, _| {
        window.try_find("bot-folder-/leads/r").is_some()
    });
    let channel = bot(ui.fake()).channels.remove(0);
    let accounts = channel.accounts.iter().map(|account| {
        let control = (!account.owner).then(|| format!("bot-level-c-agents-{}", account.id));
        (format!("bot-account-c-agents-{}", account.id), control)
    });
    let folders = channel.can_read.iter().map(|folder| {
        let path = folder.path.display();
        (
            format!("bot-folder-{path}"),
            Some(format!("bot-unread-{path}")),
        )
    });
    let rows: Vec<_> = accounts.chain(folders).collect();
    for window in [(1200., 800.), (390., 844.)] {
        scale_window(&mut ui, 100, window);
        for appearance in [Appearance::Light, Appearance::Dark] {
            ui.cx.update(|cx| {
                let mut settings = cx.global::<Settings>().clone();
                settings.appearance = appearance;
                settings.apply(cx);
            });
            ui.settle();
            ui.act(|window, _| {
                let first = SharedString::from(&rows[0].0);
                let tall = window.find(first).bounds().size.height;
                for (row, control) in &rows {
                    let at = window.find(SharedString::from(row)).bounds();
                    if row.contains("3012") || row.contains("4012") {
                        assert!(at.size.height >= tall, "{row}");
                    } else {
                        assert_eq!(at.size.height, tall, "{row}");
                    }
                    let Some(control) = control else { continue };
                    let control = window.find(SharedString::from(control)).bounds();
                    // Lines of text can end between two pixels.
                    let off = (control.center().y - at.center().y).abs();
                    assert!(off < px(0.5), "{row}: {off:?} off");
                    assert!(control.right() <= at.right(), "{row}");
                }
            });
        }
    }
}

/// Who wrote the last of `messages` in #agents, and them all.
fn from_discord(name: &str, messages: &[(&str, &str, bool)]) -> Origin {
    let said = messages.iter();
    Origin::Discord(Asked {
        name: name.into(),
        channel: "agents".into(),
        messages: said
            .map(|(name, text, bot)| DiscordMessage::new(*name, *text, *bot))
            .collect(),
        older_left_out: false,
        approved: false,
    })
}

/// A turn from Discord shows the last messages it read, as typed, a bot's
/// told from a person's of its name, and never the text made for the model;
/// find reaches into the ones that fold. What the bot sent stays after its
/// turn, whom it @s as typed; one refused shows with details alone, with why.
#[test]
fn a_turn_from_discord_shows_what_was_read_and_posted() {
    const LIMIT: &str = "Limit reached: 5 messages in one turn.";
    let mut ui = open_bot("bot-turn", &["c-agents"]);
    open_session_of(&mut ui, "c-agents");
    ui.settle();
    ui.wait_until("the bot's session", |window, _, _| {
        is_visible(window, "title-bot")
    });
    let id = ui.session().id().clone();
    let read = [
        ("matt", "it went missing", false),
        ("john", "same here", false),
        ("matt", "after a *reconnect*", true),
        ("john", "on wake", false),
        ("john", "@matt-rho which PR?", false),
    ];
    ui.fake().deliver_messages(
        &id,
        &[
            Delivered::Message(from_discord("john", &read), "[Rho] Account 1 wrote:"),
            Delivered::React("👀", Ok(())),
            Delivered::Post("[matt](https://a.test)", "It is **#412**.", Ok(())),
            Delivered::Post("john", "And more.", Err(LIMIT)),
        ],
        "Told John.",
    );
    ui.wait_until("the turn", |window, _, _| {
        !window
            .find_all_by_label("@[matt](https://a.test)")
            .is_empty()
    });
    ui.settle();
    let seen = ui.labels_seen();
    let on_last = |ui: &mut Harness| {
        let mark = ui.bounds_of("reaction-0");
        let last = ui.bounds_of("asked-0-message-4");
        assert!(mark.center().y < last.top() && mark.bottom() > last.top());
    };
    on_last(&mut ui);
    ui.click("asked-0-earlier");
    ui.settle();
    on_last(&mut ui);
    ui.click("asked-0-earlier");
    ui.settle();
    assert!(seen.contains("matt (bot): after a *reconnect*"), "as typed");
    assert!(
        seen.contains("@[matt](https://a.test)"),
        "a name is no link"
    );
    assert!(!seen.contains("[Rho] Account"), "the model's text");
    assert!(!seen.contains("matt: it went missing"), "it folds");
    assert!(!seen.contains(LIMIT), "it looks like nothing was sent");
    ui.act(|window, _| assert!(window.try_find("ending-0").is_none(), "it answered"));
    show_details(&mut ui);
    let refused = format!("Couldn't send: {LIMIT}");
    assert!(ui.labels_seen().contains(&refused));

    // A reaction is an answer, and nobody waits for one in a turn that Rho
    // began.
    let thanks = from_discord("john", &[("john", "thanks", false)]);
    let reacted = vec![
        Delivered::Message(thanks, "[Rho] Account 1 wrote:"),
        Delivered::React("\u{1f44d}", Ok(())),
    ];
    let restart = Delivered::Message(Origin::Rho(RhoNotice::Restart), "Go on.");
    for (turn, wrote) in [(reacted, "Reacted."), (vec![restart], "All done.")] {
        let before = ui.session().entries().len();
        ui.fake().deliver_messages(&id, &turn, wrote);
        ui.wait_for_session("the turn", |session| {
            session.entries().len() > before && !session.state().is_busy()
        });
    }
    ui.settle();
    let seen = ui.labels_seen();
    assert!(!seen.contains("Ended without an answer."));

    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("went missing", cx));
    ui.wait_until("the folded message", |window, _, _| {
        !window.find_all_by_label("matt: it went missing").is_empty()
    });
}

/// The mark opens room above the last writer in a Discord batch. Even the first
/// frame with it keeps the message and the post below it still, unless the whole
/// chat fits. Off screen, it must not move the post being read either.
#[test]
fn a_reaction_leaves_the_reader_in_place() {
    use super::live_line::wheel;
    for place in ["short", "end", "middle", "cut", "above"] {
        let (mut ui, id) = open_chat("bot-reaction");
        let post = Delivered::Post("", "It passed.", Ok(()));
        if place != "short" {
            let mut history = vec![Delivered::Prompt("Run the tests.")];
            history.extend(vec![post.clone(); 20]);
            ui.fake().deliver_messages(&id, &history, "");
            ui.wait_for_session("history", |s| {
                !s.entries().is_empty() && !s.state().is_busy()
            });
        }
        let ix = ui.session().entries().len();
        let group = from_discord(
            "john",
            &[("sam", "Done?", false), ("john", "Ready?", false)],
        );
        let count = if matches!(place, "short" | "end") {
            1
        } else {
            20
        };
        let mut messages = vec![Delivered::Message(group, "Ready?")];
        messages.extend(vec![post; count]);
        ui.fake().start_messages(&id, &messages);
        let last = SharedString::from(format!("post-{}-text", ix + count));
        ui.wait_for_session("the batch", |s| s.entries().len() >= ix + messages.len());
        let first = (count > 1).then(|| ui.bounds_of(last.clone()));
        ui.settle();
        ui.act(|w, _| assert!(is_visible(w, last.clone())));
        if let Some(first) = first {
            assert_eq!(
                first,
                ui.bounds_of(last.clone()),
                "a batch taller than the viewport lands immediately"
            );
        }
        let text = SharedString::from(format!("asked-{ix}-message-1"));
        let view = ui.bounds_of("transcript");
        if matches!(place, "middle" | "cut") {
            wheel(&mut ui, view.size.height.into());
            let here = ui.bounds_of(text.clone());
            let to = if place == "cut" {
                view.top() - here.size.height / 2.
            } else {
                view.center().y
            };
            wheel(&mut ui, (to - here.top()).into());
        }
        let read = if place == "above" { last } else { text };
        let before = ui.bounds_of(read.clone());
        ui.fake().stream(&id, StreamPart::React("👍"));
        ui.wait_for_session("reaction", |s| s.entries().len() > ix + messages.len());
        if place != "short" {
            assert_eq!(ui.bounds_of(read.clone()), before, "{place}");
        }
        ui.cx.advance_clock(Duration::from_millis(80));
        ui.frame();
        if place == "short" {
            let moved = ui.bounds_of(read.clone()).top() - before.top();
            assert!(moved > px(0.) && moved < px(11.), "{moved:?}");
        } else {
            assert_eq!(ui.bounds_of(read.clone()), before, "{place}");
        }
        if place == "middle" {
            let mark = SharedString::from(format!("reaction-{ix}"));
            let away = f32::from(view.size.height);
            wheel(&mut ui, -away);
            ui.act(|w, _| assert!(!is_visible(w, mark.clone())));
            wheel(&mut ui, away);
            let back = ui.bounds_of(mark.clone());
            ui.settle();
            assert_eq!(
                ui.bounds_of(mark),
                back,
                "returning must not replay the pop"
            );
        }
        ui.settle();
        let after = ui.bounds_of(read);
        if place == "short" {
            assert_eq!(after.top() - before.top(), px(11.));
        } else {
            assert_eq!(after, before, "{place}");
        }
    }
}

/// A second click reverses the badge and its space from what was on screen,
/// even if Rho has already confirmed the click or the window changes width.
#[test]
fn a_reaction_reverses_in_place() {
    let (mut ui, id) = open_chat("reaction-motion");
    ui.fake().deliver_messages(
        &id,
        &[
            Delivered::Prompt("Ready?"),
            Delivered::Post("", "Yes.", Ok(())),
        ],
        "",
    );
    ui.wait_for_session("the post", |s| {
        s.entries().len() >= 2 && !s.state().is_busy()
    });
    ui.settle();
    let toggle = |ui: &mut Harness, expected: Option<&str>| {
        hover(ui, "post-1".into());
        ui.click("React-1");
        ui.click("🎉");
        ui.wait_for_session("the confirmed reaction", |s| {
            let marks = rho_ui_core::chat::Marks::new(s.entries(), s.queue(), []);
            marks.get(1).map(|m| m.emoji.as_str()) == expected
        });
    };
    let sample = |ui: &mut Harness, ms| {
        ui.cx.advance_clock(Duration::from_millis(ms));
        ui.frame();
        (
            ui.bounds_of("reaction-1").size.width,
            ui.bounds_of("post-1-text").top(),
        )
    };
    let before = ui.bounds_of("post-1-text").top();
    toggle(&mut ui, Some("🎉"));
    let growing = sample(&mut ui, 80);
    assert!(
        growing.1 > before && growing.1 < before + px(11.),
        "{growing:?}"
    );
    toggle(&mut ui, None);
    assert_eq!(sample(&mut ui, 0), growing);
    let shrinking = sample(&mut ui, 80);
    assert!(shrinking.0 < growing.0 && shrinking.1 < growing.1);
    toggle(&mut ui, Some("🎉"));
    assert_eq!(sample(&mut ui, 0), shrinking);
    ui.act(|w, cx| {
        w.resize(size(px(920.), px(740.)));
        w.bounds_changed(cx);
    });
    assert_eq!(sample(&mut ui, 0).0, shrinking.0);
    ui.settle();
    let full = sample(&mut ui, 0);
    assert!(full.0 > growing.0);
    ui.cx.update(|cx| cx.set_reduce_motion(true));
    toggle(&mut ui, None);
    ui.act(|w, _| assert!(w.try_find("reaction-1").is_none()));
    toggle(&mut ui, Some("🎉"));
    assert_eq!(sample(&mut ui, 0), full);
}

/// The owner's own messages are on the other side from everyone else's, also
/// from those of someone with the same name, and still say who wrote them.
/// Find doesn't stop at a name that isn't drawn.
#[test]
fn the_owners_messages_are_on_their_own_side() {
    let mut ui = open_bot("bot-owner", &["c-agents"]);
    open_session_of(&mut ui, "c-agents");
    ui.settle();
    ui.wait_for_session("the channel", |session| !session.is_replaying());
    let id = ui.session().id().clone();
    let read = [
        ("matt", "is it red?", false),
        ("matt", "it is, since last night", false),
        ("john", "on wake", false),
        ("matt", "@helper which PR?", false),
    ];
    let Origin::Discord(mut asked) = from_discord("matt", &read) else {
        unreachable!()
    };
    for own in [1, 3] {
        asked.messages[own].owner = true;
    }
    let told = Delivered::Message(Origin::Discord(asked), "[Rho] Account 1 wrote:");
    ui.fake().deliver_messages(&id, &[told], "Told.");
    let own = "matt: @helper which PR?";
    ui.wait_until("the messages", |window, _, _| {
        window.try_find_by_label(own).is_some()
    });
    for size in [(1200., 800.), (390., 844.)] {
        scale_window(&mut ui, 100, size);
        ui.act(|window, _| {
            let at = |said| window.try_find_by_label(said).expect(said).bounds();
            let others = ["matt: is it red?", "john: on wake"].map(at);
            for own in ["matt: it is, since last night", own].map(at) {
                for other in others {
                    assert!(own.left() > other.left(), "{size:?}");
                    assert!(own.right() > other.right(), "{size:?}");
                }
            }
        });
    }
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("matt", cx));
    ui.settle();
    ui.act(|window, _| {
        assert_eq!(label_of(window, "find-count").as_deref(), Some("1 of 1"));
    });
}

/// A task the bot wrote for someone is the bot's, in its Markdown, and names
/// who asked, but not as approved unless Rho says so. What another bot asked
/// is that bot's own, as typed.
#[test]
fn a_task_is_told_from_what_a_bot_asked() {
    let (mut ui, id) = open_chat("bot-task");
    let told = |name, by, text| {
        Delivered::Message(from_discord(name, &[(by, text, true)]), "for the model")
    };
    let task = told("john", "helper", "Find the **red** nightly.");
    ui.fake().deliver_messages(&id, &[task], "Looking.");
    ui.wait_until("who asked", |window, _, _| {
        window.try_find("asked-0-asked-for").is_some()
    });
    ui.wait_for_session("its end", |session| !session.state().is_busy());
    let asked = told("robot", "robot", "Is **it** red?");
    ui.fake().deliver_messages(&id, &[asked], "Yes.");
    ui.wait_until("what the bot asked", |window, _, _| {
        (window.try_find_by_label("robot (bot): Is **it** red?")).is_some()
    });
    let session = ui.session();
    let from_user = |entry: &Entry| matches!(entry, Entry::User(_));
    let ix = session.entries().iter().rposition(from_user);
    let ix = ix.expect("what the bot asked");
    let line = SharedString::from(format!("asked-{ix}-asked-for"));
    ui.act(|window, _| assert!(window.try_find(line).is_none()));
    ui.act(|window, cx| window.press("secondary-f", cx));
    // Each as it is drawn: the task without its marks, the question with them.
    for (text, count) in [("the red nightly", "1 of 1"), ("**it**", "1 of 1")] {
        ui.act(|window, cx| {
            window.press("secondary-a", cx);
            window.input(text, cx);
        });
        ui.settle();
        ui.act(|window, _| {
            assert_eq!(
                label_of(window, "find-count").as_deref(),
                Some(count),
                "{text}"
            );
        });
    }
}

/// As the app starts, every session shows at once, but the private chat not
/// before Rho said that it is the bot's, or can't: it would look like any
/// other until then.
#[test]
fn only_the_private_chat_waits_for_the_bot() {
    for (name, bot) in [
        ("bot-start", BotMethods::Served),
        ("bot-start-refused", BotMethods::Refused),
        ("bot-start-older", BotMethods::Missing),
    ] {
        let daemon = FakeDaemon::start(Script {
            bot,
            ..Script::default()
        });
        keep(&daemon, &["s1"]);
        daemon.save_session("chat", Path::new("/home/me/.rho/bot"), "Hi");
        daemon.edit_bot(|bot| *bot = Some(bot_in_rho()));
        daemon.set_bot_chat("chat");
        daemon.hold(Answers::BotCalls);
        let mut ui = Harness::open(name, daemon.target(), Some(daemon), Projects::default());
        ui.wait_until("the other session", |window, _, _| {
            is_visible(window, "session-local-s1")
        });
        let older = bot == BotMethods::Missing;
        ui.act(|window, _| assert_eq!(is_visible(window, "session-local-chat"), older));

        ui.fake().release(Answers::BotCalls);
        let known = bot == BotMethods::Served;
        ui.wait_until("the chat", |window, _, _| {
            let rows = ["bot-local", "session-local-chat"].map(|row| is_visible(window, row));
            rows == [known, !known]
        });
    }
}

/// The bot heads the sidebar before anyone wrote to it. Its row opens the
/// private chat, which has no other, and offers no move, pin or delete; its
/// new name shows wherever the bot does.
#[test]
fn the_bots_row_opens_its_chat_and_renames_it() {
    let mut ui = open_page("bot-row");
    ui.fake().edit_bot(|bot| *bot = Some(bot_in_rho()));
    close_dialogs(&mut ui);
    ui.wait_for_label("bot-local-title", "helper");
    ui.click("bot-local");
    ui.wait_for_session("its chat", |session| !session.is_replaying());
    let id = ui.session().id().clone();
    ui.settle();
    ui.act(|window, _| {
        let own = SharedString::from(format!("session-local-{id}"));
        assert!(window.try_find(own).is_none(), "one row alone");
    });

    ui.act(|window, cx| window.right_click("bot-local", cx));
    ui.settle();
    ui.act(|window, _| {
        for offered in ["Pin", "Settle", "Snooze", "Delete…"] {
            assert!(window.find_all_by_label(offered).is_empty(), "{offered}");
        }
    });
    click_menu_item(&mut ui, "Rename…");
    ui.settle();
    ui.act(|window, cx| window.input("aide", cx));
    ui.click("bot-add-ok");
    ui.wait_for_label("bot-local-title", "aide");
    ui.click("session-menu");
    click_menu_item(&mut ui, "Rename…");
    ui.settle();
    ui.act(|window, cx| window.input("helper", cx));
    ui.click("bot-add-ok");
    ui.wait_for_label("bot-local-title", "helper");
    ui.wait_until("the dialog gone", |window, _, _| {
        window.try_find("bot-add-ok").is_none()
    });
}

/// What the bot runs is listed in the panel alone, with or without details.
/// A subagent has to be there too, as nothing else on the page stops it.
#[test]
fn what_a_bot_runs_shows_and_stops_in_the_panel_alone() {
    let mut ui = open_bot("bot-background", &["c-agents"]);
    let mut last = None;
    for (open, step) in [(None, "channel"), (Some("title-back"), "chat")] {
        match open {
            Some(back) => ui.click(back),
            None => open_session_of(&mut ui, "c-agents"),
        }
        // Settings fades out.
        ui.settle();
        ui.wait_until("the bot's session", |window, cx, app| {
            window.try_find("settings-view").is_none()
                && app.active_session().is_some_and(|view| {
                    let view = view.read(cx);
                    let session = view.session();
                    view.bot_session().is_some()
                        && Some(session.id()) != last.as_ref()
                        && !session.is_replaying()
                })
        });
        let id = ui.session().id().clone();
        ui.send_from_elsewhere(id.as_str(), "subagent", Send::Prompt);
        ui.wait_for_session("the turn to end with its subagent running", |session| {
            session.state() == &RunState::Idle && !session.background().is_empty()
        });
        // Shows details, then hides them again.
        for _ in 0..2 {
            ui.act(|window, _| assert!(!is_visible(window, "background-0"), "{step}"));
            show_details(&mut ui);
        }
        open_from_menu(&mut ui, "Background work · 1 running");
        ui.settle();
        ui.act(|window, _| {
            assert!(is_visible(window, "panel-background-0"), "{step}");
            assert!(!is_visible(window, "background-0"), "{step}");
        });
        shots(&mut ui, step);
        ui.click("panel-background-stop-0");
        ui.wait_for_session("the stop", |session| {
            session.background()[0].status() == BackgroundStatus::Cancelled
        });
        last = Some(id);
    }
}

/// The private chat shows what the person wrote and what the bot sent or
/// reacted with. What it did and wrote for itself shows with details alone,
/// but find finds none of that without them.
#[test]
fn the_private_chat_shows_only_what_was_said() {
    let (mut ui, id) = open_chat("bot-chat");
    ui.wait_until("whose chat it is", |window, _, _| {
        !window.find_all_by_label("helper").is_empty()
    });
    ui.fake().deliver_messages(
        &id,
        &[
            Delivered::Prompt("What did John want?"),
            Delivered::Post("", "He asked about the fix.", Ok(())),
            // It joins the turn, which has its answer.
            Delivered::Prompt("Thanks"),
            Delivered::React("\u{1f44d}", Ok(())),
        ],
        "I told them about John.",
    );
    ui.wait_until("the reaction", |window, _, _| {
        !window
            .find_all_by_label("Reacted with \u{1f44d}")
            .is_empty()
    });
    ui.settle();
    let mark = ui.bounds_of("reaction-2");
    let text = ui.bounds_of("user-2");
    assert!(mark.center().y < text.top() && mark.right() < text.left());
    let has_details = |window: &Window| {
        let mut ids = (0..9).map(|ix| SharedString::from(format!("reply-{ix}")));
        let wrote = ids.any(|id| window.try_find(id).is_some());
        (wrote, window.try_find("worked-1").is_some())
    };
    ui.act(|window, _| assert_eq!(has_details(window), (false, false)));
    ui.act(|window, _| {
        assert!(window.try_find("post-1").is_some());
    });
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("about", cx));
    ui.settle();
    ui.act(|window, _| {
        assert_eq!(label_of(window, "find-count").as_deref(), Some("1 of 1"));
    });
    show_details(&mut ui);
    ui.act(|window, _| assert_eq!(has_details(window), (true, true)));
    ui.toggle_pane("toggle-right-panel");
    ui.click("panel-surfaces");
    ui.wait_until("the bot’s work surfaces", |window, _, _| {
        !menu_labels(window).is_empty()
    });
    ui.act(|window, _| {
        let labels = menu_labels(window);
        let offered = |name: &str| labels.iter().any(|label| label == name);
        assert!(offered("Context") && offered("Files"));
        // It is the bot's only conversation, and its folder no repository.
        assert!(!offered("Side chat") && !offered("Changes"));
    });
}

/// What the bot posts on Discord from its private chat is a line there, one
/// for those in a row, that says if it failed and opens the whole of it.
#[test]
fn a_post_to_a_channel_is_a_line_that_opens_it() {
    const FIXED: &str = "The fix is out in **0.34.1**.";
    const WHY: &str = "Not confirmed. Nothing sent.";
    let mut ui = open_bot("bot-post-to", &["c-agents"]);
    ui.click("settings-back");
    ui.click("bot-open");
    ui.settle();
    ui.wait_for_session("the chat", |session| !session.is_replaying());
    let id = ui.session().id().clone();
    let url = "https://discord.com/channels/s-lab/c-agents/1";
    ui.fake().deliver_messages(
        &id,
        &[
            Delivered::Prompt("Tell #agents that the fix is out."),
            Delivered::PostTo("c-agents", "u-matt", FIXED, Ok(url)),
            Delivered::PostTo("c-agents", "u-matt", "Update when you can.", Ok(url)),
        ],
        "I posted it. John also asked for a changelog, so tell me if you want one.",
    );
    ui.wait_for_session("its end", |session| {
        session.entries().len() > 3 && !session.state().is_busy()
    });
    ui.fake().deliver_messages(
        &id,
        &[
            Delivered::Prompt("Thank them too."),
            Delivered::PostTo("c-agents", "u-matt", "Thanks!", Err(WHY)),
            Delivered::PostTo("c-agents", "u-matt", "Thank you.", Ok(url)),
        ],
        "",
    );
    ui.wait_for_label("posted-5", "Couldn't post to #agents");
    ui.wait_for_session("its end", |session| !session.state().is_busy());
    ui.settle();
    ui.shot("wide");
    assert_eq!(ui.label("posted-1").as_deref(), Some("2 posts to #agents"));
    assert_eq!(ui.label("posted-6").as_deref(), Some("Posted to #agents"));

    let open = |ui: &mut Harness, line| {
        ui.click(line);
        ui.wait_until("the post", |window, _, _| {
            is_usable(window, "messages-close")
        });
        ui.settle();
    };
    open(&mut ui, "posted-1");
    ui.shot("open");
    assert_eq!(ui.label("said-0").as_deref(), Some(FIXED));
    assert_eq!(ui.label("said-0-mentions").as_deref(), Some("@matt"));
    ui.act(|window, _| assert!(is_visible(window, "said-1-discord")));
    ui.click("messages-close");
    scale_window(&mut ui, 100, (390., 700.));
    ui.settle();
    ui.shot("phone");
    open(&mut ui, "posted-5");
    ui.shot("failed-phone");
    assert_eq!(ui.label("said-0-failed").as_deref(), Some(WHY));
}

/// Cancelling a quote keeps the draft. Replying to a different post sends
/// that quote with the text, while a reaction stays on the original post.
#[test]
fn bot_actions_follow_the_chosen_post() {
    let (mut ui, id) = open_chat("bot-actions");
    let first = Delivered::Post("", "The tests passed.", Ok(()));
    let next = Delivered::Post("", "Should I publish?", Ok(()));
    ui.fake().deliver_messages(&id, &[first, next], "");
    ui.wait_until("both posts", |w, _, _| is_visible(w, "post-2"));
    ui.wait_for_session("idle", |s| !s.state().is_busy());
    ui.settle();

    hover(&mut ui, "post-1".into());
    ui.click("Reply-1");
    ui.type_in("Not yet.");
    ui.click("cancel-reply");
    assert!(!shows(&mut ui, "cancel-reply"));
    assert_eq!(ui.composer_text(), "Not yet.");

    hover(&mut ui, "post-2".into());
    ui.click("Reply-2");
    assert!(shows(&mut ui, "cancel-reply"));
    ui.act(|w, cx| w.press("enter", cx));
    ui.wait_for_session("the sent reply", |s| {
        s.entries()
            .iter()
            .any(|entry| matches!(entry, Entry::User(user) if user.words() == "Not yet."))
            && !s.state().is_busy()
    });
    let session = ui.session();
    let (ix, quote) = session
        .entries()
        .iter()
        .enumerate()
        .find_map(|(ix, entry)| match entry {
            Entry::User(user) => rho_ui_core::chat::quote(user.about()).map(|quote| (ix, quote)),
            _ => None,
        })
        .expect("a reply");
    assert_eq!(quote.text, "Should I publish?");
    let sent = SharedString::from(format!("quote-{ix}"));
    ui.wait_until("the sent quote", |w, _, _| is_visible(w, sent.clone()));
    assert!(!shows(&mut ui, "cancel-reply"));

    hover(&mut ui, "post-1".into());
    ui.click("React-1");
    ui.click("🎉");
    ui.wait_for_session("the sent reaction", |s| {
        s.entries().iter().any(|entry| {
            matches!(entry, Entry::User(user) if rho_ui_core::chat::is_reaction(user.about()))
        })
    });
    assert!(shows(&mut ui, "reaction-1"));
    assert!(!shows(&mut ui, "reaction-2"));
}

/// Hover still reaches the menu, but cannot start a private reply or
/// reaction in a channel.
#[test]
fn bot_actions_need_a_private_chat() {
    let mut ui = open_bot("bot-channel-actions", &["c-agents"]);
    open_session_of(&mut ui, "c-agents");
    ui.settle();
    ui.wait_for_session("the channel", |s| !s.is_replaying());
    let id = ui.session().id().clone();
    let post = Delivered::Post("", "Ready.", Ok(()));
    ui.fake().deliver_messages(&id, &[post], "");
    ui.wait_until("the post", |w, _, _| is_visible(w, "post-1"));
    ui.settle();
    hover(&mut ui, "post-1".into());
    assert!(shows(&mut ui, "post-1-menu"));
    assert!(!shows(&mut ui, "React-1"));
    assert!(!shows(&mut ui, "Reply-1"));
}

/// The text on the clipboard.
fn copied(ui: &mut Harness) -> String {
    let item = ui.cx.update(|cx| cx.read_from_clipboard());
    item.and_then(|item| item.text()).unwrap_or_default()
}

/// Whether `id` can be seen once `ui` is at rest.
fn shows(ui: &mut Harness, id: &'static str) -> bool {
    ui.settle();
    let mut shows = false;
    ui.act(|window, _| shows = is_visible(window, id));
    shows
}

/// In a bot's chat each message has a ⋯ menu beside its time, for a mouse, a
/// finger and the keyboard, and both stay while the menu is open. Copy there
/// takes the message as it was written, with whom it @s. Nothing moves as they
/// come, and an old message still has its time after a restart.
#[test]
fn a_bots_chat_copies_its_messages_from_a_menu() {
    const TOLD: &str = "Tell #agents that the **fix** is out.";
    const POSTED: &str = "The fix is out in **0.34.1**.\n\n- Update with `rho update`.";
    let places = |ui: &mut Harness| {
        ["user-0", "post-1", "post-1-text", "post-2", "post-2-text"].map(|id| ui.bounds_of(id))
    };
    let mut ui = open_bot("bot-copy", &["c-agents"]);
    ui.click("settings-back");
    ui.click("bot-open");
    ui.settle();
    ui.wait_for_session("the chat", |session| !session.is_replaying());
    let id = ui.session().id().clone();
    let told = [
        Delivered::Prompt(TOLD),
        Delivered::Post("matt", POSTED, Ok(())),
        // It has John in its text, so not above it again.
        Delivered::Post("john", "@john it is out.", Ok(())),
    ];
    ui.fake().deliver_messages(&id, &told, "");
    ui.wait_until("the posts", |window, _, _| is_visible(window, "post-2"));
    ui.wait_for_session("its end", |session| !session.state().is_busy());
    let mut ui = ui.reopen_on(
        "bot-copy",
        Machines {
            dir: Some(LaunchDir::Default(None)),
            ..Machines::default()
        },
    );
    ui.wait_until("the chat again", |window, _, _| {
        is_visible(window, "post-2")
    });

    let messages = [
        (
            "post-1",
            "post-1-more",
            "post-1-menu",
            format!("@matt\n{POSTED}"),
        ),
        (
            "post-2",
            "post-2-more",
            "post-2-menu",
            "@john it is out.".to_owned(),
        ),
        ("user-0", "user-0-more", "user-0-menu", TOLD.to_owned()),
    ];
    for (size, step) in [((1200., 800.), "wide"), (narrow_window::PHONE, "phone")] {
        let phone = step == "phone";
        let reach = |ui: &mut Harness, id: &'static str| {
            if phone {
                tap(ui, &id.into());
            } else {
                hover(ui, id.into());
            }
        };
        scale_window(&mut ui, 100, size);
        for (row, more, menu, text) in &messages {
            // Nothing is under the pointer, nor was it tapped.
            reach(&mut ui, "composer");
            assert_eq!(
                shows(&mut ui, more),
                *row == "post-2",
                "{more} at rest, {step}"
            );
            let was = places(&mut ui);
            reach(&mut ui, row);
            assert!(shows(&mut ui, more), "{more} once reached for, {step}");
            assert_eq!(places(&mut ui), was, "{row} once reached for, {step}");
            if *row == "post-1" {
                shots(&mut ui, step);
            }
            if phone {
                tap(&mut ui, &(*menu).into());
            } else {
                ui.click(menu);
            }
            ui.wait_until("the menu", |window, _, _| {
                !window.find_all_by_role(gpui_kit::Role::MenuItem).is_empty()
            });
            if !phone {
                // On its way to the menu the pointer leaves the row.
                hover(&mut ui, "composer".into());
            }
            assert!(shows(&mut ui, more), "{more} under its menu, {step}");
            if *row == "post-1" {
                shots(&mut ui, &format!("{step}-menu"));
            }
            click_menu_item(&mut ui, "Copy text");
            assert_eq!(&copied(&mut ui), text, "{row}, {step}");
        }
    }

    // The keyboard reaches it too.
    scale_window(&mut ui, 100, (1200., 800.));
    hover(&mut ui, "composer".into());
    let mut presses = 0;
    while !shows(&mut ui, "post-1-more") {
        ui.act(|window, cx| window.press("tab", cx));
        presses += 1;
        assert!(presses < 100, "Tab never reached the message's menu");
    }
    // From React, past Reply to the menu.
    for key in ["tab", "tab", "enter", "down", "enter"] {
        ui.act(|window, cx| window.press(key, cx));
        ui.settle();
    }
    assert_eq!(copied(&mut ui), messages[0].3);
}

/// The bot's checklist is left out of its chat, where an ordinary session
/// shows it.
#[test]
fn a_chat_leaves_out_the_bots_checklist() {
    let (mut ui, _) = open_chat("bot-todo");
    ui.send("flaky");
    ui.wait_for_session("its checklist", |session| !session.plan().is_empty());
    ui.settle();
    shots(&mut ui, "chat");
    ui.act(|window, _| assert!(window.try_find("plan").is_none()));

    new_session_with(&mut ui, "flaky");
    ui.wait_until("an ordinary session's checklist", |window, _, _| {
        is_visible(window, "plan")
    });
}

/// On a phone, how a turn ended stands clear of the line with the time and the
/// menu under the turn's last message.
#[test]
fn a_turns_ending_stands_clear_of_its_last_messages_menu() {
    let (mut ui, id) = open_chat("bot-ending-menu");
    scale_window(&mut ui, 100, narrow_window::PHONE);
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    let done = rho_ui_core::ToolStatus::Done;
    ui.fake()
        .stream(&id, StreamPart::Post(done, Some("On it.")));
    ui.fake().stream(&id, StreamPart::FailedWith("no route"));
    ui.wait_until("that it failed", |window, _, _| {
        is_visible(window, "ending-0")
    });
    tap(&mut ui, &"post-1".into());
    ui.settle();
    shots(&mut ui, "phone");
    assert!(ui.bounds_of("post-1-more").bottom() <= ui.bounds_of("ending-0").top());
}

/// A bot's message draws what a reply does: a picture by path shows, at its own
/// size however short the text beside it, and a file's path links to the file.
#[test]
fn a_bots_message_draws_its_picture_and_links_its_file() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = rho_ui_core::platform::canonicalize(dir.path()).expect("it resolves");
    let plot = home.join("bot/plot.png");
    std::fs::create_dir(home.join("bot")).expect("make the bot's folder");
    std::fs::write(&plot, crate::attachments::png(640, 320, BLUE)).expect("write the picture");
    // Markdown reads a Windows path's `\.` as an escaped dot.
    let plot = plot.display().to_string().replace('\\', "/");
    let ui = open_page("bot-picture");
    ui.fake().set_rho_home(&home);
    let (mut ui, id) = open_chat_from(ui);
    let picture = format!("Here:\n\n![The plot]({plot})");
    let path = format!("It is in `{plot}`.");
    ui.fake().deliver_messages(
        &id,
        &[
            Delivered::Prompt("Plot it."),
            Delivered::Post("", &picture, Ok(())),
            Delivered::Post("", &path, Ok(())),
        ],
        "",
    );
    ui.wait_until("the messages", |window, _, _| is_visible(window, "post-2"));
    ui.wait_for_session("its end", |session| !session.state().is_busy());
    ui.settle();
    for (size, step) in [((1200., 800.), "wide"), ((390., 700.), "phone")] {
        scale_window(&mut ui, 100, size);
        ui.wait_until("the picture", |window, _, _| {
            (window.try_find("picture"))
                .is_some_and(|picture| picture.visible() && picture.bounds().size.width > px(200.))
        });
        ui.wait_until("the link", |window, _, _| {
            let links = window.find_all_by_label("plot.png");
            links.iter().any(gpui_kit::test::ElementSnapshot::visible)
        });
        ui.settle();
        ui.shot(step);
    }
}

/// Reading older posts keeps both the activity and the page in place.
#[test]
fn bot_activity_above_the_end() {
    use rho_ui_core::ToolStatus as Status;
    let (mut ui, id) = open_chat("bot-page");
    for _ in 0..12 {
        ui.fake().deliver_messages(
            &id,
            &[
                Delivered::Prompt("Ready?"),
                Delivered::Post("", "Yes.", Ok(())),
            ],
            "",
        );
    }
    ui.wait_for_session("history", |s| {
        s.entries().len() >= 24 && !s.state().is_busy()
    });
    ui.send("stream");
    ui.wait_for_session("turn", |s| s.running_turn().is_some());
    ui.fake()
        .stream(&id, StreamPart::Post(Status::Pending, None));
    ui.wait_for_label("live-line", "Typing");
    ui.settle();
    let anchor = ui.bounds_of("live-line").origin;
    super::live_line::wheel(&mut ui, 600.);
    ui.shot("reading");
    assert!(super::live_line::is_seen(&mut ui, "jump-to-latest"));
    assert_eq!(ui.bounds_of("live-line").origin, anchor);
    let post = ui.bounds_of("post-16");
    assert!(post.bottom() <= anchor.y);
    ui.fake()
        .stream(&id, StreamPart::Post(Status::Done, Some("Done.")));
    ui.wait_for_label("live-line", "Working");
    ui.halfway();
    assert_eq!(ui.bounds_of("post-16"), post);
    assert_eq!(ui.bounds_of("live-line").origin, anchor);
    ui.fake().stream(&id, StreamPart::Done(""));
    ui.wait_until("finished", |w, _, _| !is_visible(w, "live-line"));
    ui.settle();
    ui.shot("idle");
    assert_eq!(ui.bounds_of("post-16"), post);
}

fn reconnect_chat(ui: &mut Harness, id: &SessionId) {
    let attached = ui.fake().attaches(id.as_str());
    ui.fake().fall_behind(id);
    ui.wait_for_daemon("reattach", |fake| fake.attaches(id.as_str()) > attached);
    ui.wait_for_session("caught up", |session| !session.is_replaying());
}

/// What the bot sent while the chat followed nothing shows once it is back.
#[test]
fn an_answer_that_came_while_away_shows() {
    let (mut ui, id) = open_chat("bot-away");
    let answered = [
        Delivered::Prompt("How?"),
        Delivered::Post("", "Like this.", Ok(())),
    ];
    ui.fake().deliver_messages(&id, &answered, "Done");
    ui.wait_until("an answer", |w, _, _| is_visible(w, "post-1"));
    ui.settle();
    let entries = ui.session().entries().len();
    let attached = ui.fake().attaches(id.as_str());
    ui.fake().fall_behind(&id);
    let asked = [
        Delivered::Prompt("And now?"),
        Delivered::Post("", "Now too.", Ok(())),
    ];
    ui.fake().deliver_messages(&id, &asked, "Done");
    ui.wait_for_daemon("reattach", |fake| fake.attaches(id.as_str()) > attached);
    let sent = SharedString::from(format!("post-{}", entries + 1));
    ui.wait_until("what it sent", |w, _, _| is_visible(w, sent.clone()));
}

/// Dots end with the post, not the turn. Only a new live delivery moves,
/// never an update to an old reply or one restored from history.
#[test]
fn bot_activity() {
    use rho_ui_core::ToolStatus as Status;
    let (mut ui, id) = open_chat("bot-activity");
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.fake().stream(&id, StreamPart::Thought("private"));
    ui.wait_for_label("live-line", "Working");
    ui.shot("working");
    ui.fake().stream(&id, StreamPart::Read);
    ui.cx.advance_clock(Duration::from_millis(570));
    ui.shot("read");
    assert_eq!(ui.label("live-line").as_deref(), Some("Working"));
    ui.fake()
        .stream(&id, StreamPart::Post(Status::Pending, None));
    ui.wait_for_label("live-line", "Typing");
    ui.wait_for_label("bot-local", "helper, Rho chat, Typing");
    ui.shot("typing");
    reconnect_chat(&mut ui, &id);
    ui.settle();
    assert!(ui.session().running_turn().is_some());
    assert_eq!(ui.label("live-line").as_deref(), Some("Typing"));
    ui.fake()
        .stream(&id, StreamPart::Post(Status::Running, None));
    ui.cx.advance_clock(Duration::from_millis(270));
    ui.shot("sending");
    assert_eq!(ui.label("live-line").as_deref(), Some("Typing"));
    ui.fake().stream(
        &id,
        StreamPart::Post(Status::Done, Some("John asked about the fix.")),
    );
    ui.wait_until("delivery", |w, _, _| is_visible(w, "post-3"));
    assert_eq!(ui.label("live-line").as_deref(), Some("Working"));
    let end = landing(&mut ui);
    ui.fake().stream(&id, StreamPart::Post(Status::Done, None));
    ui.fake().stream(&id, StreamPart::Done(""));
    ui.wait_until("finished", |w, _, _| !is_visible(w, "live-line"));
    assert_eq!(ui.bounds_of("post-3-text"), end);
    ui.click("session-local-s1");
    ui.settle();
    ui.click("bot-local");
    ui.wait_until("remounted", |w, _, _| is_visible(w, "post-3"));
    ui.shot("remount");
    assert_eq!(ui.bounds_of("post-3-text"), end);
    reconnect_chat(&mut ui, &id);
    ui.shot("reconnect");
    assert_eq!(ui.bounds_of("post-3-text"), end);
    ui = ui.reopen_on(
        "bot-history",
        Machines {
            dir: Some(LaunchDir::Default(None)),
            ..Machines::default()
        },
    );
    ui.wait_until("history", |w, _, _| is_visible(w, "post-3"));
    ui.shot("history");
    assert_eq!(ui.bounds_of("post-3-text"), end);
    ui.cx.update(|cx| cx.set_reduce_motion(true));
    ui.send("stream");
    ui.wait_for_session("another turn", |session| session.running_turn().is_some());
    ui.fake()
        .stream(&id, StreamPart::Post(Status::Pending, None));
    ui.wait_for_label("live-line", "Typing");
    ui.shot("reduced-typing");
    let post = format!("post-{}", ui.session().entries().len() - 1);
    ui.fake()
        .stream(&id, StreamPart::Post(Status::Done, Some("It's fixed.")));
    ui.wait_until("reduced delivery", |w, _, _| {
        label_of(w, "live-line").as_deref() == Some("Working")
    });
    ui.shot("reduced");
    let post = format!("{post}-text");
    let delivered = ui.bounds_of(post.clone());
    ui.settle();
    ui.shot("reduced-end");
    assert_eq!(ui.bounds_of(post), delivered);
    ui.fake().stream(&id, StreamPart::Done(""));
    for status in [Status::Failed, Status::Cancelled] {
        ui.wait_for_session("idle", |session| !session.state().is_busy());
        ui.send("stream");
        ui.wait_for_session("next turn", |session| session.running_turn().is_some());
        ui.fake()
            .stream(&id, StreamPart::Post(Status::Pending, None));
        ui.wait_for_label("live-line", "Typing");
        if status == Status::Cancelled {
            ui.fake().fall_behind(&id);
        }
        ui.fake().stream(&id, StreamPart::Post(status, None));
        ui.wait_for_label("live-line", "Working");
        ui.fake().stream(&id, StreamPart::Done(""));
    }
}

fn landing(ui: &mut Harness) -> Bounds<Pixels> {
    ui.shot("arrival");
    let row = ui.bounds_of("post-3");
    let start = ui.bounds_of("post-3-text");
    ui.cx.advance_clock(Duration::from_millis(50));
    ui.shot("middle");
    let middle = ui.bounds_of("post-3-text");
    ui.settle();
    ui.shot("landed");
    let end = ui.bounds_of("post-3-text");
    assert_eq!(
        ui.bounds_of("post-3"),
        row,
        "the row has its final place throughout"
    );
    assert!(
        start.top() > middle.top() && middle.top() >= end.top(),
        "{start:?}, {middle:?}, {end:?}"
    );
    assert_eq!(start.size, end.size);
    end
}

/// The end of a turn in its private chat is told while the person is away,
/// but only what needs them is counted.
#[test]
fn a_turns_end_in_the_private_chat_is_told_but_not_counted() {
    let (mut ui, id) = open_chat("bot-told");
    let id = id.as_str();
    ui.blur();
    ui.fake().pose(id, Pose::Working);
    ui.wait_for_label("bot-local", "helper, Rho chat, Working");
    ui.fake().finish(id);
    ui.wait_for_label("bot-local-status", "Unread");
    let ended = ("helper".to_owned(), "bot-local".to_owned());
    assert_eq!(told(&mut ui), (0, vec![ended.clone()]));
    ui.fake().pose(id, Pose::Question("Which one?"));
    ui.wait_for_label("bot-local-status", "Needs you");
    assert_eq!(told(&mut ui), (1, vec![ended.clone(), ended]));
}

/// Its chats have no turn ticks, whatever Settings says, and ask for no tree
/// to draw them from, nor does one the app starts with, before Rho has said
/// whose it is; other sessions still do.
#[test]
fn a_bots_chats_have_no_turn_ticks_and_ask_for_no_tree() {
    for (name, is_channel) in [("bot-ticks-chat", false), ("bot-ticks-channel", true)] {
        let mut ui = open_bot(name, &["c-agents"]);
        ui.fake().hold(Answers::Trees);
        if is_channel {
            open_session_of(&mut ui, "c-agents");
        } else {
            ui.click("settings-back");
            ui.click("bot-open");
        }
        ui.settle();
        ui.wait_for_session("the chat", |session| !session.is_replaying());
        let id = ui.session().id().clone();
        for _ in 0..4 {
            ui.fake().deliver_messages(
                &id,
                &[
                    Delivered::Prompt("And now?"),
                    Delivered::Post("", "Now too.", Ok(())),
                ],
                "",
            );
        }
        ui.wait_for_session("four turns", |session| {
            let asked = |entry: &&Entry| matches!(entry, Entry::User(_));
            session.entries().iter().filter(asked).count() == 4 && !session.state().is_busy()
        });
        ui.settle();
        ui.act(|window, cx| {
            assert!(cx.global::<Settings>().turn_ticks);
            assert!(window.try_find("turn-rail").is_none());
        });
        assert_eq!(ui.fake().waiting(Answers::Trees), 0, "{name}");

        if !is_channel {
            ui = start_on_unsaid(ui, name, &id);
        }
        ui.click("session-local-s1");
        ui.wait_for_daemon("its tree", |fake| fake.waiting(Answers::Trees) == 1);
    }
}

/// Starts the app again on `chat`, whose trees are held, and has Rho say
/// only later that it is its bot's: no tree is asked for before or after.
fn start_on_unsaid(ui: Harness, name: &'static str, chat: &SessionId) -> Harness {
    ui.fake().hold(Answers::BotCalls);
    let machines = Machines {
        dir: Some(LaunchDir::Default(None)),
        ..Machines::default()
    };
    let mut ui = ui.reopen_on(name, machines);
    ui.wait_for_session("the chat again", |session| {
        session.id() == chat && !session.entries().is_empty() && !session.is_replaying()
    });
    ui.settle();
    assert_eq!(ui.fake().waiting(Answers::Trees), 0, "whose unsaid");
    ui.fake().release(Answers::BotCalls);
    ui.wait_until("whose it is", |window, _, _| is_visible(window, "post-1"));
    ui.settle();
    assert_eq!(ui.fake().waiting(Answers::Trees), 0, "reopened");
    ui
}

/// The private chat adds nothing to a turn that sent nothing, whoever began
/// it: not what the bot wrote, that it wasn't sent, nor Rho's reminder of
/// that, which details show. What it sends after the reminder shows.
#[test]
fn a_turn_that_sends_nothing_shows_only_with_details() {
    let (mut ui, id) = open_chat("bot-silent");
    // The list draws only what is in view.
    scale_window(&mut ui, 100, (1000., 2400.));
    let session = Origin::Session {
        id: "w1".into(),
        title: Some("Fix the scrolling".to_owned()),
        on: None,
    };
    let refused = Delivered::Post("", "Nobody got this.", Err("It is too long."));
    let again = FakeCard {
        id: "n-reminder-2",
        ..REMINDED
    };
    // What came in each turn, and what the bot wrote last.
    let silent = [
        (vec![Delivered::Prompt("Ok, thanks."), refused], "Noted."),
        (
            vec![Delivered::Prompt("Good night."), Delivered::Card(&REMINDED)],
            "No answer needed.",
        ),
        (vec![Delivered::Prompt("Hm.")], ""),
        (vec![Delivered::Card(&ANSWERED)], "Blue it is."),
        (vec![Delivered::Message(session, "It's merged.")], "Merged."),
    ];
    let says = Delivered::Post("", "They pass.", Ok(()));
    let answered = vec![
        Delivered::Prompt("And the tests?"),
        Delivered::Card(&again),
        says,
    ];
    for (delivered, reply) in silent.iter().chain([&(answered, "I told him.")]) {
        let before = ui.session().entries().len();
        ui.fake().deliver_messages(&id, delivered, reply);
        ui.wait_for_session("the turn", |session| {
            session.entries().len() > before && !session.state().is_busy()
        });
    }
    ui.settle();
    ui.shot("plain");
    let shown = |ui: &mut Harness| {
        let mut shown = Vec::new();
        ui.act(|window, _| {
            let drawn = gpui_kit::base::test_support::texts(window);
            shown.extend(drawn.iter().map(|text| text.text().to_string()));
        });
        shown
    };
    let has = |texts: &[String], text: &str| texts.iter().any(|it| it == text);
    let plain = shown(&mut ui);
    let hidden = ["Noted.", "No answer needed.", "Blue it is.", "Merged."];
    for text in hidden {
        assert!(!has(&plain, text), "{text}");
    }
    assert!(has(&plain, "They pass."));
    let reminders = |window: &Window| window.find_all_by_label(REMINDED.title).len();
    ui.act(|window, _| {
        assert_eq!(reminders(window), 0);
        let endings = (0..=silent.len()).map(|turn| format!("ending-{turn}"));
        let mut endings = endings.map(SharedString::from);
        assert!(endings.all(|ending| window.try_find(ending).is_none()));
    });

    show_details(&mut ui);
    ui.shot("details");
    let whole = shown(&mut ui);
    for text in hidden {
        assert!(has(&whole, text), "{text}");
    }
    ui.act(|window, _| assert!(reminders(window) > 0));
}

/// A failed turn says so without details, and so does what waits for the
/// person.
#[test]
fn the_private_chat_says_what_failed_and_what_waits() {
    let (mut ui, id) = open_chat("bot-failed");
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.fake()
        .stream(&id, StreamPart::FailedWith("no route to host"));
    ui.wait_until("that it failed", |window, _, _| {
        let failed = window.find_all_by_label("Couldn't answer. no route to host");
        failed.len() == 1 && window.try_find("turn-error").is_none()
    });
    // The old ending says nothing of a prompt refused since.
    ui.send("fail");
    ui.wait_until("why it was refused", |window, _, _| {
        is_visible(window, "turn-error")
    });
    ui.fake().pose(id.as_str(), Pose::Approval("rm -r build"));
    ui.wait_until("what it asks", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
}

/// While the bot works, only the owner's messages wait in the private chat.
#[test]
fn the_private_chat_shows_only_your_waiting_messages() {
    let (mut ui, id) = open_chat("bot-waiting");
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.wait_for_answer();
    ui.type_in("Wait for the build.");
    ui.wait_for_label("composer-send", "Send");
    shots(&mut ui, "draft");
    ui.click("composer-send");
    ui.wait_for_session(
        "it steers",
        |session| matches!(&session.queue().messages[..], [message] if message.steer),
    );
    let origin = Origin::Session {
        id: "w1".into(),
        title: Some("Loader".to_owned()),
        on: None,
    };
    ui.fake().queued_by(id.as_str(), &origin);
    ui.send_from_elsewhere(id.as_str(), "Please check the tests too.", Send::Prompt);
    ui.wait_for_session("both waiting", |session| {
        session.queue().messages.len() == 2
    });
    ui.settle();
    ui.shot("wide");
    scale_window(&mut ui, 100, (390., 844.));
    ui.shot("narrow");
    ui.act(|window, _| {
        assert!(is_visible(window, "edit-unread-0"));
        assert!(is_visible(window, "remove-unread-0"));
        assert!(window.try_find("unread-1").is_none());
    });
    show_details(&mut ui);
    ui.wait_for_label("waits-for-0", "From Loader · Sends after this step");
}

/// The bot asks before it starts work, in its chat: who asked, where it runs
/// and the whole task as it was typed, to start or refuse and no more. How it
/// ended stays in the chat, unlike other cards, with the way to the session.
#[test]
fn the_bot_asks_before_it_starts_work() {
    let (mut ui, id) = open_chat("bot-work");
    let task = "Fix the *double* entries.\n\n    Folder: ~/elsewhere\n[x](https://x.dev)";
    ui.fake().pose(id.as_str(), Pose::Work(task));
    ui.wait_for_label("work-asker", "john in #agents");
    let own = ui.fake().machine_name();
    ui.wait_for_label("work-machine", &own);
    ui.act(|window, _| {
        let said = |id: &'static str| label_of(window, id);
        assert_eq!(said("work-folder").as_deref(), Some("~/code/shop"));
        assert_eq!(said("work-mode").as_deref(), Some("Auto"));
        let told = "How it went is told in #agents.";
        assert_eq!(said("work-told").as_deref(), Some(told));
        assert!(is_visible(window, "work-task"));
        // The reason says the same again, for who can't show it in parts.
        assert!(window.try_find("approval-detail").is_none());
    });
    // It has the keyboard, for a screen reader to read it, but no key
    // answers it before one of its buttons is reached.
    ui.wait_until("the whole task", |window, _, _| {
        is_usable(window, "approval-allow-once")
    });
    ui.act(|window, cx| {
        assert_eq!(window.find("input-card").focused(), Some(true));
        window.press("enter", cx);
        window.press("space", cx);
    });
    ui.settle();
    ui.act(|window, _| assert!(is_usable(window, "approval-allow-once")));
    assert_eq!(ui.session().entries().len(), 0);
    // One that can't start says why, and still takes an answer.
    ui.fake().fail_work(Some("No worktree could be made."));
    ui.click("approval-allow-once");
    ui.wait_for_label("work-problem", "No worktree could be made.");
    ui.fake().fail_work(None);
    // It may wait for days, and the chat goes on meanwhile.
    let asked = Delivered::Prompt("What is this for?");
    ui.fake().deliver_messages(&id, &[asked], "John's queue.");
    ui.wait_for_session("its answer", |session| {
        session.entries().len() > 1 && !session.state().is_busy()
    });
    // What its turn waits on comes first.
    ui.fake().pose(id.as_str(), Pose::Approval("cargo test"));
    ui.wait_until("the turn's approval", |window, _, _| {
        is_visible(window, "approval-allow-session")
    });
    ui.settle();
    ui.click("approval-deny");
    // The second click of a double one starts nothing.
    ui.wait_until("the work again", |window, _, _| {
        is_visible(window, "work-task")
    });
    ui.act(|window, _| assert!(!is_usable(window, "approval-allow-once")));
    ui.settle();
    ui.act(|window, _| assert!(is_usable(window, "approval-allow-once")));
    ui.wait_for_label("work-asker", "john in #agents");
    // Only the id tells who of one name asks.
    ui.fake().edit_bot(|bot| {
        let server = BotServer::new("1", "Lab");
        let mut channel = BotChannel::new("2", "agents", server, "/bot/agents".into());
        channel.accounts = ["u-john", "u-other"]
            .map(|id| BotAccount::new(id, "john", BotLevel::Ask))
            .to_vec();
        let mut discord = BotDiscord::new("a", "matt", "https://discord.com");
        discord.channels = vec![channel];
        bot.as_mut().expect("the bot").discord = Some(discord);
    });
    ui.wait_for_label("work-asker", "john (u-john) in #agents");
    ui.click("approval-deny");
    ui.wait_until("it is answered", |window, _, _| {
        window.try_find("input-card").is_none()
    });

    // A linked machine of the same name is told from the bot's own.
    let same = own.to_uppercase();
    let work = Pose::WorkOn(&same, "Fix the entries.");
    ui.fake().pose(id.as_str(), work);
    ui.wait_for_label("work-machine", &format!("{same} (linked)"));
    ui.wait_until("the next", |window, _, _| {
        is_usable(window, "approval-deny")
    });
    ui.click("approval-deny");
    ui.wait_until("it is answered", |window, _, _| {
        window.try_find("input-card").is_none()
    });

    let other = &CARDS[4];
    ui.fake().send_card(&id, other);
    let work = Pose::WorkOn("node0", "Fix the entries.");
    ui.fake().pose(id.as_str(), work);
    ui.wait_for_label("work-machine", "node0");
    ui.wait_until("the next", |window, _, _| {
        is_usable(window, "approval-allow-once")
    });
    ui.click("approval-allow-once");
    ui.wait_until("how it ended", |window, _, _| {
        !window.find_all_by_label(WORK_STARTED.title).is_empty()
    });
    assert!(!ui.labels_seen().contains(other.title));

    // The work's own session says whose it is.
    next_list_shows(&mut ui, "session-local-work");
    click_label(&mut ui, "Open session");
    ui.wait_for_session("the work", |session| {
        session.id().as_str() == "work" && !session.is_replaying()
    });
    ui.wait_until("whose it is, over the task", |window, _, _| {
        let said = |label| !window.find_all_by_label(label).is_empty();
        said("Asked for by john in #agents, approved by you")
            && said("helper (bot): Fix the entries.")
    });
}

/// While Rho is away its bot isn't known, and whoever asked keeps the name
/// the card found before.
#[test]
fn who_asked_keeps_their_name_while_rho_is_away() {
    let (mut ui, id) = open_chat("bot-work-away");
    ui.fake().pose(id.as_str(), Pose::Work("Fix the entries."));
    ui.wait_for_label("work-asker", "john in #agents");
    ui.fake().crash();
    ui.wait_until("that Rho is away", |window, _, _| {
        is_usable(window, "link-reconnect")
    });
    ui.settle();
    assert_eq!(ui.label("work-asker").as_deref(), Some("john in #agents"));
}

/// A task that doesn't fit can't be let start before its end has shown, and
/// the card says that there is more; refusing it needs no reading.
#[test]
fn a_task_that_doesnt_fit_is_read_before_it_starts() {
    let (mut ui, id) = open_chat("bot-long-work");
    let task = format!(
        "{}Then delete it all.",
        "Look at one more page.\n".repeat(80)
    );
    for size in [(1200., 800.), (390., 844.)] {
        scale_window(&mut ui, 100, size);
        ui.fake().pose(id.as_str(), Pose::Work(&task));
        ui.wait_until("that there is more", |window, _, _| {
            is_usable(window, "work-more")
        });
        ui.settle();
        let mut pages = 0;
        while ui.label("work-more").is_some() {
            ui.act(|window, _| {
                assert!(!is_usable(window, "approval-allow-once"));
                assert!(is_usable(window, "approval-deny"));
            });
            ui.click("work-more");
            ui.settle();
            pages += 1;
        }
        assert!(pages > 1, "{pages} for {size:?}");
        ui.act(|window, _| assert!(is_usable(window, "approval-allow-once")));
        ui.click("approval-deny");
        ui.wait_until("it is answered", |window, _, _| {
            window.try_find("input-card").is_none()
        });
    }
}

/// Where a phone's keyboard leaves little room, what the bot asks in a chat
/// with nothing in it shows over the message, and opens to be answered.
#[test]
fn work_asked_in_an_empty_chat_shows_over_a_phones_keyboard() {
    for page in [(667., 149.), (320., 228.)] {
        let (mut ui, id) = open_chat("bot-low-work");
        ui.cx.update(|cx| cx.set_global(AsPage));
        ui.act(|window, _| window.activate_window());
        scale_window(&mut ui, 100, (402., 731.));
        ui.type_in("half a message");
        scale_window(&mut ui, 100, page);
        ui.fake().pose(id.as_str(), Pose::Work("Fix it."));
        ui.wait_for_session("the request", |session| !session.inputs().is_empty());
        ui.settle();
        shots(&mut ui, &format!("{}-writing", page.0));
        let (header, composer) = (ui.bounds_of("input-header"), ui.bounds_of("composer"));
        assert!(
            header.bottom() <= composer.top(),
            "{composer:?} covers {header:?} at {page:?}"
        );
        for part in ["input-header", "composer", "composer-send"] {
            assert!(is_whole(&mut ui, part), "{part} at {page:?}");
        }

        tap(&mut ui, &"input-header".into());
        ui.settle();
        shots(&mut ui, &format!("{}-asks", page.0));
        let middle = ui.bounds_of("input-card-body").size.height;
        assert!(middle >= px(24.), "{middle:?} is under a line at {page:?}");
        ui.act(|window, _| assert!(!is_visible(window, "composer"), "at {page:?}"));
    }
}

/// On a phone held on its side, its keyboard away, what the bot asks in a chat
/// with nothing in it can be read to its end and answered. The bot's face is
/// there until it asks.
#[test]
fn work_asked_in_an_empty_chat_is_read_on_a_phones_side() {
    let (mut ui, id) = open_chat("bot-side-work");
    ui.cx.update(|cx| cx.set_global(AsPage));
    scale_window(&mut ui, 100, (667., 320.));
    ui.type_in("half a message");
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "empty-chat-face")));

    let task = format!("{}Then stop.", "Look at one more page.\n".repeat(20));
    ui.fake().pose(id.as_str(), Pose::Work(&task));
    ui.wait_until("that there is more", |window, _, _| {
        is_usable(window, "work-more")
    });
    ui.settle();
    shots(&mut ui, "asks");
    ui.act(|window, _| {
        assert!(!is_visible(window, "empty-chat-face"));
        assert!(!is_usable(window, "approval-allow-once"));
    });
    let (line, middle) = (ui.bounds_of("work-asker"), ui.bounds_of("input-card-body"));
    let shown = middle.intersect(&line).size.height;
    assert!(
        shown >= line.size.height - px(1.),
        "{shown:?} of {line:?} shows in {middle:?}"
    );
    let composer = ui.bounds_of("composer");
    for part in ["work-more", "approval-allow-once", "approval-deny"] {
        let at = ui.bounds_of(part);
        assert!(
            is_whole(&mut ui, part) && at.bottom() <= composer.top(),
            "{part} at {at:?} over {composer:?}"
        );
    }

    let mut pages = 0;
    while ui.label("work-more").is_some() && pages < 60 {
        ui.click("work-more");
        ui.settle();
        pages += 1;
    }
    shots(&mut ui, "read");
    ui.act(|window, _| {
        assert!(
            is_usable(window, "approval-allow-once"),
            "after {pages} pages"
        );
    });
}

/// A bot's panel opens before it has work. Its list includes its channel
/// and a started lead's tree; the board filters work, never channels.
#[test]
fn a_bot_has_agents_beside_memory() {
    let mut ui = open_bot("bot-agents", &["c-agents"]);
    open_session_of(&mut ui, "c-agents");
    ui.settle();
    ui.wait_until("the channel", |w, _, _| is_visible(w, "title-bot"));
    let channel = ui.session().id().clone();
    ui.click("title-back");
    ui.wait_for_session("the chat", |session| {
        *session.id() != channel && !session.is_replaying()
    });
    let bot = ui.session().id().clone();
    ui.toggle_pane("toggle-right-panel");
    ui.wait_until("the bot's tabs", |window, cx, app| {
        is_visible(window, "panel-tab-agents")
            && app.panel_tabs(cx) == [Surface::Memory, Surface::Agents, Surface::Shared]
    });
    ui.click("panel-tab-agents");
    ui.wait_for_label("agents-channels", "Channels");
    ui.fake()
        .start_session(bot.as_str(), "docs", "Update the guide", Started::Idle);
    ui.fake().start_session(
        bot.as_str(),
        "review",
        "Review the parser",
        Started::Working,
    );
    ui.fake()
        .start_session(bot.as_str(), "lead", "Parser release", Started::Working);
    ui.fake().set_agent("lead", LEAD_AGENT);
    ui.fake()
        .start_session("lead", "lexer", "Check the lexer", Started::Working);
    ui.fake().say_sessions_changed();
    ui.wait_for_label("agents-finished", "Finished · 1");
    ui.wait_for_label("agents-leads", "Leads");
    ui.act(|window, _| assert!(is_visible(window, "agents-item-local-lexer")));
    ui.shot("list");
    ui.click("agents-search");
    ui.act(|window, cx| window.input("GUIDE", cx));
    ui.wait_until("the folded match", |w, _, _| {
        is_visible(w, "agents-item-local-docs")
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.wait_for_label("agents-finished", "Finished · 1");
    ui.act(|window, _| assert!(!is_visible(window, "agents-item-local-docs")));
    ui.click("agents-filter");
    click_menu_item(&mut ui, "Finished");
    ui.wait_until("no idle channel among finished sessions", |w, _, _| {
        is_visible(w, "agents-item-local-docs") && w.try_find("agents-channels").is_none()
    });
    ui.click("agents-clear-stage");
    ui.click("agents-show-board");
    ui.wait_for_label("agents-in-progress", "In progress · 2");
    ui.act(|window, _| {
        assert!(window
            .try_find(format!("agents-item-local-{channel}"))
            .is_none());
    });
    ui.shot("board");
    ui.click("agents-filter");
    click_menu_item(&mut ui, "Finished");
    ui.wait_for_label("agents-item-local-docs", "Update the guide");
    ui.act(|window, _| assert!(window.try_find("agents-in-progress").is_none()));
    ui.click("agents-search");
    ui.act(|window, cx| window.input("Working", cx));
    ui.wait_until("no finished session is working", |w, _, _| {
        w.try_find("agents-board").is_none()
    });
    ui.click("agents-clear-stage");
    ui.wait_for_label("agents-in-progress", "In progress · 2");
    ui.act(|window, _| assert!(window.try_find("agents-finished").is_none()));
    ui.click("clean");
    ui.wait_for_label("agents-finished", "Finished · 1");
    ui.act(|window, cx| window.hover("panel-tab-agents", cx));
    ui.click("close-panel-tab-agents");
    ui.click("panel-surfaces");
    click_menu_item(&mut ui, "Agents");
    ui.wait_for_label("agents-channels", "Channels");
    ui.toggle_pane("toggle-right-panel");
    assert!(!agents_tab::header_menu(&mut ui)
        .iter()
        .any(|label| label == "Agents"));
    scale_window(&mut ui, 100, (390., 844.));
    ui.toggle_pane("toggle-right-panel");
    ui.wait_for_label("agents-channels", "Channels");
    ui.fake()
        .start_session("lexer", "tokens", "Check tokens", Started::Working);
    ui.fake()
        .start_session("tokens", "deep", "Token boundaries", Started::Working);
    ui.fake()
        .pose("deep", Pose::Question("Include whitespace?"));
    ui.fake().say_sessions_changed();
    ui.wait_for_label("agents-ask-local-deep-0-question", "Include whitespace?");
    ui.shot("phone");
}

/// A bot's two layouts find both a question from a direct child and a
/// subagent delegated by a lead. Neither is a workstream of that lead.
#[test]
fn a_bot_searches_questions_and_a_leads_subagents() {
    let (mut ui, bot) = open_chat("bot-search");
    let fake = ui.fake();
    fake.start_session(bot.as_str(), "lead", "Release", Started::Idle);
    fake.set_agent("lead", LEAD_AGENT);
    ui.send_from_elsewhere("lead", "subagent", Send::Prompt);
    ui.toggle_pane("toggle-right-panel");
    ui.click("panel-tab-agents");
    let task = rho_ui_core::fake_daemon::SUBAGENT_TASK;
    ui.wait_for_label("agents-item-local-sub-1-rollup", "Working");
    ui.fake()
        .start_session(bot.as_str(), "review", "Review code", Started::Working);
    ui.fake()
        .pose("review", Pose::Question("Include whitespace?"));
    ui.fake().say_sessions_changed();
    ui.wait_for_label("agents-needs-you", "Needs you");
    ui.click("agents-search");
    ui.act(|w, cx| w.input("whitespace", cx));
    ui.wait_until("matching question", |w, _, _| {
        is_visible(w, "agents-item-local-review") && w.try_find("agents-leads").is_none()
    });
    ui.click("agents-show-board");
    ui.wait_for_label("agents-needs-you", "Needs you · 1");
    ui.click("agents-search");
    ui.act(|w, cx| {
        w.press("secondary-a", cx);
        w.input(task, cx);
    });
    ui.wait_for_label("agents-item-local-sub-1", task);
    ui.click("agents-show-list");
    ui.wait_for_label("agents-leads", "Leads");
    ui.fake().pose("sub-1", Pose::Approval("cargo check"));
    ui.fake().say_sessions_changed();
    ui.wait_for_label("agents-item-local-sub-1-rollup", "Needs you");
    ui.act(|w, _| {
        assert!(is_visible(w, "agents-ask-local-sub-1-0-question"));
        assert!(is_visible(w, "agents-item-local-sub-1"));
    });
}

/// The bot keeps one memory, which the person opens from any of its chats,
/// with how full it is.
#[test]
fn every_chat_of_the_bot_shows_its_one_memory() {
    let mut ui = open_bot("bot-memory", &["c-agents"]);
    let home = tempfile::tempdir().expect("Rho's folder");
    ui.fake().set_rho_home(home.path());
    let memory = home.path().join("bot/MEMORY.md");
    let folder = home.path().join("bot/agents");
    std::fs::create_dir_all(&folder).expect("the channel's folder");
    // Alex is there for the test to see that the change arrived.
    edit(ui.fake(), |bot| {
        let channel = &mut bot.channels[0];
        channel.folder.clone_from(&folder);
        let alex = BotAccount::new("u-alex", "alex", BotLevel::Ask);
        channel.accounts.push(alex);
    });
    ui.wait_until("its folder", |window, _, _| {
        is_visible(window, "bot-account-c-agents-u-alex")
    });
    std::fs::write(folder.join("MEMORY.md"), "No memory of Rho's.").expect("a file");
    let noted = "- Name pull requests by number.";
    std::fs::write(&memory, noted).expect("a file");
    let open_memory = |ui: &mut Harness| {
        ui.settle();
        ui.toggle_pane("toggle-right-panel");
        ui.settle();
        ui.wait_for_label("panel-tab-memory", "Memory");
        ui.wait_until("what it noted", |_, cx, app| {
            app.note_text(cx).as_deref() == Some(noted)
        });
        ui.wait_for_label("memory-room", "0.1 of 4 KB");
    };
    open_session_of(&mut ui, "c-agents");
    // Settings fades out.
    ui.settle();
    ui.wait_until("the channel's session", |window, _, _| {
        window.try_find("settings-view").is_none() && is_visible(window, "title-bot")
    });
    open_memory(&mut ui);
    ui.toggle_pane("toggle-right-panel");
    // Another of its chats writes there meanwhile.
    std::fs::write(&memory, "Nothing.").expect("a file");
    ui.toggle_pane("toggle-right-panel");
    ui.wait_until("what is there now", |_, cx, app| {
        app.note_text(cx).as_deref() == Some("Nothing.")
    });
    std::fs::write(&memory, noted).expect("a file");
    ui.toggle_pane("toggle-right-panel");
    ui.click("title-back");
    ui.wait_until("the chat", |window, _, _| {
        window.try_find("title-bot").is_none()
    });
    open_memory(&mut ui);
}

/// A Rho with no bot support offers an update, not bot actions.
#[test]
fn a_rho_without_bot_support_offers_an_update() {
    let mut ui = Harness::start("bot-none", Script::default());
    ui.fake().edit_bot(|bot| *bot = Some(bot_in_rho()));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bots");
    ui.wait_until("update instead of adding a bot", |window, _, _| {
        is_visible(window, "bot-too-old") && !is_visible(window, "bot-add")
    });
    close_dialogs(&mut ui);
    ui.act(|window, _| assert!(window.try_find("bot-local").is_none()));
    ui.click("session-local-s1");
    ui.wait_for_session("the session", |session| !session.is_replaying());
    ui.click("session-menu");
    ui.settle();
    ui.act(|window, _| {
        assert!(window.find_all_by_label("Show details").is_empty());
        assert!(window.find_all_by_label("Bot settings").is_empty());
    });
}

/// Server pictures that don't decode or fail to load fall back to global
/// pictures. A resize reuses them, and reopening finds them in history.
#[test]
fn discord_avatars_follow_the_writer() {
    use crate::transcript::AVATAR_RETRY;
    const RECOVERED: [u8; 4] = [0, 255, 255, 255];
    let mut ui = open_bot("discord-avatars", &["c-agents"]);
    open_session_of(&mut ui, "c-agents");
    ui.settle();
    ui.wait_for_session("the channel", |session| !session.is_replaying());
    let id = ui.session().id().clone();
    let read = [
        ("Emma", "How did the tests go?", false),
        ("Remy", "@Rho can you check?", false),
        ("Andy", "Including the last change?", false),
        ("Kai", "Thanks!", false),
    ];
    let Origin::Discord(mut asked) = from_discord("Kai", &read) else {
        unreachable!()
    };
    let cdn = "https://cdn.discordapp.com";
    let hash = "0123456789abcdef0123456789abcdef";
    let server = |id| format!("{cdn}/guilds/50/users/{id}/avatars/a_{hash}.png");
    let user = |id| format!("{cdn}/avatars/{id}/{hash}.png");
    for (message, author) in asked.messages.iter_mut().zip([1, 2, 3]) {
        message.member_avatar_url = Some(server(author));
        message.avatar_url = Some(user(author));
    }
    ui.fake()
        .serve_avatar(&server(1), crate::attachments::png(64, 64, GREEN));
    ui.fake().serve_avatar(&server(2), b"not an image".to_vec());
    ui.fake()
        .serve_avatar(&user(2), crate::attachments::png(64, 64, BLUE));
    ui.fake()
        .serve_avatar(&user(3), crate::attachments::png(64, 64, RED));
    ui.fake().deliver_messages(
        &id,
        &[
            Delivered::Message(Origin::Discord(asked), "[Rho] Account 1 wrote:"),
            Delivered::Post("Remy", "All tests passed.", Ok(())),
        ],
        "Told Remy.",
    );
    let pictures = |window: &Window, _: &App, _: &RhoApp| {
        let texts = gpui_kit::base::test_support::texts(window);
        let initial = |name: &str| texts.iter().any(|t| t.visible() && t.text() == name);
        initial("KA") && !initial("EM") && !initial("RE") && !initial("AN")
    };
    for (size, step) in [((1200., 800.), "wide"), ((390., 844.), "phone")] {
        scale_window(&mut ui, 100, size);
        ui.wait_until("three pictures and Kai's initials", pictures);
        ui.settle();
        ui.shot(step);
    }
    let mut got = ui.fake().avatar_requests();
    got.sort();
    assert_eq!(got, [user(2), user(3), server(1), server(2), server(3)]);
    ui.cx.advance_clock(AVATAR_RETRY);
    ui.wait_for_daemon("the missing server picture retried", |fake| {
        fake.avatar_requests().len() > got.len()
    });
    ui.settle();
    ui.cx.advance_clock(2 * AVATAR_RETRY);
    ui.settle();
    assert_eq!(ui.fake().avatar_requests().len(), got.len() + 1);
    let mut ui = ui.reopen("discord-avatars-history");
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bots");
    open_session_of(&mut ui, "c-agents");
    ui.settle();
    ui.wait_for_session("the channel again", |session| {
        session.id() == &id && !session.is_replaying()
    });
    ui.wait_until("pictures from history", pictures);
    ui.settle();
    ui.shot("reopened");
    let before = ui.fake().avatar_requests();
    ui.fake()
        .serve_avatar(&server(3), crate::attachments::png(64, 64, RECOVERED));
    ui.cx.advance_clock(AVATAR_RETRY);
    ui.settle();
    ui.poll(
        WAIT,
        "the recovered server picture",
        |ui| {
            ui.frame();
            ui.cx
                .capture_screenshot(ui.window)
                .expect("offscreen channel")
                .pixels()
                .any(|pixel| pixel.0 == RECOVERED)
        },
        Harness::labels_seen,
    );
    let mut expected = before;
    expected.push(server(3));
    assert_eq!(ui.fake().avatar_requests(), expected);
    ui.settle();
    ui.shot("recovered");
}

/// A bot's folder is no project: a new session from its private chat, a
/// subagent of it or a channel's session starts where one would with
/// nothing on screen, as rho opens no other session in that folder.
#[test]
fn a_new_session_from_a_bots_session_starts_outside_its_folder() {
    let mut ui = open_bot("bot-new-session", &["c-agents"]);
    ui.click("settings-back");
    ui.click("bot-open");
    ui.settle();
    ui.wait_for_session("the chat", |session| !session.is_replaying());
    start_outside(&mut ui, "a draft from the chat");

    ui.click("bot-local");
    ui.wait_for_session("the chat again", |session| !session.is_replaying());
    ui.send("subagent");
    ui.wait_for_session("its subagent running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    open_from_menu(&mut ui, "Background work · 1 running");
    ui.settle();
    ui.click("panel-background-0");
    ui.wait_for_session("the subagent's session", |session| {
        session.id().as_str() == "sub-1" && !session.is_replaying()
    });
    start_outside(&mut ui, "a draft from its subagent");

    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bots");
    open_session_of(&mut ui, "c-agents");
    ui.settle();
    ui.wait_until("the channel's session", |window, _, _| {
        window.try_find("settings-view").is_none() && is_visible(window, "title-bot")
    });
    start_outside(&mut ui, "a draft from the channel");
}

/// Starts a new session from the one on screen, as `what`, which opens in
/// the folder rho-ui was launched with.
fn start_outside(ui: &mut Harness, what: &'static str) {
    ui.choose_new("Session");
    ui.settle();
    ui.wait_until(what, |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.cwd().path == std::env::temp_dir() && draft.session_key().is_some()
        })
    });
    close_project_window(ui);
}

/// After a restart, a new session starts outside the bot's folder also
/// while its machine has yet to say that the session on screen is its
/// bot's.
#[test]
fn a_new_session_starts_outside_the_folder_of_a_bot_not_known_yet() {
    let home = tempfile::tempdir().expect("a home");
    let rho_home = home.path().join(".rho");
    let machines = || Machines {
        dir: Some(LaunchDir::Default(None)),
        rho_home: Some(rho_home.clone()),
        ..Machines::default()
    };
    let daemon = FakeDaemon::start(Script {
        bot: BotMethods::Served,
        // Names the daemon, so the app reopens its last session.
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    daemon.edit_bot(|bot| *bot = Some(bot_in_rho()));
    let target = daemon.target();
    let mut ui = Harness::open_with("bot-unknown", target, Some(daemon), machines());
    ui.wait_until("the bot", |window, _, _| is_visible(window, "bot-local"));
    ui.click("bot-local");
    ui.wait_for_session("the chat", |session| !session.is_replaying());
    let chat = ui.session().id().clone();

    ui.fake().hold(Answers::BotCalls);
    let mut ui = ui.reopen_on("bot-unknown-restart", machines());
    ui.wait_for_session("the chat again", |session| {
        *session.id() == chat && !session.is_replaying()
    });
    ui.choose_new("Session");
    ui.wait_until("a draft in no project", |_, cx, app| {
        app.draft().is_some_and(|draft| {
            let draft = draft.read(cx);
            draft.in_no_project(cx) && draft.session_key().is_some()
        })
    });
}

/// A link in the private chat opens a PR that no session has, though the bot's
/// folder is no repository, whose panel offers no pull requests. Once its
/// tab closes, the panel is as it was, and nothing reads the PR again.
#[test]
fn a_link_in_the_private_chat_opens_a_pr_nobody_has() {
    let (mut ui, _) = open_chat("bot-pr");
    pr_tree::opens_unlinked(&mut ui);
    ui.shot("panel");
    ui.act(|window, cx| window.hover("panel-tab-pull-request", cx));
    ui.click("close-panel-tab-pull-request");
    ui.settle();
    ui.click("panel-surfaces");
    ui.wait_until("the bot’s work surfaces", |window, _, _| {
        menu_labels(window).iter().any(|label| label == "Files")
    });
    ui.act(|window, _| {
        assert!(!menu_labels(window)
            .iter()
            .any(|label| label == "Pull requests"));
    });
    ui.act(|window, cx| window.press("escape", cx));
    let read = ui.fake().pull_requests_read().len();
    ui.cx.advance_clock(Duration::from_secs(90));
    ui.settle();
    assert_eq!(ui.fake().pull_requests_read().len(), read);
}
