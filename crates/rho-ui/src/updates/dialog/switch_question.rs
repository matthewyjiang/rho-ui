//! The Updates dialog as it asks about a switch of releases ([`Switch`]):
//! its words, what it says of each row, and its buttons.

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    assets::IconName as Lucide, div, AnyElement, App, Context, Entity, Hsla,
    InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _,
    TestSupportExt as _, Window,
};
use rho_ui_core::ReleaseChannel;

use super::{
    super::{
        switch::{Switch, SwitchState},
        AppUpdates, Chosen, Phase, Row, RowState, Updates,
    },
    checkbox_room, key, row_button, show, Content, Line, Said, UpdatesDialog, Words,
};
use crate::{design, machines::Machines};

/// The dialog's width then: the mockup's 512 px at a 16 px rem.
pub(super) const WIDTH_REMS: f32 = 32.;
/// How to get the beta where a package manager has only Stable.
const SWITCHING_DOCS: &str =
    "https://matthewyjiang.github.io/rho/installation#switching-from-a-package-manager";

/// What [`Switch::parts`] costs.
const PARTS: &str =
    "Rho UI may not connect to a machine if one is on Stable and the other is on the beta.";

/// Opens the dialog to ask about switching everything to the releases of
/// `to`; on the run under way, if one is.
pub(crate) fn open_switch(
    updates: &Entity<Updates>,
    machines: &Entity<Machines>,
    to: ReleaseChannel,
    window: &mut Window,
    cx: &mut App,
) {
    let to = (!updates.read(cx).running(cx)).then_some(to);
    show(updates.clone(), machines.clone(), None, to, window, cx);
}

/// [`open_switch`] to the beta, for a machine that connects only with it.
pub(crate) fn switch_to_beta(window: &mut Window, cx: &mut App) {
    let updates = cx.global::<AppUpdates>().0.clone();
    let machines = updates.read(cx).machines.clone();
    open_switch(&updates, &machines, ReleaseChannel::Beta, window, cx);
}

impl UpdatesDialog {
    /// The question about `switch`: what it does to each row.
    pub(super) fn switch_content(&self, switch: &Switch, cx: &Context<'_, Self>) -> Content {
        let nothing = Chosen {
            count: 0,
            app: false,
            rho: false,
        };
        let line = |row: &Row| {
            let left_out = switch.left_out.contains(&row.item);
            let (why, button) = cannot(row, cx).unzip();
            Line {
                checkbox: Some(checkbox_room(
                    (row.state.switches()).then(|| self.checkbox(&row.item, cx).checked(!left_out)),
                )),
                left_out,
                icon: None,
                said: self.said(row, Phase::Choosing, nothing, cx),
                needs: self.render_needs(row, Phase::Choosing, None, cx),
                why,
                button: button.flatten(),
                row: row.clone(),
            }
        };
        Content {
            words: switch_words(switch),
            checking: false,
            lists: vec![(None, switch.rows.iter().map(line).collect())],
            footer: self.switch_footer(switch, cx),
        }
    }

    /// The buttons under the question about `switch`, and above them what
    /// parting Rho UI from a machine costs. The switch runs on in the
    /// dialog, as an update does, unless it only saved the choice.
    fn switch_footer(&self, switch: &Switch, cx: &Context<'_, Self>) -> AnyElement {
        let busy = self.updates.read(cx).running(cx);
        let buttons = DialogFooter::new()
            .child(
                Button::new("switch-cancel")
                    .outline()
                    .label("Cancel")
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .child(
                Button::new("switch-confirm")
                    .primary()
                    .label("Switch")
                    .disabled(!switch.ready() || busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let Some(switch) = &this.switch else {
                            return;
                        };
                        let installs = this
                            .updates
                            .update(cx, |updates, cx| updates.switch(switch, cx));
                        if installs {
                            this.switch = None;
                        } else {
                            // It fades out as it was.
                            window.close_dialog(cx);
                        }
                        cx.notify();
                    })),
            );
        v_flex()
            .gap_3()
            .children(switch.parts().then(|| {
                div()
                    .id("updates-note")
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(PARTS)
            }))
            .child(buttons)
            .into_any_element()
    }
}

/// What the dialog says as it asks about `switch`.
fn switch_words(switch: &Switch) -> Words {
    if switch.to != ReleaseChannel::Beta {
        return Words {
            title: "Switch back to Stable?".into(),
            description: Some(
                "Sessions used in the beta may not open in Stable. They stay saved and will open \
                 again in 4.0."
                    .into(),
            ),
        };
    }
    let none_out = RowState::Switch(SwitchState::NothingNewer(switch.to));
    let later = if switch.rows.iter().any(|row| row.state == none_out) {
        " Where no newer beta is out yet, switching just saves your choice until one comes out."
    } else {
        ""
    };
    let description = format!(
        "You'll get new betas as they come out, and 4.0 when it's ready. You can switch back to \
         Stable anytime, but sessions used in the beta may not open there.{later}"
    );
    Words {
        title: "Switch to the 4.0 beta?".into(),
        description: Some(description.into()),
    }
}

/// How a row stands, in `color` at its right.
pub(super) fn said(state: &SwitchState, color: Hsla) -> Said {
    let said = |icon, text: &str| Said {
        icon,
        text: text.to_owned().into(),
        color,
        spinning: false,
    };
    match state {
        SwitchState::Checking => Said {
            spinning: true,
            ..said(Some(Lucide::LoaderCircle), "Checking…")
        },
        SwitchState::NothingNewer(ReleaseChannel::Beta) => said(None, "No newer beta yet"),
        SwitchState::NothingNewer(_) => said(None, "Already on latest Stable"),
        SwitchState::TooOld | SwitchState::OnlyStable(_) | SwitchState::CheckFailed(_) => {
            Said::default()
        }
    }
}

/// Why `row` can't switch, and the button that helps.
fn cannot(row: &Row, cx: &Context<'_, UpdatesDialog>) -> Option<(String, Option<Button>)> {
    let id = key(&row.item);
    let button = |action, label| {
        row_button(action, &id, label)
            .with_size(design::CHROME)
            .outline()
    };
    Some(match &row.state {
        RowState::Switch(SwitchState::TooOld) => {
            ("Update Rho on this machine first.".to_owned(), None)
        }
        RowState::Switch(SwitchState::OnlyStable(installer)) => (
            format!("Installed with {installer}, which only has Stable."),
            Some(button("how", "How to switch").on_click(|_, _, cx| cx.open_url(SWITCHING_DOCS))),
        ),
        RowState::Switch(SwitchState::CheckFailed(why)) => {
            let item = row.item.clone();
            let retry = cx.listener(move |this: &mut UpdatesDialog, _, _, cx| {
                if let Some(switch) = &mut this.switch {
                    switch.check(item.clone(), &this.updates, cx);
                }
            });
            (
                format!("Couldn't check available releases: {why}"),
                Some(
                    button("recheck", "Retry")
                        .icon(Lucide::RotateCw)
                        .on_click(retry),
                ),
            )
        }
        _ => return None,
    })
}
