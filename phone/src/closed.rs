//! What stands where the message box would, once a session takes no messages.

use nsh_base::theme;
use nsh_core::prelude::*;
use rho_mobile_core::{SessionWriter, TurnState};

use crate::{
    Reconnects,
    composer::header_height,
    design::{
        BLOCK, BODY, BODY_LINE, GROUP, PART, SIBLING, SMALL, SMALL_LINE, ink, outline_button,
        outline_height, quiet,
    },
    session::{Following, Open},
};

#[derive(Clone, PartialEq)]
enum Closed {
    /// It is no longer followed: why stands above.
    Dropped { trying: bool },
    /// Its agent lost its conversation, so it can only be read.
    NotRestored { title: String, why: String },
    /// A subagent, which only its run writes.
    Subagent { runs_as: String, later: bool },
}

pub(crate) fn notice(open: Open) -> impl IntoElement {
    let reconnects = use_context::<Reconnects>();
    let closed = computed(move || match open.following.get() {
        Following::Dropped => Some(Closed::Dropped { trying: false }),
        Following::Trying => Some(Closed::Dropped { trying: true }),
        Following::Gone => None,
        Following::Yes => open.timeline.with(|t| {
            let t = t.as_ref()?;
            if let TurnState::NotRestored { title, message } = &t.state {
                return Some(Closed::NotRestored {
                    title: title.clone(),
                    why: message.clone(),
                });
            }
            let later = match t.composing.writer {
                SessionWriter::Run { continuable, kept } => continuable && !kept,
                SessionWriter::Ended { continuable: false } => false,
                SessionWriter::Person | SessionWriter::Ended { .. } => return None,
            };
            let agent = (t.composing.agent.as_deref()).filter(|agent| *agent != "default");
            let runs_as: Vec<_> = (agent.into_iter())
                .chain(t.composing.model.as_deref())
                .collect();
            Some(Closed::Subagent {
                runs_as: if runs_as.is_empty() {
                    "Subagent".to_owned()
                } else {
                    runs_as.join(" · ")
                },
                later,
            })
        }),
    });
    dynamic(move || {
        let body = match closed.get()? {
            Closed::Dropped { trying } => view()
                .child(reason(true).child(said(
                    "Couldn't connect to this session".to_owned(),
                    text(move || sentence(&open.error.get())).text_color(|| theme().destructive),
                )))
                .child(
                    outline_button(if trying { "Connecting…" } else { "Reconnect" }.to_owned())
                        .test_id("reconnect")
                        .mt(button_gap)
                        .disabled(trying)
                        .style_when(move || trying, |s| s.opacity(0.5))
                        .on_press(move || {
                            if let Some(Reconnects(again)) = reconnects {
                                again.with(|again| again(open));
                            }
                        }),
                ),
            Closed::NotRestored { title, why } => view()
                .child(reason(false).child(said(title, text(sentence(&why)).text_color(quiet)))),
            Closed::Subagent { runs_as, later } => view()
                .gap(PART)
                .child(small(runs_as))
                .children(later.then(|| small("Message it once its run ends".to_owned()))),
        };
        Some(
            body.pt(SIBLING)
                .pl(|| safe_area().left + px(16.))
                .pr(|| safe_area().right + px(16.))
                .pb(|| GROUP + (safe_area().bottom - keyboard_height()).max(px(0.))),
        )
    })
}

/// Rho writes a reason to follow other words; here it stands alone. A first
/// word that is a name or an ID stays as it is.
fn sentence(reason: &str) -> String {
    let word = reason.split(' ').next().unwrap_or_default();
    if word.is_empty() || !word.bytes().all(|b| b.is_ascii_lowercase()) {
        return reason.to_owned();
    }
    word[..1].to_ascii_uppercase() + &reason[1..]
}

