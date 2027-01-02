//! The lead a Discord channel's work goes to, in Settings → Bot.

use rho_ui_core::{BotFolder, BotId};

use super::{
    bot_machines::open_bots,
    bot_peers::{approval_bot, keeper, CHANNEL},
    *,
};

/// The button that shows the channel's lead, and changes it.
pub(super) const LEAD: &str = "bot-channel-lead-c-agents-local-fake-1";
const GENERAL: &str = "General improvements to rho and rho-ui";

/// A daemon with two leads, whose bot may read the notes of both, and a
/// project.
fn with_leads() -> (FakeDaemon, BotId) {
    let local = keeper();
    let mut bot = approval_bot();
    let folders = &mut bot.discord.as_mut().unwrap().channels[0].can_read;
    for (id, title) in [("bots", "Rho Bots"), ("ui", GENERAL)] {
        let folder = PathBuf::from(format!("/leads/{id}"));
        local.save_lead(id, &folder, title, &[]);
        folders.push(BotFolder::new(folder, Some(title.to_owned())));
    }
    let id = local.add_bot(bot);
    (local, id)
}

/// The channel's settings, with its lead read.
fn open_channel(name: &'static str, local: &FakeDaemon, remote: &FakeDaemon) -> Harness {
    let others = [("box", Some(remote))];
    let mut ui = open_bots(name, local, &others, StateDb::in_memory());
    ui.wait_until("the bot", |window, _, _| is_usable(window, CHANNEL));
    // The lead is below the model, out of sight in a lower window.
    scale_window(&mut ui, 100, (1200., 1000.));
    ui.click(CHANNEL);
    ui.wait_until("its lead", |window, _, _| is_usable(window, LEAD));
    ui
}

/// Whether the channel's lead is said to be `lead`.
fn leads(window: &Window, lead: &str) -> bool {
    label_of(window, LEAD) == Some(format!("Lead in #agents: {lead}"))
}

fn shots_of(ui: &mut Harness, name: &str) {
    for (size, page) in [((390., 1100.), "390"), ((1200., 1000.), "wide")] {
        scale_window(ui, 100, size);
        // A palette or a notice has faded in by then.
        ui.cx.advance_clock(Duration::from_secs(1));
        assert!(is_whole(ui, LEAD), "{name} at {page}");
        shots(ui, &format!("{name}-{page}"));
    }
}

/// Notes shared of two leads designate neither, and a lead picked shares
/// nothing. Only leads of the bot's machine are offered, and a change made
/// in a terminal shows without reopening the page.
#[test]
fn a_channels_lead_is_apart_from_the_notes_it_reads() {
    let (local, bot) = with_leads();
    local.save_session("plain", Path::new("/w/shop"), "Plain");
    let remote = FakeDaemon::start(Script::default());
    remote.save_lead("away", Path::new("/leads/away"), "Away", &[]);
    let mut ui = open_channel("bot-lead", &local, &remote);
    let folders = |local: &FakeDaemon| {
        let discord = local.bot_by_id(&bot).unwrap().discord.unwrap();
        discord.channels[0].can_read.clone()
    };
    let shared = folders(&local);
    assert_eq!(shared.len(), 3, "a project and the notes of two leads");
    ui.act(|window, _| assert!(leads(window, "None")));
    shots_of(&mut ui, "none");

    ui.wait_until("the remote lead", |window, _, _| {
        window.try_find("session-box-away").is_some()
    });
    ui.click(LEAD);
    ui.wait_until("the leads", |window, _, _| {
        is_visible(window, "bot-pick-bots") && is_visible(window, "bot-pick-ui")
    });
    ui.act(|window, _| {
        assert!(window.try_find("bot-pick-away").is_none());
        assert!(window.try_find("bot-pick-plain").is_none());
    });
    shots_of(&mut ui, "picker");
    bot::pick(&mut ui, "bots");
    ui.wait_until("the lead picked", |window, _, _| {
        is_usable(window, LEAD) && leads(window, "Rho Bots")
    });
    assert_eq!(
        local.channel_lead(&bot, "c-agents").as_deref(),
        Some("bots")
    );
    assert_eq!(local.channel_lead(&bot, "c-other"), None);
    assert_eq!(folders(&local), shared);

    local.set_channel_lead(&bot, "c-agents", Some("ui"));
    ui.wait_until("the terminal's lead", |window, _, _| leads(window, GENERAL));
    shots_of(&mut ui, "chosen");
    ui.click(LEAD);
    ui.wait_until("no lead to pick", |window, _, _| {
        is_visible(window, "bot-pick-none")
    });
    shots_of(&mut ui, "picker-chosen");
    bot::pick(&mut ui, "none");
    ui.wait_until("no lead", |window, _, _| {
        is_usable(window, LEAD) && leads(window, "None")
    });
    assert_eq!(local.channel_lead(&bot, "c-agents"), None);
    assert_eq!(folders(&local), shared);
}

/// With no other lead to pick, Enter as the palette opens leaves the one
/// there is: only picking "None" removes it.
#[test]
fn enter_alone_keeps_the_only_lead() {
    let local = keeper();
    local.save_lead("only", Path::new("/leads/only"), "Only", &[]);
    let bot = local.add_bot(approval_bot());
    local.set_channel_lead(&bot, "c-agents", Some("only"));
    let remote = FakeDaemon::start(Script::default());
    let mut ui = open_channel("bot-lead-only", &local, &remote);
    ui.click(LEAD);
    ui.wait_until("what there is", |window, _, _| {
        is_visible(window, "bot-pick-none")
    });
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    assert_eq!(
        local.channel_lead(&bot, "c-agents").as_deref(),
        Some("only")
    );
    bot::pick(&mut ui, "none");
    ui.wait_until("no lead", |window, _, _| {
        is_usable(window, LEAD) && leads(window, "None")
    });
}

/// A lead that Rho refuses shows only until the answer, and then the one
/// before it does, not what was asked for.
#[test]
fn a_refused_lead_leaves_the_one_before() {
    let (local, bot) = with_leads();
    local.set_channel_lead(&bot, "c-agents", Some("bots"));
    let remote = FakeDaemon::start(Script::default());
    let mut ui = open_channel("bot-lead-refused", &local, &remote);
    let mut refuse = |why: &str| {
        local.hold(Answers::BotCalls);
        ui.click(LEAD);
        bot::pick(&mut ui, "ui");
        ui.wait_until("the lead asked for", |window, _, _| {
            is_visible(window, LEAD) && !is_usable(window, LEAD) && leads(window, GENERAL)
        });
        local.release(Answers::BotCalls);
        ui.wait_until("why not", |window, _, _| {
            is_visible(window, "notice-words") && is_usable(window, LEAD)
        });
        ui.act(|window, _| assert!(leads(window, "Rho Bots")));
        assert_eq!(
            local.channel_lead(&bot, "c-agents").as_deref(),
            Some("bots")
        );
        shots_of(&mut ui, why);
        ui.act(Window::clear_notifications);
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.wait_until("the notice gone", |window, _, _| {
            window.try_find("notice-words").is_none()
        });
    };
    // Not a built-in lead, though it was listed as one.
    local.set_agent("ui", "default");
    refuse("ineligible");
    local.set_agent("ui", rho_ui_core::LEAD_AGENT);
    local.pose("ui", Pose::Working);
    refuse("busy");
}
