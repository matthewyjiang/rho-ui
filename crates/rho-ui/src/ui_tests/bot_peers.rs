//! Several independent bots on the same machine.

use rho_ui_core::fake_daemon::BotMethods;

use super::{
    bot::bot_in_rho,
    bot_machines::{on_discord, open_bots},
    *,
};

fn keeper() -> FakeDaemon {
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
    click_menu_item(&mut ui, "Rename…");
    ui.settle();
    ui.act(|window, cx| window.input("Finch", cx));
    ui.click("bot-add-ok");
    ui.wait_for_label("bot-local:fake-2-title", "Finch");
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bot");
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

/// Permission changes in the same Discord channel remain local to one
/// bot even while Rho is slow and that bot disappears before answering.
#[test]
fn a_pending_level_never_moves_to_the_surviving_bot() {
    let local = keeper();
    let first = local.add_bot(on_discord("Robin"));
    let second = local.add_bot(on_discord("Robin"));
    let mut ui = open_bots("bot-level-peers", &local, &[], StateDb::in_memory());
    ui.wait_until("both channels", |window, _, _| {
        is_usable(window, "bot-channel-fold-c-agents-local-fake-2")
    });
    ui.click("bot-channel-fold-c-agents-local-fake-1");
    ui.click("bot-channel-fold-c-agents-local-fake-2");
    let one = "bot-level-c-agents-u-john-local-fake-1";
    let two = "bot-level-c-agents-u-john-local-fake-2";
    ui.wait_until("both levels", |window, _, _| {
        is_usable(window, one) && is_usable(window, two)
    });
    let before = ui.label(one);
    local.hold(Answers::BotCalls);
    ui.click(two);
    click_menu_item(&mut ui, "No access: Ignored");
    ui.wait_until("just the second waiting", |window, _, _| {
        !is_usable(window, two) && is_usable(window, one) && label_of(window, one) == before
    });
    local.edit_bot_by_id(&second, |bot| *bot = None);
    local.release(Answers::BotCalls);
    ui.wait_until("the refusal", |window, _, _| {
        window.try_find("notice-words").is_some()
    });
    assert_eq!(local.bot_by_id(&first), Some(on_discord("Robin")));
}

/// A Discord channel id alone cannot make an old conversation writable.
#[test]
fn a_channel_needs_one_matching_session_owner() {
    let local = keeper();
    let first = local.add_bot(on_discord("Robin"));
    let second = local.add_bot(on_discord("Finch"));
    let mut ui = open_bots("bot-seat-peers", &local, &[], StateDb::in_memory());
    let open = "bot-channel-open-c-agents-local-fake-2";
    ui.wait_until("both bots", |window, _, _| is_usable(window, open));
    ui.click(open);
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
    let claim = |owner, session| {
        local.edit_bot_by_id(owner, |bot| {
            bot.as_mut().unwrap().discord.as_mut().unwrap().channels[0].session = session;
        })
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
        )
    });
    claim(&first, None);
    ui.settle();
    ui.act(|window, _| {
        assert!(
            is_visible(window, "channel-over")
                && !is_usable(window, "composer-attach")
                && !is_usable(window, "open-in-discord")
        )
    });
}
