//! The model of a bot's channel: shown and changed in Settings → Bots, and
//! told from that of the bot's Rho chat in the composer's model menu.

use rho_ui_core::{
    fake_daemon::{Answers, Delivered, NextHandoff, StreamPart},
    BotId, HandoffState,
};

use super::{
    bot_machines::{on_discord, open_bots},
    bot_peers::keeper,
    *,
};

/// The saved session that answers in #agents.
const SESSION: &str = "in-agents";

/// Of the first bot's #agents.
const CHANNEL: &str = "bot-channel-row-c-agents-local-fake-1";
const MODEL: &str = "bot-channel-model-c-agents-local-fake-1";
const TROUBLE: &str = "bot-channel-model-trouble-c-agents-local-fake-1";

/// A bot whose #agents the saved [`SESSION`] answers in.
fn answers_in(daemon: &FakeDaemon, name: &str) -> BotId {
    daemon.save_session(SESSION, Path::new("/rho/bot/agents"), "#agents");
    let bot = daemon.add_bot(on_discord(name));
    daemon.edit_bot_by_id(&bot, |bot| {
        let discord = bot.as_mut().unwrap().discord.as_mut().unwrap();
        discord.channels[0].session = Some(SessionId::from(SESSION).into());
    });
    bot
}

/// The session that answers in `bot`'s #agents, if one does.
fn session_of(daemon: &FakeDaemon, bot: &BotId) -> Option<SessionId> {
    let discord = daemon.bot_by_id(bot).unwrap().discord.unwrap();
    discord.channels[0].session.clone().map(Into::into)
}

/// Waits until the row shows `model`, and takes another.
fn wait_for_model(ui: &mut Harness, model: &str) {
    let label = format!("Model in #agents: {model}");
    ui.wait_until(&label, |window, _, _| {
        is_usable(window, MODEL) && label_of(window, MODEL).as_deref() == Some(&label)
    });
}

/// Picks `row` in the menu the row opens.
fn pick(ui: &mut Harness, row: &'static str) {
    ui.click(MODEL);
    ui.wait_until(&format!("the row {row}"), |window, _, _| {
        is_usable(window, row)
    });
    ui.click(row);
}

fn open_page(ui: &mut Harness) {
    ui.wait_until("the channel", |window, _, _| is_usable(window, CHANNEL));
    ui.click(CHANNEL);
}

/// Closes Settings, and draws the next frame: what a press left for it holds
/// Settings until then.
fn close_settings(ui: &mut Harness) {
    close_dialogs(ui);
    ui.act(|window, cx| {
        window.simulate_next_frame(cx);
    });
}

/// Shoots `step` as it looks in each window and at each scale, in both
/// themes.
fn shots_of(ui: &mut Harness, step: &str) {
    for (size, page) in [((1200., 900.), "wide"), ((390., 844.), "390")] {
        for percent in [100, 150] {
            scale_window(ui, percent, size);
            ui.cx.advance_clock(Duration::from_secs(1));
            shots(ui, &format!("{step}-{page}-{percent}"));
        }
    }
    scale_window(ui, 100, (1200., 900.));
}

/// A channel's page reads its session's model and leaves the session
/// unloaded. A pick opens it off screen, changes that session alone, sends
/// nothing to it, and is what the next read finds. Settings closed, the
/// session goes again.
#[test]
fn a_channels_model_shows_unloaded_and_changes_off_screen() {
    let local = keeper();
    let first = answers_in(&local, "Robin");
    let second = local.add_bot(on_discord("Finch"));
    let mut ui = open_bots("channel-model", &local, &[], StateDb::in_memory());
    open_page(&mut ui);
    wait_for_model(&mut ui, "Small");
    shots_of(&mut ui, "row");
    assert_eq!((local.attaches(SESSION), local.followers(SESSION)), (0, 0));

    ui.click(MODEL);
    ui.wait_until("the models", |window, _, _| {
        is_usable(window, "model-fake/large")
    });
    shots_of(&mut ui, "menu");
    // Escape shuts the menu alone.
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();
    ui.act(|window, _| {
        assert!(window.try_find("model-fake/large").is_none());
        assert!(is_visible(window, "settings-view"));
    });
    pick(&mut ui, "model-fake/large");
    confirm_switch(&mut ui);
    wait_for_model(&mut ui, "Large");
    assert_eq!(local.attaches(SESSION), 1);
    assert_eq!(local.prompts(SESSION), 0);
    assert_eq!(session_of(&local, &first).unwrap().as_str(), SESSION);
    assert_eq!(session_of(&local, &second), None);
    ui.act(|window, _| {
        assert!(is_visible(window, "settings-view"));
        assert!(!is_visible(window, "title-bot"), "nothing opened");
    });

    close_settings(&mut ui);
    ui.wait_until("it let go", |_, _, _| local.followers(SESSION) == 0);
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bots");
    open_page(&mut ui);
    wait_for_model(&mut ui, "Large");
    assert_eq!(local.attaches(SESSION), 1);
}

