//! A bot's channel in Settings: its row among the bot's channels, which opens
//! its page, and that page, with the work the bot takes there, who may ask
//! it, what it may read, and what else it may do.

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
    menu::PopupMenu,
    setting::SettingItem,
    switch::Switch,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, relative, rems, Anchor, AnyElement, App, Div, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _, Styled,
    Window,
};
use rho_ui_core::{folders::PathStyle, BotAccount, BotChannel, BotChannelChange, BotLevel};

use super::{
    super::{
        controls::more_button,
        navigation::{row, Destination, Section, ROW},
    },
    add_to_section, delete, pick, BotFields, Choice, OpenBot, View,
};
use crate::{
    badge::{self, Badge},
    bot::{ending, BotKey, Bots},
    confirm::{Confirmation, Stakes},
    design::{space, FIELD},
    machines::{MachineId, MachineTag, Machines, THIS_MACHINE},
    menus::DropdownMenu as _,
    projects::Projects,
    sidebar::SidebarView,
    title_bar::whole_on_hover,
    window_fit::Room,
    workspaces::Workspaces,
};

/// How wide the buttons that show a setting of the channel are, 312 px: room
/// for a lead's title.
const VALUE_WIDTH: Rems = rems(19.5);

/// The most of its row such a button takes, which leaves the label whole.
const VALUE_SHARE: f32 = 0.6;

/// How wide the level's column is, 160 px.
const LEVEL_WIDTH: Rems = rems(10.);

/// The least width of a name beside its control, 96 px.
const NAME_ROOM: Rems = rems(6.);

/// The mark before a name in a list, 20 px.
const MARK: Rems = rems(1.25);

/// What the page's settings are called, which the search finds its row by.
const MODEL: &str = "Model";
const LEAD: &str = "Lead";
const DEFAULT_MODE: &str = "Default mode";
const PEOPLE: &str = "People";
const CAN_READ: &str = "Can read";
const ACCESS: &str = "Access";

/// How tall a channel's row is, 44 px.
const CHANNEL_ROW: Rems = rems(2.75);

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

/// The page of a channel that is open.
pub(in super::super) struct ChannelPage {
    pub(in super::super) key: BotKey,
    /// The channel's.
    pub(super) id: String,
    /// `#agents`, and where that is.
    pub(in super::super) name: SharedString,
    pub(in super::super) server: SharedString,
    /// While its machine is connected.
    pub(super) model: Option<Entity<ChannelModel>>,
}

impl ChannelPage {
    pub(super) fn new(key: &BotKey, channel: &BotChannel) -> Self {
        Self {
            key: key.clone(),
            id: channel.id.clone(),
            name: called(channel),
            server: channel.server.name.clone().into(),
            model: None,
        }
    }

    /// Takes the names that `channel` has now.
    pub(super) fn update(&mut self, channel: &BotChannel) {
        self.name = called(channel);
        self.server = channel.server.name.clone().into();
    }
}

fn called(channel: &BotChannel) -> SharedString {
    format!("#{}", channel.name).into()
}

/// A channel's settings as Rho has them, with what changes them.
#[derive(Clone)]
pub(super) struct ChannelSettings {
    bots: Entity<Bots>,
    sidebar: Entity<SidebarView>,
    workspaces: Entity<Workspaces>,
    projects: Entity<Projects>,
    machines: Entity<Machines>,
    open: OpenBot,
    key: BotKey,
    revision: std::rc::Weak<()>,
    channel: BotChannel,
    /// `#agents`.
    name: SharedString,
    /// Why the bot can't answer there.
    trouble: Option<SharedString>,
}

/// A setting of the channel that is on or off.
#[derive(Clone)]
struct Toggle {
    /// Its part of the switch's id.
    id: &'static str,
    label: &'static str,
    /// What a refusal says couldn't be changed.
    what: &'static str,
    on: bool,
    /// What a click asks for.
    change: BotChannelChange,
}

impl ChannelSettings {
    pub(super) fn new(
        fields: &BotFields,
        machine: &BotKey,
        channel: &BotChannel,
        revision: std::rc::Weak<()>,
    ) -> Self {
        let trouble = if channel.missing {
            // Discord doesn't tell the two apart.
            Some("Deleted, or the bot can't see it".into())
        } else {
            let lacks = channel.lacks.as_ref();
            lacks.map(|permission| format!("Needs {permission}").into())
        };
        Self {
            bots: fields.bots.clone(),
            sidebar: fields.sidebar.clone(),
            workspaces: fields.workspaces.clone(),
            projects: fields.projects.clone(),
            machines: fields.machines.clone(),
            open: Rc::clone(&fields.open),
            key: machine.clone(),
            revision,
            name: called(channel),
            trouble,
            channel: channel.clone(),
        }
    }

