use nsh_base::button;
use nsh_core::prelude::*;
use rho_mobile_core::{BotChatActivity, BotChatRow, BotReaction, Messaging, TimelineRow, WorkStep};

use crate::{
    design::{GROUP, Icon, SIBLING, SMALL, quiet},
    session::Open,
    transcript::{self, line, reply},
};

pub(crate) fn details(open: Open) -> impl IntoElement {
    when(
        move || {
            open.timeline.with(|t| {
                t.as_ref()
                    .and_then(|t| t.bot_chat.as_ref())
                    .is_some_and(|chat| chat.activity != Some(BotChatActivity::Loading))
            })
        },
        move || {
            button()
                .test_id("chat-details")
                .min_h(px(48.))
                .justify_center()
                .active(|s| s.opacity(0.65))
                .on_press(move || {
                    dismiss_keyboard();
                    open.details.set(true);
                })
                .child(text("Details").text_size(SMALL).text_color(quiet))
        },
    )
}

pub(crate) fn activity(activity: BotChatActivity) -> AnyElement {
    let label = match activity {
        BotChatActivity::Loading => "Loading…",
        BotChatActivity::Working => "Working…",
        BotChatActivity::Typing => "Typing…",
    };
    line(Icon::Think, label.into()).into_element()
}

fn reaction(r: BotReaction) -> impl IntoElement {
    text(r.shown).text_color(crate::design::ink)
}

pub(crate) fn draw(
    row: BotChatRow,
    open: Open,
    showing: Signal<bool>,
    steps: Signal<Vec<WorkStep>>,
) -> Option<AnyElement> {
    let plain = |row| transcript::draw(row, None, open, showing, steps);
    let body = view().gap(SIBLING);
    Some(match row {
        BotChatRow::Person {
            entry,
            text,
            images,
            reaction: reacted,
        } => body
            .child(plain(TimelineRow::User {
                entry,
                text,
                images,
                origin: None,
            }))
            .children(reacted.map(reaction))
            .into_element(),
        BotChatRow::Post { text, mentions, .. } => body
            .child(dynamic(move || match open.messaging.get() {
                Messaging::Channel(Some(name)) => Some(line(Icon::Send, name)),
                _ => None,
            }))
            .children((!mentions.is_empty()).then(|| line(Icon::Send, mentions)))
            .child(reply(text))
            .into_element(),
        BotChatRow::Detail { row } => {
            if let TimelineRow::Surface { surface, call, .. } = &row
                && !open.surfaces.with(|calls| calls.get(surface) == Some(call))
            {
                return None;
            }
            plain(row)
        }
        BotChatRow::Ending { text, failed, .. } => {
            line(if failed { Icon::Failed } else { Icon::Stopped }, text).into_element()
        }
        BotChatRow::Discord {
            messages,
            older_left_out,
            approval,
            reaction: reacted,
            ..
        } => body
            .gap(GROUP)
            .children(older_left_out.then(|| line(Icon::Mark, "Earlier messages omitted".into())))
            .children(messages.into_iter().map(|m| {
                let name = if m.bot {
                    format!("{} · Bot", m.name)
                } else {
                    m.name
                };
                view()
                    .gap(SIBLING)
                    .child(line(Icon::Send, name))
                    .child(reply(m.text))
            }))
            .children(reacted.map(reaction))
            .children(approval.map(|label| line(Icon::Mark, label)))
            .into_element(),
    })
}

#[cfg(test)]
mod tests {
    use nsh_core::prelude::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::{
        BotChat, BotChatRow, Client, Composing, SessionTimeline, SessionWriter, TimelineRow,
        TurnState,
    };
    use std::sync::Arc;

    #[component]
    fn Chat() -> impl IntoElement {
        fixture(true)
    }

    #[component]
    fn BeforeRoster() -> impl IntoElement {
        fixture(false)
    }

