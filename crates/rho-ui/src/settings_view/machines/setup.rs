//! Set up and Done, the steps of Add machine after Connect ([`super::add`]):
//! what the new machine links with and copies, then a checklist of what
//! came of it. What isn't finished also shows on the machine's page, so
//! the steps can be left at any time. [`Setups`] does the work.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::InputState,
    link::Link,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    stepper::{Stepper, StepperItem},
    switch::Switch,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Context, Entity, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled, Subscription, Window,
};
use rho_ui_core::sync::{Diff, GroupKind, RowKey};
use rho_ui_core::{AuthKind, AuthStatus};
use std::collections::BTreeSet;

use super::rows::section;
use super::sync::{diff_section, left_words, secret_names, Target};
use super::{inspector, list, Inspected, SettingsView};
use crate::auths::Auths;
use crate::design::space;
use crate::machines::{
    self, sign_ins, Copied, DaemonAction, KnownDaemons, Links, MachineId, Machines, Peer, Phase,
    Presence, Setup, Setups, SignIn, Step,
};
use crate::settings_sync::{Compare, Ran, SettingsSync};
use crate::sign_in;
use crate::window_fit::Room;
use crate::words::listed;

/// Which networks a machine must be on for others to reach it.
const GUIDE: &str = "https://matthewyjiang.github.io/rho-ui/guide/linked-machines/";

/// Wide enough for a setting's values beside its check, as in Copy
/// settings' own column.
const CHOOSE_REMS: f32 = 36.;

/// What these steps keep beside [`Setups`].
pub(super) struct SetupFields {
    /// The key being typed, for a machine's auth profile.
    key: Option<(MachineId, String, Entity<InputState>)>,
    _shown: Option<Subscription>,
}

impl SetupFields {
    pub(super) fn new(cx: &mut Context<'_, SettingsView>) -> Self {
        let shown = Setups::shared(cx).map(|setups| cx.observe(&setups, |_, _, cx| cx.notify()));
        Self {
            key: None,
            _shown: shown,
        }
    }
}

/// How a line of the checklist reads.
#[derive(Clone, Copy)]
enum Mark {
    Done,
    /// Under way.
    Busy,
    Asleep,
    /// It waits on something the person needn't do.
    Pending,
    /// The person can put it right.
    Problem,
    /// As it is meant to be, and not done.
    Note,
}

impl Mark {
    fn icon(self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let icon = |icon: Lucide, color: Hsla| {
            Icon::new(icon).small().text_color(color).into_any_element()
        };
        match self {
            Self::Done => icon(Lucide::CircleCheck, theme.success),
            Self::Busy => Spinner::new()
                .small()
                .color(theme.muted_foreground)
                .into_any_element(),
            Self::Asleep => icon(Lucide::Moon, theme.muted_foreground),
            Self::Pending => icon(Lucide::Clock, theme.muted_foreground),
            Self::Problem => icon(Lucide::TriangleAlert, theme.warning),
            Self::Note => icon(Lucide::Info, theme.muted_foreground),
        }
    }
}

/// One line of the checklist.
struct Line {
    id: SharedString,
    mark: Mark,
    title: String,
    detail: Option<String>,
    control: Option<AnyElement>,
    /// Its control takes the line's width, under the text.
    wide: bool,
}

impl Line {
    fn new(id: impl Into<SharedString>, mark: Mark, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            mark,
            title: title.into(),
            detail: None,
            control: None,
            wide: false,
        }
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    fn control(mut self, control: impl gpui_kit::IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }

