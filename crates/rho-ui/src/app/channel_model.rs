//! The sessions that answer in a bot's channels, for Settings → Bots, which
//! shows and changes their models with nothing else of them on screen.

use std::rc::Rc;

use futures::{channel::oneshot, future::Shared, FutureExt as _};
use gpui_kit::{App, AppContext as _, Context, Entity, SharedString, Task, WeakEntity, Window};
use rho_ui_core::{Kind, SessionOptions};

use super::{HashMap, RhoApp, Selection};
use crate::{
    auths::Auths, bot::BotKey, machines::SessionKey, pull_requests::not_connected,
    session_view::SessionView, settings_view::Start,
};

/// The app, as Settings reaches the sessions of a bot's channels.
#[derive(Clone)]
pub(crate) struct ChannelSessions {
    pub(super) app: WeakEntity<RhoApp>,
    pub(super) auths: Entity<Auths>,
}

/// The view of a session, which the app goes on following while this lives.
pub(crate) struct Followed {
    pub(crate) view: Entity<SessionView>,
    _kept: Rc<()>,
}

impl ChannelSessions {
    /// Where the sign-ins of each machine are, which name its providers.
    pub(crate) fn auths(&self) -> &Entity<Auths> {
        &self.auths
    }

    /// The view that follows session `id`, if one does.
    pub(crate) fn followed(&self, id: &SessionKey, cx: &mut App) -> Option<Followed> {
        let followed = |app: &mut RhoApp, _: &mut Context<'_, RhoApp>| app.keep_followed(id);
        self.app.update(cx, followed).ok().flatten()
    }

    /// The settings of session `id`, which no view follows, without loading
    /// it.
    pub(crate) fn read(
        &self,
        id: SessionKey,
        cx: &mut App,
    ) -> Task<Result<SessionOptions, SharedString>> {
        let read = self.app.update(cx, |app, cx| app.read_options(id, cx));
        read.unwrap_or_else(|_| Task::ready(Err("The window closed".into())))
    }

    /// Opens the session that answers in `channel`, which its Rho starts if
    /// there is none, and follows it where it is: nothing on screen changes.
    pub(crate) fn open(
        &self,
        bot: &BotKey,
        channel: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Followed, SharedString>> {
        let opened = self.app.update(cx, |app, cx| {
            app.open_channel_unseen(bot, channel.to_owned(), window, cx)
        });
        opened.unwrap_or_else(|_| Task::ready(Err("The window closed".into())))
    }

    /// Lets go of the sessions nothing keeps any more, once the update under
    /// way is over.
    pub(crate) fn settle(&self, window: &mut Window, cx: &mut App) {
        let app = self.app.clone();
        window.defer(cx, move |window, cx| {
            let _ = app.update(cx, |app, cx| app.sync_following(window, cx));
        });
    }
}

/// The reads of sessions' settings on their way. Each has its session send
/// events until it ends, which are for no view: a view follows the session
/// once the read is over.
#[derive(Default)]
pub(super) struct OptionReads(HashMap<SessionKey, Reading>);

/// Done once its sender goes.
type Done = Shared<oneshot::Receiver<()>>;

struct Reading {
    reads: usize,
    /// The last one's.
    done: Done,
}

impl OptionReads {
    /// Whether what session `id` sends is a read's.
    pub(super) fn is_on(&self, id: &SessionKey) -> bool {
        self.0.contains_key(id)
    }

    /// The end of the reads of session `id`, if any is on its way.
    pub(super) fn done(&self, id: &SessionKey) -> Option<Done> {
        self.0.get(id).map(|reading| reading.done.clone())
    }

    fn begin(&mut self, id: &SessionKey, done: Done) {
        let reads = self.0.get(id).map_or(0, |reading| reading.reads) + 1;
        self.0.insert(id.clone(), Reading { reads, done });
    }

    fn end(&mut self, id: &SessionKey) {
        if let Some(reading) = self.0.get_mut(id) {
            reading.reads -= 1;
            if reading.reads == 0 {
                self.0.remove(id);
            }
        }
    }
}

impl RhoApp {
    pub(super) fn channel_sessions(&self, cx: &Context<'_, Self>) -> ChannelSessions {
        ChannelSessions {
            app: cx.weak_entity(),
            auths: self.auths.clone(),
        }
    }