    fn fixture(known: bool) -> impl IntoElement {
        let open = crate::session::Open::new(
            signal_with(Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "chat".into(),
        );
        open.timeline.set(Some(SessionTimeline {
            rows: vec![TimelineRow::Agent {
                entry: 0,
                text: "Check the forecast".into(),
            }],
            bot_chat: known.then_some(BotChat {
                rows: vec![
                    BotChatRow::Post {
                        entry: 1,
                        text: "Clear skies".into(),
                        mentions: String::new(),
                        arrived: false,
                    },
                    BotChatRow::Ending {
                        entry: 2,
                        text: "Stopped".into(),
                        failed: false,
                    },
                ],
                activity: None,
            }),
            turns: vec![],
            state: TurnState::Failed {
                message: "Connection closed".into(),
            },
            earlier: None,
            inputs: vec![],
            composing: Composing {
                queued: None,
                waiting: vec![],
                writer: SessionWriter::Person,
                agent: None,
                model: None,
                reasoning: None,
                context: None,
            },
        }));
        view()
            .flex_1()
            .child(super::details(open))
            .child(crate::transcript::transcript(open, element_ref()))
    }

    #[test]
    fn a_failure_before_the_turn_starts_survives_an_older_ending() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Chat>())).unwrap();
        app.wait_for("text:Stopped")?;
        app.wait_for("text:Failed · Connection closed")?;
        Ok(())
    }

    #[test]
    fn a_private_bot_chat_keeps_the_composer() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::two_bots();
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Pine")?;
        app.wait_for("label:Settled")?;
        app.press("label:Pine")?;
        app.wait_for("id:chat-details")?;
        app.wait_for("id:composer")
    }

    #[test]
    fn a_channel_names_its_bot_and_takes_answers_but_not_prompts() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::two_bots();
        desk.save_session("garden", "Garden");
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Pine")?;
        app.press("label:Search")?;
        app.type_text("id:search-input", "garden")?;
        app.wait_for("label:/[Gg]arden/")?;
        app.press("label:/[Gg]arden/")?;
        app.wait_for("id:chat-details")?;
        assert!(!app.screen().matches("id:composer")?);
        desk.post("garden", "The gate is open.");
        app.wait_for("text:The gate is open.")?;
        app.wait_for("text:Pine")?;
        assert!(!app.screen().matches("id:settings-picker")?);
        desk.ask("garden", "Configure the project");
        app.wait_for("id:request")?;
        app.wait(crate::composer::DOUBLE_TAP)?;
        app.press("label:Rust")?;
        app.press("id:request >> label:Send")?;
        let timeout = std::time::Duration::from_secs(5);
        app.wait_for_gone("id:request", timeout)?;
        app.set_environment("background", |e| {
            e.lifecycle = nsh_core::platform::Lifecycle::Background
        })?;
        app.wait_until("suspended", timeout, |_| desk.followers("garden") == 0)?;
        app.set_environment("foreground", |e| {
            e.lifecycle = nsh_core::platform::Lifecycle::Active
        })?;
        app.wait_until("reattached", timeout, |_| desk.followers("garden") == 1)?;
        app.wait_for("id:chat-details")?;
        app.wait_for("text:Pine")?;
        assert!(!app.screen().matches("id:composer")?);
        Ok(())
    }

    // A link can finish replay before the machine tells us this is a bot.
    #[test]
    fn the_transcript_does_not_show_notes_while_waiting_for_the_roster() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<BeforeRoster>())).unwrap();
        app.wait_for("id:transcript")?;
        assert!(!app.screen().matches("text:Check the forecast")?);
        Ok(())
    }

    #[test]
    fn notes_are_only_in_details() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Chat>())).unwrap();
        app.wait_for("id:transcript")?;
        assert!(app.screen().layout("text:Check the forecast")?.is_none());
        app.wait_for("text:Clear skies")?;
        app.press("id:chat-details")?;
        app.wait_for("text:Check the forecast")?;
        Ok(())
    }
}
