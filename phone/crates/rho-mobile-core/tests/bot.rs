//! Integration tests for bot state, daemon API wrappers, and session list
//! bot pinning/channel folding over rho-ui-core's fake daemon and bridge.

use std::{future::Future, time::Duration};

use rho_mobile_core::{
    BotChange, BotChannelEdit, BotChatRow, BotConnectionState, BotEditor, BotFace, BotLevel,
    BotListing, BotLook, BotPartKind, BotSaveError, BotSaved, BotTarget, Client, ClientEvent,
    FakeMachine, ListBotKind, ListItem, Machine, MachineBotEntry, MachineBots, MarkKind,
};
use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{Answers, BotMethods, Delivered, FakeDaemon, Script, REFUSED_BOT_TOKEN},
    Asked, DiscordMessage, LinkedPullRequest, Origin, PullRequestLinkOrigin, SessionId,
};
use smol::block_on;

const TOKEN: &str = "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
const WAIT: Duration = Duration::from_secs(5);

async fn within<T>(what: &str, future: impl Future<Output = T>) -> T {
    let timeout = async {
        smol::Timer::after(WAIT).await;
        None
    };
    smol::future::or(async { Some(future.await) }, timeout)
        .await
        .unwrap_or_else(|| panic!("{what} took over {WAIT:?}"))
}

async fn wait_for_bots(
    client: &Client,
    mut check: impl FnMut(&[MachineBotEntry]) -> bool,
) -> Vec<MachineBotEntry> {
    let current = client.bots();
    if check(&current) {
        return current;
    }
    within("bot state", async {
        loop {
            let event = client.next_event().await;
            if let ClientEvent::BotsChanged { bots } = event {
                if check(&bots) {
                    return bots;
                }
            }
        }
    })
    .await
}

async fn connected_served(id: &str) -> (FakeDaemon, FakeBridge, Client) {
    connected(served(), id).await
}

fn served() -> FakeDaemon {
    FakeDaemon::start(Script {
        bot: BotMethods::Served,
        ..Script::default()
    })
}

async fn connected(daemon: FakeDaemon, id: &str) -> (FakeDaemon, FakeBridge, Client) {
    let bridge = FakeBridge::set_up(&daemon, TOKEN);
    let client = Client::new();
    client
        .connect(&Machine {
            id: id.to_owned(),
            address: bridge.address().to_string(),
            token: TOKEN.to_owned(),
        })
        .expect("connect");
    wait_for_bots(&client, |bots| {
        bots.iter()
            .any(|b| b.machine == id && matches!(b.listing, BotListing::Absent { .. }))
    })
    .await;
    (daemon, bridge, client)
}

#[test]
fn bot_add_rename_and_session_list_pinning() {
    block_on(async {
        let (_daemon, _bridge, client) = connected_served("devbox").await;
        assert!(client.bots()[0].shares_folders);

        client
            .add_bot("devbox", "Helper".to_owned(), BotFace::Cat)
            .await
            .expect("add_bot");
        wait_for_bots(&client, |bots| {
            matches!(
                bots.first().map(|b| &b.listing),
                Some(BotListing::Present { bot }) if bot.name == "Helper" && bot.face == BotFace::Cat
            )
        })
        .await;

        let list = client.sessions();
        let first_item = &list.sections[0].lines[0].item;
        let ListItem::Session { row, channels, .. } = first_item else {
            panic!("expected bot session item first, got {first_item:?}");
        };
        let bot_row = &list.rows[usize::try_from(*row).expect("index")];
        assert_eq!(bot_row.id, "bot:");
        assert_eq!(bot_row.title, "Helper");
        assert_eq!(
            bot_row.bot,
            Some(ListBotKind::Chat {
                face: BotFace::Cat,
                look: None,
                stand_in: true,
                unread: false,
                id: None,
            })
        );
        assert_eq!(channels, &Vec::<u32>::new());

        client
            .rename_bot("devbox", "Whiskers".to_owned(), None)
            .await
            .expect("rename_bot");
        wait_for_bots(&client, |bots| {
            matches!(
                bots.first().map(|b| &b.listing),
                Some(BotListing::Present { bot }) if bot.name == "Whiskers"
            )
        })
        .await;
    });
}

async fn setup_discord_channel(client: &Client) -> String {
    client
        .add_bot("devbox", "Helper".to_owned(), BotFace::Bunny)
        .await
        .expect("add_bot");

    let err = client
        .add_bot_to_discord("devbox", REFUSED_BOT_TOKEN.to_owned(), None)
        .await
        .expect_err("refused token should fail");
    assert!(
        err.to_string().contains("Discord"),
        "expected Discord refusal message, got {err}"
    );

    client
        .add_bot_to_discord("devbox", "valid-discord-token".to_owned(), None)
        .await
        .expect("add_bot_to_discord");
    wait_for_bots(client, |bots| {
        matches!(
            bots.first().map(|b| &b.listing),
            Some(BotListing::Present { bot })
                if bot.discord.as_ref().is_some_and(|d| d.connection == BotConnectionState::Connected)
        )
    })
    .await;

    let visible = client
        .bot_channels("devbox", None)
        .await
        .expect("bot_channels");
    let agents_id = visible
        .iter()
        .find(|c| c.name == "agents")
        .expect("agents channel")
        .id
        .clone();
    client
        .change_bot_channel("devbox", &agents_id, BotChannelEdit::Add, None)
        .await
        .expect("add channel");
    agents_id
}

