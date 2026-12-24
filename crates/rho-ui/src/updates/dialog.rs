//! The Updates dialog: every row of [`Updates::rows`], each with its own
//! progress, and what to do about it in the row itself. Its title, the
//! description under it and its buttons follow the [`Phase`] the updates
//! are in. Closing it leaves the updates going: the footer keeps track.

use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    dialog::{DialogDescription, DialogEntrance, DialogFooter, DialogTitle},
    h_flex,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    assets::IconName as Lucide, div, prelude::FluentBuilder as _, AnyElement, App, AppContext as _,
    ClickEvent, ClipboardItem, Context, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window,
};

use rho_ui_core::RESTART_DEADLINE;

use super::{
    AppUpdates, Chosen, Hold, Item, OlderFix, Phase, Row, RowState, Together, UpdateRho, Updates,
};
use crate::typed::restart_loses_text;
use crate::{
    design,
    machines::{self, fit, DaemonAction, Fit, MachineId, MachineStatus, Machines},
    rho_install::{last_lines, render_by_hand, render_said, Installs, Progress},
    words::counted,
};

/// What a row says of a connected Rho older than this rho-ui needs.
const BEHIND: &str = "Older than Rho UI needs";

/// The dialog's width: the mockup's 600 px at a 16 px rem.
const WIDTH_REMS: f32 = 37.5;
/// The most of the window's height the lists take before they scroll. At
/// the 480 px minimum window, the title, a two-line description, the
/// footer and the dialog's padding measured 142 px, and Kit keeps 16 px
/// clear above and below the dialog: 306 px (0.64) remain, and 0.6 leaves
/// room for one more line of description.
const LISTS_SHARE: f32 = 0.6;

/// Opens the dialog over whatever is open, as Settings → About is.
pub(crate) fn open(
    updates: &Entity<Updates>,
    machines: &Entity<Machines>,
    window: &mut Window,
    cx: &mut App,
) {
    show(updates.clone(), machines.clone(), None, window, cx);
}

/// Opens the dialog on `machine`, for a message that asks to update Rho
/// there: its row comes first, and the next run includes it.
pub(crate) fn open_on(machine: &MachineId, window: &mut Window, cx: &mut App) {
    let updates = cx.global::<AppUpdates>().0.clone();
    let machines = updates.read(cx).machines.clone();
    let asked = Item::Rho(machine.clone());
    updates.update(cx, |updates, cx| updates.include(&asked, cx));
    show(updates, machines, Some(asked), window, cx);
}

fn show(
    updates: Entity<Updates>,
    machines: Entity<Machines>,
    asked: Option<Item>,
    window: &mut Window,
    cx: &mut App,
) {
    let installs = updates.read(cx).installs.clone();
    let view = cx.new(|cx| UpdatesDialog::new(updates, machines, asked, cx));
    installs.update(cx, Installs::check_bridges);
    crate::confirm::open_dialog(window, cx, move |dialog, window, _| {
        let view = view.clone();
        dialog
            .entrance(DialogEntrance::Fade)
            .w(window.rem_size() * WIDTH_REMS)
            .content(move |content, _, _| content.child(view.clone()))
    });
}

/// The dialog's content.
struct UpdatesDialog {
    updates: Entity<Updates>,
    machines: Entity<Machines>,
    /// The row a message asked for ([`open_on`]), which comes first.
    asked: Option<Item>,
    _subscription: Subscription,
}

impl UpdatesDialog {
    fn new(
        updates: Entity<Updates>,
        machines: Entity<Machines>,
        asked: Option<Item>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let subscription = cx.observe(&updates, |_, _, cx| cx.notify());
        Self {
            updates,
            machines,
            asked,
            _subscription: subscription,
        }
    }
}

/// How a row reads `item` in element IDs.
fn key(item: &Item) -> String {
    match item {
        Item::App => "app".to_owned(),
        Item::Rho(machine) => machine.to_string(),
    }
}

/// When what waits for `n` tasks restarts: "when 1 task ends" or
/// "when {n} tasks end".
pub(crate) fn when_tasks_end(n: u64) -> String {
    let end = if n == 1 { "ends" } else { "end" };
    format!("when {} {end}", counted(n, "task"))
}

