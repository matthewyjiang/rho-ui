//! The Panels page: the user's own panels ([`crate::panels`]), on this
//! machine or, in a page, on its server's. Each says whether it loads and,
//! when it doesn't, why; and where it came from. Its menu updates one that
//! is a clone of a git repository, or removes it once the user confirms.
//! Update all does so for each clone, and Add… clones one ([`add`]).

mod add;

use std::collections::HashMap;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::PopupMenuItem,
    setting::{RenderOptions, SettingItem},
    spinner::Spinner,
    ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::{
    rems, Anchor, App, Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
};
use rho_ui_core::panel::PanelChange;

use super::{
    configured::redacted_url,
    detailed::DetailedRow,
    navigation::{add_button, Destination},
    nothing, status_mark, Mark, Section, SettingsView, CONTROL_REMS,
};
use crate::{
    confirm::{Confirmation, Stakes},
    design::{space, TOOL},
    failure,
    machines::{place, MachineId},
    menus::DropdownMenu as _,
    panels::{Panel, Panels},
};

/// The state the page keeps.
pub(super) struct PanelsFields {
    /// The last change to each panel since Settings opened, by its name.
    changes: HashMap<String, Change>,
    /// Draws the page again as panels come and go, and as one changes.
    _list: Subscription,
    each: Vec<Subscription>,
}

