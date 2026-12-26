//! Opening the session where a machine's bot speaks. The one the machine last
//! named shows at once, as any session does, while its daemon is asked which
//! it is now: that takes it seconds when it loads the session or makes one.

use std::{ffi::OsStr, path::PathBuf};

use gpui_kit::{Context, Entity, Task, Window};
use rho_ui_core::{session_list::BotSeat, DaemonError, Kind, SessionId};

use super::{failure, HashMap, Pane, RhoApp, Selection};
use crate::{
    bot::BotKey,
    machines::{MachineId, SessionKey},
    session_view::SessionView,
};

/// A daemon was asked which session the bot's is, whose answer its open view
/// waits for.
pub(super) struct AskedBot {
    _answer: Task<()>,
    /// The daemon doesn't have the session of the view.
    missing: bool,
}

/// The session a daemon answered, with its folder unless the asker knows it.
type Answered = Result<(SessionId, Option<PathBuf>), DaemonError>;

impl RhoApp {
    /// Opens the session where `machine`'s bot speaks in `seat`, which the
    /// daemon starts if there is none, and does `then` once it says which
    /// that is, if the user is still there.
    pub(super) fn open_bot_seat(
        &mut self,
        machine: &MachineId,
        seat: &BotSeat,
        then: impl FnOnce(&mut Self, &SessionKey, &mut Window, &mut Context<'_, Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let bot = BotKey {
            machine: machine.clone(),
            id: seat.owner.clone(),
        };
        let bots = self.bots.read(cx);
        let folder = self.bot_folder(&bot, seat, cx);
        let known = bots.seated(&bot, seat.channel.as_deref());
        // A view keeps the folder it opens with.
        let id = known
            .filter(|id| folder.is_some() || self.opened(id).is_some())
            .unwrap_or_else(|| seat.awaited(machine));
        let folder = folder.unwrap_or_default();
        self.open_session(id.clone(), folder, None, Kind::Session, window, cx);
        if matches!(&self.pane, Pane::Session(view) if view.read(cx).key() == id) {
            self.ask_bot(&id, seat.clone(), then, window, cx);
        }
    }

    /// Where the session of `bot` in `seat` works, if that is certain: a
    /// machine's first bot keeps its folder when others get theirs, and
    /// nothing says which it is. A channel's folder is in its bot's.
    fn bot_folder(&self, bot: &BotKey, seat: &BotSeat, cx: &Context<'_, Self>) -> Option<PathBuf> {
        let bots = self.bots.read(cx);
        if let Some(id) = &seat.channel {
            return bots.channel(bot, id).map(|channel| channel.folder.clone());
        }
        let on = bots.bot(bot)?.discord.as_ref();
        let workspaces = self.workspaces.read(cx);
        let style = workspaces.path_style(&bot.machine);
        if let Some(channel) = on.and_then(|on| on.channels.first()) {
            return style.parent(&channel.folder);
        }
        if bot.id.is_some() {
            return None;
        }
        let info = workspaces.host(&bot.machine).ok()?.cached_info()?;
        Some(style.join(info.rho_home.as_str().as_ref(), OsStr::new("bot")))
    }