impl Render for UpdatesDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let updates = self.updates.read(cx);
        let mut rows = updates.rows(cx);
        if let Some(asked) = &self.asked {
            rows.sort_by_key(|row| row.item != *asked);
        }
        let phase = updates.phase(&rows, cx);
        let chosen = updates.chosen(&rows);
        let together = updates.together(&rows, cx);
        let grouped = together.as_ref().filter(|together| together.grouped());
        let Words { title, description } = self.words(phase, &rows, cx);
        let theme = cx.theme();
        // rho-ui and each Rho below what it needs, as one set, then the rest.
        let (group, rest): (Vec<&Row>, Vec<&Row>) = match grouped {
            Some(together) => rows
                .iter()
                .partition(|row| row.item == Item::App || together.includes(&row.item)),
            None => (Vec::new(), rows.iter().collect()),
        };
        let list = |rows: &[&Row], header: Option<AnyElement>| {
            let after = usize::from(header.is_some());
            (!rows.is_empty()).then(|| {
                v_flex()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(theme.border)
                    .children(header)
                    .children(rows.iter().enumerate().map(|(at, row)| {
                        self.render_row(row, at + after, phase, chosen, together.as_ref(), cx)
                    }))
            })
        };
        let header = grouped.map(|together| {
            h_flex()
                .id("updates-together")
                .test_support()
                .px_3()
                .pt_2()
                .gap(design::space::PART)
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(Icon::new(Lucide::Link).xsmall().flex_shrink_0())
                .child(format!(
                    "Update together: Rho UI {} needs Rho {}",
                    together.app, together.needs
                ))
                .into_any_element()
        });
        let asked_in_rest = rest
            .iter()
            .any(|row| Some(&row.item) == self.asked.as_ref());
        let mut lists = [list(&group, header), list(&rest, None)];
        if asked_in_rest {
            lists.reverse();
        }
        let lists: Vec<_> = lists.into_iter().flatten().collect();
        let footer = self.render_footer(phase, &rows, chosen);
        v_flex()
            .id("updates-dialog")
            .test_support()
            .gap_3()
            .child(DialogTitle::new().child(title))
            .children(description.map(|text| DialogDescription::new().child(text)))
            .when(!lists.is_empty(), |this| {
                this.child(
                    v_flex()
                        .gap_3()
                        .max_h(window.viewport_size().height * LISTS_SHARE)
                        .overflow_y_scrollbar()
                        .children(lists),
                )
            })
            .child(footer)
    }
}

/// The dialog's title and optional description under it.
struct Words {
    title: SharedString,
    description: Option<SharedString>,
}

/// What restarting rho-ui now would do to what holds it.
fn cuts(hold: Hold) -> &'static str {
    match hold {
        Hold::Messages => {
            "This update can't keep messages you haven't sent. Send or copy them first."
        }
        Hold::Files => "Restarting now would lose files you haven't sent.",
        Hold::Text => "Restarting now would lose text you haven't sent or saved.",
        Hold::Upload => "Restarting now would cancel an upload.",
        Hold::Message => "Restarting now would leave a waiting message unsent.",
        Hold::SideChat => "Restarting now would close a side chat you're using.",
        Hold::Download => "Restarting now would cancel a download.",
        Hold::SignIn => "Restarting now would end a sign-in.",
        Hold::OtherTab => "Another tab has unfinished work.",
    }
}

