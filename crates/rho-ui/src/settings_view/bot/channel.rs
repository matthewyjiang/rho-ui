//! A channel's row on the Bot page: its name, which opens its session, and
//! who may do something there; unfolded, the model it runs on, what each
//! account may do, the mode its work runs in, the lead that gets it and what
//! the bot may read, each with what changes it.

mod folders;
mod lead;
mod mode;
mod model;

use std::rc::Rc;

pub(super) use model::ChannelModel;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::PopupMenuItem,
    setting::{RenderOptions, SettingItem},
    switch::Switch,
    tag::Tag,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, AxisExt as _, Disableable as _, Icon, Side, Sizable as _,
    StyledExt as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _, Styled, Window,
};
use rho_ui_core::{BotAccount, BotChannel, BotChannelChange, BotLevel};

use super::{super::controls::more_button, delete, head, pick, BotFields, Choice, OpenBot, View};
use crate::{
    bot::{ending, BotKey, Bots},
    design::{space, LIST_ROW, TOOL},
    machines::{MachineId, MachineTag, Machines},
    menus::DropdownMenu as _,
    projects::Projects,
    sidebar::SidebarView,
    title_bar::whole_on_hover,
    workspaces::Workspaces,
};

/// How wide the level's column is, and the default mode's button: "Can start
/// work" and its caret.
const LEVEL_WIDTH: Rems = rems(9.);

/// The levels an account can be given, with what each lets it do.
const LEVELS: [(BotLevel, &str); 3] = [
    (BotLevel::None, "Ignored"),
    (BotLevel::Ask, "Gets answers"),
    (BotLevel::Work, "Answers, and work you approve"),
];

fn level_name(level: BotLevel) -> &'static str {
    match level {
        BotLevel::None => "No access",
        BotLevel::Ask => "Can ask",
        BotLevel::Work => "Can start work",
        // One a newer rho sends.
        _ => "Other",
    }
}

fn account_icon(account: &BotAccount) -> Lucide {
    if account.bot {
        Lucide::Bot
    } else {
        Lucide::User
    }
}

#[derive(Clone)]
pub(super) struct ChannelRow {
    bots: Entity<Bots>,
    sidebar: Entity<SidebarView>,
    workspaces: Entity<Workspaces>,
    projects: Entity<Projects>,
    machines: Entity<Machines>,
    open: OpenBot,
    view: View,
    key: BotKey,
    revision: std::rc::Weak<()>,
    channel: BotChannel,
    /// `#agents`.
    name: SharedString,
    /// Who has a level there, or why the bot can't answer there.
    who: SharedString,
    can_answer: bool,
    unfolded: bool,
    model: Option<Entity<ChannelModel>>,
}

/// A setting of the channel that is on or off.
struct Toggle {
    /// Its part of the switch's id.
    id: &'static str,
    label: &'static str,
    /// What to know before changing it.
    help: Option<&'static str>,
    /// What a refusal says couldn't be changed.
    what: &'static str,
    on: bool,
    /// What a click asks for.
    change: BotChannelChange,
}

impl ChannelRow {
    pub(super) fn new(
        fields: &BotFields,
        machine: &BotKey,
        channel: &BotChannel,
        view: View,
        revision: std::rc::Weak<()>,
    ) -> Self {
        let who = if channel.missing {
            // Discord doesn't tell the two apart.
            "Deleted, or the bot can't see it".to_owned()
        } else if let Some(permission) = &channel.lacks {
            format!("Needs {permission}")
        } else {
            let names = channel.accounts.iter().map(|account| {
                if account.owner {
                    "You"
                } else {
                    account.name.as_str()
                }
            });
            names.collect::<Vec<_>>().join(", ")
        };
        Self {
            bots: fields.bots.clone(),
            sidebar: fields.sidebar.clone(),
            workspaces: fields.workspaces.clone(),
            projects: fields.projects.clone(),
            machines: fields.machines.clone(),
            open: Rc::clone(&fields.open),
            view,
            key: machine.clone(),
            revision,
            name: format!("#{}", channel.name).into(),
            who: who.into(),
            can_answer: !channel.missing && channel.lacks.is_none(),
            unfolded: (fields.unfolded).contains(&(machine.clone(), channel.id.clone())),
            model: (fields.models.get(&(machine.clone(), channel.id.clone()))).cloned(),
            channel: channel.clone(),
        }
    }

