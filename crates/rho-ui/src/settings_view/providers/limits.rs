//! A visible Providers visit owns one snapshot and at most one refresh.
//! Dropping its task discards late replies, even on A → B → A.

mod reading;

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::Button,
    setting::{SettingField, SettingItem},
    Disableable as _, Sizable as _,
};
use gpui_kit::{rems, App, Context, Styled as _, Task, WeakEntity};
use rho_ui_core::{Daemon, ProxyQuota};

use super::{wizard::Load, MachineId, Section, SettingsView, CONTROL_REMS};
use crate::settings_view::Tab;

const TERMS: [&str; 3] = ["CLIProxyAPI", "quota", "limits"];

pub(super) struct Quota {
    machine: MachineId,
    daemon: Daemon,
    reading: Option<Rc<ProxyQuota>>,
    task: Option<Task<()>>,
    failed: bool,
}

impl SettingsView {
    pub(super) fn providers_daemon(&self, machine: &MachineId, cx: &App) -> Option<Daemon> {
        if self.panel.read(cx).selected_index().page_ix != Tab::Providers.index()
            || self.rho_scope(cx) == crate::shared_changes::Scope::All
            || self.machine(cx) != *machine
        {
            return None;
        }
        self.providers.auths.read(cx).daemon(machine)
    }

    /// Whether what `CLIProxyAPI` adds to the page, which comes after the
    /// sign-ins, is still being read: its setup, or its quota's first answer.
    pub(super) fn is_reading_proxy(&self) -> bool {
        let providers = &self.providers;
        let is_loading = providers.load.as_ref().is_some_and(Load::reading);
        let is_first = |quota: &Quota| quota.reading.is_none() && quota.task.is_some();
        is_loading || providers.quota.as_ref().is_some_and(is_first)
    }

    pub(super) fn sync_quota(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(daemon) = self.providers_daemon(machine, cx) else {
            self.providers.quota = None;
            return;
        };
        if self
            .providers
            .quota
            .as_ref()
            .is_some_and(|q| q.machine == *machine && q.daemon.is_same_connection(&daemon))
        {
            return;
        }
        self.providers.quota = Some(Quota {
            machine: machine.clone(),
            daemon,
            reading: None,
            task: None,
            failed: false,
        });
        self.read_quota(None, cx);
    }

    fn read_quota(&mut self, refresh: Option<&Rc<ProxyQuota>>, cx: &mut Context<'_, Self>) {
        let Some(quota) = &self.providers.quota else {
            return;
        };
        if quota.task.is_some()
            || !self
                .providers_daemon(&quota.machine, cx)
                .is_some_and(|daemon| daemon.is_same_connection(&quota.daemon))
        {
            return;
        }
        if let Some(previous) = refresh {
            if !previous.can_refresh()
                || !quota
                    .reading
                    .as_ref()
                    .is_some_and(|current| Rc::ptr_eq(current, previous))
            {
                return;
            }
        }
        let daemon = quota.daemon.clone();
        let refresh = refresh.cloned();
        let task = cx.spawn(async move |this, cx| {
            let answer = match &refresh {
                Some(previous) => previous.refresh().await,
                None => daemon.cliproxyapi_limits().await,
            };
            let _ = this.update(cx, |this, cx| {
                let Some(quota) = &mut this.providers.quota else {
                    return;
                };
                quota.task = None;
                quota.failed = refresh.is_some() && answer.is_err();
                quota.reading = answer.ok().flatten().map(Rc::new);
                cx.notify();
            });
        });
        self.providers
            .quota
            .as_mut()
            .expect("the active monitor")
            .task = Some(task);
        cx.notify();
    }
}

impl Quota {
    pub(super) fn section(&self, view: &WeakEntity<SettingsView>) -> Option<Section> {
        let section = Section::named("CLIProxyAPI quota");
        if self.failed {
            return Some(
                section.item(
                    SettingItem::new(
                        "Quota unavailable",
                        super::value("Reopen Providers to check again", super::Tone::Muted),
                    )
                    .keywords(TERMS),
                ),
            );
        }
        let quota = self.reading.as_ref()?;
        let status = reading::status(quota);
        let field = if quota.can_refresh() {
            let (view, quota) = (view.clone(), Rc::clone(quota));
            let busy = self.task.is_some();
            SettingField::render(move |options, _, _| {
                let (view, quota) = (view.clone(), Rc::clone(&quota));
                Button::new("providers-refresh-quota")
                    .outline()
                    .with_size(options.size())
                    .w(rems(CONTROL_REMS))
                    .max_w_full()
                    .icon(Lucide::RotateCw)
                    .label(if busy {
                        "Refreshing…"
                    } else {
                        "Refresh quota"
                    })
                    .loading(busy)
                    .disabled(busy)
                    .on_click(move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| this.read_quota(Some(&quota), cx));
                    })
            })
        } else {
            super::value("Refresh unavailable", super::Tone::Muted)
        };
        Some(
            section
                .item(SettingItem::new(status, field).keywords(TERMS))
                .items(reading::rows(quota)),
        )
    }
}