#[test]
fn bot_discord_channels_and_removal() {
    block_on(async {
        let (_daemon, _bridge, client) = connected_served("devbox").await;
        let agents_id = setup_discord_channel(&client).await;

        let writers = client
            .bot_channel_writers("devbox", &agents_id, None)
            .await
            .expect("writers");
        let alex = writers
            .iter()
            .find(|w| w.name == "alex")
            .expect("alex writer");
        client
            .change_bot_channel(
                "devbox",
                &agents_id,
                BotChannelEdit::Level {
                    account: alex.id.clone(),
                    level: BotLevel::Ask,
                },
                None,
            )
            .await
            .expect("set level");
        client
            .change_bot_channel(
                "devbox",
                &agents_id,
                BotChannelEdit::CanRead {
                    machine: None,
                    path: "/tmp/project".to_owned(),
                    allowed: true,
                },
                None,
            )
            .await
            .expect("set can_read");

        let channel_session = client
            .open_bot_channel("devbox", &agents_id, None)
            .await
            .expect("open_bot_channel");
        assert_ne!(channel_session, "");
        let chat_session = client.open_bot("devbox", None).await.expect("open_bot");
        assert_ne!(chat_session, "");

        wait_for_bots(&client, |bots| {
            matches!(
                bots.first().map(|b| &b.listing),
                Some(BotListing::Present { bot })
                    if bot.chat_session.as_deref() == Some(chat_session.as_str())
                        && bot.discord.as_ref().is_some_and(|d| {
                            d.channels.iter().any(|c| {
                                c.id == agents_id && c.session.as_deref() == Some(channel_session.as_str())
                            })
                        })
            )
        })
        .await;

        let list = client.sessions();
        let ListItem::Session { row, channels, .. } = &list.sections[0].lines[0].item else {
            panic!("expected bot session item first");
        };
        let bot_row = &list.rows[usize::try_from(*row).expect("index")];
        assert_eq!(bot_row.id, chat_session);
        assert_eq!(channels.len(), 1);
        let ch_row = &list.rows[usize::try_from(channels[0]).expect("index")];
        assert_eq!(ch_row.title, "#agents");
        assert!(matches!(ch_row.bot, Some(ListBotKind::Channel { .. })));

        let preview = client
            .bot_removal("devbox", BotPartKind::Whole, None)
            .await
            .expect("bot_removal");
        assert!(preview.chat);
        assert!(preview.token);
        assert_eq!(preview.channel_conversations, 1);

        client.remove_bot("devbox", None).await.expect("remove_bot");
        wait_for_bots(&client, |bots| {
            matches!(
                bots.first().map(|b| &b.listing),
                Some(BotListing::Absent { .. })
            )
        })
        .await;
    });
}

/// A bot watches for as long as it lives, in its chat and in its channels,
/// so that its rows don't say it. A session's do.
#[test]
fn only_a_session_says_that_it_watches() {
    block_on(async {
        let daemon = served();
        daemon.save_session("maps", &std::env::temp_dir(), "Ship offline maps");
        let (daemon, _bridge, client) = connected(daemon, "devbox").await;
        let agents = setup_discord_channel(&client).await;
        let channel = client
            .open_bot_channel("devbox", &agents, None)
            .await
            .expect("open_bot_channel");
        let chat = client.open_bot("devbox", None).await.expect("open_bot");
        for session in [chat.as_str(), &channel, "maps"] {
            client.attach("devbox", session).await.expect("attaches");
            replaced(&client, session).await;
            let id = SessionId::from(session);
            daemon.open_pull_request(&id, "https://example.invalid");
            daemon.edit_pull_requests(&id, |set| {
                let pr = set.branch_pull_request().expect("the PR").clone();
                let mut link =
                    LinkedPullRequest::new(pr.id, pr.url, PullRequestLinkOrigin::Agent, 1);
                link.watched = true;
                set.linked.push(link);
            });
        }
        let kind = |id: &str| {
            let list = client.sessions();
            let row = list.rows.iter().find(|row| row.id == id)?;
            row.status.as_ref().map(|mark| mark.kind)
        };
        within("the session watching", async {
            while kind("maps") != Some(MarkKind::Watching) {
                client.next_event().await;
            }
        })
        .await;
        assert_eq!((kind(&chat), kind(&channel)), (None, None));
    });
}

