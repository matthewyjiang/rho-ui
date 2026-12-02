//! Paste config…: a dialog that reads the JSON a server's README gives,
//! or a `[mcp.servers]` table ([`rho_ui_core::paste_mcp_config`]), says
//! what it found as the user pastes, and on Continue opens Add server…
//! filled in with it. Nothing is written until that dialog saves.

use std::cell::Cell;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::{DialogEntrance, DialogFooter},
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Window,
};
use rho_ui_core::{paste_mcp_config, DraftSource, McpRuns, McpServerDraft, PasteError};

use super::edit::{self, Opened, Where};
use crate::design::space;

/// The dialog's width, in rems: a README's snippet without wrapping.
const WIDTH_REMS: f32 = 34.;

/// How many lines the paste field shows, at least and at most.
const ROWS: (usize, usize) = (6, 14);

/// The dialog's content.
struct PasteConfig {
    target: Option<Where>,
    text: Entity<TextareaState>,
    _edits: Subscription,
}

/// Opens the dialog over Settings, the paste field focused.
pub(super) fn open(target: Where, window: &mut Window, cx: &mut App) {
    let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(ROWS.0, ROWS.1));
    let view = cx.new(|cx| PasteConfig {
        target: Some(target),
        _edits: cx.subscribe(&text, |_, _, event, cx| {
            if let InputEvent::Change = event {
                cx.notify();
            }
        }),
        text: text.clone(),
    });
    let initial_focus = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            text.focus_handle(cx).focus(window, cx);
        }
        let content = view.clone();
        dialog
            .entrance(DialogEntrance::Fade)
            .title("Paste config")
            .w(window.rem_size() * WIDTH_REMS)
            .content(move |body, _, _| body.child(content.clone()))
    });
}

impl PasteConfig {
    fn read(&self, cx: &App) -> Result<Vec<McpServerDraft>, PasteError> {
        paste_mcp_config(&self.text.read(cx).value())
    }

    /// Opens Add server… with the first server found, in this dialog's
    /// place.
    fn proceed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(first) = self
            .read(cx)
            .ok()
            .and_then(|drafts| drafts.into_iter().next())
        else {
            return;
        };
        let Some(target) = self.target.take() else {
            return;
        };
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            edit::open(target, Opened::Add(first), window, cx);
        });
    }
}

/// What a paste found, in a sentence.
fn found(drafts: &[McpServerDraft]) -> String {
    let Some(first) = drafts.first() else {
        return String::new();
    };
    let name = if first.identity.is_empty() {
        "a server".to_owned()
    } else {
        first.identity.clone()
    };
    let count = first.values().len();
    let plural = |noun: &str| match count {
        0 => format!("no {noun}s"),
        1 => format!("1 {noun}"),
        n => format!("{n} {noun}s"),
    };
    let how = match first.runs {
        McpRuns::Command => format!("a command with {}", plural("variable")),
        McpRuns::Url => format!("a URL with {}", plural("header")),
    };
    let mut said = format!("Found {name}: {how}.");
    let typed = first
        .values()
        .iter()
        .any(|value| matches!(value.source, DraftSource::Secret(Some(_))));
    if typed {
        said.push_str(" Its values go to the credential store.");
    }
    if drafts.len() > 1 {
        let more = drafts.len();
        said = format!(
            "{said} It names {more} servers: Continue adds {name}; paste again for the others."
        );
    }
    said
}

impl Render for PasteConfig {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let read = self.read(cx);
        let theme = cx.theme();
        let (said, color, icon) = match &read {
            Ok(drafts) => (found(drafts), theme.success, Some(Lucide::CircleCheck)),
            Err(PasteError::Empty) => (
                "Claude, Cursor and VS Code's JSON read, and so does a TOML table.".to_owned(),
                theme.muted_foreground,
                None,
            ),
            Err(error) => (error.to_string(), theme.danger, Some(Lucide::CircleAlert)),
        };
        let view = cx.entity().downgrade();
        let cancel = view.clone();
        v_flex()
            .id("mcp-paste")
            .test_support()
            .gap_3()
            .child(
                div_text(
                    "Paste the JSON a server's README gives for Claude, Cursor or VS Code, or a \
                     [mcp.servers] table. Nothing is saved yet.",
                )
                .text_color(theme.muted_foreground),
            )
            .child(
                gpui_kit::div()
                    .id("mcp-paste-text")
                    .test_support()
                    .child(Textarea::new(&self.text)),
            )
            .child(
                h_flex()
                    .id("mcp-paste-found")
                    .test_support()
                    .gap(space::PART)
                    .text_xs()
                    .text_color(color)
                    .when_some(icon, |this, icon| this.child(Icon::new(icon).xsmall()))
                    .child(said),
            )
            .child(
                DialogFooter::new()
                    .child(
                        Button::new("mcp-paste-cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(move |_, window, cx| {
                                let _ = cancel.update(cx, |_, cx| window.close_dialog(cx));
                            }),
                    )
                    .child(
                        Button::new("mcp-paste-continue")
                            .primary()
                            .label("Continue")
                            .disabled(read.is_err())
                            .on_click(move |_, window, cx| {
                                let _ = view.update(cx, |this, cx| this.proceed(window, cx));
                            }),
                    ),
            )
    }
}

fn div_text(text: &'static str) -> gpui_kit::Div {
    gpui_kit::div().text_sm().child(text)
}