impl UpdatesDialog {
    /// What the dialog says in `phase`, of `rows`.
    fn words(&self, phase: Phase, rows: &[Row], cx: &App) -> Words {
        let updates = self.updates.read(cx);
        let installed = rows.iter().any(|row| row.state == RowState::Installed);
        let title: SharedString = match phase {
            Phase::Running => "Updating".into(),
            Phase::Restarting => "Restarting Rho UI".into(),
            Phase::Countdown(seconds) => format!("Restarting Rho UI in {seconds} s").into(),
            Phase::Held(_) => "Waiting to restart Rho UI".into(),
            Phase::Settled
                if !rows.is_empty() && rows.iter().all(|row| row.state == RowState::Done) =>
            {
                "Up to date".into()
            }
            Phase::Choosing | Phase::Settled => "Updates".into(),
        };
        let description: Option<SharedString> = match phase {
            Phase::Countdown(_) => Some(
                "Your sessions keep running in Rho, and messages you haven't sent are kept.".into(),
            ),
            Phase::Held(hold) => Some(cuts(hold).into()),
            // Restart rho-ui is then in reach without a countdown to wait.
            Phase::Choosing | Phase::Running | Phase::Settled if installed => {
                let hold = updates.server_hold(cx);
                // The desktop app, which has no server, loses it too.
                hold.or_else(|| restart_loses_text(cx).then_some(Hold::Text))
                    .map(|hold| cuts(hold).into())
            }
            Phase::Settled if rows.is_empty() => Some(updates.none_out(cx).into()),
            Phase::Choosing | Phase::Running | Phase::Restarting | Phase::Settled => None,
        };
        let terminals = (installed && updates.ends_terminals(cx)).then_some("Open terminals end.");
        let description = match (description, terminals) {
            (Some(text), Some(terminals)) => Some(format!("{text} {terminals}").into()),
            (text, terminals) => text.or(terminals.map(Into::into)),
        };
        Words { title, description }
    }
}

/// A row's state at its right: an icon and a word or two, in a color.
struct Said {
    icon: Option<Lucide>,
    spinning: bool,
    text: SharedString,
    color: Hsla,
}