async fn replaced(client: &Client, session: &str) {
    within("timeline", async {
        loop {
            if matches!(
                client.next_event().await,
                ClientEvent::TimelineReplaced { session: id, .. } if id == session
            ) {
                return;
            }
        }
    })
    .await;
}

async fn added_bot(client: &Client) {
    client
        .add_bot("devbox", "Helper".to_owned(), BotFace::Cat)
        .await
        .expect("add_bot");
    wait_for_bots(client, |bots| {
        matches!(
            bots.first().map(|b| &b.listing),
            Some(BotListing::Present { .. })
        )
    })
    .await;
}

#[test]
fn bot_chat_shows_a_post_and_a_reaction() {
    block_on(async {
        let (daemon, _bridge, client) = connected_served("devbox").await;
        added_bot(&client).await;

        client.attach("devbox", "s1").await.expect("s1 attaches");
        replaced(&client, "s1").await;
        assert!(
            client
                .timeline("devbox", "s1")
                .expect("s1")
                .bot_chat
                .is_none(),
            "an ordinary session stays a session transcript"
        );

        let chat = client.open_bot("devbox", None).await.expect("open_bot");
        wait_for_bots(&client, |bots| {
            matches!(
                bots.first().map(|b| &b.listing),
                Some(BotListing::Present { bot }) if bot.chat_session.as_deref() == Some(chat.as_str())
            )
        })
        .await;
        client.attach("devbox", &chat).await.expect("chat attaches");
        replaced(&client, &chat).await;
        let folder = client.terminal_folder("devbox", &chat).expect("a folder");
        assert!(
            std::path::Path::new(&folder).is_absolute(),
            "a terminal in the chat opens in its folder: {folder:?}"
        );

        let emoji = "1234567890123";
        daemon.deliver_messages(
            &SessionId::from(chat.as_str()),
            &[
                Delivered::Prompt("Check the channel"),
                Delivered::Prompt("What did #eng-help ask?"),
                Delivered::React(emoji, Ok(())),
                Delivered::Post("", "Matt asked about the mascot.", Ok(())),
            ],
            "I looked it up.",
        );
        let rows = posted(&client, &chat).await;
        let BotChatRow::Person { entry, .. } = &rows[0] else {
            panic!("expected the first prompt")
        };
        let actions = client.message_actions("devbox", &chat, *entry).unwrap();
        assert!(!actions.react && actions.reply.is_some());
        assert!(
            matches!(
                &rows[1],
                BotChatRow::Person { text, reaction: Some(reaction), .. }
                    if text == "What did #eng-help ask?"
                        && reaction.shown == "123456789012"
                        && reaction.label == format!("Reacted with {emoji}")
            ),
            "{rows:?}"
        );
        assert!(
            matches!(
                &rows[2],
                BotChatRow::Post { text, .. } if text == "Matt asked about the mascot."
            ),
            "{rows:?}"
        );
        assert_eq!(
            rows.len(),
            3,
            "the reply stays out once a post was sent: {rows:?}"
        );
        assert!(
            !rows.iter().any(|row| matches!(
                row,
                BotChatRow::Person { text, .. }
                    | BotChatRow::Post { text, .. }
                    | BotChatRow::Ending { text, .. }
                    if text == "I looked it up."
            )),
            "the ordinary reply is not chat content: {rows:?}"
        );
    });
}

