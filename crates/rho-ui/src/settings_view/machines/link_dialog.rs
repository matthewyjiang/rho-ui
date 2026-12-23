//! The Link dialog: linking two machines in one action, after showing what
//! the link will allow. A drag from one machine's handle onto another
//! opens it on the two; the toolbar's Link… opens it with the machines to
//! pick. Link is never silent: nothing links until the
//! person presses it.
//!
//! Linking turns each machine's bridge on unless it listens already, then
//! links them both ways ([`rho_ui_core::link_machines`]). What failed shows
//! in the dialog, on the machine it failed on: a Rho too old, a machine
//! that couldn't reach the other, or one that can't listen yet, with what
//! to enable there. The dialog stays to try again.
//!
//! Linking a machine with no links yet offers to link it with the rest
//! too ([`also`]).

mod also;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex,
    notification::NotificationType,
    select::{SearchableVec, Select, SelectEvent, SelectState},
    v_flex, ActiveTheme as _, Disableable as _, Icon, IndexPath, WindowExt as _,
};
use gpui_kit::{
    div, App, AppContext as _, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, WeakEntity, Window,
};
use rho_ui_core::{Daemon, Grant, LinkError, LinkSide, LinkState, ListenRefusal, MeshError};

use super::graph::Item;
use super::link_inspector::grant_words;
use super::links::{machine_ids, Mesh};
use super::{list, Inspected, SettingsView};
use crate::confirm::opened_on;
use crate::machines::MachineId;
use crate::updates::UpdateRho;

/// The dialog's width, 30 rems: two columns of what the link allows.
const WIDTH_REMS: f32 = 30.;

/// The dialog's content.
struct LinkDialog {
    view: WeakEntity<SettingsView>,
    /// The machines it may link: those whose Rho links machines, in the
    /// settings' order, each named as assistive technology names it.
    linkable: Vec<(MachineId, SharedString)>,
    from: Option<MachineId>,
    to: Option<MachineId>,
    /// The pickers of the two machines, when they weren't both given.
    pickers: Option<Pickers>,
    phase: Phase,
    /// What the person unticked of linking with the rest too.
    unticked: also::Unticked,
    /// The confirm button's keyboard focus: the dialog opens on it with
    /// both machines given, and on the first picker otherwise.
    confirm: FocusHandle,
}

/// A select for each machine to link, and what follows each.
struct Pickers {
    selects: [Entity<SelectState<SearchableVec<SharedString>>>; 2],
    _subscriptions: [Subscription; 2],
}

/// Where linking is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Ready,
    Linking,
    /// It failed: what to say, the daemon's words under it, and the machine
    /// whose Rho was too old, if that is why.
    Failed(SharedString, Option<SharedString>, Option<MachineId>),
}

/// Opens the Link dialog on `from` and `to`; with either missing, it has
/// both to pick.
pub(super) fn open(
    view: &WeakEntity<SettingsView>,
    from: Option<MachineId>,
    to: Option<MachineId>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(settings) = view.upgrade() else {
        return;
    };
    let linkable: Vec<(MachineId, SharedString)> = machine_ids(cx)
        .into_iter()
        .filter(|id| settings.read(cx).machines.links.links_machines(id, cx))
        .map(|id| {
            let label = list::spoken_label(&id, cx).into();
            (id, label)
        })
        .collect();
    let picking = from.is_none() || to.is_none();
    let content = cx.new(|cx| {
        let mut dialog = LinkDialog {
            view: view.clone(),
            linkable,
            from,
            to,
            pickers: None,
            phase: Phase::Ready,
            unticked: also::Unticked::default(),
            confirm: cx.focus_handle(),
        };
        if picking {
            dialog.add_pickers(window, cx);
        }
        dialog
    });
    let confirm = (!picking).then(|| content.read(cx).confirm.clone());
    crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
        let content_now = content.read(cx);
        let title = content_now.title(&content_now.mesh(cx), cx);
        let content = content.clone();
        dialog
            .entrance(DialogEntrance::Fade)
            .title(title)
            .w(window.rem_size() * WIDTH_REMS)
            .content(move |body, _, _| body.child(content.clone()))
    });
    if let Some(confirm) = confirm {
        confirm.focus(window, cx);
    }
}

