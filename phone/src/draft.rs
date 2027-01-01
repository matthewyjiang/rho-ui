use crate::{
    composer,
    design::{BODY, Icon, SMALL, icon, ink, quiet},
    live::Live,
    search::Filter,
    session::{Open, Submission},
};
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{
    Checkout, ClientError, ConnectionState, ModelPick, NewSession, Project, Runtime,
    SessionSettings, Setting, StartChoices, StartSettings,
};

use std::sync::Arc;

mod projects;

#[derive(Clone, PartialEq)]
struct Destination {
    machine: String,
    pairing: u64,
    label: String,
    projects: Vec<Project>,
    supports_lead: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Draft {
    live: Live,
    text: Signal<String>,
    pub attachments: crate::attachments::Attachments,
    destination: Signal<Option<Destination>>,
    lead: Signal<bool>,
    worktree: Signal<bool>,
    settings: Signal<Option<SessionSettings>>,
    busy: Signal<bool>,
    error: Signal<String>,
    abandoned: Signal<bool>,
    pending: Signal<Option<(rho_mobile_core::Opened, Arc<Submission>)>>,
    filter: Signal<Option<Filter>>,
}

impl Draft {
    pub fn new(live: Live) -> Self {
        let (text, missing, _) = crate::saved::BoxId::New.restore();
        let draft = Self {
            live,
            text: signal(text),
            attachments: crate::attachments::Attachments::new(),
            destination: signal(None),
            lead: signal(false),
            worktree: signal(false),
            settings: signal(None),
            busy: signal(false),
            error: signal(String::new()),
            abandoned: signal(false),
            pending: signal(None),
            filter: signal(None),
        };
        draft.attachments.on_change(missing, move || {
            if crate::saved::BoxId::New
                .save(&draft.text.get(), !draft.attachments.is_empty(), None)
                .is_err()
            {
                draft.error.set("Couldn’t save draft".into());
            }
        });
        effect(move || {
            live.machines().get();
            if draft.pending.with(Option::is_some)
                && let Some(target) = draft.destination.get()
                && live.client.get().machine_pairing(&target.machine) != Some(target.pairing)
            {
                draft.pending.set(None);
                draft.text.set(String::new());
                draft.reset();
            }
        });
        draft
    }

    pub fn show(self, filter: Option<Filter>) {
        self.filter.set(filter);
    }

    pub fn leave(self) {
        self.abandoned.set(true);
        self.attachments.cancel();
        self.live.open.set(None);
        if !self.locked()
            && self.text.with(String::is_empty)
            && self.attachments.is_empty()
            && !self.attachments.loading()
        {
            self.reset();
        }
    }

    fn reset(self) {
        self.attachments.clear();
        self.destination.set(None);
        self.settings.set(None);
        self.worktree.set(false);
        self.lead.set(false);
        self.error.set(String::new());
    }

    fn locked(self) -> bool {
        self.busy.get() || self.pending.with(Option::is_some)
    }

    fn select(self, destination: Destination, choices: &StartChoices) {
        if self.locked() {
            return;
        }
        if self.destination.with(|old| {
            old.as_ref()
                .is_none_or(|d| d.machine != destination.machine)
        }) {
            self.settings.set(picker(choices));
        }
        self.worktree.set(false);
        self.error.set(String::new());
        self.destination.set(Some(destination));
    }

    fn choose(self, change: Setting) -> Option<ModelPick> {
        if self.locked() {
            return None;
        }
        self.error.set(String::new());
        self.settings.update(|s| {
            let Some(s) = s else {
                return;
            };
            match change {
                Setting::Mode(mode) => s.mode = Some(mode),
                Setting::Reasoning(level) => s.reasoning = Some(level),
                Setting::Model { to, .. } => {
                    s.levels = to.levels.clone();
                    s.reasoning = s.reasoning.filter(|level| s.levels.contains(level));
                    s.model = to;
                }
                Setting::OpenPicker | Setting::LoadModels | Setting::CancelSwitch => (),
            }
        });
        None
    }