#[test]
fn bot_channel_shows_discord_bubbles() {
    block_on(async {
        let (daemon, _bridge, client) = connected_served("devbox").await;
        added_bot(&client).await;
        client
            .add_bot_to_discord("devbox", "valid-discord-token".to_owned(), None)
            .await
            .expect("discord");
        wait_for_bots(&client, |bots| {
            matches!(
                bots.first().map(|b| &b.listing),
                Some(BotListing::Present { bot })
                    if bot.discord.as_ref().is_some_and(|d| d.connection == BotConnectionState::Connected)
            )
        })
        .await;
        let agents = client
            .bot_channels("devbox", None)
            .await
            .expect("channels")
            .into_iter()
            .find(|channel| channel.name == "agents")
            .expect("agents")
            .id;
        client
            .change_bot_channel("devbox", &agents, BotChannelEdit::Add, None)
            .await
            .expect("add channel");
        let channel = client
            .open_bot_channel("devbox", &agents, None)
            .await
            .expect("open channel");
        wait_for_bots(&client, |bots| {
            matches!(
                bots.first().map(|b| &b.listing),
                Some(BotListing::Present { bot })
                    if bot.discord.as_ref().is_some_and(|d| {
                        d.channels.iter().any(|c| c.session.as_deref() == Some(channel.as_str()))
                    })
            )
        })
        .await;
        client
            .attach("devbox", &channel)
            .await
            .expect("channel attaches");
        replaced(&client, &channel).await;
        let asked = Origin::Discord(Asked {
            name: "Matt".to_owned(),
            channel: "agents".to_owned(),
            messages: vec![
                DiscordMessage::new("Sam", "one", false),
                DiscordMessage::new("Riley", "two", false),
                DiscordMessage::new("Alex", "three", false),
                DiscordMessage::new("Jo", "four", false),
                DiscordMessage::new("Matt", "does it include the mascot?", false),
            ],
            older_left_out: true,
            approved: false,
        });
        daemon.deliver_messages(
            &SessionId::from(channel.as_str()),
            &[
                Delivered::Message(asked, "does it include the mascot?"),
                Delivered::React("👍", Ok(())),
                Delivered::Post("Matt", "Yes.", Ok(())),
            ],
            "answered",
        );
        let rows = posted(&client, &channel).await;
        assert!(
            matches!(
                &rows[0],
                BotChatRow::Discord { folded: 1, older_left_out: true, messages, reaction: Some(_), .. }
                    if messages.len() == 5 && messages[4].text == "does it include the mascot?"
            ),
            "{rows:?}"
        );
        for row in &rows {
            if let BotChatRow::Post { entry, .. } | BotChatRow::Discord { entry, .. } = row {
                let actions = client.message_actions("devbox", &channel, *entry).unwrap();
                assert!(!actions.react && actions.reply.is_none());
            }
        }
        assert!(
            matches!(&rows[1], BotChatRow::Post { mentions, text, .. } if mentions == "@Matt" && text == "Yes."),
            "{rows:?}"
        );
    });
}

#[test]
fn bot_too_old_and_removal_waits() {
    block_on(async {
        let old_daemon = FakeDaemon::start(Script {
            bot: BotMethods::Missing,
            ..Script::default()
        });
        let old_bridge = FakeBridge::set_up(&old_daemon, TOKEN);

        let new_daemon = FakeDaemon::start(Script {
            bot: BotMethods::Served,
            ..Script::default()
        });
        new_daemon.hold_bot_removal(Some("Removing old folder…"));
        let new_bridge = FakeBridge::set_up(&new_daemon, TOKEN);

        let client = Client::new();
        client
            .connect(&Machine {
                id: "old".to_owned(),
                address: old_bridge.address().to_string(),
                token: TOKEN.to_owned(),
            })
            .expect("connect old");
        client
            .connect(&Machine {
                id: "new".to_owned(),
                address: new_bridge.address().to_string(),
                token: TOKEN.to_owned(),
            })
            .expect("connect new");

        let bots = wait_for_bots(&client, |bots| {
            bots.iter()
                .any(|b| b.machine == "old" && matches!(b.listing, BotListing::TooOld))
                && bots.iter().any(|b| {
                    b.machine == "new"
                        && matches!(
                            &b.listing,
                            BotListing::Absent { removal_waits: Some(why) } if why == "Removing old folder…"
                        )
                })
        })
        .await;
        assert_eq!(bots.len(), 2);
    });
}

#[test]
fn each_bot_opens_its_own_chat_and_only_its_channels_fold_under_it() {
    block_on(async {
        let machine = rho_mobile_core::FakeMachine::two_bots();
        machine.save_session("garden", "Garden");
        machine.start_session("garden", "task", "Water the garden", "worker");
        let client = Client::new();
        client
            .connect(&machine.machine("desk".into()))
            .expect("connect");
        wait_for_bots(&client, |bots| bots.len() == 2).await;
        within("channel work", async {
            while !client.sessions().rows.iter().any(|r| r.id == "task") {
                client.next_event().await;
            }
        })
        .await;
        let list = client.sessions();
        let mut chats = Vec::new();
        for line in list.sections.iter().flat_map(|section| &section.lines) {
            let ListItem::Session { row, channels, .. } = &line.item else {
                continue;
            };
            let row = &list.rows[usize::try_from(*row).expect("index")];
            assert_ne!(row.id, "task");
            assert_ne!(row.id, "garden");
            let Some(ListBotKind::Chat {
                id, face, stand_in, ..
            }) = &row.bot
            else {
                continue;
            };
            assert!(*stand_in);
            match row.title.as_str() {
                "Willow" => {
                    assert_eq!(*face, BotFace::Cat);
                    assert_eq!(channels, &Vec::<u32>::new());
                }
                "Pine" => {
                    assert_eq!(*face, BotFace::Sprout);
                    assert_eq!(channels.len(), 1);
                    assert_eq!(
                        list.rows[usize::try_from(channels[0]).expect("index")].id,
                        "garden"
                    );
                }
                _ => panic!("unexpected bot"),
            }
            let chat = client.open_bot("desk", id.clone()).await.expect("open");
            wait_for_bots(&client, |bots| {
                bots.iter().any(|entry| {
                    entry.id == *id
                        && matches!(&entry.listing, BotListing::Present { bot }
                        if bot.chat_session.as_ref() == Some(&chat) && bot.name == row.title)
                })
            })
            .await;
            chats.push(chat);
        }
        assert_eq!(chats.len(), 2);
        assert_ne!(chats[0], chats[1]);
    });
}

