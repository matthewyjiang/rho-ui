//! Settings → Bot: the machine's bot as its daemon pushes it, and what is
//! asked of it; and the session that answers in one of its channels.

use rho_ui_core::{
    fake_daemon::{BotMethods, Delivered, MeshMethods, Pose, StreamPart, REFUSED_BOT_TOKEN},
    Asked, Bot, BotAccount, BotDiscord, BotFace, BotFolder, BotLevel, DiscordMessage, Origin,
};
use serde_json::json;

use super::{main_sessions::told, *};

const TOKEN: &str = "a-token";

/// Settings on its Bot page, on a machine with no bot.
fn open_page(name: &'static str) -> Harness {
    let script = Script {
        bot: BotMethods::Served,
        // Names the daemon, so the app reopens its last session.
        mesh: MeshMethods::Served,
        ..Script::default()
    };
    let mut ui = Harness::start(name, script);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bot");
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
    for channel in channels {
        ui.click("bot-add-channel");
        pick(&mut ui, channel);
        let row = SharedString::from(format!("bot-channel-row-{channel}"));
        ui.wait_until("the channel", |window, _, _| {
            is_visible(window, row.clone())
        });
    }
    ui
}

/// A bot that lives in Rho alone.
fn bot_in_rho() -> Bot {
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
fn pick(ui: &mut Harness, id: &str) {
    let row = SharedString::from(format!("bot-pick-{id}"));
    ui.wait_until("what to add", |window, _, _| {
        is_visible(window, row.clone())
    });
    ui.act(|window, cx| window.click(row.clone(), cx));
}

/// Its private chat, opened from Settings.
fn open_chat(name: &'static str) -> (Harness, SessionId) {
    let mut ui = open_page(name);
    ui.fake().edit_bot(|bot| *bot = Some(bot_in_rho()));
    ui.wait_until("the bot", |window, _, _| is_usable(window, "bot-open"));
    ui.click("bot-open");
    ui.settle();
    ui.wait_for_session("the chat", |session| !session.is_replaying());
    let id = ui.session().id().clone();
    (ui, id)
}

fn show_details(ui: &mut Harness) {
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
        label_of(window, "bot-status").as_deref() == Some("Discord · Connected")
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
    // The channel was just added, so it is unfolded.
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
    ui.wait_until("the level it had", |window, _, _| {
        is_usable(window, level) && label_of(window, level) == asks
    });

    edit(ui.fake(), |bot| {
        let channel = &mut bot.channels[0];
        channel.accounts[1].level = BotLevel::Work;
        let other = BotAccount::new("u-alex", "alex", BotLevel::Ask);
        channel.accounts.push(other);
    });
    ui.wait_until("what another client changed", |window, _, _| {
        is_visible(window, "bot-level-c-agents-u-alex")
    });
    let label = ui.label(level).expect("its label");
    assert!(label.contains("u-alex-2"), "told from the other: {label}");
    assert!(label.ends_with("Can ask"), "{label}");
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
    ui.click("bot-channel-open-c-agents");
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
    ui.wait_until("it takes messages", |window, _, _| {
        is_usable(window, "composer-attach") && window.try_find("composer-stop").is_none()
    });

    edit(ui.fake(), |bot| bot.channels[0].session = None);
    ui.wait_until("it is over", |window, _, _| {
        !is_usable(window, "composer-attach") && is_visible(window, "toggle-settled")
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

/// A channel where the bot misses a permission says which, folded or not.
#[test]
fn a_channel_says_what_the_bot_needs_there() {
    let mut ui = open_bot("bot-lacks", &["c-agents"]);
    edit(ui.fake(), |bot| {
        bot.channels[0].lacks = Some("Read Message History".to_owned());
    });
    let needs = "Needs Read Message History";
    ui.wait_for_label("bot-channel-row-c-agents", needs);
    shots(&mut ui, "folded");
    ui.click("bot-channel-fold-c-agents");
    ui.settle();
    shots(&mut ui, "unfolded");
}

/// A daemon that is slow to say which session answers in a channel doesn't
/// take the user from what they opened meanwhile.
#[test]
fn a_late_channel_leaves_what_was_opened_since() {
    let mut ui = open_bot("bot-late", &["c-agents"]);
    ui.fake().hold(Answers::BotCalls);
    ui.click("bot-channel-open-c-agents");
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

/// A channel's name gives way to the box's own controls, however long
/// Discord lets it be.
#[test]
fn a_long_channel_name_leaves_send_in_the_box() {
    let mut ui = open_bot("bot-long-channel", &["c-agents"]);
    edit(ui.fake(), |bot| {
        bot.channels[0].name = "retargeting-".repeat(8);
    });
    ui.click("bot-channel-open-c-agents");
    ui.settle();
    ui.wait_until("the bot's session", |window, _, _| {
        window.try_find("settings-view").is_none() && is_visible(window, "title-bot")
    });
    let pages = [
        ((390., 844.), "phone"),
        // Its keyboard leaves the controls and the text one row.
        ((410., 149.), "strip"),
        ((1200., 800.), "desktop"),
    ];
    for (page, name) in pages {
        scale_window(&mut ui, 100, page);
        shots(&mut ui, name);
        assert!(is_whole(&mut ui, "composer-send"), "{name}");
    }
}

/// A channel's session stays the bot's while its machine is away.
#[test]
fn a_channels_session_keeps_its_bot_through_a_lost_connection() {
    let mut ui = open_bot("bot-lost", &["c-agents"]);
    ui.click("bot-channel-open-c-agents");
    ui.settle();
    ui.wait_until("the bot's session", |window, _, _| {
        is_visible(window, "title-bot")
    });
    ui.wait_for_session("it", |session| !session.is_replaying());
    let named = ui.label("composer-channel");
    ui.fake().crash();
    ui.wait_until("the crash", |window, _, _| {
        is_visible(window, "retry-local")
    });
    ui.settle();
    ui.act(|window, _| assert!(is_visible(window, "title-bot")));
    assert_eq!(ui.label("composer-channel"), named);
}

/// "2 need you" leads to the Agents tab of the bot's chat, which lists both,
/// also when that chat was never opened.
#[test]
fn channels_that_ask_are_listed_in_a_chat_not_opened_yet() {
    let mut ui = open_bot("bot-asks", &["c-agents", "c-papers"]);
    let mut asks = |open: &'static str| {
        ui.click(open);
        ui.settle();
        ui.wait_until("the channel's session", |window, _, _| {
            window.try_find("settings-view").is_none() && is_visible(window, "title-bot")
        });
        let id = ui.session().id().clone();
        ui.click("session-local-s1");
        ui.wait_for_session("another session", |session| session.id().as_str() == "s1");
        ui.fake().pose(id.as_str(), Pose::Question("Start work?"));
        open_settings(&mut ui);
        open_settings_page(&mut ui, "Bot");
        id
    };
    let ids = ["bot-channel-open-c-agents", "bot-channel-open-c-papers"].map(&mut asks);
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

/// Every row of a list is one line and as tall, its control in its middle
/// and inside it, whatever the row holds.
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
                let tall = crate::design::LIST_ROW.to_pixels(window.rem_size());
                for (row, control) in &rows {
                    let at = window.find(SharedString::from(row)).bounds();
                    assert_eq!(at.size.height, tall, "{row}");
                    let Some(control) = control else { continue };
                    let control = window.find(SharedString::from(control)).bounds();
                    assert_eq!(control.center().y, at.center().y, "{row}");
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
    ui.click("bot-channel-open-c-agents");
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
    assert!(seen.contains("matt (bot): after a *reconnect*"), "as typed");
    assert!(
        seen.contains("@[matt](https://a.test)"),
        "a name is no link"
    );
    assert!(!seen.contains("[Rho] Account"), "the model's text");
    assert!(!seen.contains("matt: it went missing"), "it folds");
    assert!(!seen.contains(LIMIT), "it looks like nothing was sent");
    show_details(&mut ui);
    let refused = format!("Couldn't send: {LIMIT}");
    assert!(ui.labels_seen().contains(&refused));

    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("went missing", cx));
    ui.wait_until("the folded message", |window, _, _| {
        !window.find_all_by_label("matt: it went missing").is_empty()
    });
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
    let has_details = |window: &Window| {
        let mut ids = (0..9).map(|ix| SharedString::from(format!("reply-{ix}")));
        let wrote = ids.any(|id| window.try_find(id).is_some());
        (wrote, window.try_find("worked-1").is_some())
    };
    ui.act(|window, _| assert_eq!(has_details(window), (false, false)));
    ui.act(|window, _| {
        assert!(window.try_find("post-1").is_some());
        assert!(window
            .find_all_by_label("Ended without an answer.")
            .is_empty());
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
    ui.act(|window, _| {
        let offered = |id| is_visible(window, id);
        assert!(offered("open-surface-context") && offered("open-surface-files"));
        // It is the bot's only conversation, and its folder no repository.
        assert!(!offered("open-surface-side-chat") && !offered("open-surface-diff"));
    });
}

/// The end of a turn in its private chat is told while the person is away,
/// but only what needs them is counted.
#[test]
fn a_turns_end_in_the_private_chat_is_told_but_not_counted() {
    let (mut ui, id) = open_chat("bot-told");
    let id = id.as_str();
    ui.blur();
    ui.fake().pose(id, Pose::Working);
    ui.wait_for_label("bot-local-status", "Working");
    ui.fake().finish(id);
    ui.wait_for_label("bot-local-status", "Done");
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
    for (name, open) in [
        ("bot-ticks-chat", "bot-open"),
        ("bot-ticks-channel", "bot-channel-open-c-agents"),
    ] {
        let mut ui = open_bot(name, &["c-agents"]);
        ui.fake().hold(Answers::Trees);
        ui.click(open);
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
        assert_eq!(ui.fake().waiting(Answers::Trees), 0, "{open}");

        if open == "bot-open" {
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

/// A turn that sent nothing is never left unsaid: what the bot wrote shows,
/// with details as not sent, or that it ended so. So does a failed turn, and
/// what it asks of the person.
#[test]
fn a_turn_that_sends_nothing_says_so_without_details() {
    let (mut ui, id) = open_chat("bot-silent");
    let refused = Delivered::Post("", "Nobody got this.", Err("It is too long."));
    let turn = |ui: &Harness, delivered: &[Delivered<'_>], reply| {
        ui.fake().deliver_messages(&id, delivered, reply);
    };
    turn(
        &ui,
        &[Delivered::Prompt("And now?"), refused],
        "I wrote this.",
    );
    ui.wait_until("what it wrote", |window, _, _| {
        is_visible(window, "unsent-2")
    });
    assert!(!ui.labels_seen().contains("Not sent as a message"));
    ui.act(|window, _| assert!(window.try_find("post-1").is_none()));
    let react = Delivered::React(":custom:", Err("Unknown emoji."));
    turn(&ui, &[Delivered::Prompt("Hello?"), react], "");
    ui.wait_until("that it ended so", |window, _, _| {
        !window
            .find_all_by_label("Ended without an answer.")
            .is_empty()
    });
    assert!(!ui.labels_seen().contains("Reacted with"));

    // A card alone is an answer.
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    let card = json!({"version":"1.0", "createSurface":{"surfaceId":"plan",
        "catalogId":surfaces::BASIC_CATALOG, "components":[
            {"id":"root","component":"Text","text":"Merged on Monday"}]}});
    ui.fake()
        .stream(&id, StreamPart::Surface("show", "plan", &[card]));
    ui.fake().stream(&id, StreamPart::Done(""));
    ui.wait_for_session("its end", |session| !session.state().is_busy());
    ui.wait_until("the card", |window, _, _| {
        !window.find_all_by_label("plan").is_empty()
    });
    ui.settle();
    ui.act(|window, _| {
        let ended = window.find_all_by_label("Ended without an answer.");
        assert_eq!(ended.len(), 1, "the turn before");
    });

    // Of a turn that a steer joined, too.
    ui.send("stream");
    ui.wait_for_session("its turn", |session| session.running_turn().is_some());
    ui.fake().stream(&id, StreamPart::Reply("I'll look."));
    ui.send("keep going");
    ui.wait_for_session("the steer", |session| {
        matches!(session.entries().last(), Some(Entry::User(m)) if m.text() == "keep going")
    });
    ui.fake().stream(&id, StreamPart::Done(""));
    show_details(&mut ui);
    ui.wait_until("that neither was an answer", |window, _, _| {
        let count = |label| window.find_all_by_label(label).len();
        count("Not sent as a message") == 2 && count("Ended without an answer.") == 2
    });
    show_details(&mut ui);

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

/// A Rho that names no bot, as one from before it, is asked nothing of it, and nothing here tells of one.
#[test]
fn a_rho_that_names_no_bot_shows_nothing_of_it() {
    let mut ui = Harness::start("bot-none", Script::default());
    ui.fake().edit_bot(|bot| *bot = Some(bot_in_rho()));
    open_settings(&mut ui);
    ui.act(|window, _| {
        assert!(!window.find_all_by_label("Agents").is_empty());
        assert!(window.find_all_by_label("Bot").is_empty());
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