    fn id(&self, part: &str) -> SharedString {
        self.key
            .element(&format!("bot-channel-{part}-{}", self.channel.id))
    }

    /// What the search finds the channel by: what it is called, and all that
    /// its page has.
    fn words(&self) -> Vec<SharedString> {
        let toggles = self.approvals().into_iter().chain(self.access());
        let toggles: Vec<_> = toggles.map(|toggle| toggle.label).collect();
        let access = self.access().first().map(|_| ACCESS);
        let accounts = self.channel.accounts.iter().map(|account| &account.name);
        let notes = self.channel.can_read.iter();
        let notes = notes.filter_map(|folder| folder.lead.as_ref());
        let named = accounts.chain(notes).chain([&self.channel.server.name]);
        let folders = self.channel.can_read.iter();
        let folders = folders.map(|folder| crate::repo::folder_name(&folder.path));
        [
            self.name.clone(),
            MODEL.into(),
            PEOPLE.into(),
            CAN_READ.into(),
        ]
        .into_iter()
        .chain(self.trouble.clone())
        .chain(self.has_lead().then(|| LEAD.into()))
        .chain(self.has_mode().then(|| DEFAULT_MODE.into()))
        .chain(toggles.into_iter().chain(access).map(SharedString::from))
        .chain(named.cloned().chain(folders).map(SharedString::from))
        .collect()
    }

    /// Its row among the bot's channels, which opens its page in `view`, and
    /// the words that find it.
    pub(super) fn row(self, view: View) -> (SettingItem, Vec<SharedString>) {
        let words = self.words();
        let item = row(words.clone(), move |_, _, cx| self.link(view.clone(), cx));
        (item, words)
    }