    fn render(self, window: &Window, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let below = self.wide || Room::of(window) == Room::Page;
        let said = match &self.detail {
            Some(detail) => format!("{}. {detail}", self.title),
            None => self.title.clone(),
        };
        let text = v_flex()
            .min_w_0()
            .child(div().text_sm().child(self.title))
            .children(self.detail.map(|detail| {
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(detail)
            }));
        let (under, beside) = if below {
            let control = self.control.map(|control| {
                if self.wide {
                    control
                } else {
                    // At its own width.
                    h_flex().child(control).into_any_element()
                }
            });
            (control, None)
        } else {
            (None, self.control)
        };
        let at_top = under.is_some();
        h_flex()
            .when(at_top, Styled::items_start)
            .id(self.id)
            .aria_label(SharedString::from(said))
            .test_support()
            .w_full()
            .min_h(rems(2.75))
            .py_2()
            .gap_3()
            // Level with the title.
            .child(
                div()
                    .flex_shrink_0()
                    .when(at_top, Styled::pt_0p5)
                    .child(self.mark.icon(cx)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(text)
                    .children(under),
            )
            .children(beside.map(|control| div().flex_shrink_0().child(control)))
            .into_any_element()
    }
}

/// `lines` in one filled card, `id`.
fn checklist(
    id: impl Into<SharedString>,
    lines: Vec<Line>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let border = cx.theme().border;
    let lines = (lines.into_iter().enumerate()).map(|(ix, line)| {
        div()
            .w_full()
            .when(ix > 0, |row| row.border_t_1().border_color(border))
            .child(line.render(window, cx))
    });
    let list = v_flex().w_full().children(lines).into_any_element();
    section(id, None, [list]).into_any_element()
}

/// Which lines of a setup show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Show {
    All,
    /// Those still to finish, on the machine's page.
    Unfinished,
}