/// What happened, and why in Rho's words.
fn said(title: String, why: Text) -> impl IntoElement {
    view()
        .gap(PART)
        .child(
            text(title)
                .text_size(BODY)
                .line_height(BODY_LINE)
                .text_color(ink),
        )
        .child(why.text_size(SMALL).line_height(SMALL_LINE))
}

fn line() -> Points {
    BODY_LINE * font_scale()
}

/// What the header, the button and the edges leave the messages and the
/// reason to share.
fn shared(button: bool) -> Points {
    let button = if button { outline_height() } else { px(0.) };
    window().height
        - safe_area().top
        - header_height()
        - SIBLING
        - button
        - GROUP
        - safe_area().bottom
}

/// Closer than [`BLOCK`] only where the two would lose a whole line to it.
fn button_gap() -> Points {
    (shared(true) - line() * 2.).clamp(PART, BLOCK)
}

/// Holds words of any length. They scroll past half of what is shared, and
/// the messages keep the other half.
fn reason(button: bool) -> Scroll {
    let most = move || {
        let gap = if button { button_gap() } else { px(0.) };
        ((shared(button) - gap) / 2.).max(line())
    };
    scroll()
        .test_id("reason")
        .max_h(most)
        .flex_shrink_0()
        // A line always shows whole.
        .fading_edge_length(move || nsh_core::FadingEdge {
            start: px(0.),
            end: (most() - line()).clamp(px(0.), BODY * font_scale()),
        })
}