#[test]
fn opening_a_new_channel_uses_its_bots_selector() {
    block_on(async {
        let machine = rho_mobile_core::FakeMachine::two_bots();
        let client = Client::new();
        client
            .connect(&machine.machine("desk".into()))
            .expect("connect");
        let bots = wait_for_bots(&client, |bots| bots.len() == 2).await;
        let owner = bots
            .iter()
            .find(
                |entry| matches!(&entry.listing, BotListing::Present { bot } if bot.name == "Pine"),
            )
            .expect("second bot")
            .id
            .clone();
        let channel = client
            .bot_channels("desk", owner.clone())
            .await
            .expect("visible channels")
            .into_iter()
            .next()
            .expect("a channel")
            .id;
        client
            .change_bot_channel("desk", &channel, BotChannelEdit::Add, owner.clone())
            .await
            .expect("add channel");
        let opened = client
            .open_bot_channel("desk", &channel, owner.clone())
            .await
            .expect("open new channel");
        wait_for_bots(&client, |bots| bots.iter().any(|entry| {
            entry.id == owner && matches!(&entry.listing, BotListing::Present { bot } if bot.discord.as_ref().is_some_and(|discord| discord.channels.iter().any(|c|c.id == channel && c.session.as_ref() == Some(&opened))))
        })).await;
    });
}

#[test]
fn only_a_channel_marks_a_silent_turn_live_and_on_replay() {
    use rho_ui_core::fake_daemon::REMINDED;

    block_on(async {
        let (daemon, _bridge, client) = connected_served("devbox").await;
        let agents = setup_discord_channel(&client).await;
        let private = client.open_bot("devbox", None).await.unwrap();
        let channel = client
            .open_bot_channel("devbox", &agents, None)
            .await
            .unwrap();
        for chat in [&private, &channel] {
            client.attach("devbox", chat).await.unwrap();
            replaced(&client, chat).await;
            let id = SessionId::from(chat.as_str());
            daemon.deliver_messages(&id, &[Delivered::Prompt("Thanks!")], "No reply needed");
            daemon.deliver_messages(
                &id,
                &[Delivered::Message(
                    Origin::Rho(rho_ui_core::RhoNotice::Restart),
                    "Go on",
                )],
                "",
            );
            daemon.deliver_messages(
                &id,
                &[
                    Delivered::Prompt("Ready?"),
                    Delivered::Card(&REMINDED),
                    Delivered::Post("", "Yes", Ok(())),
                ],
                "Note to self",
            );
            let timeline = || client.timeline("devbox", chat).unwrap();
            let live = within("post after reminder", async {
                loop {
                    let t = timeline();
                    if t.state == rho_mobile_core::TurnState::Idle && t.rows.iter().any(
                        |row| matches!(row, rho_mobile_core::TimelineRow::Agent{text,..} if text == "Note to self"),
                    ) {
                        break t;
                    }
                    let _ = client.next_event().await;
                }
            }).await;
            let check = |rows: &[BotChatRow]| {
                let mut shown = rows.iter();
                assert!(matches!(shown.next(), Some(BotChatRow::Person { .. })));
                if chat == &channel {
                    assert!(
                        matches!(shown.next(), Some(BotChatRow::Ending { failed: false, text, .. }) if text == "Ended without an answer.")
                    );
                }
                assert!(
                    matches!(shown.as_slice(), [BotChatRow::Person{..}, BotChatRow::Post{text,..}] if text == "Yes"),
                    "{rows:?}"
                );
            };
            check(&live.bot_chat.unwrap().rows);
            client.detach("devbox", chat).await.unwrap();
            client.attach("devbox", chat).await.unwrap();
            replaced(&client, chat).await;
            check(&timeline().bot_chat.unwrap().rows);
        }
    });
}

#[test]
fn a_bot_surface_is_sent_but_its_work_and_final_note_are_not() {
    use rho_mobile_core::{PromptKey, TimelineRow};
    block_on(async {
        let (_daemon, _bridge, client) = connected_served("devbox").await;
        added_bot(&client).await;
        let chat = client.open_bot("devbox", None).await.expect("open bot");
        wait_for_bots(&client, |bots| matches!(bots.first().map(|b| &b.listing), Some(BotListing::Present { bot }) if bot.chat_session.as_deref()==Some(chat.as_str()))).await;
        client.attach("devbox", &chat).await.expect("chat attaches");
        replaced(&client, &chat).await;
        client
            .prompt("devbox", &chat, "gallery", vec![], &PromptKey::new())
            .await
            .expect("show gallery");
        let rows = within("gallery and its note", async {
            loop {
                let t = client.timeline("devbox", &chat).expect("chat");
                if t.rows
                    .iter()
                    .any(|row| matches!(row, TimelineRow::Agent { .. }))
                {
                    return t.bot_chat.expect("chat").rows;
                }
                let _ = client.next_event().await;
            }
        })
        .await;
        assert!(
            matches!(rows.as_slice(), [BotChatRow::Person{..},BotChatRow::Detail{row:TimelineRow::Surface{surface,..}}] if surface == "gallery")
        );
    });
}