    fn link(&self, view: View, cx: &App) -> Button {
        let theme = cx.theme();
        let server = SharedString::from(self.channel.server.name.clone());
        let label = [Some(&self.name), Some(&server), self.trouble.as_ref()];
        let label: Vec<_> = label.into_iter().flatten().map(|it| &**it).collect();
        let label = label.join(", ");
        let names = h_flex()
            .flex_wrap()
            .gap_x(space::SIBLING)
            .child(div().min_w_0().child(self.name.clone()))
            .child(
                div()
                    .min_w_0()
                    .text_color(theme.muted_foreground)
                    .child(server),
            );
        let trouble = self.trouble.clone();
        let trouble = trouble.map(|why| div().text_color(theme.warning).child(why));
        let (key, channel) = (self.key.clone(), self.channel.clone());
        Button::new(self.id("row"))
            .ghost()
            .accessibility_label(label)
            // Its text on the page's edge, and its frame around it.
            .mx(-space::SIBLING)
            .px(space::SIBLING)
            .h_auto()
            .min_h(CHANNEL_ROW)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(space::GROUP)
                    .text_sm()
                    .line_height(rems(1.25))
                    .whitespace_normal()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .child(names)
                            .children(trouble),
                    )
                    .child(
                        Icon::new(Lucide::ChevronRight)
                            .small()
                            .flex_shrink_0()
                            .text_color(theme.muted_foreground),
                    ),
            )
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.open_channel(&key, &channel, window, cx);
                });
            })
    }

    /// Its page, with the `model` it runs on.
    pub(super) fn page(self, model: Option<Entity<ChannelModel>>) -> Destination {
        let this = Rc::new(self);
        let trouble = this.trouble.clone().map(|why| {
            let id = this.id("trouble");
            Section::new().rows([row([], move |_, _, cx| {
                div()
                    .id(id.clone())
                    .test_support()
                    .aria_label(why.clone())
                    .py_2()
                    .text_sm()
                    .text_color(cx.theme().warning)
                    .child(why.clone())
            })])
        });
        let work: Vec<_> = (model.map(|model| row([], move |_, _, _| model.clone())))
            .into_iter()
            .chain((this.has_lead()).then(|| this.drawn(Self::lead)))
            .chain((this.has_mode()).then(|| this.drawn(Self::default_mode)))
            .chain(
                this.approvals()
                    .into_iter()
                    .map(|toggle| this.toggle(toggle)),
            )
            .collect();
        // An older Rho has none.
        let work = (!work.is_empty()).then(|| Section::named("Work").rows(work));
        let access: Vec<_> = (this.access().into_iter())
            .map(|toggle| this.toggle(toggle))
            .collect();
        let access = (!access.is_empty()).then(|| Section::named(ACCESS).rows(access));
        let sections = (trouble.into_iter())
            .chain(work)
            .chain([this.people(), this.can_read()])
            .chain(access);
        Destination::new()
            .groups(sections)
            .action(&[], move |_, _| this.menu())
    }

    /// A row that `draw` draws.
    fn drawn(self: &Rc<Self>, draw: impl Fn(&Self, &Window, &App) -> Div + 'static) -> SettingItem {
        let this = Rc::clone(self);
        row([], move |_, window, cx| draw(&this, window, cx))
    }

    /// What of its work the owner is asked about first, but for what this Rho
    /// is too old to change.
    fn approvals(&self) -> Vec<Toggle> {
        let work = self.channel.work_approval.as_ref().map(|approval| Toggle {
            id: "work-approval",
            label: "Ask before work starts",
            what: "work approval",
            on: approval.required,
            change: BotChannelChange::WorkApproval {
                revision: approval.revision.clone(),
                required: !approval.required,
            },
        });
        let posts = self.channel.post_approval.as_ref().map(|approval| Toggle {
            id: "post-approval",
            label: "Ask before posting",
            what: "post approval",
            on: approval.required,
            change: BotChannelChange::PostApproval {
                revision: approval.revision.clone(),
                required: !approval.required,
            },
        });
        self.of_this_rho([work, posts])
    }

    /// What the bot may do there beyond answering, each a risk.
    fn access(&self) -> Vec<Toggle> {
        let web = self.channel.web_access.map(|allowed| Toggle {
            id: "web-access",
            label: "Web access",
            what: "web access",
            on: allowed,
            change: BotChannelChange::WebAccess(!allowed),
        });
        let shell = self.channel.shell_access.map(|allowed| Toggle {
            id: "shell-access",
            label: "Shell access",
            what: "shell access",
            on: allowed,
            change: BotChannelChange::ShellAccess(!allowed),
        });
        self.of_this_rho([web, shell])
    }

    fn of_this_rho(&self, toggles: [Option<Toggle>; 2]) -> Vec<Toggle> {
        let known = toggles.into_iter().flatten();
        known.filter(|_| self.key.id.is_some()).collect()
    }

    fn toggle(self: &Rc<Self>, toggle: Toggle) -> SettingItem {
        self.drawn(move |this, _, cx| this.switch(&toggle, cx))
    }

    fn switch(&self, toggle: &Toggle, cx: &App) -> Div {
        let Toggle {
            id,
            label,
            what,
            on,
            ref change,
        } = *toggle;
        let pending = (self.bots.read(cx)).pending(&self.key, &self.channel.id, change);
        let submit = self.changes(
            change.clone(),
            format!("Couldn't change {what} for {}", self.name),
        );
        let (this, change) = (self.clone(), change.clone());
        let switch = Switch::new(self.id(id))
            .accessibility_label(format!("{label} in {}", self.name))
            .checked(on)
            .disabled(pending)
            .with_size(FIELD)
            .on_click(move |_, window, cx| match this.risk(&change, cx) {
                Some(question) => {
                    question.ask(window, cx, submit.clone());
                }
                None => submit(window, cx),
            });
        line(label, switch)
    }

    /// The question before `change`, where it lets others do more.
    fn risk(&self, change: &BotChannelChange, cx: &App) -> Option<Confirmation> {
        let name = &self.name;
        let (title, consequence) = match change {
            BotChannelChange::WebAccess(true) => (
                format!("Let the bot search the web from {name}?"),
                format!(
                    "Anyone who can ask the bot in {name} can have it search the web at your \
                     cost. Anything the bot can read in this channel could end up in a search."
                ),
            ),
            BotChannelChange::ShellAccess(true) => {
                let machine = &self.key.machine;
                let on = if machine.is_local() {
                    THIS_MACHINE.into()
                } else {
                    self.machines.read(cx).label(machine)
                };
                let is_windows = match self.workspaces.read(cx).path_style(machine) {
                    PathStyle::Windows => true,
                    PathStyle::Native => cfg!(windows),
                    PathStyle::Posix => false,
                };
                let reads = if is_windows {
                    "system settings and your account's saved environment variables, plus"
                } else {
                    "system settings and"
                };
                (
                    format!("Let the bot run commands from {name}?"),
                    format!(
                        "Commands run in an offline sandbox. Anyone who can ask the bot in \
                         {name} can still read {on}'s {reads} the full Git history of shared \
                         projects, including deleted files, stashes and anything ever staged."
                    ),
                )
            }
            _ => return None,
        };
        Some(Confirmation {
            icon: Lucide::ShieldAlert,
            stakes: Stakes::Risk,
            title: title.into(),
            consequence: consequence.into(),
            confirm: "Turn on".into(),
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
        let (bots, machine, open) = (self.bots.clone(), self.key.clone(), Rc::clone(&self.open));
        let (id, name) = (self.channel.id.clone(), self.name.clone());
        let revision = std::rc::Weak::clone(&self.revision);
        more_button(self.id("menu"), &self.name)
            .with_size(FIELD)
            // The dialog's close button is right after it.
            .mr_0()
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let (bots, machine) = (bots.clone(), machine.clone());
                let (id, name) = (id.clone(), name.clone());
                let revision = std::rc::Weak::clone(&revision);
                let session = {
                    let (open, machine, id) = (Rc::clone(&open), machine.clone(), id.clone());
                    move |_: &_, window: &mut Window, cx: &mut App| {
                        window.close_dialog(cx);
                        open(&machine, Some(&id), window, cx);
                    }
                };
                menu.item(
                    crate::menus::action("Open session", Lucide::MessagesSquare).on_click(session),
                )
                .item(crate::menus::remove().on_click(move |_, window, cx| {
                    if !super::current(&revision, window, cx) {
                        return;
                    }
                    let part = delete::Part::Channel(id.clone());
                    delete::ask(&bots, &machine, part, &name, window, cx);
                }))
            })
    }

    /// Who has a level there, each with what changes it.
    fn people(self: &Rc<Self>) -> Section {
        let rows = self.channel.accounts.iter().map(|account| {
            let account = account.clone();
            self.drawn(move |this, window, cx| this.person(&account, window, cx))
        });
        let this = Rc::clone(self);
        let add = move |_: &Window, _: &App| {
            let (bots, machine) = (this.bots.clone(), this.key.clone());
            let id = this.channel.id.clone();
            add_to_section(this.id("add-account"), "Add person…")
                .accessibility_label(format!("Add person to {}", this.name))
                .on_click(move |_, window, cx| add_account(&bots, &machine, &id, window, cx))
        };
        Section::named(PEOPLE).action(&[], add).rows(rows)
    }

    fn person(&self, account: &BotAccount, window: &Window, cx: &App) -> Div {
        let same = self.channel.accounts.iter();
        let same = same.filter(|other| other.name == account.name);
        // Only their ids tell two of one name apart.
        let ids: Vec<_> = same.map(|other| other.id.as_str()).collect();
        let id = (ids.len() > 1).then_some(account.id.as_str());
        let kind = match account {
            account if account.owner => Some("You"),
            account if account.bot => Some("Bot"),
            _ => None,
        };
        Line {
            id: self
                .key
                .element(&format!("bot-account-{}-{}", self.channel.id, account.id)),
            mark: Mark::Icon(account_icon(account)),
            name: account.name.clone().into(),
            told_by: id.map(|id| (ending(id, &ids).into(), id.to_owned().into())),
            kind,
            machine: None,
            unusable: None,
        }
        .render(self.level(account, id, cx), window, cx)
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
                .px_2p5()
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
        .with_size(FIELD)
        .w_full()
        .justify_between()
        .child(level_name(level))
        .accessibility_label(format!("{called}: {}", level_name(level)))
        .dropdown_caret(true)
        .disabled(asked.is_some())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, _| {
            set.iter().fold(
                as_wide(menu, LEVEL_WIDTH, window),
                |menu, (name, means, set)| {
                    let set = set.clone();
                    let (name, means) = (*name, *means);
                    menu.item(
                        crate::menus::choice_row(format!("{name}: {means}"), move |_, cx| {
                            let muted = cx.theme().muted_foreground;
                            let means = div().text_xs().text_color(muted).child(means);
                            v_flex().flex_grow_1().py_1().child(name).child(means)
                        })
                        .checked(name == level_name(level))
                        .on_click(move |_, window, cx| set(window, cx)),
                    )
                },
            )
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

/// The setting `label` with the button that shows it, `value`, at the end of
/// its line, or in a narrow window under it; and under both, what is wrong.
fn setting(
    label: &'static str,
    value: impl IntoElement,
    trouble: Option<impl IntoElement>,
    window: &Window,
) -> Div {
    let value = div().child(value);
    let line = match Room::of(window) {
        Room::Sides => line(label, value.w(VALUE_WIDTH).max_w(relative(VALUE_SHARE))),
        Room::Page => v_flex()
            .py(space::PART)
            .gap(space::PART)
            .text_sm()
            .child(label)
            .child(value.w_full()),
    };
    v_flex().w_full().child(line).children(trouble)
}

/// A row with `label`, and `control` at its end.
fn line(label: &'static str, control: impl IntoElement) -> Div {
    h_flex()
        .w_full()
        .min_h(ROW)
        .gap(space::GROUP)
        .text_sm()
        .child(div().flex_1().min_w_0().child(label))
        .child(control)
}

/// `menu`, at least as wide as the field it opens from, `width`, or what the
/// window has room for.
fn as_wide(menu: PopupMenu, width: Rems, window: &Window) -> PopupMenu {
    let rem = window.rem_size();
    menu.min_w(
        width
            .to_pixels(rem)
            .min(window.viewport_size().width - rem * 2.),
    )
}

/// What stands before a name.
enum Mark {
    Icon(Lucide),
    Project(badge::Mark),
}

/// A row of a list, which names what it is. A name that doesn't fit wraps.
struct Line {
    id: SharedString,
    mark: Mark,
    name: SharedString,
    /// What tells it from another of its name, short and whole.
    told_by: Option<(SharedString, SharedString)>,
    kind: Option<&'static str>,
    /// The machine it is on, where that tells something.
    machine: Option<MachineTag>,
    /// Why it can't be used now.
    unusable: Option<SharedString>,
}

impl Line {
    /// The row, with `control` at its end.
    fn render(self, control: impl IntoElement, window: &Window, cx: &App) -> Div {
        let muted = cx.theme().muted_foreground;
        let part = |part: &str| SharedString::from(format!("{}-{part}", self.id));
        let told_by = self.told_by.map(|(short, whole)| {
            div()
                .id(part("told-by"))
                .min_w_0()
                .text_color(muted)
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                .child(short)
        });
        let kind = self.kind.map(|kind| div().text_color(muted).child(kind));
        let is_unusable = self.unusable.is_some();
        let unusable = self.unusable.map(|why| {
            div()
                .id(part("unusable"))
                .test_support()
                .aria_label(why.clone())
                .flex_shrink_0()
                .child(why)
        });
        let machine = self
            .machine
            .map(|machine| machine.element(part("machine"), Some(pick::MACHINE_WIDTH), cx.theme()));
        let (under, beside) = match Room::of(window) {
            Room::Page => (unusable, None),
            // It may name a machine, whose name may be long.
            Room::Sides => (None, unusable.map(|why| why.max_w_1_2().truncate())),
        };
        let mark = match self.mark {
            Mark::Icon(icon) => Icon::new(icon).small().text_color(muted).into_any_element(),
            Mark::Project(mark) => Badge::new(mark, MARK).into_any_element(),
        };
        let mark = h_flex()
            .size(MARK)
            .flex_shrink_0()
            .justify_center()
            .child(mark);
        let name = h_flex()
            .flex_wrap()
            .gap_x(space::SIBLING)
            .child(div().min_w_0().child(self.name))
            .children(told_by)
            .children(kind);
        let row = h_flex()
            .id(self.id.clone())
            .test_support()
            .w_full()
            .min_h(ROW)
            // Large text in a narrow window takes the control to a line of
            // its own, as the name keeps room for its words.
            .flex_wrap()
            .gap_x(space::GROUP)
            .text_sm()
            .when(is_unusable, |row| row.text_color(muted))
            .child(mark)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(NAME_ROOM)
                    .child(name)
                    .children(under),
            )
            .children(beside)
            .children(machine)
            .child(div().flex_shrink_0().ml_auto().child(control));
        div().w_full().child(row)
    }
}
