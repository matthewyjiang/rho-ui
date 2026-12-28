use nsh_base::button;
use nsh_core::prelude::*;
use rho_mobile_core::{BotChatActivity, BotChatRow, BotReaction, TimelineRow, WorkStep};

use crate::{
    design::{GROUP, Icon, SIBLING, SMALL, quiet},
    session::Open,
    transcript::{self, line, reply},
};

pub(crate) fn details(open: Open) -> impl IntoElement {
    when(
        move || {
            open.timeline
                .with(|t| t.as_ref().is_some_and(|t| t.bot_chat.is_some()))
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
    let plain = |row| transcript::draw(row, None, showing, steps);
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
            .children((!mentions.is_empty()).then(|| line(Icon::Send, mentions)))
            .child(reply(text))
            .into_element(),
        BotChatRow::Unsent { text, .. } => body
            .child(line(Icon::Mark, "Not sent as a message".into()))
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
            bot_chat: Some(BotChat {
                rows: vec![
                    BotChatRow::Post {
                        entry: 1,
                        text: "Clear skies".into(),
                        mentions: String::new(),
                        arrived: false,
                    },
                    BotChatRow::Ending {
                        entry: 2,
                        text: "Ended without an answer.".into(),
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
        app.wait_for("text:Ended without an answer.")?;
        app.wait_for("text:Failed · Connection closed")?;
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
