//! Extensions for the same machine and project as Tools. Only the host reads scripts.
mod add;
mod fields;
mod manage;
mod review;

use super::{configured::Spot, nothing, Destination, Section, SettingsView, Tab};
use crate::{
    configured::{Answer, Configured, ExtensionChange, ExtensionWrite},
    design::{space, FIELD, TOOL},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button, clipboard::Clipboard, h_flex, setting::SettingItem, switch::Switch, v_flex,
    ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::{
    div, prelude::FluentBuilder as _, App, Context, Div, Entity, InteractiveElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
};
use rho_ui_core::{
    Daemon, ExtensionEntry, ExtensionOrigin, ExtensionStatus as Status,
    ExtensionsSetEnabledParams as Approval,
};

pub(super) struct Detail {
    state: manage::State,
    spot: Spot,
    id: String,
    pub(super) name: SharedString,
}

#[derive(Clone)]
struct Target {
    view: WeakEntity<SettingsView>,
    label: SharedString,
    configured: Entity<Configured>,
    daemon: Daemon,
    spot: Spot,
    busy: bool,
    read: u64,
}

impl Target {
    fn send(&self, write: ExtensionWrite, cx: &mut App) {
        self.configured.update(cx, |state, cx| {
            state.change_extension(&self.spot.machine, &self.daemon, write, cx);
        });
    }

    /// Turns a built-in one on. It is Rho's own code, so there is nothing to
    /// review.
    fn enable(&self, entry: &ExtensionEntry, cx: &mut App) {
        if let Some(revision) = entry.revision.clone() {
            let workspace = self.spot.workspace.clone();
            self.send(
                ExtensionWrite::Approval(Approval::enable(workspace, entry.id.clone(), revision)),
                cx,
            );
        }
    }

    fn disable(&self, id: String, cx: &mut App) {
        self.send(
            ExtensionWrite::Approval(Approval::disable(self.spot.workspace.clone(), id)),
            cx,
        );
    }
}

impl SettingsView {
    fn open_extension(
        &mut self,
        spot: &Spot,
        id: &str,
        name: &SharedString,
        window: &mut gpui_kit::Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.choose(Tab::Extensions, window, cx);
        self.panel.update(cx, |panel, cx| {
            panel.set_selected_index(
                gpui_kit::component::setting::SelectIndex {
                    page_ix: Tab::Extensions.index(),
                    group_ix: Some(0),
                },
                cx,
            );
        });
        self.detail = Some(super::Detail::Extension(Detail {
            state: manage::State::Idle,
            spot: spot.clone(),
            id: id.to_owned(),
            name: name.clone(),
        }));
    }

    pub(super) fn has_extensions(&self, cx: &App) -> bool {
        self.configured
            .configured
            .read(cx)
            .reading(&self.machine(cx))
            .is_some_and(|read| !matches!(read.extensions, Answer::TooOld))
    }

    pub(super) fn extensions_page(&mut self, cx: &Context<'_, Self>) -> Destination {
        let view = cx.weak_entity();
        let head = match self.configured_head(Destination::new(), view.clone(), cx) {
            Ok(head) => head,
            Err(page) => return *page,
        };
        let configured = self.configured.configured.clone();
        let machine = &head.spot.machine;
        let inventory = match &head.reading.extensions {
            Answer::Listed(entries) => entries,
            Answer::TooOld => {
                let status = super::configured::too_old(&head.shown(), "extensions");
                return head.page([Section::new().item(status)]);
            }
            Answer::Failed(error) => {
                let error = format!("Couldn't load extensions: {error}");
                let machine = machine.clone();
                let retry = SettingItem::render(move |_, _, cx| {
                    let (machine, configured) = (machine.clone(), configured.clone());
                    h_flex()
                        .w_full()
                        .gap(space::SIBLING)
                        .child(
                            div()
                                .flex_1()
                                .text_color(cx.theme().danger)
                                .child(error.clone()),
                        )
                        .child(
                            Button::new("extensions-retry")
                                .with_size(TOOL)
                                .label("Retry")
                                .disabled(configured.read(cx).asking(&machine))
                                .on_click(move |_, _, cx| {
                                    configured.update(cx, |state, cx| state.reread(&machine, cx));
                                }),
                        )
                });
                return head.page([Section::new().item(retry)]);
            }
        };
        let Some(daemon) = self.rho_settings(cx).daemon(machine) else {
            return Destination::new();
        };
        let change = head.configured.extension_change(machine);
        let entries = &inventory.entries;
        let target = Target {
            label: head.shown().label.to_owned().into(),
            view: view.clone(),
            configured,
            daemon,
            spot: head.spot.clone(),
            read: head.reading.ask,
            busy: matches!(change, ExtensionChange::Saving(_)) || head.configured.asking(machine),
        };
        let mut groups = Vec::new();
        if let ExtensionChange::Failed(workspace, error) = change {
            if *workspace == head.spot.workspace {
                groups.push(Section::new().item(problem(error.clone(), "extension-error")));
            }
        }
        let detail = match &self.detail {
            Some(super::Detail::Extension(detail)) if detail.spot == head.spot => entries
                .iter()
                .find(|e| e.id == detail.id)
                .map(|entry| (detail, entry)),
            _ => None,
        };
        if let Some((detail, entry)) = detail {
            if let Some(d) = entry
                .definition
                .as_ref()
                .filter(|d| !d.description.is_empty())
            {
                groups.push(Section::new().item(message(d.description.clone().into())));
            }
            if entry.install.is_some() {
                groups.push(manage::actions(entry, &target, &detail.state));
            }
            groups.extend(fields::sections(entry, &target));
            let entry = entry.clone();
            return Destination::new()
                .groups(groups)
                .action(&[], move |_, cx| control(&entry, &target, cx));
        }
        groups.extend(list(entries, &target, &view));
        let project = inventory.project.clone();
        let page = head
            .page(groups)
            .action(&["Add extension"], move |window, cx| {
                let (target, project) = (target.clone(), project.clone());
                super::navigation::add_button("extension-add", "Add extension…", window, cx)
                    .disabled(target.busy)
                    .on_click(move |_, window, cx| {
                        add::open(target.clone(), project.clone(), window, cx);
                    })
            });
        if matches!(self.detail, Some(super::Detail::Extension(_))) {
            self.detail = None;
        }
        page
    }
}

fn problem(text: SharedString, id: &'static str) -> SettingItem {
    let keyword = text.clone();
    SettingItem::render(move |_, _, cx| {
        div()
            .id(id)
            .test_support()
            .aria_label(text.clone())
            .text_sm()
            .text_color(cx.theme().danger)
            .child(text.clone())
    })
    .keywords([keyword])
}

fn message(text: SharedString) -> SettingItem {
    let keyword = text.clone();
    SettingItem::render(move |_, _, cx| super::Tone::Muted.text(text.clone(), cx))
        .keywords([keyword])
}

fn list(
    entries: &[ExtensionEntry],
    target: &Target,
    view: &WeakEntity<SettingsView>,
) -> Vec<Section> {
    let mut groups = vec![Section::new().item(message(
        "Small scripts that add to what Rho does. Extensions you add stay off until you turn them on."
            .into(),
    ))];
    if entries.is_empty() {
        groups.push(Section::new().item(nothing("No extensions yet")));
    }
    for (origin, title, about) in [
        (ExtensionOrigin::User, "Yours", None),
        (ExtensionOrigin::Project, "From this project", None),
        (ExtensionOrigin::Unknown, "Other", None),
        (
            ExtensionOrigin::BuiltIn,
            "Built in",
            Some("Included with Rho and on by default."),
        ),
    ] {
        let rows = entries
            .iter()
            .filter(|entry| entry.origin == origin)
            .map(|entry| row(entry, target, view))
            .collect::<Vec<_>>();
        if !rows.is_empty() {
            groups.push(
                Section::named(title)
                    .when_some(about, Section::description)
                    .items(rows),
            );
        }
    }
    groups
}

fn row(entry: &ExtensionEntry, target: &Target, view: &WeakEntity<SettingsView>) -> SettingItem {
    let (entry, target, view) = (entry.clone(), target.clone(), view.clone());
    let name = SharedString::from(entry.display_name.clone());
    let description = entry
        .definition
        .as_ref()
        .map(|d| SharedString::from(d.description.clone()));
    let mut terms = vec![name.clone(), entry.id.clone().into()];
    terms.extend(description.clone());
    if let Some(settings) = &entry.settings {
        for field in &settings.fields {
            terms.extend([field.name.clone().into(), field.description.clone().into()]);
        }
    }
    SettingItem::render(move |_, _, cx| {
        let theme = cx.theme();
        let problem = entry.settings.as_ref().and_then(|settings| {
            if settings.error.is_some() {
                Some("Couldn't read its settings.")
            } else {
                settings
                    .fields
                    .iter()
                    .any(|field| field.error.is_some())
                    .then_some("A setting has a wrong value.")
            }
        });
        let mut end = h_flex()
            .gap(space::SIBLING)
            .flex_wrap()
            .max_w_full()
            .justify_end()
            .ml_auto();
        let mut under = v_flex().text_sm().text_color(theme.muted_foreground);
        if let Status::Invalid { error, .. } = &entry.status {
            under = under.child(div().text_color(theme.danger).child(error.clone()));
            if let Some(path) = &entry.path {
                under = under.child(path_row(&entry.id, path));
            }
        } else {
            under = under.children(description.clone());
        }
        if !entry.pending.is_empty() {
            under = under.child(format!("Not yet supported: {}", entry.pending.join(", ")));
        }
        if let Some(problem) = problem {
            under = under.child(div().text_color(theme.danger).child(problem));
        }
        if entry.install.is_some()
            || (entry.origin != ExtensionOrigin::BuiltIn
                && matches!(entry.status, Status::Disabled | Status::Enabled))
            || (entry.settings.is_some() && needs_review(&entry.status))
        {
            let (view, id, name, spot) = (
                view.clone(),
                entry.id.clone(),
                name.clone(),
                target.spot.clone(),
            );
            end = end.child(
                Button::new(format!("extension-open-{id}"))
                    .outline()
                    .with_size(TOOL)
                    .label("Configure…")
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.open_extension(&spot, &id, &name, window, cx);
                        });
                    }),
            );
        }
        let end = end.child(control(&entry, &target, cx));
        let text = v_flex()
            .flex_basis(gpui_kit::rems(super::CONTROL_REMS))
            .flex_grow(1.)
            .min_w_0()
            .text_sm()
            .child(name.clone())
            .child(under);
        h_flex()
            .w_full()
            .flex_wrap()
            .gap(space::SIBLING)
            .child(text)
            .child(end)
    })
    .keywords(terms)
}