async fn posted(client: &Client, chat: &str) -> Vec<BotChatRow> {
    within("chat rows", async {
        loop {
            let rows = client
                .timeline("devbox", chat)
                .expect("chat")
                .bot_chat
                .expect("chat")
                .rows;
            if rows
                .iter()
                .any(|row| matches!(row, BotChatRow::Post { .. }))
            {
                return rows;
            }
            let _ = client.next_event().await;
        }
    })
    .await
}

async fn private_post(machine: &FakeMachine) -> (Client, String, u32) {
    let client = Client::new();
    machine.connect_with_clock(&client, "devbox");
    wait_for_bots(&client, |bots| {
        matches!(
            bots.first().map(|b| &b.listing),
            Some(BotListing::Absent { .. })
        )
    })
    .await;
    added_bot(&client).await;
    let chat = client.open_bot("devbox", None).await.expect("open bot");
    client.attach("devbox", &chat).await.expect("attach");
    replaced(&client, &chat).await;
    machine.post(&chat, "Take a look");
    let rows = posted(&client, &chat).await;
    let [BotChatRow::Post { entry, .. }] = rows.as_slice() else {
        panic!("expected one post")
    };
    (client, chat, *entry)
}

/// Replacing an unread tap before its receipt must leave just one message;
/// removing it must not answer the pending approval.
#[test]
fn reaction_changes_during_approval() {
    block_on(within("queued reactions", async {
        let machine = FakeMachine::start_with_bot();
        let (client, chat, entry) = private_post(&machine).await;
        machine.ask_approval(&chat);
        let timeline = || client.timeline("devbox", &chat).unwrap();
        while timeline().inputs.is_empty() {
            client.next_event().await;
        }
        let approval = timeline().inputs[0].id;
        let mark = || {
            let rows = timeline().bot_chat.unwrap().rows;
            let [BotChatRow::Post { reaction, .. }] = rows.as_slice() else {
                panic!("{rows:?}")
            };
            reaction
                .as_ref()
                .map(|r| (r.shown.clone(), r.mine, r.taken))
        };
        machine.hold_prompt_answers();
        let mut first = std::pin::pin!(client.react("devbox", &chat, entry, "👍"));
        assert!(futures::poll!(&mut first).is_pending());
        while !machine.waiting(Answers::PromptAnswers) {
            smol::future::yield_now().await;
        }
        let mut change = std::pin::pin!(client.react("devbox", &chat, entry, "🎉"));
        assert!(futures::poll!(&mut change).is_pending());
        assert_eq!(mark(), Some(("🎉".into(), true, false)));
        machine.release_prompt_answers();
        first.await.unwrap();
        change.await.unwrap();
        assert_eq!(machine.steer_texts(&chat).len(), 2);
        assert_eq!(timeline().composing.waiting, Vec::<String>::new());
        // The queue update can follow the receipt, both on replacement and removal.
        while mark() != Some(("🎉".into(), true, true)) {
            client.next_event().await;
        }
        client.react("devbox", &chat, entry, "🎉").await.unwrap();
        while mark().is_some() {
            client.next_event().await;
        }
        assert_eq!(machine.steer_texts(&chat).len(), 2);
        assert_eq!(timeline().inputs[0].id, approval);
    }));
}

/// Replaying a delivered reaction after losing its receipt neither duplicates
/// the turn nor inserts the fallback text in the chat.
#[test]
fn reaction_receipt_after_reconnect() {
    block_on(within("reaction reconnect", async {
        let machine = FakeMachine::start_with_bot();
        let (client, chat, entry) = private_post(&machine).await;
        let actions = client.message_actions("devbox", &chat, entry).unwrap();
        assert!(actions.react && actions.reply.is_some());
        machine.hold_prompt_answers();
        let mut send = std::pin::pin!(client.react("devbox", &chat, entry, "👍"));
        assert!(futures::poll!(&mut send).is_pending());
        while !machine.waiting(Answers::PromptAnswers) {
            smol::future::yield_now().await;
        }
        machine.lose_answer(Answers::PromptAnswers);
        send.await.unwrap();
        let rows = client
            .timeline("devbox", &chat)
            .unwrap()
            .bot_chat
            .unwrap()
            .rows;
        assert!(
            matches!(rows.as_slice(), [BotChatRow::Post { reaction: Some(mark), .. }] if mark.mine && mark.taken)
        );
        assert!(client
            .react("devbox", &chat, entry, "invalid")
            .await
            .is_err());
        let restored = client
            .timeline("devbox", &chat)
            .unwrap()
            .bot_chat
            .unwrap()
            .rows;
        assert_eq!(restored, rows);
        assert_eq!(machine.prompts(&chat), 1);
    }));
}