impl UpdatesDialog {
    /// One row: its checkbox while choosing, its icon, its name over its
    /// versions, its state at the right, and under it, what it needs. The
    /// rows after the first, `at` 0, have a line above them.
    fn render_row(
        &self,
        row: &Row,
        at: usize,
        phase: Phase,
        chosen: Chosen,
        together: Option<&Together>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let updates = self.updates.read(cx);
        let machines = self.machines.read(cx);
        let theme = cx.theme();
        let id = key(&row.item);
        let left_out = updates.left_out(&row.item);
        let checkbox = (phase == Phase::Choosing).then(|| {
            let checkable = row.state == RowState::Available;
            let item = row.item.clone();
            let updates = self.updates.clone();
            div().w_4().children(checkable.then(|| {
                Checkbox::new(SharedString::from(format!("update-check-{id}")))
                    .checked(!left_out)
                    .accessibility_label(updates.read(cx).name(&item, cx))
                    .on_click(move |_, _, cx| {
                        updates.update(cx, |updates, cx| updates.toggle(&item, cx));
                    })
            }))
        });
        let icon = match &row.item {
            Item::App => Lucide::AppWindow,
            Item::Rho(machine) => machines.icon(machine).lucide(),
        };
        let name = h_flex()
            .gap(design::space::PART)
            .text_sm()
            .child(updates.name(&row.item, cx))
            .when(row.item == Item::App, |name| {
                name.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("this app"),
                )
            });
        let versions = h_flex()
            .gap_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .children(row.from.clone())
            .when_some(row.to.clone(), |line, to| {
                line.child("→")
                    .child(div().text_color(theme.foreground).child(to))
            });
        let said = self.said(row, phase, chosen, cx);
        let state = h_flex()
            .id(SharedString::from(format!("update-state-{id}")))
            .test_support()
            .aria_label(said.text.clone())
            .gap_1()
            .flex_shrink_0()
            .text_xs()
            .text_color(said.color)
            .children(said.icon.map(|icon| {
                if said.spinning {
                    Spinner::new().icon(icon).xsmall().into_any_element()
                } else {
                    Icon::new(icon).xsmall().into_any_element()
                }
            }))
            .child(said.text);
        v_flex()
            .id(SharedString::from(format!("update-row-{id}")))
            .test_support()
            .px_3()
            .py_2p5()
            .gap_2()
            .when(at > 0, |row| row.border_t_1().border_color(theme.border))
            .child(
                h_flex()
                    .gap_3()
                    .when(left_out, |line| line.opacity(0.6))
                    .children(checkbox)
                    .child(
                        Icon::new(icon)
                            .small()
                            .flex_shrink_0()
                            .text_color(theme.muted_foreground),
                    )
                    .child(v_flex().flex_1().min_w_0().child(name).child(versions))
                    .child(state),
            )
            .children(self.render_needs(row, phase, together, cx))
            .into_any_element()
    }

    /// Whether `item` is a connected Rho older than this rho-ui needs.
    fn is_behind(&self, item: &Item, cx: &App) -> bool {
        let Item::Rho(machine) = item else {
            return false;
        };
        matches!(
            self.machines.read(cx).status(machine),
            Some(MachineStatus::Ready {
                fit: Fit::Older,
                ..
            })
        )
    }

    /// How many tasks a Rho that `item`'s update installed waits for, when
    /// its daemon, which refused rho-ui for being older, restarts only then.
    fn waits_to_restart(&self, item: &Item, cx: &App) -> Option<u64> {
        let Item::Rho(machine) = item else {
            return None;
        };
        match self.updates.read(cx).installs.read(cx).progress(machine)? {
            Progress::Restarts { waiting_for, .. } => Some(*waiting_for),
            Progress::Said(_) => None,
        }
    }

    /// What `row`'s state says at its right.
    fn said(&self, row: &Row, phase: Phase, chosen: Chosen, cx: &App) -> Said {
        let theme = cx.theme();
        let said = |icon, text: &str, color| Said {
            icon,
            spinning: false,
            text: text.to_owned().into(),
            color,
        };
        let (muted, warn, bad, ok) = (
            theme.muted_foreground,
            theme.warning,
            theme.danger,
            theme.success,
        );
        match &row.state {
            RowState::Available
                if row.item == Item::App
                    && phase == Phase::Choosing
                    && chosen.app
                    && chosen.rho =>
            {
                said(None, "Restarts last", muted)
            }
            RowState::Available if self.is_behind(&row.item, cx) => said(None, BEHIND, muted),
            RowState::Available => said(None, "", muted),
            RowState::Behind { .. } => said(None, BEHIND, muted),
            RowState::InTerminal { .. } => said(None, "In a terminal", muted),
            RowState::Installing if let Some(n) = self.waits_to_restart(&row.item, cx) => said(
                Some(Lucide::Clock),
                &format!("Restarts {}", when_tasks_end(n)),
                muted,
            ),
            RowState::Installing => Said {
                spinning: true,
                ..said(Some(Lucide::LoaderCircle), "Installing…", muted)
            },
            RowState::Restarting => Said {
                spinning: true,
                ..said(Some(Lucide::LoaderCircle), "Restarting…", muted)
            },
            RowState::Installed if phase == Phase::Running => {
                said(Some(Lucide::CircleCheck), "Installed · restarts last", ok)
            }
            RowState::Installed => said(Some(Lucide::CircleCheck), "Installed", ok),
            RowState::Waits { tasks: n } => said(
                Some(Lucide::Clock),
                &format!("Restarts {}", when_tasks_end(*n)),
                muted,
            ),
            RowState::Done => {
                let version = row.to.clone().unwrap_or_else(|| "Updated".into());
                said(Some(Lucide::CircleCheck), &version, ok)
            }
            RowState::Failed { .. } => said(Some(Lucide::CircleX), "Couldn't update", bad),
            RowState::NotBack { .. } => said(Some(Lucide::TriangleAlert), "Didn't come back", warn),
            RowState::Older { .. } => said(Some(Lucide::TriangleAlert), "Older than Rho UI", warn),
            RowState::Newer => said(Some(Lucide::TriangleAlert), "Newer than Rho UI", warn),
            RowState::CheckFailed => said(None, "Couldn't check", muted),
            RowState::Unreachable => {
                let Item::Rho(machine) = &row.item else {
                    return said(None, "", muted);
                };
                let label = self.machines.read(cx).label(machine);
                said(Some(Lucide::Unplug), &format!("Can't reach {label}"), muted)
            }
        }
    }
}

