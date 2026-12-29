//! The tab that shows comes back with its session, once, as Rho UI starts
//! again or its page reloads.
//!
//! It is saved only as a run ends in good order ([`RightPanel::leave_tab`]),
//! and forgotten before it shows again. So one that stops Rho UI, or hangs it
//! until it is ended, at once or an hour later, is gone in the next run. One
//! that is only slow, and still lets Rho UI quit or its page go, comes back.

use gpui_kit::{App, Context, Window};
use serde::{Deserialize, Serialize};

use super::{tabs::Tab, RightPanel, Surface};
use crate::{
    panels::Panels,
    store::{Key, StateDb},
};
use rho_ui_core::SessionKey;

/// A session's tab, as it is saved.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SavedTab {
    machine: String,
    session: String,
    tab: TabName,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum TabName {
    /// By [`Surface::id`].
    Surface(String),
    /// A custom panel, by its folder's name.
    Panel(String),
}

impl TabName {
    /// `None` for a tab that would start something by coming back: a shell, or
    /// a fork of the session.
    fn of(tab: &Tab, cx: &App) -> Option<Self> {
        match tab {
            Tab::Terminal { .. } | Tab::SideChat { .. } => None,
            Tab::Custom { view, .. } => {
                let panel = view.read(cx).panel().read(cx);
                Some(Self::Panel(panel.name().to_owned()))
            }
            _ => Some(Self::Surface(tab.key().surface.id().to_owned())),
        }
    }
}

pub(super) struct LastTab {
    /// The page's own, or the desktop app's.
    db: StateDb,
    /// What to save.
    now: Option<SavedTab>,
    /// Until its session shows in the panel.
    due: Option<SavedTab>,
}

impl LastTab {
    /// Takes what the last run saved.
    pub(super) fn take(db: StateDb) -> Self {
        let saved = db.get(Key::LastTab);
        let saved: Option<SavedTab> = saved.and_then(|json| serde_json::from_str(&json).ok());
        db.remove(Key::LastTab);
        Self {
            db,
            now: saved.clone(),
            due: saved,
        }
    }

    /// The tab due in session `key`, if any.
    fn due(&self, key: &SessionKey) -> Option<&TabName> {
        let due = self.due.as_ref()?;
        let its = due.machine == key.machine.to_string() && due.session == key.id.to_string();
        its.then_some(&due.tab)
    }

    /// None is due in session `key` any more, as the user picked or closed one.
    pub(super) fn done(&mut self, key: &SessionKey) {
        if self.due(key).is_some() {
            self.due = None;
        }
    }
}

impl RightPanel {
    /// Saves the tab for the next run, as this one ends in good order.
    pub(crate) fn leave_tab(&self) {
        let now = self.last_tab.now.as_ref().map(serde_json::to_string);
        if let Some(Ok(json)) = now {
            self.last_tab.db.set(Key::LastTab, &json);
        }
    }

    /// Forgets what [`Self::leave_tab`] saved, as the run goes on after all.
    #[cfg(target_family = "wasm")]
    pub(crate) fn forget_left_tab(&self) {
        self.last_tab.db.remove(Key::LastTab);
    }

    /// Shows the tab due in the session on screen, and notes the one that
    /// shows. For each time the panel is drawn: a hidden one runs nothing.
    pub(super) fn sync_tab(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(key) = self.on_screen().cloned() else {
            return;
        };
        let view = self.set().and_then(|set| set.view.upgrade());
        // The next run opens no subagent's session, but the one it is under.
        let Some(view) = view.filter(|view| view.read(cx).is_listed()) else {
            return;
        };
        match self.last_tab.due(&key).cloned() {
            // It draws again once they are, a moment after the start.
            Some(TabName::Panel(_)) if !Panels::are_listed(cx) => return,
            Some(TabName::Panel(name)) => self.pick_panel(&name, window, cx),
            Some(TabName::Surface(id)) => {
                if let Some(surface) = Surface::ALL.into_iter().find(|it| it.id() == id) {
                    let view = view.read(cx);
                    // Until the user joins the session, or Rho has said whose
                    // it is.
                    let waits = view.lacks(surface).is_some()
                        || surface == Surface::Memory && view.bot_session().is_none();
                    if waits {
                        return;
                    }
                    self.pick(surface, window, cx);
                }
            }
            None => {}
        }
        self.last_tab.done(&key);
        let tab = self
            .set()
            .and_then(|set| TabName::of(set.active_tab()?, cx));
        self.last_tab.now = tab.map(|tab| SavedTab {
            machine: key.machine.to_string(),
            session: key.id.to_string(),
            tab,
        });
    }
}