/// "1 prompt", or "3 prompts".
fn count(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// What copying the `checked` rows of `diff` brings, by kind: "14 settings
/// (replaces 3) · Global instructions · 3 prompts".
fn summary(diff: &Diff, checked: &BTreeSet<RowKey>) -> String {
    let part = |kind: GroupKind, instructions: bool, words: &dyn Fn(usize) -> String| {
        let rows: Vec<_> = diff
            .rows()
            .filter(|row| row.key.kind == kind && row.key.is_instructions() == instructions)
            .filter(|row| checked.contains(&row.key))
            .collect();
        let replaced = rows.iter().filter(|row| row.replaces()).count();
        let named = (!rows.is_empty()).then(|| words(rows.len()))?;
        Some(if replaced == 0 {
            named
        } else {
            format!("{named} (replaces {replaced})")
        })
    };
    let counted = |kind, one: &'static str| part(kind, false, &|n| count(n, one));
    let parts: Vec<String> = [
        counted(GroupKind::RhoSettings, "setting"),
        part(GroupKind::Prompts, true, &|_| {
            "Global instructions".to_owned()
        }),
        counted(GroupKind::Prompts, "prompt"),
        counted(GroupKind::SignIns, "API key"),
        counted(GroupKind::Mcp, "MCP server"),
        part(GroupKind::Hooks, false, &|_| "Hooks".to_owned()),
        counted(GroupKind::Plugins, "plugin"),
        counted(GroupKind::Models, "model"),
        counted(GroupKind::Providers, "provider profile"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        "No items selected".to_owned()
    } else {
        parts.join(" · ")
    }
}

/// Whether machine `id` is still to sign in to `sign_in`.
fn is_signed_out(auths: &Auths, id: &MachineId, sign_in: &SignIn) -> bool {
    auths
        .profile(id, &sign_in.auth)
        .is_some_and(|profile| profile.status != AuthStatus::SignedIn)
}

/// Updates the app's setups, while there are any.
fn with_setups<R>(
    cx: &mut App,
    update: impl FnOnce(&mut Setups, &mut Context<'_, Setups>) -> R,
) -> Option<R> {
    Setups::shared(cx).map(|setups| setups.update(cx, update))
}

impl SettingsView {
    /// The step of Add machine that shows, if one does. Once a setup ended,
    /// as when another machine answers there now, its machine shows.
    pub(super) fn add_step(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let id = match self.machines.inspected.clone()? {
            Inspected::AddMachine => return Some(self.add_section(window, cx).into_any_element()),
            Inspected::SetUp(id) => id,
            _ => return None,
        };
        let step = self.setup_section(&id, window, cx);
        if step.is_none() {
            self.machines.inspected = Some(Inspected::Machine(id));
        }
        step
    }

    /// The Set up or Done step for machine `id`; `None` with no setup.
    fn setup_section(
        &self,
        id: &MachineId,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let setups = Setups::shared(cx)?;
        let setups = setups.read(cx);
        let setup = setups.get(id)?;
        let machines = self.machine_list.read(cx);
        let leave = |button: Button, cx: &Context<'_, Self>| {
            let id = id.clone();
            button.on_click(cx.listener(move |this, _, _, cx| {
                this.inspect(Some(Inspected::Machine(id.clone())), cx);
            }))
        };
        let (step, body, action) = match setup.phase {
            Phase::Choosing => {
                let head = inspector::head(id, machines, None, cx);
                let mut body = vec![head];
                body.extend(inspector::unreached(id, &self.machine_list, cx));
                let online = list::state(machines, id, cx).online();
                let offered = (setup.links.is_none() && online)
                    .then(|| setups.offered_links(id, cx))
                    .flatten();
                body.extend(offered.and_then(|links| link_card(setup, &links, machines, cx)));
                if online {
                    body.push(self.copy_card(setup, machines, cx));
                }
                let read = setup.sync().is_some_and(|sync| {
                    let compare = sync.read(cx).compare();
                    matches!(compare, Compare::Ready { .. } | Compare::Failed(_))
                });
                let label = if setup.links.is_some() {
                    "Copy settings".to_owned()
                } else {
                    format!("Add {}", list::label(id, cx))
                };
                let machine = id.clone();
                let add = Button::new("setup-start")
                    .primary()
                    .label(label)
                    .disabled(!online || (setup.picks.copy && !read))
                    .on_click(move |_, _, cx| {
                        with_setups(cx, |setups, cx| setups.start(&machine, cx));
                    });
                (1, body, add)
            }
            Phase::Started => {
                let mut lines = vec![connected_line(id, &self.machine_list, cx)];
                lines.extend(self.setup_lines(setup, Show::All, cx));
                let body = vec![checklist("setup-done", lines, window, cx)];
                let done = Button::new("setup-finish").primary().label("Done");
                (2, body, leave(done, cx))
            }
        };
        let back = Button::new("machine-inspector-close")
            .ghost()
            .small()
            .icon(Lucide::ArrowLeft)
            .label("Add machine");
        let steps = Stepper::new("setup-steps")
            .small()
            .text_center(true)
            .disabled(true)
            .selected_index(step)
            .items(["Connect", "Set up", "Done"].map(|title| StepperItem::new().child(title)));
        Some(
            v_flex()
                .id("machine-setup")
                .test_support()
                .w_full()
                .gap_3()
                .child(h_flex().child(leave(back, cx)))
                .child(steps)
                .children(body)
                .child(h_flex().justify_end().child(action))
                .into_any_element(),
        )
    }

    /// What of machine `id`'s setup isn't finished, on its page.
    pub(super) fn unfinished_setup(
        &self,
        id: &MachineId,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let setups = Setups::shared(cx)?;
        let setup = setups.read(cx).unfinished(id)?;
        let mut lines = self.setup_lines(setup, Show::Unfinished, cx);
        if setup.phase == Phase::Choosing && setup.copy == Copied::Off {
            let machine = id.clone();
            let open = Button::new("setup-open")
                .outline()
                .label("Set up…")
                .on_click(cx.listener(move |this, _, _, cx| {
                    if with_setups(cx, |setups, _| {
                        setups
                            .get(&machine)
                            .is_some_and(|setup| setup.sync().is_none())
                    }) == Some(true)
                    {
                        with_setups(cx, |setups, cx| setups.choose_again(&machine, cx));
                    }
                    this.inspect(Some(Inspected::SetUp(machine.clone())), cx);
                }));
            let line = Line::new("setup-row-open", Mark::Note, "Setup not finished");
            lines.insert(0, line.control(open));
        }
        (!lines.is_empty()).then(|| checklist(format!("machine-setup-{id}"), lines, window, cx))
    }

    /// The copy card of the Set up step: its switch, what comes, and what
    /// to sign in to after.
    fn copy_card(&self, setup: &Setup, machines: &Machines, cx: &App) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let from = machines.label(&setup.from);
        let machine = setup.machine.clone();
        let switch = Switch::new("setup-copy")
            .checked(setup.picks.copy)
            .accessibility_label(format!("Copy settings from {from}"))
            .on_click(move |on: &bool, _, cx| {
                let on = *on;
                with_setups(cx, |setups, cx| {
                    setups.pick(&machine, |picks| picks.copy = on, cx);
                });
            });
        let mut card = vec![card_head(
            format!("Copy settings from {from}"),
            None,
            switch,
            cx,
        )];
        let line = |id: &'static str, text: String| {
            div()
                .id(id)
                .aria_label(SharedString::from(text.clone()))
                .text_sm()
                .child(text)
        };
        let Some(sync) = setup.sync().filter(|_| setup.picks.copy) else {
            return section("setup-copy-card", None, card).into_any_element();
        };
        match sync.read(cx).compare() {
            Compare::Idle | Compare::Reading => {
                let why = [&setup.from, &setup.machine]
                    .into_iter()
                    .find_map(|id| machines::unreachable_note(machines, id))
                    .unwrap_or_else(|| "Reading both machines…".to_owned());
                card.push(
                    line("setup-items", why)
                        .text_color(muted)
                        .into_any_element(),
                );
            }
            Compare::Failed(why) => {
                let sync = sync.clone();
                let retry = Button::new("setup-reread")
                    .outline()
                    .label("Retry")
                    .on_click(move |_, _, cx| sync.update(cx, SettingsSync::reread));
                let why = format!("Couldn't read them: {why}");
                card.push(
                    line("setup-items", why)
                        .text_color(muted)
                        .into_any_element(),
                );
                card.push(h_flex().child(retry).into_any_element());
            }
            Compare::Ready { diff, .. } if diff.is_empty() => {
                let same = "Both machines hold the same.".to_owned();
                card.push(
                    line("setup-items", same)
                        .text_color(muted)
                        .into_any_element(),
                );
            }
            Compare::Ready { diff, checked } => {
                let items = line("setup-items", summary(diff, checked)).text_color(muted);
                card.push(items.into_any_element());
                let auths = self.sync.auths.read(cx);
                let after: Vec<SharedString> = sign_ins(diff)
                    .into_iter()
                    .filter(|sign_in| is_signed_out(auths, &setup.machine, sign_in))
                    .map(|sign_in| sign_in.label.into())
                    .collect();
                if !after.is_empty() {
                    let text = format!("Sign in to {} after setup", listed(&after));
                    let after = line("setup-sign-ins", text)
                        .pt_3()
                        .border_t_1()
                        .border_color(cx.theme().border);
                    card.push(after.into_any_element());
                }
                let choose = {
                    let (sync, auths) = (sync.clone(), self.sync.auths.clone());
                    let machine = setup.machine.clone();
                    Button::new("setup-choose")
                        .outline()
                        .label("Choose items…")
                        .on_click(move |_, window, cx| {
                            choose_items(&sync, &auths, &machine, window, cx);
                        })
                };
                card.push(h_flex().child(choose).into_any_element());
            }
        }
        section("setup-copy-card", None, card).into_any_element()
    }

    /// What came of `setup`, a line each: the copy, the links, then the
    /// sign-ins left.
    fn setup_lines(&self, setup: &Setup, show: Show, cx: &Context<'_, Self>) -> Vec<Line> {
        let mut lines = match setup.copy {
            Copied::Off => Vec::new(),
            Copied::Done if show == Show::Unfinished => Vec::new(),
            Copied::Done => vec![Line::new("setup-row-copy", Mark::Done, "Settings copied")],
            Copied::Unfinished => vec![self.uncopied_line(setup, cx)],
        };
        if show == Show::All {
            lines.extend(left_behind(setup, cx));
        }
        let machines = self.machine_list.read(cx);
        if let Some(links) = &setup.links {
            lines.extend(link_lines(setup, links, machines, show, cx));
        }
        for sign_in in &setup.sign_ins {
            if is_signed_out(self.sync.auths.read(cx), &setup.machine, sign_in) {
                lines.push(self.sign_in_line(&setup.machine, sign_in, cx));
            }
        }
        lines
    }

    /// A copy under way, or why it stopped.
    fn uncopied_line(&self, setup: &Setup, cx: &Context<'_, Self>) -> Line {
        const ID: &str = "setup-row-copy";
        let machines = self.machine_list.read(cx);
        let target = machines.label(&setup.machine);
        let sync = setup.sync().map(|sync| sync.read(cx));
        let outcome = sync.and_then(SettingsSync::outcome);
        // Before this run of it, too.
        let mut landed_some = setup.has_copied();
        let why = match (sync, outcome.map(|outcome| &outcome.ran)) {
            (Some(sync), _)
                if sync.busy().is_some() || matches!(sync.compare(), Compare::Reading) =>
            {
                return Line::new(ID, Mark::Busy, "Copying settings");
            }
            (
                _,
                Some(Ran::Written {
                    stale: true,
                    landed,
                    ..
                }),
            ) => {
                landed_some |= *landed > 0;
                Some(format!("{target} changed while copying."))
            }
            (_, Some(Ran::Written { landed, failed, .. })) => {
                landed_some |= *landed > 0;
                let more = failed.len().saturating_sub(1);
                failed.first().map(|failure| {
                    let first = format!("{}: {}", failure.item.label(), failure.reason);
                    if more == 0 {
                        first
                    } else {
                        format!("{first} (and {more} more)")
                    }
                })
            }
            (_, Some(Ran::Unread(why))) => Some(why.clone()),
            (Some(sync), None) => match sync.compare() {
                Compare::Failed(why) => Some(why.to_string()),
                _ => [&setup.from, &setup.machine]
                    .into_iter()
                    .find_map(|id| machines::unreachable_note(machines, id)),
            },
            (None, None) => None,
        };
        let title = if landed_some {
            "Settings not fully copied"
        } else {
            "Settings not copied"
        };
        let retries = setup.can_retry_copy();
        let label = if retries { "Retry" } else { "Choose items…" };
        let machine = setup.machine.clone();
        let again = Button::new("setup-copy-again")
            .outline()
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                let choose = if retries {
                    with_setups(cx, |setups, cx| setups.retry_copy(&machine, cx)) == Some(true)
                } else {
                    with_setups(cx, |setups, cx| setups.choose_again(&machine, cx)).is_some()
                };
                if choose {
                    this.inspect(Some(Inspected::SetUp(machine.clone())), cx);
                }
            }));
        let mut line = Line::new(ID, Mark::Problem, title).control(again);
        line.detail = why;
        line
    }

    /// A profile the new machine isn't signed in to, with what signs it
    /// in there.
    fn sign_in_line(&self, id: &MachineId, sign_in: &SignIn, cx: &Context<'_, Self>) -> Line {
        let ids = format!("setup-sign-in-{}", sign_in.auth);
        let title = format!("Not signed in to {}", sign_in.label);
        let line = Line::new(
            format!("setup-row-sign-in-{}", sign_in.auth),
            Mark::Problem,
            title,
        );
        let auths = self.sync.auths.read(cx);
        let Some(profile) = auths.profile(id, &sign_in.auth) else {
            return line;
        };
        let note = auths.note(id, &sign_in.auth).cloned();
        let login = auths.login(id);
        let logging_in = login.is_some_and(|login| login.auth() == Some(sign_in.auth.as_str()));
        let key = (self.machines.setup.key.as_ref())
            .filter(|(machine, auth, _)| machine == id && *auth == sign_in.auth)
            .map(|(_, _, key)| key);
        let open = key.is_some() || logging_in;
        let control = if open {
            sign_in::controls(
                &ids,
                &self.sync.auths,
                id,
                profile,
                key,
                Size::default(),
                cx,
            )
        } else {
            let (machine, auth, kind) = (id.clone(), sign_in.auth.clone(), profile.kind);
            Button::new(SharedString::from(format!("{ids}-open")))
                .outline()
                .label("Sign in…")
                .accessibility_label(format!("Sign in to {}", sign_in.label))
                // One login at a time per machine.
                .disabled(login.is_some() && kind == AuthKind::Login)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if kind == AuthKind::Login {
                        this.sync
                            .auths
                            .update(cx, |auths, cx| auths.login_to(&machine, &auth, cx));
                    } else {
                        let key = sign_in::key_box("API key", window, cx);
                        key.update(cx, |key, cx| key.focus(window, cx));
                        this.machines.setup.key = Some((machine.clone(), auth.clone(), key));
                    }
                    cx.notify();
                }))
                .into_any_element()
        };
        let control = v_flex()
            .gap(space::PART)
            .child(control)
            .children(note.map(|note| sign_in::note_line(&ids, &note, cx)));
        let mut line = line.control(control);
        line.wide = open;
        line
    }
}

