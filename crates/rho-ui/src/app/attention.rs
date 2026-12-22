//! Telling the user, from the app's side, of the sessions that want them
//! (see [`crate::attention`]): the count in the window's title and on the
//! Dock, kept as the sidebar's list changes, and a desktop notification for
//! the sessions that start to want the user while the window doesn't have
//! the focus, one for what [`COALESCE`] brings. A click on it brings the
//! window forward, where the platform lets an app do that, and opens the
//! session.
//!
//! Only main sessions, the ones directly in the sidebar, call: what a
//! session they started finishes is theirs to read. A request under one
//! that waits on the user calls as the main session's, and a click opens
//! the session that asks.

use std::{collections::HashSet, mem, time::Duration};

use gpui_kit::{App, Context, Task, Window};
use rho_ui_core::JobFeed;

use super::RhoApp;
use crate::{
    attention::{self, Call, Called, Notifier, Watch},
    machines::{MachineId, SessionKey},
    pull_requests::Focus,
    session_list::{Family, Row},
    settings::Settings,
    shelf::Shelf,
    sidebar::SidebarView,
};

/// How long the first session to want the user waits for others, to go in
/// one notification with them. A session that isn't open here changes on
/// the daemon's jobs, pushed as they change or polled every [`JobFeed::POLL`]
/// from a daemon before rho 3.10, so sessions that call together, as a
/// lead that ends its turn and one of its workers that asks, land at most
/// one poll apart: two polls catch them, and a notification two seconds
/// late costs nothing to someone away from the window.
const COALESCE: Duration = JobFeed::POLL.saturating_mul(2);

/// What [`RhoApp`] keeps to tell the user of sessions that want them.
pub(super) struct Attention {
    watch: Watch,
    /// As the window's last change said; it starts with it.
    focus: Focus,
    /// The sessions that started to want the user since the first of them,
    /// waiting out [`COALESCE`].
    batch: Vec<(SessionKey, Call)>,
    /// Posts `batch` once [`COALESCE`] has passed; `None` while it is
    /// empty.
    post: Option<Task<()>>,
    /// The sessions the title counts.
    count: usize,
    notifier: Notifier,
}

impl Attention {
    pub(super) fn new(notifier: Notifier) -> Self {
        Self {
            watch: Watch::default(),
            focus: Focus::Focused,
            batch: Vec::new(),
            post: None,
            count: 0,
            notifier,
        }
    }
}

/// The main session that session `id`'s `call` reaches the user as, if it
/// does: a request under a main session calls as that one's, while a turn
/// that ends there is its starter's to read.
fn calls_as<'a>(sidebar: &'a SidebarView, id: &SessionKey, call: Call) -> Option<&'a Row> {
    let main = sidebar.list().main_session(id)?;
    (call == Call::NeedsYou || main.id == *id).then_some(main)
}

