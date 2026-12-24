//! A page's part in its server's update ([`crate::app_update`]): what the
//! restart would cost it, keeping the rest in its tab before the server
//! goes, and loading itself anew, once, when one of another version answers.

use std::{rc::Rc, time::Duration};

use gpui_kit::component::{button::Button, notification::Notification, WindowExt as _};
use gpui_kit::{App, Context, Entity, SharedString, Task, WeakEntity, Window};
use rho_ui_core::OfferState;

use super::{RhoApp, Standing};
use crate::{
    app_update::{AppUpdate, Loses, Restart, Server},
    failure,
    link_menu::copy,
    settings::Settings,
    store::{Key, StateDb},
    unsent::{Attached, Held, Message},
    updates::Hold,
    words::{counted, listed},
};

/// How often a page looks what a restart would cost it, while one may come:
/// as often as the countdown to it moves.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The browser tab a page is in.
#[derive(Clone)]
pub(crate) struct Tab {
    /// The page's own state database, which it finds again as it reloads.
    pub(crate) db: StateDb,
    /// Has the tab keep all of that database, or as much as it has room for
    /// ([`Kept`]).
    pub(crate) keep: Rc<dyn Fn(&StateDb) -> Kept>,
    /// Loads the page anew, asking nothing.
    pub(crate) reload: Rc<dyn Fn()>,
}

/// What a tab kept of its database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kept {
    All,
    /// All but what is attached to messages.
    #[cfg_attr(
        not(any(target_family = "wasm", test)),
        expect(dead_code, reason = "only a browser has a tab")
    )]
    WithoutFiles,
    /// All but that and the text typed in files.
    #[cfg_attr(
        not(any(target_family = "wasm", test)),
        expect(dead_code, reason = "only a browser has a tab")
    )]
    WithoutEdits,
    /// Nothing new: the browser stores nothing for the page, or there is no
    /// room even for the text.
    Nothing,
}

impl Kept {
    /// Whether it kept the text typed in files, if there was some.
    pub(crate) fn has_edits(self) -> bool {
        matches!(self, Self::All | Self::WithoutFiles)
    }
}

/// How much there is for a tab to keep: how many attachments, of how many
/// bytes, and how many times [`TEXT_STEP`] of text, in messages and files.
type Load = (usize, i64, i64);

/// How much longer the text gets before the page tries the tab's room
/// again, which copies all there is: 1% of the 5 MB a browser gives.
const TEXT_STEP: i64 = 50_000;

/// Where the page is with its server's update.
pub(super) struct Page {
    tab: Tab,
    app_update: Entity<AppUpdate>,
    /// What the tab last kept, when there was so much.
    keeps: Option<(Load, Kept)>,
    /// Looks every [`LOOK_EVERY`] while a restart may come.
    looks: Option<Task<()>>,
    /// Whether it kept what it could for the restart under way.
    is_ready: bool,
    /// What ended with that restart, beside files.
    ended: Vec<SharedString>,
    /// Whether it loads itself anew, or asked to.
    leaves: bool,
}

impl Page {
    pub(super) fn new(tab: Tab, app_update: Entity<AppUpdate>) -> Self {
        Self {
            tab,
            app_update,
            keeps: None,
            looks: None,
            is_ready: false,
            ended: Vec::new(),
            leaves: false,
        }
    }
}

/// Names the notice that a page loads anew only once its user says so.
struct Updated;

impl RhoApp {
    /// Follows the update of the page's server, and says what the last one
    /// lost.
    pub(super) fn follow_server(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(page) = &self.page else {
            return;
        };
        cx.observe_in(&page.app_update, window, |this, _, window, cx| {
            this.server_changed(window, cx);
        })
        .detach();
        let Some(lost) = self.own.get(Key::LostInUpdate) else {
            return;
        };
        self.own.remove(Key::LostInUpdate);
        // Once the window has the app in it.
        cx.defer_in(window, move |_, window, cx| {
            let why = format!("It couldn't keep {lost}.");
            failure::tell("The update lost some of your work", why, window, cx);
        });
    }