/// A card's title, with `detail` under it, and its `switch`.
fn card_head(title: String, detail: Option<&'static str>, switch: Switch, cx: &App) -> AnyElement {
    h_flex()
        .w_full()
        .justify_between()
        .gap_3()
        .text_sm()
        .child(v_flex().flex_1().min_w_0().child(title).children(
            detail.map(|detail| div().text_color(cx.theme().muted_foreground).child(detail)),
        ))
        .child(div().flex_shrink_0().child(switch))
        .into_any_element()
}

/// The link card of the Set up step, naming the machines `links` links the
/// new one with; `None` with none it can.
fn link_card(setup: &Setup, links: &Links, machines: &Machines, cx: &App) -> Option<AnyElement> {
    let via = (links.step == Step::Waiting).then(|| machines.label(&links.via.machine));
    let peers = (links.peers.iter())
        .filter(|peer| peer.step == Step::Waiting)
        .map(|peer| peer.name.clone().into());
    let names: Vec<SharedString> = via.into_iter().chain(peers).collect();
    if names.is_empty() {
        return None;
    }
    let title = format!("Link to {}", listed(&names));
    let machine = setup.machine.clone();
    let switch = Switch::new("setup-link")
        .checked(setup.picks.link)
        .accessibility_label(title.clone())
        .on_click(move |on: &bool, _, cx| {
            let on = *on;
            with_setups(cx, |setups, cx| {
                setups.pick(&machine, |picks| picks.link = on, cx);
            });
        });
    let access = Some("Agents get full access in both directions.");
    let head = card_head(title, access, switch, cx);
    Some(section("setup-link-card", None, [head]).into_any_element())
}