impl LinkDialog {
    /// Adds a picker for each machine, showing the one given, if any.
    fn add_pickers(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let labels: Vec<SharedString> = self
            .linkable
            .iter()
            .map(|(_, label)| label.clone())
            .collect();
        let mut picker = |shown: Option<&MachineId>, is_from: bool, cx: &mut Context<'_, Self>| {
            let selected = shown
                .and_then(|shown| self.linkable.iter().position(|(id, _)| id == shown))
                .map(|row| IndexPath::default().row(row));
            let state = cx.new(|cx| {
                SelectState::new(SearchableVec::new(labels.clone()), selected, window, cx)
                    .searchable(labels.len() > super::VISIBLE_ROWS)
            });
            let subscription = cx.subscribe_in(
                &state,
                window,
                move |this: &mut Self,
                      _,
                      event: &SelectEvent<SearchableVec<SharedString>>,
                      _,
                      cx| {
                    let SelectEvent::Confirm(Some(label)) = event else {
                        return;
                    };
                    let picked = this
                        .linkable
                        .iter()
                        .find(|(_, each)| each == label)
                        .map(|(id, _)| id.clone());
                    if is_from {
                        this.from = picked;
                    } else {
                        this.to = picked;
                    }
                    this.phase = Phase::Ready;
                    cx.notify();
                },
            );
            (state, subscription)
        };
        let (from, from_sub) = picker(self.from.clone().as_ref(), true, cx);
        let (to, to_sub) = picker(self.to.clone().as_ref(), false, cx);
        self.pickers = Some(Pickers {
            selects: [from, to],
            _subscriptions: [from_sub, to_sub],
        });
    }

    /// Who is linked with whom, as the page knows it.
    fn mesh(&self, cx: &App) -> Mesh {
        self.view
            .upgrade()
            .map_or_else(Mesh::default, |view| view.read(cx).mesh(cx))
    }

    /// The dialog's title: the two machines once both are picked.
    fn title(&self, mesh: &Mesh, cx: &App) -> SharedString {
        match self.pair(mesh) {
            Some((from, to)) => format!(
                "Link {} and {}",
                list::spoken_label(&from, cx),
                list::spoken_label(&to, cx)
            )
            .into(),
            None => "Link machines".into(),
        }
    }

    /// The two machines, once both are picked and are two: not one
    /// machine added twice, as over ssh and its bridge.
    fn pair(&self, mesh: &Mesh) -> Option<(MachineId, MachineId)> {
        let (Some(from), Some(to)) = (&self.from, &self.to) else {
            return None;
        };
        (!mesh.same_machine(from, to)).then(|| (from.clone(), to.clone()))
    }

    /// The two machines picked, once they are linked already.
    fn linked_already(&self, mesh: &Mesh) -> Option<[Item; 2]> {
        let (from, to) = self.pair(mesh)?;
        let ends = [Item::Machine(from), Item::Machine(to)];
        mesh.between(&ends[0], &ends[1])?;
        Some(ends)
    }

    /// Shows the link `ends` join in the inspector, and closes the dialog.
    fn show_link(&self, ends: [Item; 2], window: &mut Window, cx: &mut App) {
        let _ = self.view.update(cx, |view, cx| {
            view.inspect(Some(Inspected::Link(ends)), cx);
        });
        window.close_dialog(cx);
    }

    /// Links the two machines; the dialog closes once they are, and the
    /// inspector shows the new link.
    fn link(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some((from, to)) = self.pair(&self.mesh(cx)) else {
            return;
        };
        if self.phase == Phase::Linking {
            return;
        }
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let join = also::Join::of(view.read(cx), &from, &to, cx);
        let (machines, unticked) = (view.read(cx).machine_list.clone(), self.unticked.clone());
        let links = &view.read(cx).machines.links;
        let labels = (list::spoken_label(&from, cx), list::spoken_label(&to, cx));
        let daemons = (links.daemon(&from, cx), links.daemon(&to, cx));
        let (Some(from_daemon), Some(to_daemon)) = daemons else {
            let words = match daemons {
                (None, None) => format!("{} and {} aren't connected.", labels.0, labels.1),
                (None, _) => format!("{} isn't connected.", labels.0),
                _ => format!("{} isn't connected.", labels.1),
            };
            self.phase = Phase::Failed(words.into(), None, None);
            cx.notify();
            return;
        };
        let version = |daemon: &Daemon| semver::Version::parse(daemon.info().version()).ok();
        let from_is_older = version(&from_daemon) < version(&to_daemon);
        self.phase = Phase::Linking;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let mut notes = Vec::new();
            let mut refusal = None;
            let linked = from_daemon
                .link_with_listen(&to_daemon, |side, reply| {
                    let machine = match side {
                        LinkSide::From => &labels.0,
                        LinkSide::To | LinkSide::Either => &labels.1,
                    };
                    match reply {
                        Ok(on) => {
                            if on.started {
                                notes.push(format!("Rho is now listening on {machine}."));
                            }
                            for note in on.notes {
                                notes.push(format!("{machine}: {note}"));
                            }
                        }
                        Err(why) => refusal = Some(why),
                    }
                })
                .await;
            // The join goes on in `Machines`, even if the dialog closed.
            if let (Ok(_), Some(join)) = (&linked, join) {
                cx.update(|_, cx| join.start(&unticked, &machines, cx)).ok();
            }
            if !notes.is_empty() && (linked.is_ok() || this.upgrade().is_none()) {
                let notice = crate::failure::closed_by_tap(
                    NotificationType::Info,
                    "Machine connections",
                    Some(notes.join("\n").into()),
                    |_, _| None,
                )
                .autohide(false);
                let _ = cx.update(|window, cx| window.push_notification(notice, cx));
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let _ = this.view.update(cx, SettingsView::links_changed);
                match linked {
                    Ok(_) => {
                        let _ = this.view.update(cx, |view, cx| view.linked(&from, &to, cx));
                        let ends = [Item::Machine(from.clone()), Item::Machine(to.clone())];
                        this.show_link(ends, window, cx);
                    }
                    Err(error) => {
                        let (said, details) =
                            problem(&error, &labels.0, &labels.1, refusal.as_ref());
                        if let Some(details) = details {
                            notes.insert(0, details);
                        }
                        let details = (!notes.is_empty()).then(|| notes.join("\n").into());
                        let outdated =
                            matches!(error.error, MeshError::NeedsUpdate(_)).then(|| {
                                match error.side {
                                    LinkSide::From => from,
                                    LinkSide::Either if from_is_older => from,
                                    LinkSide::To | LinkSide::Either => to,
                                }
                            });
                        this.phase = Phase::Failed(said.into(), details, outdated);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

/// What the dialog says of `error`, linking `from` with `to`: what failed
/// on which machine and what to do, then the daemon's own words, where
/// they add to that.
fn problem(
    error: &LinkError,
    from: &str,
    to: &str,
    refusal: Option<&ListenRefusal>,
) -> (String, Option<String>) {
    let side = match error.side {
        LinkSide::From => from,
        LinkSide::To | LinkSide::Either => to,
    };
    match &error.error {
        MeshError::NeedsUpdate(why) if error.side == LinkSide::Either => {
            ("Update Rho to link machines.".to_owned(), Some(why.clone()))
        }
        MeshError::NeedsUpdate(_) => (format!("Update Rho on {side} to link machines."), None),
        MeshError::LinkFailed(why) => (format!("{to} couldn't reach {from}."), Some(why.clone())),
        MeshError::CannotListen(why)
            if matches!(refusal, Some(ListenRefusal::NoOverlayAddress { .. })) =>
        {
            (
                format!("{side} needs Tailscale or NetBird."),
                Some(why.clone()),
            )
        }
        MeshError::CannotListen(why) => (
            format!("{side} can't listen for other machines."),
            Some(why.clone()),
        ),
        MeshError::AlreadyLinked => (
            format!("{side} still has this link."),
            Some("To link again, unlink on both machines first.".into()),
        ),
        MeshError::SameMachine => (format!("{from} and {to} are one machine."), None),
        why @ (MeshError::NotLinked(_) | MeshError::Refused { .. } | MeshError::Daemon(_)) => {
            (format!("Couldn't link on {side}."), Some(why.to_string()))
        }
    }
}

impl Render for LinkDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = cx.theme();
        let pickers = self.pickers.as_ref().map(|pickers| {
            let [from, to] = &pickers.selects;
            let select = |id: &'static str, state: &Entity<SelectState<_>>, label: &'static str| {
                Select::new(state)
                    .id(id)
                    .accessibility_label(label)
                    .placeholder("Pick a machine")
                    .flex_1()
            };
            h_flex()
                .w_full()
                .gap_2()
                .child(select("link-from", from, "Link"))
                .child(Icon::new(Lucide::ArrowLeftRight).text_color(theme.muted_foreground))
                .child(select("link-to", to, "With"))
        });
        let mesh = self.mesh(cx);
        let linked = self.linked_already(&mesh);
        let already = linked.as_ref().map(|ends| {
            let text = mesh
                .between(&ends[0], &ends[1])
                .and_then(|link| {
                    link.halves
                        .iter()
                        .flatten()
                        .find(|half| matches!(half.link.state, LinkState::Unlinked { .. }))
                })
                .map_or_else(
                    || "Already linked.".to_owned(),
                    |half| {
                        format!(
                            "Unlink on {} before linking again.",
                            list::spoken_label(&half.keeper, cx)
                        )
                    },
                );
            div()
                .id("link-already")
                .test_support()
                .aria_label(text.clone())
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        });
        let columns = self
            .pair(&mesh)
            .filter(|_| linked.is_none())
            .map(|(from, to)| preview(&from, &to, cx));
        let join = (self.pair(&mesh).filter(|_| linked.is_none()))
            .zip(self.view.upgrade())
            .and_then(|((from, to), view)| also::Join::of(view.read(cx), &from, &to, cx))
            .map(|join| join.render(&self.unticked, cx));
        let problem = match &self.phase {
            Phase::Failed(said, details, outdated) => {
                let update = (outdated.as_ref()).map(|machine| UpdateRho::new("link", machine));
                let details = details.clone().unwrap_or_default();
                let heard = format!("{said} {details}");
                let alert = Alert::error("link-problem-alert", details).title(said.clone());
                // Kit's Alert says nothing to assistive tech itself.
                let problem = div()
                    .id("link-problem")
                    .role(gpui_kit::Role::Alert)
                    .aria_label(heard)
                    .child(alert)
                    .test_support();
                let problem = v_flex().gap_2().child(problem).children(update);
                Some(problem)
            }
            Phase::Ready | Phase::Linking => None,
        };
        let linking = self.phase == Phase::Linking;
        let label = match self.phase {
            _ if linked.is_some() => "Show link",
            Phase::Failed(..) => "Retry",
            Phase::Linking => "Linking…",
            Phase::Ready => "Link",
        };
        let entity = cx.entity().downgrade();
        let confirm = Button::new("link-confirm")
            .primary()
            .icon(Lucide::Link)
            .label(label)
            .loading(linking)
            .disabled(self.pair(&mesh).is_none() || linking)
            .on_click(move |_, window, cx| {
                let _ = entity.update(cx, |this, cx| match linked.clone() {
                    Some(ends) => this.show_link(ends, window, cx),
                    None => this.link(window, cx),
                });
            });
        v_flex()
            .id("link-dialog")
            .test_support()
            .gap_4()
            .children(pickers)
            .children(already)
            .children(columns)
            .children(join)
            .children(problem)
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("link-cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(opened_on(confirm, &self.confirm, window, cx)),
            )
    }
}

/// What linking `from` with `to` lets each do on the other: the default
/// grants, one column for each machine that keeps one.
fn preview(from: &MachineId, to: &MachineId, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let grant = grant_words(&Grant::default());
    let column = |keeper: &MachineId, other: &MachineId| {
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .text_sm()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("On {}", list::spoken_label(keeper, cx))),
            )
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(format!("{}'s agents may", list::spoken_label(other, cx))),
            )
            .children(grant.iter().map(|line| div().child(line.clone())))
    };
    h_flex()
        .id("link-preview")
        .test_support()
        .w_full()
        .items_start()
        .gap_4()
        .child(column(from, to))
        .child(column(to, from))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each way linking fails says on which machine, and what to do there.
    #[test]
    fn a_failed_link_says_where_and_why() {
        let failed = |side, error| problem(&LinkError { side, error }, "workstation", "mac", None);
        assert_eq!(
            failed(LinkSide::To, MeshError::NeedsUpdate("old".into())).0,
            "Update Rho on mac to link machines."
        );
        assert_eq!(
            failed(
                LinkSide::Either,
                MeshError::NeedsUpdate("update Rho on mac".into())
            ),
            (
                "Update Rho to link machines.".to_owned(),
                Some("update Rho on mac".to_owned())
            ),
            "the daemon names which"
        );
        assert_eq!(
            failed(LinkSide::To, MeshError::LinkFailed("timed out".into())),
            (
                "mac couldn't reach workstation.".to_owned(),
                Some("timed out".to_owned())
            )
        );
        let listen = MeshError::CannotListen("connect NetBird or Tailscale".into());
        assert_eq!(
            failed(LinkSide::From, listen),
            (
                "workstation can't listen for other machines.".to_owned(),
                Some("connect NetBird or Tailscale".to_owned())
            )
        );
    }
}
