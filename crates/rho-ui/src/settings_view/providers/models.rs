//! The Providers page's Models group: Refresh models, which has the
//! machine's Rho fetch its signed-in providers' model lists and the
//! models.dev catalog again, then a row for each fetch, its model count or
//! Rho's reason it failed. The rows stay while Settings is open; pickers
//! and sessions follow the new lists on their own.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    h_flex,
    separator::Separator,
    setting::{SettingField, SettingGroup, SettingItem},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, WeakEntity,
};
use rho_ui_core::{ModelListKind, ModelListRefresh, ModelRefreshOutcome, ModelRefreshResponse};

use super::super::{SettingsView, CONTROL_REMS};
use crate::{
    design::space,
    machines::MachineId,
    model_refresh::{sentence, ModelRefresh},
};

impl SettingsView {
    /// Has `machine`'s Rho fetch its model lists again, unless a refresh
    /// from here runs there already.
    fn refresh_models(&mut self, machine: MachineId, cx: &mut Context<'_, Self>) {
        let refreshes = &self.providers.model_refreshes;
        if refreshes
            .get(&machine)
            .is_some_and(ModelRefresh::is_running)
        {
            return;
        }
        let Some(daemon) = self.providers.auths.read(cx).daemon(&machine) else {
            return;
        };
        self.providers
            .model_refreshes
            .insert(machine.clone(), ModelRefresh::Running);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = ModelRefresh::finish(daemon.refresh_models()).await;
            let _ = this.update(cx, |this, cx| {
                this.providers.model_refreshes.insert(machine, done);
                cx.notify();
            });
        })
        .detach();
    }

    /// The Models group for `machine`: Refresh models, and what the last
    /// refresh from here found.
    pub(super) fn models_group(
        &self,
        machine: &MachineId,
        view: &WeakEntity<Self>,
    ) -> SettingGroup {
        let refresh = self.providers.model_refreshes.get(machine);
        let running = refresh.is_some_and(ModelRefresh::is_running);
        let (machine, view) = (machine.clone(), view.clone());
        let field = SettingField::render(move |options, _, _| {
            let (machine, view) = (machine.clone(), view.clone());
            Button::new("providers-refresh-models")
                .outline()
                .with_size(options.size())
                .w(rems(CONTROL_REMS))
                .icon(Lucide::RotateCw)
                .label(if running {
                    "Refreshing…"
                } else {
                    "Refresh models"
                })
                .loading(running)
                .disabled(running)
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.refresh_models(machine.clone(), cx));
                })
        });
        let refresh_item = SettingItem::new("Model lists", field)
            .description(
                "Rho fetches a provider's models when you sign in. Refresh to pick up models \
                 released since, and the models.dev catalog of their names and limits.",
            )
            .keywords(["refresh models", "models.dev catalog"]);
        let answer = match refresh {
            Some(ModelRefresh::Done(answer)) => Some(answer.clone()),
            Some(ModelRefresh::Running) | None => None,
        };
        SettingGroup::new()
            .title("Models")
            .item(refresh_item)
            .items(answer.map(answer_item))
    }
}

/// The rows under Refresh models: one for each list and the catalog, or
/// why the refresh failed.
fn answer_item(answer: Result<ModelRefreshResponse, SharedString>) -> SettingItem {
    SettingItem::render(move |_, _, cx| {
        let theme = cx.theme();
        let rows = v_flex()
            .id("providers-model-lists")
            .test_support()
            .w_full()
            .gap(space::SIBLING)
            .text_sm()
            .child(Separator::horizontal());
        match &answer {
            Err(why) => rows.child(
                div()
                    .text_color(theme.danger)
                    .child(format!("Couldn't refresh the model lists: {why}")),
            ),
            Ok(answer) => rows
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Refreshed"),
                )
                .when(answer.lists.is_empty(), |rows| {
                    rows.child(
                        h_flex()
                            .gap(space::SIBLING)
                            .text_color(theme.muted_foreground)
                            .child(Icon::new(Lucide::Info).small())
                            .child("No provider Rho is signed in to here lists its models."),
                    )
                })
                .children(answer.lists.iter().filter_map(|list| list_row(list, cx)))
                .children(answer.catalog.as_ref().and_then(|catalog| {
                    outcome_row(
                        "providers-model-catalog".into(),
                        "models.dev catalog".into(),
                        catalog,
                        cx,
                    )
                })),
        }
    })
}

/// The row of one provider list's fetch.
fn list_row(list: &ModelListRefresh, cx: &App) -> Option<AnyElement> {
    let provider = &list.provider;
    let (kind, name) = match list.list {
        ModelListKind::Chat => ("chat", provider.clone()),
        ModelListKind::Decision => ("decision", format!("{provider} · decision models")),
        // A list a newer daemon fetches.
        _ => ("other", format!("{provider} · other models")),
    };
    let id = SharedString::from(format!("providers-model-list-{provider}-{kind}"));
    outcome_row(id, name.into(), &list.outcome, cx)
}

/// A row for one fetch: a check and its count, or a cross and Rho's
/// reason. None for an outcome a newer daemon reports.
fn outcome_row(
    id: SharedString,
    name: SharedString,
    outcome: &ModelRefreshOutcome,
    cx: &App,
) -> Option<AnyElement> {
    let theme = cx.theme();
    let (icon, color, value, problem) = match outcome {
        ModelRefreshOutcome::Refreshed { models } => (
            Lucide::CircleCheck,
            theme.success,
            SharedString::from(match models {
                1 => "1 model".to_owned(),
                models => format!("{models} models"),
            }),
            None,
        ),
        ModelRefreshOutcome::Failed { message } => (
            Lucide::CircleX,
            theme.danger,
            "Failed".into(),
            Some(format!("{} The list Rho had stays.", sentence(message))),
        ),
        _ => return None,
    };
    let value_color = if problem.is_some() {
        theme.danger
    } else {
        theme.muted_foreground
    };
    let mark = Icon::new(icon).small().text_color(color);
    let reason = SharedString::from(format!("{id}-reason"));
    Some(
        v_flex()
            .id(id)
            .test_support()
            .child(
                h_flex()
                    .gap(space::SIBLING)
                    .child(mark.clone())
                    .child(div().flex_1().min_w_0().child(name))
                    .child(div().text_color(value_color).child(value)),
            )
            // The reason sits under the name: a hidden mark keeps it past
            // the icon.
            .children(problem.map(|problem| {
                h_flex()
                    .id(reason.clone())
                    .test_support()
                    .items_start()
                    .gap(space::SIBLING)
                    .child(mark.invisible())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.danger)
                            .child(problem),
                    )
            }))
            .into_any_element(),
    )
}
