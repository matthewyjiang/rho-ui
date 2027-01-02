//! The model of the session that answers in a channel, which the channel's
//! row shows and changes as that session's composer does.
//!
//! Showing it never loads the session. Where a view follows the session, its
//! own settings show here too; else they are read once, as the channel
//! unfolds. A pick then opens the session, which Rho starts if the channel
//! has none yet, and makes the change in the view that follows it from then
//! on, off screen. So a turn under way, and a handoff, hold and ask as they do
//! in the composer.

use super::*;

use gpui_kit::{relative, AppContext as _, Context, Render, Subscription};
use rho_ui_core::{Daemon, OptionChange, SessionId, SessionOptions};

use crate::{
    app::{ChannelSessions, Followed},
    design::problem_line,
    machines::SessionKey,
    session_settings::{Reach, Scope, SessionSettings, SettingsEvent},
    session_view::SessionView,
};

/// The most of its row that the model and a switch that waits take, which
/// leaves the label whole.
const MODEL_SHARE: f32 = 0.6;

const LABEL: &str = "Model";

/// The session that answers in the channel.
enum Answering {
    Nobody,
    /// Opened by a pick, and the bot has yet to list it.
    Opened(SessionId),
    Listed(SessionId),
}

impl Answering {
    fn id(&self) -> Option<&SessionId> {
        match self {
            Self::Nobody => None,
            Self::Opened(id) | Self::Listed(id) => Some(id),
        }
    }
}

pub(in super::super) struct ChannelModel {
    sessions: ChannelSessions,
    daemon: Daemon,
    key: BotKey,
    /// The channel's id, and its name as `#agents`.
    channel: String,
    name: SharedString,
    session: Answering,
    /// What was read of it, for as long as no view has it open.
    picker: Option<(Entity<SessionSettings>, [Subscription; 2])>,
    kept: Option<(Followed, [Subscription; 3])>,
    /// Picked, for once the session is open, with the row itself, which
    /// Settings closing doesn't end until then.
    picked: Option<(OptionChange, Entity<Self>)>,
    /// Why the settings couldn't be read, or the last pick not made.
    problem: Option<SharedString>,
}

impl ChannelModel {
    pub(in super::super) fn new(
        sessions: ChannelSessions,
        key: BotKey,
        channel: &BotChannel,
        daemon: Daemon,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        // The app may be the one that opens Settings just now.
        cx.defer_in(window, Self::start);
        cx.on_release_in(window, |this, window, cx| {
            this.kept = None;
            this.sessions.settle(window, cx);
        })
        .detach();
        Self {
            sessions,
            daemon,
            key,
            channel: channel.id.clone(),
            name: format!("#{}", channel.name).into(),
            session: (channel.session.clone())
                .map_or(Answering::Nobody, |id| Answering::Listed(id.into())),
            picker: None,
            kept: None,
            picked: None,
            problem: None,
        }
    }