    fn id(&self, part: &str) -> SharedString {
        self.key
            .element(&format!("bot-channel-{part}-{}", self.channel.id))
    }

    pub(super) fn item(self) -> SettingItem {
        let keywords = [
            self.name.clone(),
            self.channel.server.name.clone().into(),
            self.who.clone(),
        ];
        SettingItem::render(move |options, _, cx| self.render(options, cx)).keywords(keywords)
    }

    fn render(&self, options: &RenderOptions, cx: &App) -> AnyElement {
        let narrow = options.layout().is_vertical();
        let parts = self.unfolded.then(|| {
            let model = self.model.clone().map(IntoElement::into_any_element);
            let rest = (self.lead(cx).into_iter())
                .chain(self.default_mode(cx))
                .chain(
                    self.switches()
                        .map(|toggle| self.switch(toggle, options, cx)),
                );
            let settings = (model.into_iter()).chain(rest.map(IntoElement::into_any_element));
            let settings: Vec<_> = settings.collect();
            v_flex()
                .w_full()
                .gap_4()
                // Under the names.
                .when(!narrow, Styled::pl_7)
                // An older Rho has none.
                .children((!settings.is_empty()).then(|| v_flex().children(settings)))
                .child(self.people(options, cx))
                .child(self.can_read(options, cx))
        });
        ruled(cx)
            .id(self.id("row"))
            .test_support()
            .aria_label(self.who.clone())
            .gap(space::GROUP)
            .text_sm()
            .child(head(self.chevron(), self.heading(cx), self.menu()))
            .children(parts)
            .into_any_element()
    }