    pub fn screen(
        self,
        back: impl Fn() + Copy + 'static,
        owner: Owner,
        started: impl Fn(Open, String) + Copy + 'static,
    ) -> impl IntoElement {
        let editor = element_ref();
        let showing = signal(false);
        let send = move || {
            if self.busy.get() || self.attachments.loading() {
                return;
            }
            let Some(target) = self
                .destination
                .get()
                .filter(|d| self.lead.get() || !d.projects.is_empty())
            else {
                editor.blur();
                showing.set(true);
                return;
            };
            if self.live.client.get().machine_pairing(&target.machine) != Some(target.pairing) {
                editor.blur();
                showing.set(true);
                return;
            }
            if !self.live.machines().with(|rows| {
                rows.iter()
                    .any(|r| r.saved.id == target.machine && r.state == ConnectionState::Connected)
            }) {
                self.live.retry();
                return;
            }
            if !self
                .attachments
                .supported(&self.live.client.get(), &target.machine)
            {
                return;
            }
            self.abandoned.set(false);
            self.busy.set(true);
            self.error.set(String::new());
            self.attachments.keep_pictures();
            let send = self.pending.get().map_or_else(
                || {
                    Arc::new(Submission::new(
                        self.text.get(),
                        self.attachments.snapshot(),
                        None,
                    ))
                },
                |(_, send)| send,
            );
            owner.run(|| {
                spawn(async move {
                    let result = self.start(target, &send).await;
                    self.busy.set(false);
                    match result {
                        Ok(Some(open)) => {
                            let title = if send.text.trim().is_empty() {
                                "New session".into()
                            } else {
                                send.text.clone()
                            };
                            self.text.set(String::new());
                            self.reset();
                            if !self.abandoned.get() {
                                started(open, title);
                            } else {
                                open.close().await;
                            }
                        }
                        Ok(None) => (),
                        Err(e) => self.error.set(e.to_string()),
                    }
                })
            });
        };
        // While the draft is on screen, a reconnect only looks up its receipt.
        effect(move || {
            let connected = self.live.machines().with(|rows| {
                rows.iter().any(|row| {
                    row.state == ConnectionState::Connected
                        && self
                            .destination
                            .with(|d| d.as_ref().is_some_and(|d| d.machine == row.saved.id))
                })
            });
            if connected && self.attachments.uncertain() && !self.attachments.uncheckable() {
                untracked(send);
            }
        });
        view()
            .flex_1()
            .child(self.header(back))
            .child(view().flex_1())
            .child(self.projects(showing, editor))
            .child(composer::compose(
                None,
                (self.text, self.attachments, self.error),
                self.settings,
                editor,
                move || (self.busy.get(), self.locked()),
                move || {
                    if let Some((opened, send)) = self.pending.get()
                        && let Some(target) = self.destination.get()
                    {
                        let receipt = crate::saved::BoxId::Session {
                            machine: target.machine,
                            session: opened.session,
                        };
                        if receipt.settle(&send, false).is_err() {
                            self.error.set("Couldn’t save draft".into());
                            return;
                        }
                    }
                    self.pending.set(None);
                },
                move |choice| self.choose(choice),
                send,
            ))
    }

    // This task belongs to the app, not the page. Back can abandon an open,
    // but once a prompt is on the wire we need its answer even off screen.
    async fn start(
        self,
        target: Destination,
        send: &Arc<Submission>,
    ) -> Result<Option<Open>, ClientError> {
        let client = self.live.client.get();
        let machine = &target.machine;
        let _write = client.hold_write(machine)?;
        let settings = self.settings.with(|s| {
            s.as_ref()
                .map(|s| StartSettings {
                    mode: s.mode,
                    model: (!s.model.model.is_empty()).then(|| s.model.clone()),
                    reasoning: s.reasoning,
                })
                .unwrap_or_default()
        });
        let retry = self.pending.get();
        let opened = if let Some((opened, _)) = &retry {
            opened.clone()
        } else if self.lead.get() {
            client
                .open_lead(
                    machine,
                    target.projects.into_iter().map(|p| p.path).collect(),
                    &send.text,
                    settings,
                )
                .await?
        } else {
            client
                .open_session(
                    machine,
                    NewSession {
                        folder: target.projects[0].path.clone(),
                        checkout: if self.worktree.get() {
                            Checkout::NewWorktree
                        } else {
                            Checkout::Local
                        },
                        runtime: Runtime::Rho,
                        settings,
                    },
                )
                .await?
        };
        if self.abandoned.get() && retry.is_none() {
            client.let_go(machine, opened).await;
            return Ok(None);
        }
        let open = Open::new(self.live.client, machine.clone(), opened.session.clone());
        self.live.open.set(Some(open));
        let result = async {
            client.attach(machine, &opened.session).await?;
            if self.abandoned.get() {
                return Ok(None);
            }
            // An attach can finish after its follow was lost. A loose prompt
            // would not retry and its timeline would have no reader.
            client.timeline(machine, &opened.session)?;
            if client.machine_pairing(machine) != Some(target.pairing) {
                return Err(ClientError::Closed);
            }
            let receipt = crate::saved::BoxId::Session {
                machine: machine.clone(),
                session: opened.session.clone(),
            };
            if receipt.first(send, self.attachments.has_files()).is_err() {
                self.error.set("Couldn’t save draft".into());
                return Ok(None);
            }
            self.pending.set(Some((opened.clone(), send.clone())));
            if self.attachments.has_files() {
                let keep = |key| receipt.dispatching(send, &key).is_ok();
                let sent = self
                    .attachments
                    .upload(
                        &client,
                        machine,
                        &opened.session,
                        &send.text,
                        None,
                        None,
                        keep,
                    )
                    .await;
                if !self.attachments.uncertain() || sent {
                    match receipt.settle(send, sent) {
                        Err(()) if sent => {
                            open.error.set("Couldn’t clear draft".into());
                            open.draft.set(String::new());
                        }
                        Err(()) => self.error.set("Couldn’t save draft".into()),
                        Ok(()) if sent && retry.is_some() => {
                            open.confirmed_after_restart(receipt.restore().0)
                        }
                        Ok(()) => (),
                    }
                    self.pending.set(None);
                }
                return Ok(sent.then_some(open));
            }
            let sent = client
                .prompt(
                    machine,
                    &opened.session,
                    &send.text,
                    send.payload(),
                    &send.key,
                )
                .await;
            if matches!(
                sent,
                Ok(())
                    | Err(ClientError::Daemon { .. }
                        | ClientError::Busy { .. }
                        | ClientError::Unsupported { .. }
                        | ClientError::InvalidAttachment { .. })
            ) {
                if receipt.settle(send, sent.is_ok()).is_err() {
                    self.error.set("Couldn’t clear draft".into());
                }
                self.pending.set(None);
            }
            sent?;
            if retry.is_some() {
                open.confirmed_after_restart(receipt.restore().0);
            }
            Ok(Some(open))
        }
        .await;
        if !matches!(result, Ok(Some(_))) {
            if self.live.open.get() == Some(open) {
                self.live.open.set(None);
            }
            if self.pending.with(Option::is_some) {
                client.end_follow(machine, &opened.session).await;
            } else {
                client.let_go(machine, opened).await;
            }
        }
        result
    }