/// A channel nobody wrote in has no session, and gets none from being
/// looked at: only a pick starts it, in that channel. No model that searches
/// X is offered, by either name of its provider.
#[test]
fn a_channel_never_used_starts_on_the_model_picked() {
    let local = keeper();
    for provider in ["xai", "xai-oauth"] {
        local.add_models(provider, &[("grok", "Grok")]);
    }
    let first = local.add_bot(on_discord("Robin"));
    let second = local.add_bot(on_discord("Finch"));
    let mut ui = open_bots("channel-model-new", &local, &[], StateDb::in_memory());
    open_page(&mut ui);
    wait_for_model(&mut ui, "Default");
    shots_of(&mut ui, "row");
    ui.click(MODEL);
    ui.wait_until("the models", |window, _, _| {
        is_usable(window, "model-fake/large")
    });
    ui.act(|window, _| {
        for grok in ["model-xai/grok", "model-xai-oauth/grok"] {
            assert!(window.try_find(grok).is_none(), "{grok}");
        }
    });
    assert_eq!(session_of(&local, &first), None);
    ui.click("model-fake/large");
    wait_for_model(&mut ui, "Large");
    let session = session_of(&local, &first).expect("a session");
    assert_eq!(local.prompts(session.as_str()), 0);
    assert_eq!(session_of(&local, &second), None);
}