    /// What the owner switches on or off here, but for what this Rho is too
    /// old to change.
    fn switches(&self) -> impl Iterator<Item = Toggle> + '_ {
        let work = self.channel.work_approval.as_ref().map(|approval| Toggle {
            id: "work-approval",
            label: "Ask me before work starts",
            help: None,
            what: "work approval",
            on: approval.required,
            change: BotChannelChange::WorkApproval {
                revision: approval.revision.clone(),
                required: !approval.required,
            },
        });
        let posts = self.channel.post_approval.as_ref().map(|approval| Toggle {
            id: "post-approval",
            label: "Ask me before the bot posts",
            help: None,
            what: "post approval",
            on: approval.required,
            change: BotChannelChange::PostApproval {
                revision: approval.revision.clone(),
                required: !approval.required,
            },
        });
        let web = self.channel.web_access.map(|allowed| Toggle {
            id: "web-access",
            label: "Web access",
            help: Some(
                "Anyone who can ask here can have the bot search the web at your cost. \
                 What it reads here could end up in a search.",
            ),
            what: "web access",
            on: allowed,
            change: BotChannelChange::WebAccess(!allowed),
        });
        let shell = self.channel.shell_access.map(|allowed| Toggle {
            id: "shell-access",
            label: "Shell access",
            help: Some(
                "Let the bot run commands in an offline sandbox. Anyone who can ask here can \
                 then read this machine's system settings, on Windows also the environment \
                 variables saved for your account, and the shared projects' whole Git history: \
                 also deleted files, stashes and anything ever staged.",
            ),
            what: "shell access",
            on: allowed,
            change: BotChannelChange::ShellAccess(!allowed),
        });
        let switches = [work, posts, web, shell].into_iter().flatten();
        switches.filter(|_| self.key.id.is_some())
    }

    fn switch(&self, toggle: Toggle, options: &RenderOptions, cx: &App) -> Div {
        let Toggle {
            id,
            label,
            help,
            what,
            on,
            change,
        } = toggle;
        let bots = self.bots.read(cx);
        let pending = bots.pending(&self.key, &self.channel.id, &change);
        let submit = self.changes(change, format!("Couldn't change {what} for {}", self.name));
        let switch = Switch::new(self.id(id))
            .accessibility_label(format!("{label} in {}", self.name))
            .checked(on)
            .disabled(pending)
            .with_size(options.size())
            .on_click(move |_, window, cx| submit(window, cx));
        setting(label, switch, help, cx)
    }

    fn chevron(&self) -> Button {
        let (view, machine, id) = (self.view.clone(), self.key.clone(), self.channel.id.clone());
        let (icon, does) = if self.unfolded {
            (Lucide::ChevronDown, "Hide")
        } else {
            (Lucide::ChevronRight, "Show")
        };
        Button::new(self.id("fold"))
            .ghost()
            .with_size(TOOL)
            .icon(icon)
            .accessibility_label(format!("{does} who can use {}", self.name))
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.toggle_channel(&machine, &id, window, cx);
                });
            })
    }

    /// Its name and server, and who may do something there, which open its
    /// session. Why the bot can't answer there goes under them.
    fn heading(&self, cx: &App) -> Button {
        let theme = cx.theme();
        let (open, machine) = (Rc::clone(&self.open), self.key.clone());
        let id = self.channel.id.clone();
        let names = h_flex()
            .min_w_0()
            .gap(space::SIBLING)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_medium()
                    .text_color(theme.foreground)
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(self.channel.server.name.clone())),
            );
        // Its people are listed right below while it is open.
        let people = (self.can_answer && !self.unfolded).then(|| {
            div()
                .min_w_0()
                .truncate()
                .text_color(theme.muted_foreground)
                .child(self.who.clone())
        });
        Button::new(self.id("open"))
            .text()
            .flex_1()
            .min_w_0()
            .accessibility_label(format!("Open the session of {}", self.name))
            .child(
                // A button would set these tighter than text elsewhere.
                v_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .line_height(rems(1.25))
                    // Its people go under the names where they don't fit.
                    .child(
                        h_flex()
                            .w_full()
                            .min_h_6()
                            .flex_wrap()
                            .gap_x(space::GROUP)
                            .child(names)
                            .children(people),
                    )
                    .when(!self.can_answer, |body| {
                        body.child(
                            div()
                                .max_w_full()
                                .truncate()
                                .text_color(theme.warning)
                                .child(self.who.clone()),
                        )
                    }),
            )
            .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                open(&machine, Some(&id), window, cx);
            })
    }

    /// Asks for `change`, and tells `failed` if the answer is no.
    fn changes(
        &self,
        change: BotChannelChange,
        failed: String,
    ) -> impl Fn(&mut Window, &mut App) + Clone + 'static {
        let (bots, machine, id) = (self.bots.clone(), self.key.clone(), self.channel.id.clone());
        let revision = std::rc::Weak::clone(&self.revision);
        move |window, cx| {
            if !super::current(&revision, window, cx) {
                return;
            }
            bots.update(cx, |bots, cx| {
                bots.change(&machine, &id, change.clone(), failed.clone(), window, cx);
            });
        }
    }

    fn menu(&self) -> impl IntoElement {
        let (bots, machine) = (self.bots.clone(), self.key.clone());
        let (id, name) = (self.channel.id.clone(), self.name.clone());
        let revision = std::rc::Weak::clone(&self.revision);
        more_button(self.id("menu"), &self.name)
            .with_size(TOOL)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let (bots, machine) = (bots.clone(), machine.clone());
                let (id, name) = (id.clone(), name.clone());
                let revision = std::rc::Weak::clone(&revision);
                menu.item(crate::menus::remove().on_click(move |_, window, cx| {
                    if !super::current(&revision, window, cx) {
                        return;
                    }
                    let part = delete::Part::Channel(id.clone());
                    delete::ask(&bots, &machine, part, &name, window, cx);
                }))
            })
    }

    /// Who has a level there, each with what changes it.
    fn people(&self, options: &RenderOptions, cx: &App) -> Div {
        let accounts = &self.channel.accounts;
        let rows = accounts.iter().map(|account| {
            let tag = match account {
                account if account.owner => Some("You"),
                account if account.bot => Some("Bot"),
                _ => None,
            };
            let same = accounts.iter().filter(|other| other.name == account.name);
            // Only their ids tell two of one name apart.
            let ids: Vec<_> = same.map(|other| other.id.as_str()).collect();
            let id = (ids.len() > 1).then_some(account.id.as_str());
            Line {
                id: self
                    .key
                    .element(&format!("bot-account-{}-{}", self.channel.id, account.id))
                    .to_string(),
                icon: account_icon(account),
                name: account.name.clone(),
                told_by: id.map(|id| (ending(id, &ids), id.to_owned())),
                tag,
                machine: None,
                unusable: None,
            }
            .render(self.level(account, id, cx), options, cx)
        });
        let (bots, machine, id) = (self.bots.clone(), self.key.clone(), self.channel.id.clone());
        let add = add_button(self.id("add-account"), "Add person…")
            .accessibility_label(format!("Add person to {}", self.name))
            .on_click(move |_, window, cx| add_account(&bots, &machine, &id, window, cx));
        part("People", add, cx).children(rows)
    }

    /// What `account` may do: the level asked for until its answer comes,
    /// then the one it has. The owner's is fixed. `id` is said where another
    /// has its name.
    fn level(&self, account: &BotAccount, id: Option<&str>, cx: &App) -> AnyElement {
        let state = self.bots.read(cx);
        let asked = state.asked_level(&self.key, &self.channel.id, &account.id);
        let level = asked.unwrap_or(account.level);
        let column = div().w(LEVEL_WIDTH).flex_shrink_0();
        if account.owner {
            // In the frame of a button, unseen, for its text to line up.
            return column
                .px_2()
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .text_color(cx.theme().muted_foreground)
                .child(level_name(level))
                .into_any_element();
        }
        let called = match id {
            Some(id) => format!("{} ({id})", account.name),
            None => account.name.clone(),
        };
        let failed = format!("Couldn't change what {called} can do");
        let set: Vec<_> = LEVELS
            .into_iter()
            .map(|(level, means)| {
                let means = match (level, &self.channel.work_approval) {
                    (BotLevel::Work, Some(approval)) if !approval.required => {
                        "Answers and work requests"
                    }
                    _ => means,
                };
                let account = account.id.clone();
                let change = BotChannelChange::Level { account, level };
                (
                    level_name(level),
                    means,
                    self.changes(change, failed.clone()),
                )
            })
            .collect();
        let button = Button::new(
            self.key
                .element(&format!("bot-level-{}-{}", self.channel.id, account.id)),
        )
        .outline()
        .with_size(TOOL)
        .w_full()
        .justify_between()
        .child(level_name(level))
        .accessibility_label(format!("{called}: {}", level_name(level)))
        .dropdown_caret(true)
        .disabled(asked.is_some())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            set.iter()
                .fold(menu.check_side(Side::Right), |menu, (name, means, set)| {
                    let set = set.clone();
                    let (name, means) = (*name, *means);
                    menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            let muted = cx.theme().muted_foreground;
                            let means = div().text_xs().text_color(muted).child(means);
                            v_flex().flex_grow_1().py_1().child(name).child(means)
                        })
                        .accessibility_label(format!("{name}: {means}"))
                        .checked(name == level_name(level))
                        .on_click(move |_, window, cx| set(window, cx)),
                    )
                })
        });
        column.child(button).into_any_element()
    }
}

