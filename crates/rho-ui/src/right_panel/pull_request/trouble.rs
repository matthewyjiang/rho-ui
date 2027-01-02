//! Why what shows of a PR may be out of date, with what may help.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{alert::Alert, button::Button, h_flex, v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _,
};
use rho_ui_core::{ExtensionEntry, PullRequestTrouble};

use super::{list, PullRequestSurface};
use crate::{
    design::{space, TOOL},
    forge,
    machines::MachineId,
    pull_requests::{site_name, Reading, Seen, Selection, Which},
    settings_view::AddForge,
    web_link,
};

impl PullRequestSurface {
    /// Turns on the built-in extension that serves the PR's host, then reads
    /// it.
    fn turn_on_button(&self, off: &ExtensionEntry, cx: &Context<'_, Self>) -> Button {
        let (off, machine) = (off.clone(), self.at().machine.clone());
        Button::new("pull-request-turn-on")
            .outline()
            .with_size(TOOL)
            .label(format!("Turn on {}", off.display_name))
            .on_click(cx.listener(move |this, _, window, cx| {
                let view = cx.weak_entity();
                let read = move |cx: &mut App| {
                    let _ = view.update(cx, Self::refresh);
                };
                let forges = this.prs.read(cx).forges().clone();
                forge::switch(&forges, &machine, &off, read, window, cx);
            }))
    }

    /// Why what shows may be out of date, over what may help.
    pub(super) fn trouble(
        &self,
        reading: &Reading<'_>,
        which: &Which,
        why: SharedString,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let said = match which {
            Which::Branch | Which::Repo(_) => {
                let set = self.prs.read(cx).of(self.at());
                set.and_then(|set| which.branch(set)?.trouble.as_ref())
            }
            Which::Linked(_) => reading.link.and_then(|link| link.trouble.as_ref()),
            Which::Unlinked(_) => None,
        };
        let host = match said {
            Some(PullRequestTrouble::NoForge { host }) => Some(host),
            _ => None,
        };
        let machine = &self.at().machine;
        let forges = self.prs.read(cx).forges().read(cx);
        let off = host.and_then(|host| forges.turned_off_for(machine, host));
        // A refused unlink is asked again from the menu.
        let was_read = reading.trouble.as_ref() == Some(&why);
        let retry = (was_read && said.is_none_or(list::retry_helps)).then(|| {
            Button::new("pull-request-retry")
                .outline()
                .with_size(TOOL)
                .label("Retry")
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
        });
        // Once it is read, the toolbar opens it.
        let open = match (&reading.seen, self.selected.as_ref().map(|shown| &shown.pr)) {
            (Seen::Looking, Some(Selection::Unlinked(id, page))) => Some((id, page.clone())),
            _ => None,
        };
        let open = open.map(|(id, page)| {
            Button::new("pull-request-open-page")
                .outline()
                .with_size(TOOL)
                .label(format!("Open on {}", site_name(&id.host)))
                .on_click(move |event, window, cx| web_link::open(&page, event, window, cx))
        });
        let said = match (off, host) {
            (Some(off), Some(host)) => format!(
                "{} is turned off, so Rho can't read pull requests on {host}.",
                off.display_name
            )
            .into(),
            _ => why,
        };
        let can_help = retry.is_some() || host.is_some() || open.is_some();
        v_flex()
            .id("pull-request-trouble")
            .test_support()
            .gap(space::SIBLING)
            .child(Alert::warning("trouble", said).small())
            .when(can_help, |this| {
                this.child(
                    h_flex()
                        .gap(space::SIBLING)
                        .children(retry)
                        .children(host.map(|host| match off {
                            Some(off) => self.turn_on_button(off, cx).into_any_element(),
                            None => add_forge_button(machine, host).into_any_element(),
                        }))
                        .children(open),
                )
            })
            .into_any_element()
    }
}

/// Opens Settings to add a forge for `host`, which nothing on `machine`
/// serves.
fn add_forge_button(machine: &MachineId, host: &str) -> impl IntoElement {
    let add = AddForge {
        machine: machine.clone(),
        host: host.to_owned(),
    };
    Button::new("pull-request-add-forge")
        .outline()
        .with_size(TOOL)
        .label("Add forge…")
        .on_click(move |_, window, cx| window.dispatch_action(Box::new(add.clone()), cx))
}