/// Whether Rho UI reaches the new machine still, with Reconnect.
fn connected_line(id: &MachineId, machine_list: &Entity<Machines>, cx: &App) -> Line {
    const ID: &str = "setup-row-connected";
    let machines = machine_list.read(cx);
    if list::state(machines, id, cx).online() {
        return Line::new(ID, Mark::Done, "Connected");
    }
    let (label, icon) = machines.connect_label(id);
    let (machine_list, action) = (machine_list.clone(), DaemonAction::Connect(id.clone()));
    let connect = Button::new("setup-connect")
        .outline()
        .icon(icon)
        .label(label)
        .on_click(move |_, _, cx| machines::ask(&machine_list, action.clone(), cx));
    let title = format!("Can't reach {}", machines.label(id));
    Line::new(ID, Mark::Problem, title).control(connect)
}

/// The MCP servers that came without the secrets they read.
fn left_behind(setup: &Setup, cx: &App) -> Vec<Line> {
    let target = list::label(&setup.machine, cx);
    (setup.left_secrets().iter())
        .map(|left| {
            let title = format!("{} copied without {}", left.server, secret_names(left));
            let id = format!("setup-row-left-{}", left.server);
            Line::new(id, Mark::Problem, title).detail(left_words(left, &target))
        })
        .collect()
}