#[test]
fn older_rho_has_no_message_actions() {
    block_on(within("old Rho", async {
        let machine = FakeMachine::start_with_bot();
        machine.without_prompt_about();
        let (client, chat, entry) = private_post(&machine).await;
        assert!(client.message_actions("devbox", &chat, entry).is_none());
        assert!(client.react("devbox", &chat, entry, "👍").await.is_err());
        assert_eq!(machine.prompts(&chat), 0);
    }));
}

/// The prompt receipt settles once after reconnect, and both inline content
/// and a separate uploaded file keep the reply's original message identity.
#[test]
fn quoted_attachments_and_receipts() {
    use rho_mobile_core::{OutgoingAttachment, PromptKey, UploadError, UploadPart};
    block_on(within("quoted attachments", async {
        let machine = FakeMachine::start_with_bot();
        machine.enable_named_uploads();
        let (client, chat, entry) = private_post(&machine).await;
        let reply = client
            .message_actions("devbox", &chat, entry)
            .unwrap()
            .reply
            .unwrap();
        assert!(client
            .reply("devbox", "s1", "wrong", vec![], &PromptKey::new(), &reply)
            .await
            .is_err());
        assert_eq!(machine.prompts("s1"), 0);
        let key = PromptKey::new();
        machine.hold_prompt_answers();
        let inline = OutgoingAttachment::Image {
            bytes: include_bytes!("../src/testing/plot.png").to_vec(),
            mime_type: "image/png".into(),
        };
        let mut send =
            std::pin::pin!(client.reply("devbox", &chat, "map", vec![inline], &key, &reply));
        assert!(futures::poll!(&mut send).is_pending());
        while !machine.waiting(Answers::PromptAnswers) {
            smol::future::yield_now().await;
        }
        machine.lose_answer(Answers::PromptAnswers);
        send.await.unwrap();
        assert!(client.steer_known("devbox", &chat, &key).await.unwrap());
        assert_eq!(machine.prompts(&chat), 1);
        // The upload below says that no turn runs.
        while client.timeline("devbox", &chat).unwrap().state != rho_mobile_core::TurnState::Idle {
            client.next_event().await;
        }
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), b"chart").unwrap();
        let part = UploadPart::File {
            path: file.path().to_owned(),
            name: "chart.bin".into(),
        };
        let uploaded = client
            .upload(
                "devbox",
                &chat,
                "",
                Some(&reply),
                vec![part],
                None,
                std::future::pending(),
                |_| {},
                |_| true,
            )
            .await;
        match uploaded {
            Ok(()) => {}
            Err(UploadError::Refused(why)) => panic!("the upload was refused: {why}"),
            Err(UploadError::Cancelled) => panic!("nobody cancels the upload"),
            Err(UploadError::Uncertain(_)) => panic!("the upload's answer was lost"),
        }
        loop {
            let rows = client
                .timeline("devbox", &chat)
                .unwrap()
                .bot_chat
                .unwrap()
                .rows;
            if let [_, BotChatRow::Person {
                entry: image,
                images,
                ..
            }, BotChatRow::Person {
                entry: file, files, ..
            }] = rows.as_slice()
            {
                assert_eq!(images.len(), 1);
                assert_eq!(files, &["chart.bin"]);
                for ix in [*image, *file] {
                    assert_eq!(
                        client.chat_quote("devbox", &chat, ix).as_ref(),
                        Some(reply.about())
                    );
                }
                break;
            }
            client.next_event().await;
        }
    }));
}