/// Offers those who wrote in `channel` of late and have no level there, to
/// give them one: at first, to ask.
fn add_account(
    bots: &Entity<Bots>,
    machine: &BotKey,
    channel: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let channel = channel.to_owned();
    pick::open(
        bots,
        machine,
        pick::Words {
            placeholder: "Search people and bots",
            nothing: "Nobody else wrote here lately",
            note: None,
        },
        window,
        cx,
        async move |daemon, _| {
            let accounts = daemon.bot_channel_writers(&channel).await?;
            let new = accounts
                .into_iter()
                .filter(|account| account.level == BotLevel::None);
            Ok(new
                .map(|account| Choice {
                    icon: account_icon(&account),
                    label: account.name.into(),
                    // Two may share a name, so their ids tell them apart.
                    detail: Some(account.id.clone().into()),
                    tag: account.bot.then_some("Bot"),
                    machine: None,
                    id: account.id.clone(),
                    channel: channel.clone(),
                    change: BotChannelChange::Level {
                        account: account.id,
                        level: BotLevel::Ask,
                    },
                })
                .collect())
        },
    );
}

/// The place of a row under the bot's, with a line above it.
pub(super) fn ruled(cx: &App) -> Div {
    v_flex()
        .w_full()
        // As far below its line as the group keeps it above.
        .pt_4()
        .border_t_1()
        .border_color(cx.theme().border)
}

