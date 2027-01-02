//! The mode new work from a Discord channel runs in, in Settings → Bot.

use rho_ui_core::BotId;

use super::{
    bot_machines::open_bots,
    bot_peers::{approval_bot, keeper, CHANNEL},
    *,
};

const MODE: &str = "bot-channel-mode-c-agents-local-fake-1";

/// The mode Rho has for `channel` of `bot`.
fn saved(local: &FakeDaemon, bot: &BotId, channel: usize) -> Option<PermissionMode> {
    let discord = local.bot_by_id(bot).unwrap().discord.unwrap();
    discord.channels[channel]
        .default_mode
        .and_then(PermissionMode::from_wire)
}

/// Waits until the picker shows `mode` and can be used.
fn wait_for_mode(ui: &mut Harness, mode: &str) {
    let label = format!("Default mode in #agents: {mode}");
    ui.wait_until(mode, |window, _, _| {
        is_usable(window, MODE) && label_of(window, MODE).as_deref() == Some(&label)
    });
}

fn shots_of(ui: &mut Harness, name: &str) {
    for (size, page) in [((390., 1100.), "390"), ((1200., 1000.), "wide")] {
        scale_window(ui, 100, size);
        // A menu or a dialog has faded in by then.
        ui.cx.advance_clock(Duration::from_secs(1));
        shots(ui, &format!("{name}-{page}"));
    }
}

/// The picker follows Rho, one too old for it included, and changes only
/// this channel of this bot. Bypass goes out only once it is confirmed.
#[test]
fn a_channels_default_mode_asks_before_bypass() {
    let local = keeper();
    let [first, second] = [(); 2].map(|()| local.add_bot(approval_bot()));
    let mut ui = open_bots("bot-mode", &local, &[], StateDb::in_memory());
    ui.wait_until("the bot", |window, _, _| is_usable(window, CHANNEL));
    // The mode is below the switches, out of sight in a lower window.
    scale_window(&mut ui, 100, (1200., 1000.));
    ui.click(CHANNEL);
    ui.wait_until("a channel with no mode", |window, _, _| {
        is_usable(window, "bot-level-c-agents-u-john-local-fake-1")
            && window.try_find(MODE).is_none()
    });
    for bot in [&first, &second] {
        for channel in ["c-agents", "c-other"] {
            local.set_channel_mode(bot, channel, Some(PermissionMode::Auto));
        }
    }
    wait_for_mode(&mut ui, "Auto");
    shots_of(&mut ui, "row");
    ui.click(MODE);
    ui.settle();
    shots(&mut ui, "menu-wide");
    click_menu_item(&mut ui, "Allow edits");
    wait_for_mode(&mut ui, "Allow edits");
    assert_eq!(saved(&local, &first, 0), Some(PermissionMode::AllowEdits));
    assert_eq!(saved(&local, &first, 1), Some(PermissionMode::Auto));
    assert_eq!(saved(&local, &second, 0), Some(PermissionMode::Auto));

    for (answer, mode) in [
        ("confirm-cancel", PermissionMode::AllowEdits),
        ("confirm-ok", PermissionMode::Bypass),
    ] {
        ui.click(MODE);
        click_menu_item(&mut ui, "Bypass…");
        ui.wait_until("the question", |window, _, _| {
            is_usable(window, "confirm-ok")
        });
        assert_eq!(saved(&local, &first, 0), Some(PermissionMode::AllowEdits));
        if answer == "confirm-ok" {
            shots_of(&mut ui, "bypass");
        }
        ui.click(answer);
        wait_for_mode(&mut ui, mode.label());
        assert_eq!(saved(&local, &first, 0), Some(mode));
    }

    local.set_channel_mode(&first, "c-agents", None);
    wait_for_mode(&mut ui, "Choose a mode");
    scale_window(&mut ui, 100, (390., 1100.));
    ui.click(MODE);
    ui.settle();
    shots(&mut ui, "menu-390");
    click_menu_item(&mut ui, "Supervised");
    wait_for_mode(&mut ui, "Supervised");
    assert_eq!(saved(&local, &first, 0), Some(PermissionMode::Supervised));
}

/// While a mode is saved the picker waits, and once Rho refuses it, shows
/// the one Rho still has.
#[test]
fn a_refused_default_mode_leaves_the_one_before() {
    let local = keeper();
    let bot = local.add_bot(approval_bot());
    local.set_channel_mode(&bot, "c-agents", Some(PermissionMode::Auto));
    local.fail_default_mode(Some("The bot's file can't be written."));
    let mut ui = open_bots("bot-mode-refused", &local, &[], StateDb::in_memory());
    ui.wait_until("the bot", |window, _, _| is_usable(window, CHANNEL));
    // The mode is below the switches, out of sight in a lower window.
    scale_window(&mut ui, 100, (1200., 1000.));
    ui.click(CHANNEL);
    wait_for_mode(&mut ui, "Auto");
    local.hold(Answers::BotCalls);
    ui.click(MODE);
    click_menu_item(&mut ui, "Supervised");
    ui.wait_until("the mode asked for", |window, _, _| {
        is_visible(window, MODE)
            && !is_usable(window, MODE)
            && label_of(window, MODE).as_deref() == Some("Default mode in #agents: Supervised")
    });
    local.release(Answers::BotCalls);
    ui.wait_until("why not", |window, _, _| is_visible(window, "notice-words"));
    wait_for_mode(&mut ui, "Auto");
    assert_eq!(saved(&local, &bot, 0), Some(PermissionMode::Auto));
}