/// What a row needs, in a line, with the buttons that act on it, the
/// command that line names, and what a failure said, once Details shows it.
struct Need {
    alert: Alert,
    buttons: Vec<Button>,
    command: Option<SharedString>,
    /// What updates Rho there, on a line of its own.
    update: Option<UpdateRho>,
    said: Option<SharedString>,
}

impl Need {
    fn new(alert: Alert, buttons: Vec<Button>) -> Self {
        Self {
            alert,
            buttons,
            command: None,
            update: None,
            said: None,
        }
    }
}

/// The button `{action}` of the row `id`: `update-{action}-{id}`.
fn row_button(action: &str, id: &str, label: &str) -> Button {
    Button::new(SharedString::from(format!("update-{action}-{id}")))
        .with_size(design::TOOL)
        .label(label.to_owned())
}

impl UpdatesDialog {
    /// What `row` needs, under it: what went wrong or waits, in a line,
    /// with the buttons that act on it. What a failure said, in rho's or
    /// the script's words, shows only on Details.
    fn render_needs(
        &self,
        row: &Row,
        phase: Phase,
        together: Option<&Together>,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let machine = match &row.item {
            Item::Rho(machine) => Some(machine),
            Item::App => None,
        };
        let need = match (&row.state, machine) {
            (RowState::InTerminal { command }, Some(machine)) => {
                let copy = self.machines.read(cx).control_name("Copy", machine);
                return Some(
                    render_by_hand(machine, command, copy, cx)
                        .pl_7()
                        .into_any_element(),
                );
            }
            (RowState::Installing, Some(machine)) => {
                let installs = self.updates.read(cx).installs.read(cx);
                let Some(Progress::Said(said)) = installs.progress(machine) else {
                    return None;
                };
                let said = render_said("update", machine, said, cx);
                return Some(div().pl_7().child(said).into_any_element());
            }
            (RowState::CheckFailed, Some(machine)) => {
                let update = UpdateRho::new(&format!("unchecked-{machine}"), machine);
                return Some(div().pl_7().child(update).into_any_element());
            }
            (RowState::Waits { tasks: n }, _) => self.waits(&row.item, *n, cx),
            (RowState::Failed { why, command }, _) => self.failed(row, why, command.as_ref(), cx),
            (RowState::NotBack { why }, None) => Need::new(
                Alert::warning("update-not-back-app", why.clone()),
                Vec::new(),
            ),
            (RowState::NotBack { why }, Some(machine)) => self.not_back(row, machine, why, cx),
            (RowState::Older { fix }, Some(machine)) => self.older(row, machine, *fix),
            (RowState::Behind { installed }, Some(machine)) => {
                self.behind(row, machine, installed.as_ref())
            }
            (RowState::Newer, Some(machine)) => {
                let id = key(&row.item);
                let alert = Alert::new(
                    SharedString::from(format!("update-newer-{id}")),
                    "Requires a newer Rho UI.",
                );
                Need::new(alert, vec![self.reconnect(machine, &id)])
            }
            (RowState::Available, Some(machine)) if phase == Phase::Choosing => {
                self.left_behind(row, machine, together?, cx)?
            }
            (RowState::Available, None) if phase == Phase::Choosing => self.short(together?, cx)?,
            _ => return None,
        };
        let theme = cx.theme();
        let id = key(&row.item);
        // A script's words, or what to run, in the code font.
        let words = |what: &str, said: SharedString| {
            div()
                .id(SharedString::from(format!("update-{what}-{id}")))
                .test_support()
                .p_2()
                .rounded(theme.radius)
                .bg(theme.muted)
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .text_color(theme.muted_foreground)
                .child(said)
        };
        Some(
            v_flex()
                .pl_7()
                .gap_1()
                .child(
                    // On a phone the buttons go under the text.
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .justify_end()
                        .child(
                            v_flex()
                                .id(SharedString::from(format!("update-need-{id}")))
                                .test_support()
                                .flex_1()
                                .min_w_56()
                                .gap_1()
                                .child(need.alert.small())
                                .children(need.command.map(|command| words("command", command))),
                        )
                        .children(need.buttons),
                )
                .children(need.update)
                .children(need.said.map(|said| words("said", said)))
                .into_any_element(),
        )
    }