fn needs_review(status: &Status) -> bool {
    matches!(
        status,
        Status::NeedsApproval
            | Status::PermissionsChanged { .. }
            | Status::Changed
            | Status::CodeChanged
    )
}

fn control(entry: &ExtensionEntry, target: &Target, cx: &App) -> Div {
    let (entry, target) = (entry.clone(), target.clone());
    let id = &entry.id;
    let locked = target.busy || entry.revision.is_none() || entry.definition.is_none();
    let line = h_flex().gap(space::SIBLING).text_sm();
    match entry.status {
        Status::Disabled | Status::Enabled => line.child(
            Switch::new(format!("extension-toggle-{id}"))
                .with_size(FIELD)
                .accessibility_label(entry.display_name.clone())
                .checked(entry.status == Status::Enabled)
                .disabled(if entry.status == Status::Enabled {
                    target.busy
                } else {
                    locked
                })
                .on_click(move |on, window, cx| {
                    if *on && entry.origin == ExtensionOrigin::BuiltIn {
                        target.enable(&entry, cx);
                    } else if *on {
                        review::ask(&entry, &target, window, cx);
                    } else {
                        target.disable(entry.id.clone(), cx);
                    }
                }),
        ),
        Status::Invalid {
            has_grant: true, ..
        } => line.child(
            Button::new(format!("extension-off-{id}"))
                .with_size(TOOL)
                .label("Turn off")
                .disabled(target.busy)
                .on_click(move |_, _, cx| target.disable(entry.id.clone(), cx)),
        ),
        Status::Invalid { .. } => line,
        Status::NeedsApproval
        | Status::Changed
        | Status::PermissionsChanged { .. }
        | Status::CodeChanged => line
            .child(div().text_color(cx.theme().warning).child(
                if entry.status == Status::NeedsApproval {
                    "Needs approval"
                } else {
                    "Changed"
                },
            ))
            .child(
                Button::new(format!("extension-review-{id}"))
                    .outline()
                    .with_size(TOOL)
                    .label("Review…")
                    .disabled(locked)
                    .on_click(move |_, window, cx| review::ask(&entry, &target, window, cx)),
            ),
        _ => line.child("Read only"),
    }
}

fn path_row(id: &str, path: &std::path::Path) -> Div {
    let text = path.display().to_string();
    h_flex()
        .w_full()
        .gap(space::PART)
        .child(div().flex_1().min_w_0().child(text.clone()))
        .child(Clipboard::new(SharedString::from(format!("extension-copy-{id}"))).value(text))
}