    fn header(self, back: impl Fn() + 'static) -> impl IntoElement {
        let switch = move || {
            if self.lead.get() {
                "New session"
            } else {
                "New lead"
            }
        };
        crate::header_row()
            .child(
                button()
                    .accessibility_label("Back")
                    .size(px(48.))
                    .items_center()
                    .justify_center()
                    .active(|s| s.opacity(0.65))
                    .on_press(back)
                    .child(icon(Icon::Back, 23., ink)),
            )
            .child(
                text(move || {
                    if self.lead.get() {
                        "New lead"
                    } else {
                        "New session"
                    }
                })
                .text_size(BODY)
                .my_4()
                .text_color(ink)
                .font_weight(FontWeight::SEMIBOLD)
                .flex_1(),
            )
            .child(
                button()
                    .min_h(px(44.))
                    .min_w(px(44.))
                    .justify_center()
                    .disabled(move || {
                        self.locked()
                            || !self
                                .destination
                                .with(|d| d.as_ref().is_some_and(|d| d.supports_lead))
                    })
                    .active(|s| s.opacity(0.65))
                    .accessibility_label(move || Some(SharedString::from(switch())))
                    .on_press(move || {
                        self.lead.update(|lead| *lead = !*lead);
                        self.worktree.set(false);
                        self.error.set(String::new());
                        if !self.lead.get() {
                            self.destination.update(|d| {
                                if let Some(d) = d {
                                    d.projects.truncate(1);
                                }
                            });
                        }
                    })
                    .child(text(switch).text_size(SMALL).text_color(quiet)),
            )
    }
}

fn picker(choices: &StartChoices) -> Option<SessionSettings> {
    let rho = choices
        .runtimes
        .iter()
        .find(|r| r.runtime == Runtime::Rho)?;
    if rho.models.is_empty() && rho.modes.is_empty() {
        return None;
    }
    let model = rho
        .models
        .iter()
        .find(|m| Some(&m.label) == rho.default_model.as_ref())
        .cloned()
        .unwrap_or_else(|| ModelPick {
            label: "Default".into(),
            provider: String::new(),
            model: String::new(),
            levels: vec![],
        });
    Some(SessionSettings {
        runtime: Runtime::Rho,
        summarizes: false,
        one_way: Vec::new(),
        hidden_tools: None,
        others: Vec::new(),
        fixed: None,
        mode: choices.mode,
        modes: rho.modes.clone(),
        levels: model.levels.clone(),
        reasoning: None,
        model,
        models: rho.models.clone(),
        switching: None,
        running: false,
        waiting: false,
        error: None,
    })
}

#[cfg(test)]
mod tests;