/// What to know before changing a setting, under it.
fn hint(text: &'static str, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

/// The rows named `name`, which follow, with `add` for another.
fn part(name: &'static str, add: Button, cx: &App) -> Div {
    let name = div().text_color(cx.theme().muted_foreground).child(name);
    let line = h_flex().h(LIST_ROW).justify_between();
    v_flex().child(line.child(name).child(add))
}

/// The setting `label` with `control` at the end of its line, and under it
/// the `help` to know before changing it.
fn setting(
    label: &'static str,
    control: impl IntoElement,
    help: Option<&'static str>,
    cx: &App,
) -> Div {
    let line = h_flex()
        .min_h(LIST_ROW)
        .gap(space::GROUP)
        .child(div().flex_1().min_w_0().child(label))
        .child(control);
    v_flex()
        .child(line)
        .children(help.map(|help| hint(help, cx).pb(space::PART)))
}

/// A row of a part, which names what it is. All are one line and as tall,
/// whatever they hold; but on a narrow page, why one can't be used goes
/// under its name.
struct Line {
    id: String,
    icon: Lucide,
    name: String,
    /// What tells it from another of its name, short and whole.
    told_by: Option<(String, String)>,
    tag: Option<&'static str>,
    /// The machine it is on, where that tells something.
    machine: Option<MachineTag>,
    /// Why it can't be used now.
    unusable: Option<&'static str>,
}

impl Line {
    /// The row, with `control` at its end.
    fn render(self, control: impl IntoElement, options: &RenderOptions, cx: &App) -> AnyElement {
        let narrow = options.layout().is_vertical();
        let name = div().id(SharedString::from(format!("{}-name", self.id)));
        let told_by = self.told_by.map(|(short, whole)| {
            div()
                .id(SharedString::from(format!("{}-told-by", self.id)))
                .flex_shrink_0()
                .text_color(cx.theme().muted_foreground)
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                .child(short)
        });
        let tag = self.tag.map(|tag| Tag::secondary().small().child(tag));
        let muted = cx.theme().muted_foreground;
        let unusable = self.unusable.map(|why| {
            div()
                .id(SharedString::from(format!("{}-unusable", self.id)))
                .test_support()
                .aria_label(why)
                .flex_shrink_0()
                .child(why)
        });
        let machine = self.machine.map(|machine| {
            let id = SharedString::from(format!("{}-machine", self.id));
            machine.element(id, Some(pick::MACHINE_WIDTH), cx.theme())
        });
        let (under, beside) = if narrow {
            (unusable, None)
        } else {
            (None, unusable)
        };
        let name = h_flex()
            .w_full()
            .gap(space::SIBLING)
            .child(whole_on_hover(name, self.name.into()))
            .children(told_by)
            .children(tag.map(Styled::flex_shrink_0));
        h_flex()
            .id(SharedString::from(self.id))
            .test_support()
            .w_full()
            .min_h(LIST_ROW)
            .when(under.is_some(), |row| row.py(space::PART))
            .gap(space::SIBLING)
            .when(self.unusable.is_some(), |row| row.text_color(muted))
            .child(Icon::new(self.icon).small().flex_shrink_0())
            .child(v_flex().flex_1().min_w_0().child(name).children(under))
            .children(beside)
            .children(machine)
            .child(control)
            .into_any_element()
    }
}

fn add_button(id: SharedString, label: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .with_size(TOOL)
        .icon(Lucide::Plus)
        .label(label)
}