impl RhoApp {
    /// Answers a click on one of rho-ui's notifications, from now on, in
    /// this window.
    pub(super) fn answer_notifications(&self, window: &Window, cx: &mut Context<'_, Self>) {
        let (app, handle) = (cx.entity().downgrade(), window.window_handle());
        let clicked = move |tag: &str, cx: &mut App| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = app.update(cx, |app, cx| app.notification_clicked(tag, window, cx));
            });
        };
        self.attention.notifier.on_click(clicked, cx);
    }

    /// The sidebar's list changed: counts the main sessions that want the
    /// user, for themselves or for one under them, in the title and on the
    /// Dock, and queues a notification for each main session that started
    /// to, and each under one that started to need them, unless the window
    /// has the focus.
    pub(super) fn attention_changed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let sidebar = self.sidebar.read(cx);
        let count = sidebar
            .rows()
            .filter(|row| match row.family {
                Family::Top(marks) => {
                    row.shelf == Shelf::Active && (marks.asks() || Call::of(row.status()).is_some())
                }
                Family::Started { .. } | Family::Hidden => false,
            })
            .count();
        let mut calls = self
            .attention
            .watch
            .update(sidebar.rows().map(|row| (&row.id, Call::of(row.status()))));
        if count != self.attention.count {
            self.attention.count = count;
            window.set_window_title(&attention::window_title(count));
            attention::set_dock_badge(count);
        }
        if self.attention.focus == Focus::Focused {
            return;
        }
        let sends = cx.global::<Settings>().notifications;
        // Dropped here and not from what the watch takes: a child whose
        // starter goes, and which is then a main session, isn't news.
        calls.retain(|(id, call)| sends.sends(*call) && calls_as(sidebar, id, *call).is_some());
        if calls.is_empty() {
            return;
        }
        self.attention.batch.extend(calls);
        if self.attention.post.is_none() {
            self.attention.post = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(COALESCE).await;
                let _ = this.update_in(cx, Self::post_attention);
            }));
        }
    }

    /// Posts the batch as one notification, of the sessions that still want
    /// what they started to and the setting still sends: a question
    /// answered elsewhere meanwhile is left out. A main session is in it
    /// once, needing the user over its turn's end.
    fn post_attention(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.attention.post = None;
        let mut batch = mem::take(&mut self.attention.batch);
        batch.sort_by_key(|&(_, call)| call);
        // The setting may have changed meanwhile.
        let sends = cx.global::<Settings>().notifications;
        let sidebar = self.sidebar.read(cx);
        let mut called: Vec<Called> = Vec::new();
        let mut listed = HashSet::new();
        for (id, call) in batch {
            let Some((row, main)) = sidebar.row(&id).zip(calls_as(sidebar, &id, call)) else {
                continue;
            };
            let stands = Call::of(row.status()) == Some(call) && sends.sends(call);
            if stands && listed.insert(&main.id) {
                called.push(Called {
                    row: row.element_id.as_ref().into(),
                    title: main.title().into(),
                    call,
                });
            }
        }
        if let Some(notification) = attention::notification(called) {
            self.attention.notifier.post(notification, cx);
            window.request_attention();
        }
    }

    /// The user clicked notification `tag`: brings the window forward and
    /// opens the session whose row it names, if it is still listed.
    pub(crate) fn notification_clicked(
        &mut self,
        tag: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // A page is in front already (`web/notifications.rs`), and GPUI's
        // web platform would take this for the focus itself and never say
        // that it came.
        if cfg!(not(target_family = "wasm")) {
            window.activate_window();
        }
        let id = self
            .sidebar
            .read(cx)
            .rows()
            .find(|row| &*row.element_id == tag)
            .map(|row| row.id.clone());
        if let Some(id) = id {
            self.sidebar.update(cx, |sidebar, cx| sidebar.open(&id, cx));
        }
    }

    /// The window gained the focus or lost it. Back in it, the user sees
    /// what a notification would say, so a waiting one is dropped.
    pub(super) fn focus_changed(&mut self, focus: Focus, cx: &mut Context<'_, Self>) {
        self.attention.focus = focus;
        if focus == Focus::Focused {
            self.attention.batch.clear();
            self.attention.post = None;
        }
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_focus(focus, cx));
    }

    /// Lets `machine`'s sessions call once its first jobs listing on a
    /// connection is in the sidebar, which then shows what it ran and
    /// waited on before rho-ui connected: that is no news.
    pub(super) fn prime_attention(&mut self, machine: &MachineId, cx: &App) {
        if self.attention.watch.is_primed(machine) {
            return;
        }
        let rows = self.sidebar.read(cx).rows();
        self.attention
            .watch
            .prime(machine, rows.map(|row| (&row.id, Call::of(row.status()))));
    }

    /// How many sessions the window's title counts, for UI tests: headless
    /// GPUI keeps no title to read back.
    #[cfg(test)]
    pub(crate) fn attention_count(&self) -> usize {
        self.attention.count
    }

    /// Stops `machine`'s sessions calling until its next connection lists
    /// its jobs: what its rows do meanwhile is the connection coming and
    /// going, not the sessions.
    pub(super) fn unprime_attention(&mut self, machine: &MachineId) {
        self.attention.watch.unprime(machine);
    }
}
