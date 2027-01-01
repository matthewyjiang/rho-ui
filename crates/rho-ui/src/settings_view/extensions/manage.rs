//! Only an explicit request may read a source. Only its reviewed revision may be applied.
use super::super::Detail;
use super::{path_row, review, Answer, ExtensionEntry, ExtensionWrite, Section, Tab, Target};
use crate::design::{space, TOOL};
use gpui_kit::component::{
    button::Button, h_flex, setting::SettingItem, v_flex, ActiveTheme as _, Disableable as _,
    Sizable as _,
};
use gpui_kit::{div, App, ParentElement as _, SharedString, Styled as _, Task, Window};
use rho_ui_core::{
    ExtensionAction as Action, ExtensionsApplyParams as Apply, ExtensionsPrepareParams as Request,
    ExtensionsPrepareResponse as Response,
};
use std::path::PathBuf;

pub(super) enum State {
    Idle,
    Preparing {
        label: &'static str,
        _task: Task<()>,
    },
    Current,
    Edited(PathBuf),
    Failed(SharedString),
}

pub(super) fn actions(entry: &ExtensionEntry, target: &Target, state: &State) -> Section {
    let locked = target.busy || matches!(state, State::Preparing { .. });
    let id = entry.id.clone();
    let target = target.clone();
    let mut group = Section::new().item(SettingItem::render(move |_, _, _| {
        let button = |key, label, action: Action| {
            let target = target.clone();
            Button::new(key)
                .outline()
                .with_size(TOOL)
                .label(label)
                .disabled(locked)
                .on_click(move |_, window, cx| target.check(action.clone(), window, cx))
        };
        h_flex()
            .flex_wrap()
            .gap(space::SIBLING)
            .child(button(
                "extension-update",
                "Check for updates",
                Action::Update { id: id.clone() },
            ))
            .child(button(
                "extension-remove",
                "Remove…",
                Action::Remove { id: id.clone() },
            ))
    }));
    let note = match state {
        State::Idle => return group,
        State::Preparing { label, .. } => super::message((*label).into()),
        State::Current => super::message(format!("{} is up to date.", entry.display_name).into()),
        State::Edited(path) => {
            let path = path.clone();
            SettingItem::render(move |_, _, cx| {
                v_flex()
                    .w_full()
                    .gap(space::PART)
                    .text_sm()
                    .child(
                        div()
                            .text_color(cx.theme().warning)
                            .child("Local edits prevent this update."),
                    )
                    .child("Move your copy out of the extensions folder, then add it again.")
                    .child(path_row("edited", &path))
            })
        }
        State::Failed(error) => super::problem(error.clone(), "extension-check-error"),
    };
    group = group.item(note);
    group
}

impl Target {
    pub(super) async fn prepare(&self, request: &Request) -> Result<Response, String> {
        let failed = match request.action {
            Action::Update { .. } => "Couldn't check for updates.",
            Action::Remove { .. } => "Couldn't prepare removal:",
            _ => "Couldn't prepare extension:",
        };
        self.daemon
            .prepare_extension(request)
            .await
            .map_err(|e| format!("{failed} {e}"))?
            .ok_or_else(|| {
                format!(
                    "Update Rho on {} to add, update, or remove extensions here.",
                    self.label
                )
            })
    }

    fn check(&self, action: Action, window: &mut Window, cx: &mut App) {
        let target = self.clone();
        let _ = self.view.update(cx, move |this, cx| {
            let Some(Detail::Extension(detail)) = &mut this.detail else {
                return;
            };
            let label = match &action {
                Action::Update { id } if *id == detail.id => "Checking for updates…",
                Action::Remove { id } if *id == detail.id => "Preparing removal…",
                _ => return,
            };
            let request = Request::new(target.spot.workspace.clone(), action);
            let task = cx.spawn_in(window, async move |view, cx| {
                let result = target.prepare(&request).await;
                let _ = view.update_in(cx, |this, window, cx| {
                    let Some(Detail::Extension(detail)) = &mut this.detail else {
                        return;
                    };
                    detail.state = match result {
                        Ok(Response::Review { preview })
                            if preview.id == detail.id
                                && matches!(
                                    (&request.action, &preview.update),
                                    (Action::Remove { .. }, None)
                                        | (Action::Update { .. }, Some(_))
                                ) =>
                        {
                            review::change(target, request, *preview, window, cx);
                            State::Idle
                        }
                        Ok(Response::Unchanged { id }) if id == detail.id => State::Current,
                        Ok(Response::Edited { id, path }) if id == detail.id => State::Edited(path),
                        Err(error) => State::Failed(error.into()),
                        _ => State::Failed(
                            "Couldn't check for updates. Rho didn't return update details.".into(),
                        ),
                    };
                    cx.notify();
                });
            });
            detail.state = State::Preparing { label, _task: task };
            cx.notify();
        });
    }

    pub(super) fn apply(self, params: Apply, id: String, window: &mut Window, cx: &mut App) {
        let add = matches!(params.request.action, Action::Add { .. });
        let (done, answer) = futures::channel::oneshot::channel();
        self.send(ExtensionWrite::Apply(params, done), cx);
        if add {
            let _ = self.view.update(cx, |_, cx| {
                cx.spawn_in(window, async move |view, cx| {
                    if answer.await.is_err() {
                        return;
                    }
                    let _ = view.update_in(cx, |this, window, cx| {
                        if Tab::selected(&this.panel, cx) != Tab::Extensions
                            || this.detail.is_some()
                            || this.configured_target(cx) != self.spot
                        {
                            return;
                        }
                        let Some(read) = self.configured.read(cx).reading(&self.spot.machine)
                        else {
                            return;
                        };
                        let Answer::Listed(list) = &read.extensions else {
                            return;
                        };
                        if let Some(entry) = list.entries.iter().find(|e| e.id == id) {
                            this.open_extension(
                                &self.spot,
                                &id,
                                &entry.display_name.clone().into(),
                                window,
                                cx,
                            );
                        }
                    });
                })
                .detach();
            });
        }
    }
}