    /// Asks the daemon which session is the bot's in `seat`, for open view
    /// `id`, in place of an answer it waits for.
    pub(super) fn ask_bot(
        &mut self,
        id: &SessionKey,
        seat: BotSeat,
        then: impl FnOnce(&mut Self, &SessionKey, &mut Window, &mut Context<'_, Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some((daemon, _)) = self.ready(&id.machine) else {
            return;
        };
        let Some(client) = daemon.bot_client(seat.owner.clone()) else {
            // Rho was replaced by one that names its bots otherwise.
            if let Some(view) = self.opened(id).map(|open| open.view.clone()) {
                let gone = DaemonError::SessionMissing("There is no such bot.".to_owned());
                view.update(cx, |view, cx| view.attached(Err(gone), window, cx));
            }
            return;
        };
        let Some(open) = self.sessions.iter_mut().find(|open| open.id == *id) else {
            return;
        };
        let id = id.clone();
        let answer = cx.spawn_in(window, async move |this, cx| {
            let answered = match &seat.channel {
                None => (client.open_bot().await).map(|(id, folder)| (id, Some(folder))),
                Some(channel) => (client.open_bot_channel(channel).await).map(|id| (id, None)),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(now) = this.bot_answered(&id, &seat, answered, window, cx) {
                    then(this, &now, window, cx);
                }
            });
        });
        open.asked_bot = Some(AskedBot {
            _answer: answer,
            missing: false,
        });
    }

    /// Whether session `id`, which its daemon doesn't have, is a bot's that
    /// it was asked for: its answer names another.
    pub(super) fn await_bot(&mut self, id: &SessionKey) -> bool {
        let mut open = self.sessions.iter_mut();
        let asked = open.find(|open| open.id == *id);
        let asked = asked.and_then(|open| open.asked_bot.as_mut());
        asked.map(|asked| asked.missing = true).is_some()
    }

    /// Takes the answer to what was asked for view `asked`, and returns the
    /// session it names if that is on screen.
    fn bot_answered(
        &mut self,
        asked: &SessionKey,
        seat: &BotSeat,
        answered: Answered,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<SessionKey> {
        let open = self.sessions.iter_mut().find(|open| open.id == *asked)?;
        let missing = open.asked_bot.take().is_some_and(|asked| asked.missing);
        let view = open.view.clone();
        let shown = matches!(&self.pane, Pane::Session(on_screen) if *on_screen == view);
        let gone = missing || BotSeat::of_awaited(&asked.id).is_some();
        let (id, folder) = match answered {
            Ok(answered) => answered,
            Err(error) if gone => {
                view.update(cx, |view, cx| view.attached(Err(error), window, cx));
                return None;
            }
            Err(error) => {
                if shown {
                    failure::tell("Couldn't open the session", error.to_string(), window, cx);
                }
                return None;
            }
        };
        if let Some(channel) = &seat.channel {
            self.sidebar.update(cx, |sidebar, cx| {
                let of = HashMap::from([(id.clone(), channel.clone())]);
                sidebar.note_bot_channels(&asked.machine, &of, cx);
            });
        }
        let id = SessionKey::new(asked.machine.clone(), id);
        if id != *asked {
            let folder = folder.unwrap_or_else(|| view.read(cx).cwd().path.clone());
            if !self.move_bot(&view, &id, folder, window, cx) {
                return None;
            }
            if gone {
                self.forget_session(asked, window, cx);
                self.forget_unsent(asked);
                self.sidebar
                    .update(cx, |sidebar, cx| sidebar.remove(asked, cx));
            }
        } else if missing {
            self.reattach(&id, window, cx);
        }
        (shown && self.limits.is_none()).then_some(id)
    }

    /// Has session `id` take the place of `from`, with what is typed there
    /// and the keyboard. Off screen, it opens only for what is typed. Returns
    /// whether `from` is needed no more: not without a connection.
    fn move_bot(
        &mut self,
        from: &Entity<SessionView>,
        id: &SessionKey,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let shown = matches!(&self.pane, Pane::Session(view) if view == from);
        if !shown && !from.read(cx).has_message(cx) {
            return true;
        }
        let as_saved = (None, Kind::Session);
        let to = self.saved_view(id.clone(), folder, as_saved, Selection::Join, window, cx);
        let Some(to) = to else {
            return false;
        };
        let typed = from.update(cx, |view, cx| view.take_message(window, cx));
        to.update(cx, |view, cx| view.carry_message(typed, window, cx));
        if shown {
            let keyboard = from.read(cx).keyboard_in(to.read(cx), window, cx);
            self.set_pane(Pane::Session(to), cx);
            self.sync_following(window, cx);
            if let Some(keyboard) = keyboard {
                window.focus(&keyboard, cx);
            }
        }
        true
    }
}