    /// Whether this still tells of the channel, in which `session` answers
    /// now, as `daemon` says.
    pub(in super::super) fn goes_on(
        &mut self,
        daemon: &Daemon,
        session: Option<&SessionId>,
    ) -> bool {
        if !self.daemon.is_same_connection(daemon) {
            return false;
        }
        match (&self.session, session) {
            (Answering::Nobody | Answering::Opened(_), None) => true,
            // The one a pick is opening.
            (Answering::Nobody, Some(_)) => self.picked.is_some(),
            (Answering::Opened(id) | Answering::Listed(id), Some(now)) if id == now => {
                self.session = Answering::Listed(now.clone());
                true
            }
            (Answering::Opened(_) | Answering::Listed(_), _) => false,
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(session) = self.session.id() else {
            self.show_read(None, window, cx);
            return;
        };
        let id = SessionKey::new(self.key.machine.clone(), session.clone());
        if let Some(kept) = self.sessions.followed(&id, cx) {
            self.follow(kept, window, cx);
            return;
        }
        let read = self.sessions.read(id, cx);
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(options) => this.show_read(Some(&options), window, cx),
                Err(why) => {
                    this.problem = Some(format!("Couldn't read: {why}").into());
                    this.show_read(None, window, cx);
                }
            });
        })
        .detach();
    }

    /// Shows `options`, as read of the session, or where it has none, rho's
    /// models to pick from.
    fn show_read(
        &mut self,
        options: Option<&SessionOptions>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some((picker, _)) = &self.picker {
            picker.update(cx, |picker, cx| picker.sync(options, window, cx));
            return;
        }
        let (auths, machine) = (self.sessions.auths().clone(), self.key.machine.clone());
        let picker = cx.new(|cx| {
            let daemon = self.daemon.clone();
            let mut picker =
                SessionSettings::new(daemon, None, options, Scope::Session, window, cx);
            picker.set_reach(Reach::Channel, window, cx);
            picker.follow_providers(&auths, machine, window, cx);
            picker
        });
        let subscriptions = [
            cx.observe(&picker, |_, _, cx| cx.notify()),
            cx.subscribe_in(&picker, window, |this, _, event, window, cx| match event {
                SettingsEvent::Switch(model) => {
                    this.pick(OptionChange::Model(model.clone()), window, cx);
                }
                SettingsEvent::Configure(change) => this.pick(change.clone(), window, cx),
                _ => {}
            }),
        ];
        self.picker = Some((picker, subscriptions));
        cx.notify();
    }

    /// Opens the session to make `change` in it.
    fn pick(&mut self, change: OptionChange, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.picked.is_some() {
            return;
        }
        self.problem = None;
        // A view Rho refused would answer for the one that opens now.
        let refused = |(kept, _): &(Followed, _)| kept.view.read(cx).unfollowed_why().is_some();
        if self.kept.as_ref().is_some_and(refused) {
            self.kept = None;
        }
        self.picked = Some((change, cx.entity()));
        cx.notify();
        let opened = self.sessions.open(&self.key, &self.channel, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            let _ = this.update_in(cx, |this, window, cx| match opened {
                Ok(kept) => {
                    let id = kept.view.read(cx).key().id;
                    if this.session.id() != Some(&id) {
                        this.session = Answering::Opened(id);
                    }
                    this.follow(kept, window, cx);
                }
                Err(why) => this.refused(&why, cx),
            });
        })
        .detach();
    }

    /// Shows the settings of a view that follows the session, and changes
    /// them there.
    fn follow(&mut self, kept: Followed, window: &mut Window, cx: &mut Context<'_, Self>) {
        let settings = kept.view.read(cx).settings().clone();
        let subscriptions = [
            cx.observe_in(&kept.view, window, |this, _, window, cx| {
                this.view_changed(window, cx);
            }),
            cx.observe(&settings, |_, _, cx| cx.notify()),
            cx.subscribe(&settings, |this, _, event, cx| {
                this.problem = match event {
                    SettingsEvent::Failed { message, .. } => Some(message.clone().into()),
                    SettingsEvent::Changed(_) | SettingsEvent::Switch(_) => None,
                    _ => return,
                };
                cx.notify();
            }),
        ];
        self.kept = Some((kept, subscriptions));
        self.view_changed(window, cx);
    }

    /// Makes the change that waits once the session takes it.
    fn view_changed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        cx.notify();
        let Some((kept, _)) = &self.kept else {
            return;
        };
        let view = kept.view.read(cx);
        if view.takes_changes() {
            if let Some((change, _)) = self.picked.take() {
                let settings = view.settings().clone();
                settings.update(cx, |settings, cx| settings.pick(change, window, cx));
            }
        } else if let Some(why) = view.unfollowed_why().filter(|_| self.picked.is_some()) {
            self.refused(&why, cx);
        } else if !view.holds() {
            // One that only shows what was said, as restored at start.
            let options = view.settings().read(cx).options().cloned();
            self.show_read(options.as_ref(), window, cx);
        }
    }

    /// Says why what was picked isn't so.
    fn refused(&mut self, why: &str, cx: &mut Context<'_, Self>) {
        self.picked = None;
        self.problem = Some(format!("Couldn't change model: {why}").into());
        cx.notify();
    }

    /// The settings to show: the view's, or while it waits for the session,
    /// or can't have it, those read before. `None` until they are read.
    fn settings<'a>(&'a self, cx: &'a App) -> Option<&'a Entity<SessionSettings>> {
        let picker = self.picker.as_ref().map(|(picker, _)| picker);
        let followed = (self.kept.as_ref()).map(|(kept, _)| kept.view.read(cx));
        let followed = followed.filter(|view| self.picked.is_none() && view.holds());
        let settings = followed.map(SessionView::settings);
        (settings.filter(|settings| settings.read(cx).options().is_some())).or(picker)
    }
}

impl Render for ChannelModel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let id = |part: &str| {
            self.key
                .element(&format!("bot-channel-{part}-{}", self.channel))
        };
        let settings = self.settings(cx);
        let model = settings.map(|settings| settings.read(cx).model_name());
        let (shown, known) = match (model, self.session.id()) {
            (Some(Some(model)), _) => (model, true),
            (Some(None), None) => ("Default".into(), true),
            (Some(None), Some(_)) if self.problem.is_some() => ("Choose a model".into(), true),
            _ => ("Loading…".into(), false),
        };
        let busy = self.picked.is_some()
            || settings.is_some_and(|settings| settings.read(cx).is_switching());
        let trigger = Button::new(id("model"))
            .outline()
            .with_size(TOOL)
            .min_w(LEVEL_WIDTH)
            .max_w_full()
            .justify_between()
            .loading(busy)
            .accessibility_label(format!("{LABEL} in {}: {shown}", self.name))
            .child(whole_on_hover(div().id(id("model-name")), shown))
            .dropdown_caret(true);
        let control = match settings.filter(|_| known && !busy) {
            Some(settings) => SessionSettings::render_in_settings(settings, trigger, window, cx)
                .map(IntoElement::into_any_element),
            None => Some(trigger.disabled(true).into_any_element()),
        };
        let control = h_flex()
            .ml_auto()
            .min_h(LIST_ROW)
            .min_w(LEVEL_WIDTH)
            .max_w(relative(MODEL_SHARE))
            .children(control);
        let problem = self
            .problem
            .clone()
            .map(|why| problem_line(id("model-trouble"), why, cx));
        // The label stays beside the button when a switch that waits wraps,
        // and the button goes under it where both don't fit.
        let label = h_flex().h(LIST_ROW).flex_shrink_0().child(LABEL);
        let line = h_flex().items_start().flex_wrap().gap_x(space::GROUP);
        v_flex()
            .child(line.child(label).child(control))
            .children(problem)
    }
}