/// A button that tries the link with `peer`, or with the machine that
/// vouches for `newcomer`, again.
fn retry_link(newcomer: &MachineId, peer: Option<&Peer>) -> Button {
    let id = peer.map_or("via", |peer| peer.id.as_str());
    let (newcomer, peer) = (newcomer.clone(), peer.map(|peer| peer.id.clone()));
    Button::new(SharedString::from(format!("setup-retry-link-{id}")))
        .outline()
        .label("Retry")
        .on_click(move |_, _, cx| {
            with_setups(cx, |setups, cx| {
                setups.retry_link(&newcomer, peer.as_ref(), cx);
            });
        })
}

/// A line for each of `links`, or one for all when the first, which the
/// rest go through, wasn't made.
fn link_lines(
    setup: &Setup,
    links: &Links,
    machines: &Machines,
    show: Show,
    cx: &App,
) -> Vec<Line> {
    let newcomer = &setup.machine;
    let via_name = machines.label(&links.via.machine).to_string();
    let link_line = |step: &Step, peer: Option<&Peer>| {
        let (name, id) = match peer {
            Some(peer) => (peer.name.clone(), peer.id.as_str()),
            None => (via_name.clone(), links.via.daemon.as_str()),
        };
        let id = format!("setup-row-link-{id}");
        let not_linked = match peer {
            // The rest go through it.
            None if !links.peers.is_empty() => "Not linked to your other machines".to_owned(),
            _ => format!("Not linked to {name}"),
        };
        let retry = || retry_link(newcomer, peer);
        match step {
            Step::Linked => Line::new(id, Mark::Done, format!("Linked to {name}")),
            Step::Restricted { by, whom } => {
                Line::new(id, Mark::Note, not_linked).detail(format!("{by} restricts {whom}"))
            }
            Step::NotAccepted => Line::new(id, Mark::Note, not_linked)
                .detail(format!("{name} doesn't accept linked devices")),
            Step::NoNetwork(which) => Line::new(id, Mark::Problem, not_linked)
                .detail(format!("{which} needs Tailscale or NetBird"))
                .control(
                    h_flex()
                        .gap_3()
                        .child(
                            Link::new("setup-guide")
                                .href(GUIDE)
                                .text_sm()
                                .child("Guide"),
                        )
                        .child(retry()),
                ),
            Step::Failed(why) => Line::new(id, Mark::Problem, not_linked)
                .detail(why.clone())
                .control(retry()),
            Step::Waiting => {
                if peer.is_some_and(|peer| links.waits_for_via(newcomer, peer, machines)) {
                    let newcomer = machines.label(newcomer);
                    return Line::new(id, Mark::Pending, format!("Link to {name} pending")).detail(
                        format!("{newcomer} can't reach {via_name}. Links automatically."),
                    );
                }
                let away = waits_on(newcomer, links, peer, machines, cx);
                let asked = peer.is_some_and(Peer::was_asked);
                match away {
                    Some((who, asleep)) => {
                        let (mark, why) = if asleep {
                            (Mark::Asleep, format!("{who} is asleep"))
                        } else {
                            (Mark::Pending, format!("Can't reach {who}"))
                        };
                        Line::new(id, mark, format!("Link to {name} pending"))
                            .detail(format!("{why}. Links automatically."))
                    }
                    None if asked && !links.is_busy() => Line::new(id, Mark::Problem, not_linked)
                        .detail(format!("{name} didn't answer"))
                        .control(retry()),
                    None => Line::new(id, Mark::Busy, format!("Linking to {name}")),
                }
            }
        }
    };
    let is_shown = |step: &Step| {
        show == Show::All || matches!(step, Step::Waiting | Step::NoNetwork(_) | Step::Failed(_))
    };
    let mut shown = Vec::new();
    if is_shown(&links.step) {
        shown.push(link_line(&links.step, None));
    }
    if matches!(links.step, Step::Linked | Step::Waiting) {
        let peers = links.peers.iter().filter(|peer| is_shown(&peer.step));
        shown.extend(peers.map(|peer| link_line(&peer.step, Some(peer))));
    }
    shown
}