    /// While choosing, what leaving `machine`'s Rho out of rho-ui's update
    /// costs, when it's older than the Rho that needs.
    fn left_behind(
        &self,
        row: &Row,
        machine: &MachineId,
        together: &Together,
        cx: &App,
    ) -> Option<Need> {
        let from = together.rho.get(machine)?;
        if !self.updates.read(cx).left_out(&row.item) {
            return None;
        }
        let label = self.machines.read(cx).label(machine);
        let Together { app, needs, .. } = together;
        let alert = Alert::warning(
            SharedString::from(format!("update-behind-{machine}")),
            format!(
                "{label} keeps Rho {from}, older than the {needs} Rho UI {app} needs: some of \
                 it won't work there until you update it."
            ),
        );
        Some(Need::new(alert, Vec::new()))
    }

    /// While choosing, in rho-ui's row: the machines that can't get the Rho
    /// its update needs yet.
    fn short(&self, together: &Together, cx: &App) -> Option<Need> {
        if together.short.is_empty() {
            return None;
        }
        let machines = self.machines.read(cx);
        let labels: Vec<SharedString> = together
            .short
            .iter()
            .map(|machine| machines.label(machine))
            .collect();
        let alert = Alert::new(
            "update-short-app",
            format!(
                "It needs Rho {}, which isn't out yet for {}: some of it won't work there \
                 until it is.",
                together.needs,
                labels.join(", ")
            ),
        );
        Some(Need::new(alert, Vec::new()))
    }