    /// The server's update moved on, or its connection went or came back.
    fn server_changed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(page) = &mut self.page else {
            return;
        };
        let update = page.app_update.read(cx);
        let Some(server) = update.server() else {
            return;
        };
        if server.was_updated() {
            self.load_updated(window, cx);
            return;
        }
        if server.is_open() && self.own.get(Key::Reloaded).is_some() {
            // It takes this version, so a later update may load anew again.
            self.own.remove(Key::Reloaded);
        }
        let is_leaving = server.is_leaving();
        let was_ready = std::mem::replace(&mut page.is_ready, is_leaving);
        if server.restart() == Restart::Idle {
            page.ended.clear();
        }
        let may_restart =
            (update.offer()).is_some_and(|offer| offer.state == OfferState::Installed);
        if !may_restart {
            if page.looks.take().is_some() {
                (page.app_update).update(cx, |update, cx| update.tell_loses(Loses::default(), cx));
            }
        } else if page.looks.is_none() {
            page.looks = Some(cx.spawn(async move |this, cx| {
                while this.update(cx, Self::look).is_ok() {
                    cx.background_executor().timer(LOOK_EVERY).await;
                }
            }));
        }
        if is_leaving && !was_ready {
            self.make_ready(cx);
        }
    }

    /// Tells the server what its restart would cost this page.
    fn look(&mut self, cx: &mut Context<'_, Self>) {
        let holds = [self.work_held(cx), self.page_held(cx)];
        let loses = Loses {
            hold: holds.into_iter().flatten().min(),
            terminal: self.panel.read(cx).has_terminal(),
        };
        if let Some(page) = &self.page {
            (page.app_update).update(cx, |update, cx| update.tell_loses(loses, cx));
        }
    }

    /// What a restart of rho-ui would cut short, for its update to wait.
    pub(super) fn holds_restart(&mut self, cx: &mut Context<'_, Self>) -> Option<Hold> {
        if self.page.is_none() {
            return self.work_held(cx);
        }
        self.look(cx);
        self.server(cx)?.hold()
    }

    /// What a page alone would lose in its server's restart.
    fn page_held(&mut self, cx: &mut App) -> Option<Hold> {
        if self.reload_loses_messages(cx) {
            Some(Hold::Messages)
        } else if !self.keeps_files(cx) {
            Some(Hold::Files)
        } else if !self.unsaved_files.read(cx).is_empty() {
            Some(Hold::Edits)
        } else if self.downloads(cx) {
            Some(Hold::Download)
        } else {
            self.auths.read(cx).is_signing_in().then_some(Hold::SignIn)
        }
    }

    fn server<'a>(&self, cx: &'a App) -> Option<&'a Server> {
        self.page.as_ref()?.app_update.read(cx).server()
    }

    /// Whether something is typed that the tab can't keep, or that the
    /// version to load drops as it starts the tab's database over.
    fn reload_loses_messages(&mut self, cx: &mut App) -> bool {
        let held = self.unsent_held(cx);
        held.messages > 0 && (self.empties_tab(cx) || self.keeps(&held, cx) == Kept::Nothing)
    }

    /// The text typed in files that a reload would lose, in words, if any.
    fn reload_loses_edits(&mut self, cx: &mut App) -> Option<SharedString> {
        let files = self.unsaved_files.read(cx).count();
        let loses = files > 0 && (self.empties_tab(cx) || !self.keep_in_tab(cx).has_edits());
        let files = u64::try_from(files).unwrap_or(u64::MAX);
        loses.then(|| format!("unsaved changes in {}", counted(files, "file")).into())
    }

    fn empties_tab(&self, cx: &App) -> bool {
        self.server(cx).is_some_and(Server::empties_tab)
    }

    /// All that is typed and not sent, now that the database has it.
    fn unsent_held(&mut self, cx: &mut App) -> Held {
        self.save_unsent(cx);
        self.unsent.kept.held()
    }

    /// The messages typed and not sent in what is open, the discarded drafts'
    /// aside.
    fn unsent_messages<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = Message> + 'a {
        let drafts = (self.drafts.iter())
            .filter(|open| open.standing != Standing::Discarded)
            .filter_map(|open| open.view.read(cx).unsent(cx))
            .map(|(_, message)| message);
        drafts.chain((self.sessions.iter()).filter_map(|open| open.view.read(cx).unsent(cx)))
    }

    fn unsent_files(&self, cx: &App) -> Vec<Attached> {
        self.unsent_messages(cx)
            .flat_map(|message| message.attachments)
            .collect()
    }

    /// Whether a session opens with a message that has files, which waits
    /// for it to load.
    fn opens_with_files(&self, cx: &App) -> bool {
        (self.sessions.iter()).any(|open| open.view.read(cx).opens_with_files())
    }

    /// Whether files are attached to a message that hasn't gone, or a file
    /// has edits not saved. A page keeps small ones over a reload, but none
    /// once it closes, and a browser doesn't say which it is about to do.
    #[cfg(any(target_family = "wasm", test))]
    pub(crate) fn closing_loses_files(&self, cx: &App) -> bool {
        !self.unsent_files(cx).is_empty()
            || self.opens_with_files(cx)
            || !self.unsaved_files.read(cx).is_empty()
    }

    /// Takes what the page's tab just kept.
    #[cfg(target_family = "wasm")]
    pub(crate) fn tab_kept(&self, kept: Kept, cx: &mut App) {
        self.unsaved_files
            .update(cx, |files, cx| files.tab_kept(kept, cx));
    }

    /// The files with unsaved text, for UI tests.
    #[cfg(test)]
    pub(crate) fn unsaved_files(&self) -> &Entity<crate::unsaved_files::UnsavedFiles> {
        &self.unsaved_files
    }

    /// Whether the page finds all that is attached again as it reloads.
    fn keeps_files(&mut self, cx: &mut App) -> bool {
        if self.opens_with_files(cx) || !self.unsent_files(cx).iter().all(Attached::is_kept) {
            return false;
        }
        let held = self.unsent_held(cx);
        held.attached.is_empty() || self.keeps(&held, cx) == Kept::All
    }

    /// What the tab keeps of what is unsent, `held`, tried once for as much.
    fn keeps(&mut self, held: &Held, cx: &mut App) -> Kept {
        let bytes = held.attached.iter().map(|(_, bytes)| bytes).sum();
        let edits = i64::try_from(self.unsaved_files.read(cx).text_len()).unwrap_or(i64::MAX);
        let text = held.text.saturating_add(edits);
        let load: Load = (held.attached.len(), bytes, text / TEXT_STEP);
        let known = self.page.as_ref().and_then(|page| page.keeps);
        if let Some((_, kept)) = known.filter(|(of, _)| *of == load) {
            return kept;
        }
        let kept = self.keep_in_tab(cx);
        if let Some(page) = &mut self.page {
            page.keeps = Some((load, kept));
        }
        kept
    }

    /// Writes what is typed now and has the tab keep it.
    fn keep_in_tab(&mut self, cx: &mut App) -> Kept {
        self.write_typed(cx);
        (self.page.as_ref()).map_or(Kept::All, |page| (page.tab.keep)(&self.own))
    }

    /// The server restarts now: keeps what the page can, and tells the
    /// server once that has its changes too.
    fn make_ready(&mut self, cx: &mut Context<'_, Self>) {
        let ended = self.ends(cx);
        self.keep_in_tab(cx);
        let Some(page) = &mut self.page else {
            return;
        };
        page.ended = ended;
        let app_update = page.app_update.clone();
        let synced = Settings::synced(cx);
        cx.spawn(async move |_, cx| {
            synced.await;
            app_update.update(cx, |update, _| update.tell_ready());
        })
        .detach();
    }

    /// Whether a file, or a conversation's export, is on its way to the page.
    pub(crate) fn downloads(&self, cx: &App) -> bool {
        let export = self.export.as_ref().and_then(WeakEntity::upgrade);
        copy::under_way(cx) || export.is_some_and(|export| export.read(cx).is_saving())
    }

    /// The work under way that ends with the page's connection.
    fn ends(&self, cx: &App) -> Vec<SharedString> {
        let side_chat = (self.sessions.iter()).any(|open| {
            let view = open.view.read(cx);
            view.is_side() && (view.unfinished(cx).is_some() || view.unsent(cx).is_some())
        });
        [
            (side_chat, "a side chat"),
            (self.downloads(cx), "a download"),
            (self.auths.read(cx).is_signing_in(), "a sign-in"),
        ]
        .into_iter()
        .filter(|(ends, _)| *ends)
        .map(|(_, what)| what.into())
        .collect()
    }

    /// Has the tab keep what it can, and says what the page won't find again
    /// as it reloads.
    fn keep_and_list_lost(&mut self, cx: &mut App) -> Vec<SharedString> {
        let edits = self.reload_loses_edits(cx);
        let has_room = self.keep_in_tab(cx) == Kept::All;
        let kept = self.unsent.kept.held().attached;
        let left_out = kept.into_iter().map(|(name, _)| name);
        let lent = self.unsent_files(cx).into_iter();
        let lent = lent.filter(|file| !file.is_kept()).map(|file| file.name());
        let (files, pictures): (Vec<_>, Vec<_>) = left_out
            .filter(|_| !has_room)
            .chain(lent)
            .partition(Option::is_some);
        let mut lost: Vec<SharedString> = files.into_iter().flatten().collect();
        match pictures.len() {
            0 => {}
            1 => lost.push("a picture".into()),
            n => lost.push(format!("{n} pictures").into()),
        }
        lost.extend(edits);
        lost.extend(self.page.iter().flat_map(|page| page.ended.clone()));
        for ends in self.ends(cx) {
            if !lost.contains(&ends) {
                lost.push(ends);
            }
        }
        if Settings::changes_unsaved(cx) {
            lost.push("your last changes to settings".into());
        }
        lost
    }

    /// A server of another version answers: loads the page of that version,
    /// unless that was tried and gave this one again. It asks first where
    /// that costs text the user typed, or the new page couldn't say what was
    /// lost, and
    /// leaves it to the user in a browser that keeps nothing for the page,
    /// its key included.
    fn load_updated(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(page) = &mut self.page else {
            return;
        };
        let tried = self.own.get(Key::Reloaded);
        if page.leaves || tried.as_deref() == Some(env!("CARGO_PKG_VERSION")) {
            return;
        }
        page.leaves = true;
        page.looks = None;
        page.keeps = None;
        let edits = self.reload_loses_edits(cx);
        let asks = edits.is_some() || self.empties_tab(cx);
        let costs = if self.reload_loses_messages(cx) {
            let messages = "messages you haven't sent".into();
            listed(
                &[Some(messages), edits]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>(),
            )
        } else {
            listed(&self.keep_and_list_lost(cx))
        };
        let is_kept = self.keep_in_tab(cx) != Kept::Nothing;
        if is_kept && (costs.is_empty() || !asks) {
            self.load_anew(cx);
            return;
        }
        if costs.is_empty() {
            return;
        }
        let app = cx.weak_entity();
        let notice = Notification::warning(format!("Reloading loses {costs}."))
            .id::<Updated>()
            .title("Rho UI was updated")
            .autohide(false)
            .action(move |_, _, _| {
                let app = app.clone();
                Button::new("reload-updated")
                    .outline()
                    .label("Reload")
                    .on_click(move |_, _, cx| {
                        let _ = app.update(cx, |app, cx| app.load_anew(cx));
                    })
            });
        window.push_notification(notice, cx);
    }

    /// Loads the page anew, which then says what it lost.
    fn load_anew(&mut self, cx: &mut App) {
        self.own.set(Key::Reloaded, env!("CARGO_PKG_VERSION"));
        // Again, as saying so may itself take the last of the tab's room.
        for _ in 0..2 {
            let lost = self.keep_and_list_lost(cx);
            if !lost.is_empty() {
                self.own.set(Key::LostInUpdate, &listed(&lost));
            }
        }
        self.keep_in_tab(cx);
        if let Some(page) = &self.page {
            (page.tab.reload)();
        }
    }
}