/// Where a change to a panel stands.
#[derive(Clone)]
enum Change {
    /// On its way: what the row says meanwhile.
    Busy(&'static str),
    Done(Option<String>),
    /// What the row says of it, and why it failed.
    Failed(&'static str, String),
}

impl PanelsFields {
    pub(super) fn new(cx: &mut Context<'_, SettingsView>) -> Self {
        Self {
            changes: HashMap::new(),
            _list: cx.observe_global::<Panels>(|this, cx| {
                this.panels.each.clear();
                this.panels.each.extend(each(cx));
                // Another panel may take the name of one that is gone.
                let panels = Panels::all(cx);
                let is_there =
                    |name: &str| panels.iter().any(|panel| panel.read(cx).name() == name);
                this.panels.changes.retain(|name, _| is_there(name));
                cx.notify();
            }),
            each: each(cx),
        }
    }
}

fn each(cx: &mut Context<'_, SettingsView>) -> Vec<Subscription> {
    let panels = Panels::all(cx);
    let observe = |panel| cx.observe(panel, |_, _, cx| cx.notify());
    panels.iter().map(observe).collect()
}

impl SettingsView {
    pub(super) fn panels_page(&self, cx: &mut Context<'_, Self>) -> Destination {
        let machine = MachineId::local();
        let on = place(&machine, &self.machine_list.read(cx).label(&machine));
        let panels = Panels::all(cx);
        let view = cx.entity().downgrade();
        let clones: Vec<_> = panels
            .iter()
            .map(|panel| panel.read(cx))
            .filter(|panel| panel.origin().is_some())
            .map(|panel| panel.name().to_owned())
            .collect();
        let busy = clones
            .iter()
            .any(|name| matches!(self.panels.changes.get(name), Some(Change::Busy(_))));
        let mut rows: Vec<_> = panels
            .iter()
            .map(|panel| {
                let panel = panel.read(cx);
                let change = self.panels.changes.get(panel.name());
                row(panel, change, &on, &view)
            })
            .collect();
        if rows.is_empty() {
            rows.push(nothing("No panels"));
        }
        let page = Destination::new("Panels", Lucide::PanelsTopLeft);
        page.group(Section::new().items(rows)).action(
            &[
                "Add a panel",
                "Update all panels",
                "custom panels",
                "github",
                "git",
                "install",
            ],
            move |window, cx| {
                let update_all = (clones.len() > 1).then(|| {
                    let (clones, view) = (clones.clone(), view.clone());
                    Button::new("panels-update-all")
                        .outline()
                        .with_size(TOOL)
                        .label("Update all")
                        .disabled(busy)
                        .on_click(move |_, _, cx| {
                            for name in &clones {
                                update(&view, name, cx);
                            }
                        })
                });
                let on = on.clone();
                let add = add_button("panels-add", "Add…", window, cx)
                    .on_click(move |_, window, cx| add::open(&on, window, cx));
                h_flex().gap(space::SIBLING).children(update_all).child(add)
            },
        )
    }

    /// Makes `change` to the panel `name`, which its row calls `busy`, or
    /// `failed` if it does.
    fn change_panel(
        &mut self,
        name: String,
        change: PanelChange,
        (busy, failed): (&'static str, &'static str),
        cx: &mut Context<'_, Self>,
    ) {
        self.panels.changes.insert(name.clone(), Change::Busy(busy));
        cx.notify();
        let removes = matches!(change, PanelChange::Remove { .. });
        let changed = Panels::change(change, cx);
        cx.spawn(async move |this, cx| {
            let done = match changed.await {
                // Its row went with it.
                Ok(Some(left)) if removes => {
                    let what = format!("{name}: Removed, but not all of it");
                    cx.update(|cx| failure::tell_app(what, left, cx));
                    Change::Done(None)
                }
                Ok(said) => Change::Done(said),
                Err(why) => Change::Failed(failed, why),
            };
            let shown = this.update(cx, |this, cx| {
                let panels = Panels::all(cx);
                let has_row = panels.iter().any(|panel| panel.read(cx).name() == name);
                if has_row {
                    this.panels.changes.insert(name.clone(), done.clone());
                } else {
                    this.panels.changes.remove(&name);
                }
                cx.notify();
                has_row
            });
            if let (Ok(false) | Err(_), Change::Failed(what, why)) = (shown, done) {
                // Settings closed or the panel went meanwhile.
                cx.update(|cx| failure::tell_app(format!("{name}: {what}"), why, cx));
            }
        })
        .detach();
    }
}

/// The row of `panel`, which is `on` a machine, after its last `change`.
fn row(
    panel: &Panel,
    change: Option<&Change>,
    on: &str,
    view: &WeakEntity<SettingsView>,
) -> SettingItem {
    let name = panel.name();
    let (failed, note) = match change {
        // One line, so that it wraps whole.
        Some(Change::Failed(_, why)) => {
            let words: Vec<_> = why.split_whitespace().collect();
            (Some(words.join(" ")), None)
        }
        Some(Change::Done(said)) => (None, said.clone()),
        Some(Change::Busy(_)) | None => (None, None),
    };
    let warnings = panel.problem().map(str::to_owned).into_iter().chain(failed);
    let folder = format!("panels/{name}");
    let source = match panel.origin() {
        Some(origin) => format!("From {}", redacted_url(origin)),
        None => format!("In {folder}"),
    };
    let controls = controls(panel, change, on, view.clone());
    DetailedRow::new(
        format!("panel-details-{name}"),
        panel.title(),
        warnings,
        note.into_iter().chain([source]),
        controls,
    )
    .wrap_warnings()
    .keyword(folder)
    .item()
}

/// A row's controls: its status, and its menu, which offers Update for a
/// clone, and Remove…. They wait while a change is on its way.
fn controls(
    panel: &Panel,
    change: Option<&Change>,
    on: &str,
    view: WeakEntity<SettingsView>,
) -> impl Fn(&RenderOptions, &mut Window, &mut App) -> Div + 'static {
    let (name, title) = (panel.name().to_owned(), panel.title());
    let clone = panel.origin().is_some();
    let (busy, (mark, status)) = match change {
        Some(Change::Busy(what)) => (true, (Mark::Off, *what)),
        Some(Change::Failed(what, _)) => (false, (Mark::Bad, *what)),
        _ if panel.problem().is_some() => (false, (Mark::Bad, "Rejected")),
        _ => (false, (Mark::On, "Loaded")),
    };
    let consequence: SharedString =
        format!("Rho UI deletes its folder on {on}, panels/{name}, with what was changed there.")
            .into();
    move |options, _, cx| {
        let id = SharedString::from(format!("panel-{name}"));
        let label = format!("{title}: {status}");
        let status = if busy {
            h_flex()
                .id(id)
                .test_support()
                .aria_label(label)
                .gap(space::PART)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(Spinner::new().small())
                .child(status)
                .into_any_element()
        } else {
            status_mark(id, label, mark, status, cx).into_any_element()
        };
        let (name, title, consequence, view) = (
            name.clone(),
            title.clone(),
            consequence.clone(),
            view.clone(),
        );
        let menu = Button::new(format!("panel-menu-{name}"))
            .ghost()
            .with_size(options.size())
            .icon(Lucide::Ellipsis)
            .accessibility_label(format!("{title} actions"))
            .tooltip("More actions")
            .disabled(busy)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let menu = if clone {
                    let (name, view) = (name.clone(), view.clone());
                    menu.item(PopupMenuItem::new("Update").on_click(move |_, _, cx| {
                        update(&view, &name, cx);
                    }))
                } else {
                    menu
                };
                let (name, title, consequence, view) = (
                    name.clone(),
                    title.clone(),
                    consequence.clone(),
                    view.clone(),
                );
                menu.item(
                    PopupMenuItem::new("Remove…").on_click(move |_, window, cx| {
                        let (name, view) = (name.clone(), view.clone());
                        Confirmation {
                            icon: Lucide::Trash,
                            stakes: Stakes::Loss,
                            title: format!("Remove {title}?").into(),
                            consequence: consequence.clone(),
                            confirm: "Remove".into(),
                        }
                        .ask(window, cx, move |_, cx| {
                            let change = PanelChange::Remove { name: name.clone() };
                            send(&view, &name, change, ("Removing…", "Not removed"), cx);
                        });
                    }),
                )
            });
        h_flex()
            .w(rems(CONTROL_REMS))
            .max_w_full()
            .justify_between()
            .child(status)
            .child(menu)
    }
}

/// Updates the panel `name`, which is a clone.
fn update(view: &WeakEntity<SettingsView>, name: &str, cx: &mut App) {
    let change = PanelChange::Update {
        name: name.to_owned(),
    };
    send(view, name, change, ("Updating…", "Update failed"), cx);
}

fn send(
    view: &WeakEntity<SettingsView>,
    name: &str,
    change: PanelChange,
    words: (&'static str, &'static str),
    cx: &mut App,
) {
    let _ = view.update(cx, |this, cx| {
        this.change_panel(name.to_owned(), change, words, cx);
    });
}