    /// A click that runs `run` on the updates, for `item`.
    fn on_item(
        &self,
        item: &Item,
        run: fn(&mut Updates, &Item, &mut Context<'_, Updates>),
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let (updates, item) = (self.updates.clone(), item.clone());
        move |_, _, cx| updates.update(cx, |updates, cx| run(updates, &item, cx))
    }

    /// A click that asks `action` of a machine's daemon.
    fn on_daemon(
        &self,
        action: DaemonAction,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let machines = self.machines.clone();
        move |_, _, cx| machines::ask(&machines, action.clone(), cx)
    }

    /// Reconnect: connects to `machine` again.
    fn reconnect(&self, machine: &MachineId, id: &str) -> Button {
        row_button("connect", id, "Reconnect")
            .outline()
            .icon(Lucide::RotateCw)
            .on_click(self.on_daemon(DaemonAction::Connect(machine.clone())))
    }

    /// Details, which shows or hides what `row`'s failure said, `why`.
    fn details(&self, row: &Row, why: &str, cx: &App) -> (Button, Option<SharedString>) {
        let shown = self.updates.read(cx).shows_details(&row.item);
        let label = if shown { "Hide details" } else { "Details" };
        let toggle = row_button("details", &key(&row.item), label)
            .ghost()
            .on_click(self.on_item(&row.item, Updates::toggle_details));
        (toggle, shown.then(|| last_lines(why)))
    }

    /// `item` restarts once `n` tasks end: Restart now, which asks first in
    /// the row, saying what it cuts short.
    fn waits(&self, item: &Item, n: u64, cx: &App) -> Need {
        let id = key(item);
        let machines = self.machines.read(cx);
        let updates = self.updates.clone();
        if self.updates.read(cx).confirming() != Some(item) {
            let item = item.clone();
            let ask = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                let item = Some(item.clone());
                updates.update(cx, |updates, cx| updates.confirm_restart(item, cx));
            };
            let alert = Alert::new(
                SharedString::from(format!("update-waits-{id}")),
                "Restarts once running tasks finish.",
            )
            .icon(Lucide::Clock);
            let restart = row_button("restart-now", &id, "Restart now…")
                .outline()
                .icon(Lucide::RotateCw)
                .on_click(ask);
            return Need::new(alert, vec![restart]);
        }
        let cancel = {
            let updates = updates.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                updates.update(cx, |updates, cx| updates.confirm_restart(None, cx));
            }
        };
        let (label, cut) = match item {
            Item::App => {
                let on = machines.label(&MachineId::local());
                let cut = format!(
                    "Restarting now stops {} on {on}, such as an install of Rho.",
                    counted(n, "task")
                );
                (SharedString::from("Rho UI"), cut)
            }
            Item::Rho(machine) => {
                let label = machines.label(machine);
                let cut = format!(
                    "Restarting now cuts short {} on {label}. Running turns carry on after the \
                     restart; background processes stop.",
                    counted(n, "task")
                );
                (label, cut)
            }
        };
        let restart = {
            let (machines, item) = (self.machines.clone(), item.clone());
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                updates.update(cx, |updates, cx| updates.confirm_restart(None, cx));
                match &item {
                    Item::App => updates.update(cx, Updates::restart_app),
                    Item::Rho(machine) => {
                        machines::ask(&machines, DaemonAction::RestartNow(machine.clone()), cx);
                    }
                }
            }
        };
        let alert = Alert::warning(SharedString::from(format!("update-cut-{id}")), cut);
        let buttons = vec![
            row_button("restart-cancel", &id, "Cancel")
                .outline()
                .on_click(cancel),
            row_button("restart-confirm", &id, &format!("Restart {label}"))
                .danger()
                .on_click(restart),
        ];
        Need::new(alert, buttons)
    }

    /// `row`'s update failed, saying `why`: Details and Retry, or the reason
    /// itself where it is a line on rho-ui's own. Copy takes the `command`
    /// that puts the version before back, or the reason if none is needed.
    fn failed(&self, row: &Row, why: &str, command: Option<&SharedString>, cx: &App) -> Need {
        let id = key(&row.item);
        let why = why.trim();
        let is_app = row.item == Item::App;
        let (mut says, toggle, said) = if is_app && why.lines().count() == 1 {
            (format!("Update failed: {why}"), None, None)
        } else {
            let (toggle, said) = self.details(row, why, cx);
            ("Update failed.".to_owned(), Some(toggle), said)
        };
        if let (Some(_), Some(from)) = (command, &row.from) {
            if !says.ends_with('.') {
                says.push('.');
            }
            says = format!("{says} To put {from} back, run:");
        }
        let alert = Alert::error(SharedString::from(format!("update-failed-{id}")), says);
        let copy = is_app.then(|| {
            let text = command.map_or_else(|| why.to_owned(), ToString::to_string);
            row_button("copy", &id, "Copy")
                .ghost()
                .icon(Lucide::Copy)
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                })
        });
        let retry = row_button("retry", &id, "Retry")
            .outline()
            .icon(Lucide::RotateCw)
            .on_click(self.on_item(&row.item, Updates::update_one));
        Need {
            command: command.cloned(),
            said,
            ..Need::new(
                alert,
                toggle.into_iter().chain(copy).chain([retry]).collect(),
            )
        }
    }

    /// `machine`'s daemon didn't come back from a restart, saying `why`.
    fn not_back(&self, row: &Row, machine: &MachineId, why: &SharedString, cx: &App) -> Need {
        let id = key(&row.item);
        let (toggle, said) = self.details(row, why, cx);
        let alert = Alert::warning(
            SharedString::from(format!("update-not-back-{id}")),
            format!(
                "It hasn't answered for {} s since it restarted.",
                RESTART_DEADLINE.as_secs()
            ),
        );
        Need {
            said,
            ..Need::new(alert, vec![toggle, self.reconnect(machine, &id)])
        }
    }

    /// `machine`'s daemon is older than rho-ui: Reconnect, and what else
    /// would `fix` it.
    fn older(&self, row: &Row, machine: &MachineId, fix: OlderFix) -> Need {
        let id = key(&row.item);
        let reconnect = self.reconnect(machine, &id);
        let (text, buttons) = match fix {
            OlderFix::Update => {
                let update = row_button("one", &id, "Update")
                    .outline()
                    .icon(Lucide::ArrowDown)
                    .on_click(self.on_item(&row.item, Updates::update_one));
                ("Requires an update to connect.", vec![reconnect, update])
            }
            OlderFix::Restart => {
                let restart = row_button("restart-older", &id, "Restart…")
                    .outline()
                    .icon(Lucide::RotateCw)
                    .on_click(self.on_daemon(DaemonAction::Restart(machine.clone())));
                let text = "A newer Rho is installed there: restart it to connect.";
                (text, vec![reconnect, restart])
            }
            OlderFix::ByHand => ("Update Rho there to connect.", vec![reconnect]),
        };
        let alert = Alert::new(SharedString::from(format!("update-older-{id}")), text);
        Need {
            update: (fix == OlderFix::ByHand)
                .then(|| UpdateRho::new(&format!("older-{id}"), machine)),
            ..Need::new(alert, buttons)
        }
    }

    /// `machine`'s Rho connects, but is older than this rho-ui needs: a
    /// restart into the Rho `installed`, if that is new enough, else what
    /// updates it.
    fn behind(&self, row: &Row, machine: &MachineId, installed: Option<&SharedString>) -> Need {
        let id = key(&row.item);
        let alert = |text| Alert::new(SharedString::from(format!("update-behind-{id}")), text);
        if let Some(installed) = installed {
            let restart = row_button("restart-behind", &id, "Restart…")
                .outline()
                .icon(Lucide::RotateCw)
                .on_click(self.on_daemon(DaemonAction::Restart(machine.clone())));
            let text = format!(
                "Rho {installed} is installed there. Some things won't work until Rho restarts."
            );
            return Need::new(alert(text), vec![restart]);
        }
        let text = format!(
            "This Rho UI needs Rho {}. Some things won't work until you update Rho.",
            fit::needed()
        );
        Need {
            update: Some(UpdateRho::new(&format!("behind-{id}"), machine)),
            ..Need::new(alert(text), Vec::new())
        }
    }

    /// The dialog's buttons in `phase`, with `chosen` what the next run
    /// would update.
    fn render_footer(&self, phase: Phase, rows: &[Row], chosen: Chosen) -> DialogFooter {
        let close = |id: &'static str, label: &'static str| {
            Button::new(id)
                .outline()
                .label(label)
                .on_click(|_, window, cx| window.close_dialog(cx))
        };
        let on = |run: fn(&mut Updates, &mut Context<'_, Updates>)| {
            let updates = self.updates.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| updates.update(cx, run)
        };
        let restart_app = |id: &'static str, label: &'static str| {
            Button::new(id)
                .icon(Lucide::RotateCw)
                .label(label)
                .on_click(on(Updates::restart_app))
        };
        let not_now = || {
            Button::new("updates-not-now")
                .outline()
                .label("Not now")
                .on_click(on(Updates::not_now))
        };
        // rho-ui installed and waiting for its restart: offered beside
        // whatever else the dialog offers, as after Not now.
        let installed = rows.iter().any(|row| row.state == RowState::Installed);
        let restart = installed.then(|| restart_app("updates-restart-app", "Restart Rho UI"));
        let footer = DialogFooter::new();
        match phase {
            Phase::Choosing => {
                let label = match chosen.count {
                    _ if chosen.app => "Update and restart".to_owned(),
                    0 | 1 => "Update".to_owned(),
                    n => format!("Update {n}"),
                };
                footer
                    .child(close("updates-later", "Later"))
                    // With nothing checked, restarting is what's left to do.
                    .children(restart.map(|button| match chosen.count {
                        0 => button.primary(),
                        _ => button.outline(),
                    }))
                    .child(
                        Button::new("updates-update")
                            .primary()
                            .label(label)
                            .disabled(chosen.count == 0)
                            .on_click(on(Updates::update)),
                    )
            }
            Phase::Running | Phase::Restarting => footer
                .child(close("updates-hide", "Hide"))
                .children(restart.map(Button::outline)),
            Phase::Held(_) => footer
                .child(not_now())
                .children(restart.map(Button::outline)),
            Phase::Countdown(_) => footer
                .child(not_now())
                .child(restart_app("updates-restart-now", "Restart now").primary()),
            Phase::Settled => footer
                .child(close("updates-close", "Close"))
                .children(restart.map(Button::primary)),
        }
    }
}