/// The model-switch fallback would discard quotes. Stop must restore only
/// unread replies, in order, with the first original, not the waiting reaction.
#[test]
fn stop_quoted_steers_while_switching() {
    use rho_mobile_core::{PromptKey, Setting};
    block_on(within("stopped replies", async {
        let machine = FakeMachine::start_with_bot();
        let (client, chat, entry) = private_post(&machine).await;
        let first = client
            .message_actions("devbox", &chat, entry)
            .unwrap()
            .reply
            .unwrap();
        machine.post(&chat, "Another one");
        let second = loop {
            let rows = client
                .timeline("devbox", &chat)
                .unwrap()
                .bot_chat
                .unwrap()
                .rows;
            if let [_, BotChatRow::Post { entry, .. }] = rows.as_slice() {
                break client
                    .message_actions("devbox", &chat, *entry)
                    .unwrap()
                    .reply
                    .unwrap();
            }
            client.next_event().await;
        };
        machine.defer_model_switch(&chat);
        machine.ask_approval(&chat);
        let timeline = || client.timeline("devbox", &chat).unwrap();
        while timeline().inputs.is_empty() {
            client.next_event().await;
        }
        let input = timeline().inputs[0].id;
        let before = client.session_settings("devbox", &chat).unwrap();
        let to = before
            .models
            .into_iter()
            .find(|m| m != &before.model)
            .unwrap();
        client
            .change_setting(
                "devbox",
                &chat,
                Setting::Model {
                    to,
                    confirmed_from: Some(before.model),
                },
            )
            .unwrap();
        assert!(client.session_settings("devbox", &chat).unwrap().waiting);
        client
            .reply("devbox", &chat, "first", vec![], &PromptKey::new(), &first)
            .await
            .unwrap();
        client.react("devbox", &chat, entry, "👍").await.unwrap();
        client
            .reply(
                "devbox",
                &chat,
                "second",
                vec![],
                &PromptKey::new(),
                &second,
            )
            .await
            .unwrap();
        assert_eq!(timeline().inputs[0].id, input);
        let stopped = client.stop("devbox", &chat, None).await.unwrap();
        assert_eq!(stopped.text, "first\nsecond");
        assert_eq!(stopped.reply.as_deref(), Some(&first));
        assert!(
            matches!(&timeline().bot_chat.unwrap().rows[0], BotChatRow::Post { reaction: Some(mark), .. } if mark.taken)
        );
    }));
}

/// Opens Pine, which is on Discord, in an editor.
async fn editing_pine() -> (FakeMachine, Client, BotEditor) {
    let machine = FakeMachine::two_bots();
    let client = Client::new();
    client
        .connect(&machine.machine("desk".into()))
        .expect("connect");
    wait_for_bots(&client, |bots| bots.len() == 2).await;
    let Some(MachineBots::Known { bots, .. }) = client.machine_bots("desk") else {
        panic!("the bots are known");
    };
    let pine = bots.into_iter().find(|bot| bot.name == "Pine");
    let target = BotTarget::Kept(pine.expect("Pine").id);
    let editor = client.bot_editor("desk", target).expect("an editor");
    (machine, client, editor)
}

fn as_rocket(name: &str) -> BotChange {
    BotChange {
        name: name.into(),
        face: BotFace::Chat,
        look: Some(BotLook {
            shape: "rocket".into(),
            body: "#1f7cf2".into(),
            eyes: "#ffffff".into(),
            material: "metal".into(),
            depth: 6,
        }),
        on_discord: true,
    }
}

/// The check before the picture is drawn can't see what changes meanwhile.
#[test]
fn an_edit_overtaken_while_its_picture_is_drawn_saves_nothing() {
    block_on(async {
        for (gone, expected) in [
            (false, BotSaveError::ChangedElsewhere),
            (true, BotSaveError::Gone),
        ] {
            let (machine, client, editor) = editing_pine().await;
            let daemon = machine.shells();
            let pine = daemon.bots()[1].id.clone();
            let overtake = async {
                daemon.edit_bot_by_id(&pine, |bot| {
                    if gone {
                        *bot = None;
                    } else if let Some(bot) = bot {
                        bot.face = rho_ui_core::BotFace::Cloud;
                    }
                });
                within("the change", async {
                    while client.machine_bots("desk").is_some_and(|bots| match bots {
                        MachineBots::Known { bots, .. } => bots
                            .iter()
                            .any(|bot| bot.name == "Pine" && bot.face == BotFace::Sprout),
                        _ => true,
                    }) {
                        client.next_event().await;
                    }
                })
                .await;
                Ok(vec![1])
            };
            let saved = client.save_bot(&editor, as_rocket("Pine"), overtake).await;
            assert_eq!(saved, Err(expected));
            assert!(daemon.bot_picture().0.is_none());
        }
    });
}

#[test]
fn a_look_is_saved_without_the_picture_that_failed_and_keeps_a_name_from_elsewhere() {
    block_on(async {
        let (machine, client, editor) = editing_pine().await;
        let daemon = machine.shells();
        let pine = daemon.bots()[1].id.clone();
        daemon.edit_bot_by_id(&pine, |bot| {
            bot.as_mut().expect("Pine").name = "Fir".into();
        });
        wait_for_bots(&client, |bots| {
            bots.iter().any(
                |entry| matches!(&entry.listing, BotListing::Present { bot } if bot.name == "Fir"),
            )
        })
        .await;
        let failed = async { Err("no room".to_owned()) };
        let saved = client.save_bot(&editor, as_rocket("Pine"), failed).await;
        assert_eq!(saved, Ok(BotSaved::WithoutPicture));
        let bot = daemon.bot_by_id(&pine).expect("the bot");
        assert_eq!(bot.name, "Fir");
        assert_eq!(bot.look.expect("a look").shape.as_str(), "rocket");
        assert_eq!(daemon.bot_picture(), (None, false));
    });
}