/// The machine a link of `newcomer`'s waits for, and whether it is asleep:
/// itself, the one vouching for it, or `peer`. `None` with all there.
fn waits_on(
    newcomer: &MachineId,
    links: &Links,
    peer: Option<&Peer>,
    machines: &Machines,
    cx: &App,
) -> Option<(String, bool)> {
    let away = |name: String, presence: Presence| {
        (presence != Presence::Online).then(|| (name, presence.is_asleep()))
    };
    let of = |id: &MachineId| {
        let presence = machines.presence(id, KnownDaemons::of(id, cx).as_ref());
        away(machines.label(id).to_string(), presence)
    };
    if let Some(waits) = of(newcomer) {
        return Some(waits);
    }
    let Some(peer) = peer else {
        return of(&links.via.machine);
    };
    if links.step == Step::Waiting {
        if let Some(waits) = of(&links.via.machine) {
            return Some(waits);
        }
    }
    let listed = machines.live_links(&links.via.machine);
    let said = (listed.iter())
        .find(|link| link.machine == peer.id)
        .and_then(|link| Presence::of_link(&link.state));
    let presence = said.unwrap_or_else(|| {
        let known = KnownDaemons::all(cx);
        let machine = (known.into_iter())
            .find(|(_, daemon)| *daemon == peer.id)
            .map_or_else(|| MachineId::linked(&peer.id), |(machine, _)| machine);
        machines.presence(&machine, Some(&peer.id))
    });
    away(peer.name.clone(), presence)
}