/// With the channel's session on screen behind Settings, the row is that
/// session's own menu: a pick made while the bot answers asks the same
/// question and waits behind the same chip, and the view goes on following
/// the turn. A switch that fails leaves the old model, with why.
#[test]
fn a_model_picked_while_the_bot_answers_waits_for_the_turn() {
    let local = keeper();
    let _bot = answers_in(&local, "Robin");
    let mut ui = open_bots("channel-model-turn", &local, &[], StateDb::in_memory());
    super::bot::open_session_of(&mut ui, "c-agents-local-fake-1");
    ui.wait_for_session("the channel's session", |session| {
        session.id().as_str() == SESSION && !session.is_replaying()
    });
    let id = ui.session().id().clone();
    local.hand_off_model_changes(&id);
    local.start_messages(&id, &[Delivered::Prompt("Is it merged?")]);
    ui.wait_for_session("the turn", |session| session.state().is_busy());

    open_settings(&mut ui);
    open_settings_page(&mut ui, "Bots");
    open_page(&mut ui);
    wait_for_model(&mut ui, "Small");
    pick(&mut ui, "model-fake/large");
    ui.wait_until("the question", |window, _, _| {
        window.try_find_by_label("Switch to Large?").is_some()
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "asks");
    confirm_switch(&mut ui);
    ui.wait_until("the chip", |window, _, _| {
        is_usable(window, "channel-config-queued")
    });
    wait_for_model(&mut ui, "Small");
    shots_of(&mut ui, "queued");
    assert_eq!((local.attaches(SESSION), local.followers(SESSION)), (1, 1));

    local.stream(&id, StreamPart::Done("Yes."));
    wait_for_model(&mut ui, "Large");
    ui.wait_for_session("the answer and the handoff", |session| {
        let handed_off = |entry: &Entry| {
            matches!(entry, Entry::Handoff(it) if matches!(it.state, HandoffState::Done(_)))
        };
        !session.state().is_busy() && session.entries().iter().any(handed_off)
    });

    // Something to hand off again.
    local.deliver_messages(&id, &[Delivered::Prompt("And now?")], "Still yes.");
    ui.wait_for_session("another reply", |session| {
        !session.state().is_busy() && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    local.script_handoff(&id, NextHandoff::Fails("out of quota".to_owned()));
    pick(&mut ui, "model-fake/huge");
    confirm_switch(&mut ui);
    ui.wait_until("why not", |window, _, _| is_visible(window, TROUBLE));
    wait_for_model(&mut ui, "Large");
    shots_of(&mut ui, "failed");
}

/// Settings closes while Rho still has a switch to answer, which keeps the
/// session open until then, also when the switch fails.
#[test]
fn a_switch_that_fails_after_settings_close_lets_the_session_go() {
    let local = keeper();
    let _bot = answers_in(&local, "Robin");
    let mut ui = open_bots("channel-model-late", &local, &[], StateDb::in_memory());
    let id = SessionId::from(SESSION);
    local.hand_off_model_changes(&id);
    local.script_handoff(&id, NextHandoff::Fails("out of quota".to_owned()));
    local.hold(Answers::Configures);
    open_page(&mut ui);
    wait_for_model(&mut ui, "Small");
    pick(&mut ui, "model-fake/large");
    confirm_switch(&mut ui);
    ui.wait_until("the switch sent", |_, _, _| {
        local.waiting(Answers::Configures) == 1
    });
    close_settings(&mut ui);
    assert_eq!(local.followers(SESSION), 1);
    local.release(Answers::Configures);
    ui.wait_until("it let go", |_, _, _| local.followers(SESSION) == 0);
}

/// Rho won't open the session: the row goes back to the model it has, with
/// why, and can be picked from again. So it can after that pick fails too,
/// until one goes through, whatever the refused view does.
#[test]
fn a_channels_model_stays_where_its_session_wont_open() {
    const FULL: &str = "The disk is full.";
    let local = keeper();
    let _bot = answers_in(&local, "Robin");
    let mut ui = open_bots("channel-model-refused", &local, &[], StateDb::in_memory());
    open_page(&mut ui);
    wait_for_model(&mut ui, "Small");
    local.refuse_attaches(&SessionId::from(SESSION));
    pick(&mut ui, "model-fake/large");
    ui.wait_until("why not", |window, _, _| is_visible(window, TROUBLE));
    wait_for_model(&mut ui, "Small");
    shots(&mut ui, "refused");
    local.take_attaches(&SessionId::from(SESSION));
    local.fail_channel_open(Some(FULL));
    pick(&mut ui, "model-fake/large");
    let full = format!("Couldn't change model: {FULL}");
    ui.wait_until("the new reason", |window, _, _| {
        window.try_find_by_label(&full).is_some()
    });
    wait_for_model(&mut ui, "Small");
    local.fail_channel_open(None);
    local.hold(Answers::BotCalls);
    pick(&mut ui, "model-fake/large");
    ui.wait_until("the session asked for", |_, _, _| {
        local.waiting(Answers::BotCalls) == 1
    });
    // The view that was refused is told of each change of focus.
    ui.blur();
    ui.act(|window, _| {
        window.activate_window();
        assert!(!is_visible(window, TROUBLE), "refused for the last pick");
    });
    local.release(Answers::BotCalls);
    confirm_switch(&mut ui);
    wait_for_model(&mut ui, "Large");
    ui.act(|window, _| assert!(!is_visible(window, TROUBLE)));
}

/// The chat of a bot with channels says its model is for it alone, and goes
/// to those of that bot's channels, whichever bot it is. A channel's menu
/// says so with nowhere to go; a bot without channels, and any other
/// session, say nothing.
#[test]
fn the_model_menu_says_what_the_model_is_for() {
    const REACH: &str = "config-reach";
    const CHANNELS: &str = "config-channel-models";
    const IN_CHANNEL: &str = "the second bot's channel";
    let local = keeper();
    let _alone = local.add_bot(super::bot::bot_in_rho());
    let _first = local.add_bot(on_discord("Robin"));
    let _second = local.add_bot(on_discord("Finch"));
    let mut ui = open_bots("channel-model-reach", &local, &[], StateDb::in_memory());
    let opened = |ui: &mut Harness, row: &'static str| {
        if row == IN_CHANNEL {
            super::bot::open_session_of(ui, "c-agents-local-fake-2");
        } else {
            ui.click(row);
        }
        // Settings fades out.
        ui.settle();
        ui.wait_until("its model", |window, _, _| {
            window.try_find("settings-view").is_none() && is_usable(window, "config-panel")
        });
        ui.settle();
        ui.click("config-panel");
        ui.wait_until("the models", |window, _, _| {
            is_usable(window, "model-fake/large")
        });
        let mut shown = [false; 2];
        ui.act(|window, _| shown = [REACH, CHANNELS].map(|part| is_visible(window, part)));
        shown
    };
    let shut = |ui: &mut Harness| ui.act(|window, cx| window.press("escape", cx));
    assert_eq!(opened(&mut ui, IN_CHANNEL), [true, false]);
    shots_of(&mut ui, "channel");
    shut(&mut ui);
    ui.click("toggle-settled");
    for (row, says) in [
        ("session-local-old", [false; 2]),
        ("bot-local:fake-1", [false; 2]),
        ("bot-local:fake-3", [true; 2]),
    ] {
        assert_eq!(opened(&mut ui, row), says, "{row}");
        if says[1] {
            shots_of(&mut ui, "chat");
            scale_window(&mut ui, 100, (1200., 480.));
            assert!(is_whole(&mut ui, CHANNELS), "in a low window");
            shots(&mut ui, "chat-low");
            scale_window(&mut ui, 100, (1200., 900.));
        } else {
            shut(&mut ui);
        }
    }
    ui.click(CHANNELS);
    ui.wait_until("the page of that bot's only channel", |window, _, _| {
        is_usable(window, "bot-channel-model-c-agents-local-fake-3")
    });
    ui.act(|window, _| {
        assert!(window
            .try_find("bot-channel-model-c-agents-local-fake-2")
            .is_none());
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots_of(&mut ui, "opened");
}
