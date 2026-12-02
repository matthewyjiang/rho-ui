//! What the view says of a session that runs on another runtime than
//! rho's own loop, as Claude Code: a line above the composer naming what
//! that runtime keeps rho from doing, and once the runtime has lost its
//! own copy of the conversation (`RunState::NotRestored`), a card saying
//! so, with Start fresh for a new session on the same runtime and project.
//! Each control the runtime rules out greys out where it is, with the
//! daemon's reason.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{button::Button, h_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{
    div, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};
use rho_ui_core::{Capability, RunState, Runtime};

use super::handoff::Card;
use super::{SessionEvent, SessionView};
use crate::design::{space, TOOL};

/// The conversation moves the note names, each with its word, in the
/// order it lists them.
const KEPT: [(Capability, &str); 4] = [
    (Capability::Rewind, "rewind"),
    (Capability::Fork, "fork"),
    (Capability::SideChat, "side chat"),
    (Capability::Compact, "/compact"),
];

impl SessionView {
    /// Whether the session's runtime lost its own copy of the
    /// conversation, so it takes no more turns.
    pub(super) fn not_restored(&self) -> Option<&str> {
        match self.session.state() {
            RunState::NotRestored(why) => Some(why),
            _ => None,
        }
    }

    /// The line above the composer of a session on another runtime that
    /// keeps its own conversation: which of rho's moves along it are off.
    pub(super) fn render_runtime_note(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let engine = self.session.engine();
        let runtime = engine.external()?;
        if self.not_restored().is_some() {
            return None;
        }
        let off: Vec<&str> = KEPT
            .iter()
            .filter(|(capability, _)| engine.unavailable(*capability).is_some())
            .map(|&(_, word)| word)
            .collect();
        let text = format!(
            "{} keeps this conversation: {} {} off.",
            runtime.label(),
            listed(&off)?,
            if off.len() == 1 { "is" } else { "are" },
        );
        Some(
            h_flex()
                .id("runtime-note")
                .aria_label(text.clone())
                .test_support()
                .gap(space::PART)
                .px_3()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(Icon::new(Lucide::Info).xsmall().flex_shrink_0())
                .child(div().min_w_0().truncate().child(SharedString::from(text)))
                .into_any_element(),
        )
    }

    /// The card above the composer once the session's runtime couldn't
    /// restore its conversation, with Start fresh on a runtime rho-ui
    /// knows, which it can open a session on.
    pub(super) fn render_not_restored(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let why = self.not_restored()?;
        let runtime = self.session.engine().runtime();
        let fresh = runtime.map(|runtime| {
            Button::new("start-fresh")
                .outline()
                .with_size(TOOL)
                .label("Start fresh")
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(SessionEvent::StartFresh(runtime));
                }))
        });
        let name = runtime.map_or("Its runtime", Runtime::label);
        let card = Card {
            id: "not-restored",
            mark: Icon::new(Lucide::TriangleAlert)
                .small()
                .flex_shrink_0()
                .text_color(cx.theme().warning)
                .into_any_element(),
            title: format!("{name} couldn't restore this conversation"),
            what: format!(
                "Its own copy is gone, cleaned up or on another machine ({why}), so it would \
                 start with no memory of it. The transcript stays here to read."
            ),
            border: cx.theme().warning,
            close: None,
            actions: h_flex()
                .gap(space::SIBLING)
                .children(fresh)
                .into_any_element(),
        };
        Some(card.render(cx))
    }
}

/// `words` as a sentence lists them: "a", "a and b", "a, b and c"; `None`
/// for none.
fn listed(words: &[&str]) -> Option<String> {
    match words {
        [] => None,
        [only] => Some((*only).to_owned()),
        [rest @ .., last] => Some(format!("{} and {last}", rest.join(", "))),
    }
}