fn small(words: String) -> impl IntoElement {
    text(words)
        .text_size(SMALL)
        .line_height(px(20.))
        .text_color(quiet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{phone, wait_for_machine};
    use nsh_base::button;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::{Answers, Client, FakeMachine};
    use std::sync::Arc;

    fn open(desk: &FakeMachine) -> Result<Headless, String> {
        desk.save_session("atlas", "Chart routes");
        let mut app = phone(desk, None);
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:composer")?;
        desk.deliver("atlas", "Two lakes");
        app.wait_for("text:Two lakes")?;
        Ok(app)
    }

    /// Has Rho refuse the open session on a new connection, until told.
    fn drop_session(desk: &FakeMachine, app: &mut Headless) -> Result<(), String> {
        desk.shells().refuse_attaches(&"atlas".into());
        desk.shells().crash();
        app.wait_for("id:reconnect")
    }

    /// The client keeps wanting a session it was refused, so asking for it
    /// again alone does nothing.
    #[test]
    fn a_refused_session_can_be_followed_again_from_its_page() -> Result<(), String> {
        let desk = FakeMachine::start();
        let mut app = open(&desk)?;
        drop_session(&desk, &mut app)?;
        let refused = desk.shells().refused_attaches("atlas");
        app.press("id:reconnect")?;
        wait_for_machine(&mut app, "another refusal", || {
            desk.shells().refused_attaches("atlas") > refused
        });
        app.wait_for("text:Reconnect")?;
        assert!(app.screen().matches("text:Session atlas is busy")?);

        desk.shells().take_attaches(&"atlas".into());
        desk.hold(Answers::Attaches);
        app.press("id:reconnect")?;
        wait_for_machine(&mut app, "the try", || desk.waiting(Answers::Attaches));
        assert!(app.screen().matches("text:Connecting…")?);
        assert!(!app.screen().enabled("id:reconnect")?);
        assert!(app.screen().matches("text:Two lakes")?);
        desk.release(Answers::Attaches);
        app.wait_for("id:composer")?;
        assert!(!app.screen().matches("id:reconnect")?);
        assert!(app.screen().matches("text:Two lakes")?);
        let sent = desk.prompts("atlas");
        app.type_text("id:composer", "Third lake")?;
        app.press("id:send")?;
        wait_for_machine(&mut app, "the message", || desk.prompts("atlas") > sent);
        Ok(())
    }

    /// Sideways at the largest text, where the two share the least room.
    #[test]
    fn a_long_reason_leaves_room_for_the_messages_and_the_button() -> Result<(), String> {
        #[component]
        fn Page() -> impl IntoElement {
            crate::palette::install();
            let open = Open::new(
                signal_with(Arc::new(Client::new()), SignalEquals::Never),
                "desk".into(),
                "atlas".into(),
            );
            open.following.set(Following::Dropped);
            open.error.set("Busy".into());
            view()
                .flex_1()
                .child(view().h(header_height))
                .child(
                    button()
                        .test_id("messages")
                        .flex_1()
                        .on_press(move || open.error.set("Another program writes it. ".repeat(20))),
                )
                .child(crate::page_notices(open))
        }
        let mut app = Headless::start(EngineConfig::new(Root::of::<Page>())).unwrap();
        let high = |app: &Headless, id: &str| {
            let layout = app.screen().layout(id).unwrap();
            layout.expect("a laid out view").bounds
        };
        app.wait_for("id:reconnect")?;
        let short = high(&app, "id:reason").size.height;
        assert_eq!(short, BODY_LINE + PART + SMALL_LINE, "only its own height");
        app.set_environment("text size", |e| e.font_scale = 53. / 17.)?;
        app.set_viewport(size(px(874.), px(402.)))?;
        app.press("id:messages")?;
        app.wait_for("text:/Another program/")?;
        let [messages, reason, button] =
            ["id:messages", "id:reason", "id:reconnect"].map(|id| high(&app, id));
        // Each shows a whole line.
        for part in [messages, reason] {
            assert!(part.size.height >= px(68.), "{part:?}");
        }
        assert!(button.size.height >= px(48.) && button.bottom() <= px(402.));
        Ok(())
    }

    /// What it showed last stays readable, but takes no message it can't send.
    #[test]
    fn a_session_refused_on_reopening_hides_its_message_box() -> Result<(), String> {
        let desk = FakeMachine::start();
        let mut app = open(&desk)?;
        app.press("label:Back")?;
        app.wait_for("id:home-list")?;
        crate::tests::wait_for_followers(&mut app, &desk, "atlas", 0);
        desk.shells().refuse_attaches(&"atlas".into());
        app.press("label:Chart routes")?;
        app.wait_for("id:reconnect")?;
        assert!(app.screen().matches("text:Two lakes")?);
        assert!(!app.screen().matches("id:composer")?);
        desk.shells().take_attaches(&"atlas".into());
        app.press("id:reconnect")?;
        app.wait_for("id:composer")
    }

    /// The try must not follow a session whose page is gone, or keep the next
    /// visit from it.
    #[test]
    fn leaving_ends_a_reconnect() -> Result<(), String> {
        let desk = FakeMachine::start();
        let mut app = open(&desk)?;
        drop_session(&desk, &mut app)?;
        desk.shells().take_attaches(&"atlas".into());
        desk.hold(Answers::Attaches);
        app.press("id:reconnect")?;
        wait_for_machine(&mut app, "the try", || desk.waiting(Answers::Attaches));
        app.press("label:Back")?;
        app.wait_for("id:home-list")?;
        desk.release(Answers::Attaches);
        wait_for_machine(&mut app, "no follower", || desk.followers("atlas") == 0);
        app.press("label:Chart routes")?;
        app.wait_for("id:composer")?;
        app.wait_for("text:Two lakes")
    }

    /// Nothing brings the agent's memory back, but the messages stay.
    #[test]
    fn a_session_whose_agent_lost_it_says_so_and_stays_readable() -> Result<(), String> {
        let desk = FakeMachine::start();
        let mut app = open(&desk)?;
        app.type_text("id:composer", "lost")?;
        app.press("id:send")?;
        app.wait_for("text:Rho couldn't restore this conversation")?;
        app.wait_for("text:/not found/")?;
        assert!(app.screen().matches("text:Two lakes")?);
        assert!(!app.screen().matches("id:composer")?);
        assert!(!app.screen().matches("id:reconnect")?);
        Ok(())
    }
}