/// The dialog to pick what to copy.
struct ChooseItems {
    sync: Entity<SettingsSync>,
    auths: Entity<Auths>,
    machine: MachineId,
    _subscriptions: [Subscription; 2],
}

/// Opens the dialog to pick what `sync` copies to `machine`.
fn choose_items(
    sync: &Entity<SettingsSync>,
    auths: &Entity<Auths>,
    machine: &MachineId,
    window: &mut Window,
    cx: &mut App,
) {
    let content = cx.new(|cx| ChooseItems {
        sync: sync.clone(),
        auths: auths.clone(),
        machine: machine.clone(),
        _subscriptions: [
            cx.observe(sync, |_, _, cx| cx.notify()),
            cx.observe(auths, |_, _, cx| cx.notify()),
        ],
    });
    crate::confirm::open_dialog(window, cx, move |dialog, window, _| {
        let content = content.clone();
        dialog
            .entrance(DialogEntrance::Fade)
            .title("Choose items")
            .w(window.rem_size() * CHOOSE_REMS)
            .content(move |body, _, _| body.child(content.clone()))
    });
}

impl Render for ChooseItems {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> impl gpui_kit::IntoElement {
        let label = list::label(&self.machine, cx);
        let target = Target {
            machine: &self.machine,
            label: &label,
            auths: &self.auths,
        };
        let groups: Vec<AnyElement> = match self.sync.read(cx).compare() {
            Compare::Ready { diff, checked } => diff
                .groups
                .iter()
                .map(|group| diff_section(group, checked, &target, &self.sync, cx))
                .collect(),
            Compare::Idle | Compare::Reading | Compare::Failed(_) => {
                vec![Spinner::new().into_any_element()]
            }
        };
        v_flex()
            .id("setup-choose-items")
            .test_support()
            .gap_4()
            .child(
                v_flex()
                    .gap_4()
                    // The dialog's title and button stay in sight.
                    .max_h(window.viewport_size().height * 0.6)
                    .overflow_y_scrollbar()
                    .children(groups),
            )
            .child(
                h_flex().justify_end().child(
                    Button::new("setup-chosen")
                        .primary()
                        .label("Done")
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    }
}
