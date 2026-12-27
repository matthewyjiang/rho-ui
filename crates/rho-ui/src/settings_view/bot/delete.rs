//! The question before a machine's bot, or what it has of a channel, is
//! deleted: what goes with it, as its Rho says.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{App, Entity, SharedString, Window};
use rho_ui_core::{BotChannelChange, BotPart, BotRemoval};

use crate::{
    bot::{BotKey, Bots},
    confirm::ListedParts,
    failure,
    pull_requests::not_connected,
    words::counted,
};

/// How many of the files in its folder the question names.
const NAMED: usize = 3;

/// What is deleted.
#[derive(Clone)]
pub(super) enum Part {
    /// The bot and all of it.
    Bot,
    /// Its place on Discord, with all its channels.
    Discord,
    /// What it has of the channel with this id.
    Channel(String),
}

/// Reads what would go with `part` of `machine`'s bot, called `name`, and
/// asks before it does.
pub(super) fn ask(
    bots: &Entity<Bots>,
    machine: &BotKey,
    part: Part,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let on_discord = format!("{name} from Discord");
    let (verb, does, name, kept, asked) = match &part {
        Part::Bot => (
            "Delete",
            "delete",
            name,
            "Sessions it started, and everything on Discord",
            BotPart::Whole,
        ),
        Part::Discord => (
            "Disconnect",
            "disconnect",
            on_discord.as_str(),
            "The bot, its private chat and memory, sessions it started, and everything on Discord",
            BotPart::Discord,
        ),
        Part::Channel(id) => (
            "Remove",
            "remove",
            name,
            "The bot's private chat and memory, sessions it started, and everything on Discord",
            BotPart::Channel {
                channel: id.clone(),
            },
        ),
    };
    let failed = format!("Couldn't {does} {name}");
    let Some(daemon) = bots.read(cx).client(machine) else {
        failure::tell(failed, not_connected(&machine.machine), window, cx);
        return;
    };
    let revision = bots.read(cx).revision(machine);
    let title = SharedString::from(format!("{verb} {name}?"));
    let (bots, machine) = (bots.clone(), machine.clone());
    window
        .spawn(cx, async move |cx| {
            let read = daemon.bot_removal(asked).await;
            let read = read.map(|removal| deleted(&part, &removal));
            let _ = cx.update(|window, cx| match read {
                Ok(goes) => ListedParts {
                    title,
                    deleted: goes,
                    kept: kept.into(),
                    confirm: verb.into(),
                }
                .ask(window, cx, move |window, cx| {
                    delete(&bots, &machine, part, &revision, failed, window, cx);
                }),
                Err(error) => failure::tell(failed, error.to_string(), window, cx),
            });
        })
        .detach();
}

/// Deletes `part` of `machine`'s bot, of which `asked` said what goes. A reconnect
/// invalidates the preview.
fn delete(
    bots: &Entity<Bots>,
    machine: &BotKey,
    part: Part,
    revision: &std::rc::Weak<()>,
    failed: String,
    window: &mut Window,
    cx: &mut App,
) {
    let state = bots.read(cx);
    let Some(daemon) = state
        .client(machine)
        .filter(|_| revision.upgrade().is_some())
    else {
        failure::tell(
            failed,
            "This bot changed. Check what will be deleted again.",
            window,
            cx,
        );
        return;
    };
    if let Part::Channel(id) = &part {
        bots.update(cx, |bots, cx| {
            bots.change(machine, id, BotChannelChange::Remove, failed, window, cx);
        });
        return;
    }
    window
        .spawn(cx, async move |cx| {
            let removed = if matches!(part, Part::Discord) {
                daemon.remove_bot_from_discord().await
            } else {
                daemon.remove_bot().await
            };
            if let Err(error) = removed {
                let _ = cx.update(|window, cx| {
                    failure::tell(failed, error.to_string(), window, cx);
                });
            }
        })
        .detach();
}

/// What goes with `part`, a line each.
fn deleted(part: &Part, removal: &BotRemoval) -> Vec<(Lucide, SharedString)> {
    let talks = removal.channel_conversations;
    let talks = (talks > 0).then(|| counted(talks, "channel conversation"));
    let chats = match (removal.chat, talks) {
        (true, Some(talks)) => Some(format!("Its chat and {talks}")),
        (true, None) => Some("Its chat".to_owned()),
        (false, talks) => talks,
    };
    let files = removal.file_count;
    let in_folder = (files > 0).then(|| {
        // One line, whatever a file is called.
        let named = removal.files.iter().take(NAMED);
        let named = named.map(|name| name.replace(char::is_control, " "));
        let named = named.collect::<Vec<_>>();
        let all = u64::try_from(named.len()).is_ok_and(|named| named >= files);
        let more = if all { "" } else { ", …" };
        let files = counted(files, "file");
        format!("{files} in its folder: {}{more}", named.join(", "))
    });
    let memory = removal.memory.then(|| "Its memory".to_owned());
    // Rho doesn't list it, as the bot has none of its own.
    let access = match part {
        Part::Bot => None,
        Part::Discord => Some("Its channels, and who has access".to_owned()),
        Part::Channel(_) => Some("Who has access".to_owned()),
    };
    let token = removal.token.then(|| "Its Discord token".to_owned());
    [
        (Lucide::MessageSquare, chats),
        (Lucide::User, access),
        (Lucide::Brain, memory),
        (Lucide::KeyRound, token),
        (Lucide::Folder, in_folder),
    ]
    .into_iter()
    .filter_map(|(icon, line)| Some((icon, line?.into())))
    .collect()
}