    /// Shows the channels of `bot` in Settings, where each has its model.
    pub(super) fn open_channel_models(
        &mut self,
        bot: &BotKey,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.open_settings_at(Start::BotChannels(bot.clone()), window, cx);
    }

    /// The view that follows session `id`, if one does, to go on so.
    fn keep_followed(&mut self, id: &SessionKey) -> Option<Followed> {
        let mut sessions = self.sessions.iter_mut();
        let open = sessions.find(|open| open.id == *id && open.let_go.is_none())?;
        let kept = open.kept.upgrade().unwrap_or_default();
        open.kept = Rc::downgrade(&kept);
        Some(Followed {
            view: open.view.clone(),
            _kept: kept,
        })
    }

    fn read_options(
        &mut self,
        id: SessionKey,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<SessionOptions, SharedString>> {
        let Some((daemon, _)) = self.ready(&id.machine) else {
            return Task::ready(Err(not_connected(&id.machine)));
        };
        let (tell, told) = oneshot::channel();
        let (ending, done) = oneshot::channel::<()>();
        let before = self.option_reads.done(&id);
        self.option_reads.begin(&id, done.shared());
        // The app's own, as the row that asked may go: cut short, the read
        // would leave the session followed.
        cx.spawn(async move |this, cx| {
            if let Some(before) = before {
                let _ = before.await;
            }
            let read = daemon.read_options(&id.id).await;
            let _ = this.update(cx, |this, _| this.option_reads.end(&id));
            drop(ending);
            let _ = tell.send(read);
        })
        .detach();
        cx.background_spawn(async move {
            match told.await {
                Ok(read) => read.map_err(|error| error.to_string().into()),
                Err(_) => Err("The window closed".into()),
            }
        })
    }

    fn open_channel_unseen(
        &mut self,
        bot: &BotKey,
        channel: String,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<Followed, SharedString>> {
        let Some(client) = self.bots.read(cx).client(bot) else {
            return Task::ready(Err(not_connected(&bot.machine)));
        };
        let bot = bot.clone();
        cx.spawn_in(window, async move |this, cx| {
            let opened = client.open_bot_channel(&channel).await;
            let id = opened.map_err(|error| SharedString::from(error.to_string()))?;
            let kept = this.update_in(cx, |this, window, cx| {
                let bots = this.bots.read(cx);
                let now = bots.daemon(&bot.machine);
                // Another connection, or another bot by now: not its session.
                if !now.is_some_and(|now| client.is_current(&now)) {
                    return Err(not_connected(&bot.machine));
                }
                let Some(folder) = bots.channel(&bot, &channel).map(|now| now.folder.clone())
                else {
                    return Err("The bot no longer answers there".into());
                };
                this.sidebar.update(cx, |sidebar, cx| {
                    let of = HashMap::from([(id.clone(), channel)]);
                    sidebar.note_bot_channels(&bot.machine, &of, cx);
                });
                let id = SessionKey::new(bot.machine.clone(), id);
                this.follow_unseen(&id, folder, window, cx);
                (this.keep_followed(&id)).ok_or_else(|| not_connected(&bot.machine))
            });
            kept.unwrap_or_else(|_| Err("The window closed".into()))
        })
    }

    /// Attaches session `id` with nothing on screen changing: in its view, if
    /// it has one, or in a new one.
    fn follow_unseen(
        &mut self,
        id: &SessionKey,
        folder: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let open = self.opened(id);
        if let Some((view, released)) = open.map(|open| (open.view.clone(), open.let_go.is_some()))
        {
            if !view.read(cx).failed_to_attach() {
                self.join(&view, window, cx);
                if released {
                    self.reattach(id, window, cx);
                }
                return;
            }
            self.forget_session(id, window, cx);
        }
        let as_listed = (None, Kind::Session);
        self.open_view(
            id.clone(),
            folder,
            as_listed,
            Selection::Unseen,
            None,
            window,
            cx,
        );
    }
}
