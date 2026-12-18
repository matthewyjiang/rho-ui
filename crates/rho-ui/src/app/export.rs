//! Native export. Until the typed client ships, only headless tests mount it.

mod form;

use std::{cell::Cell, path::PathBuf, rc::Rc};

use futures::future::LocalBoxFuture;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    dialog::{DialogEntrance, DialogId},
    menu::{PopupMenu, PopupMenuItem},
    Icon, WindowExt as _,
};
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, Global, ParentElement as _, Subscription, Task,
    WeakEntity, Window,
};
use rho_ui_core::{
    platform,
    transcript_file::{Format, Verified},
    Daemon, SessionKey,
};

use super::{Pane, RhoApp, SessionView};
use form::Preset;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Includes {
    pub images: bool,
    pub tools_and_diffs: bool,
    pub timestamps: bool,
}

pub(crate) struct Request {
    pub daemon: Daemon,
    pub session: SessionKey,
    pub workspace: String,
    pub format: Format,
    pub include: Includes,
}

pub(crate) enum Failure {
    Unsupported,
    Interrupted,
}

// Both boundaries are controlled by the headless test. The picker is local;
// only Request crosses to the provider, never a local path.
pub(crate) struct Mount {
    pub app: WeakEntity<RhoApp>,
    pub byte_limit: u64,
    pub picker: Box<dyn Fn(&'static str) -> LocalBoxFuture<'static, Option<PathBuf>>>,
    pub download: Box<dyn Fn(Request) -> LocalBoxFuture<'static, Result<Payload, Failure>>>,
}
impl Global for Mount {}

pub(crate) struct Payload {
    pub bytes: &'static [u8],
    pub digest: [u8; 32],
}

/// Existing session rows can remain visible through a detach or deletion.
/// A deletion owns a hold even if a concurrent follow answers first.
#[derive(Default)]
pub(super) struct Follow {
    waiting: Cell<bool>,
    deleting: std::cell::RefCell<std::rc::Weak<()>>,
}

impl Follow {
    fn ready(&self) -> bool {
        !self.waiting.get() && self.deleting.borrow().upgrade().is_none()
    }
    pub(super) fn wait(&self, cx: &mut Context<'_, RhoApp>) {
        self.waiting.set(true);
        cx.notify();
    }
    pub(super) fn deleting(&self, cx: &mut Context<'_, RhoApp>) -> Rc<()> {
        self.wait(cx);
        let token = self.deleting.take().upgrade().unwrap_or_default();
        *self.deleting.borrow_mut() = Rc::downgrade(&token);
        token
    }
    pub(super) fn attached(
        &self,
        answer: &Result<rho_ui_core::Attached, rho_ui_core::DaemonError>,
    ) {
        self.waiting.set(answer.is_err());
    }
}

struct Binding {
    app: WeakEntity<RhoApp>,
    view: WeakEntity<SessionView>,
    session: SessionKey,
    workspace: String,
    attachment: u64,
    daemon: Daemon,
    epoch: u64,
}

impl Binding {
    fn capture(view: &WeakEntity<SessionView>, cx: &App) -> Option<Self> {
        let app = cx.try_global::<Mount>()?.app.clone();
        let entity = view.upgrade()?;
        let source = entity.read(cx);
        let session = source.key();
        let (workspace, attachment) = source.export_attachment()?;
        let (daemon, epoch) = app.upgrade()?.read(cx).ready(&session.machine)?;
        let binding = Self {
            app,
            view: view.clone(),
            session,
            workspace: workspace.to_owned(),
            attachment,
            daemon,
            epoch,
        };
        binding.current(cx).then_some(binding)
    }

    fn current(&self, cx: &App) -> bool {
        let (Some(app), Some(view)) = (self.app.upgrade(), self.view.upgrade()) else {
            return false;
        };
        let app = app.read(cx);
        let source = view.read(cx);
        matches!(&app.pane,Pane::Session(active) if active == &view)
            && app.limits.is_none()
            && app
                .connection(&self.session.machine)
                .is_some_and(|c| !c.export_ended)
            && app.opened(&self.session).is_some_and(|open| {
                open.view == view && open.let_go.is_none() && open.export_follow.ready()
            })
            && source.key() == self.session
            && source.export_attachment() == Some((&self.workspace, self.attachment))
            && source.daemon().is_same_connection(&self.daemon)
            && app
                .ready(&self.session.machine)
                .is_some_and(|(daemon, epoch)| {
                    epoch == self.epoch && daemon.is_same_connection(&self.daemon)
                })
    }
}

pub(crate) fn menu_item(menu: PopupMenu, view: &WeakEntity<SessionView>, cx: &App) -> PopupMenu {
    let Some(binding) = Binding::capture(view, cx) else {
        return menu;
    };
    let binding = Rc::new(binding);
    menu.separator().item(
        PopupMenuItem::new("Export conversation…")
            .icon(Icon::new(IconName::Download))
            .on_click(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                if !binding.current(cx) || window.has_active_dialog(cx) {
                    return;
                }
                let (Some(app), Some(view)) = (binding.app.upgrade(), binding.view.upgrade())
                else {
                    return;
                };
                let form = cx.new(|cx| Export {
                    _watches: [
                        cx.observe(&app, |form: &mut Export, _, cx| form.invalidate(cx)),
                        cx.observe(&view, |form, _, cx| form.invalidate(cx)),
                    ],
                    dialog: None,
                    binding: Rc::clone(&binding),
                    format: Format::Html,
                    preset: Preset::Conversation,
                    phase: Phase::Ready(None),
                });
                let handle = form.downgrade();
                let id = window.open_dialog(cx, move |dialog, window, _| {
                    let content = form.clone();
                    let closing = form.downgrade();
                    dialog
                        .title("Export conversation")
                        .entrance(DialogEntrance::Fade)
                        .centered()
                        .w(window.rem_size() * 28.)
                        .on_close(move |_, _, cx| {
                            let _ = closing.update(cx, |form, _| form.phase = Phase::Closed);
                        })
                        .content(move |body, _, _| body.child(content.clone()))
                });
                let _ = handle.update(cx, |form, _| form.dialog = Some(id));
            }),
    )
}

enum Phase {
    Ready(Option<String>),
    Saving { _task: Task<()> },
    Invalidated,
    Closed,
}

struct Export {
    binding: Rc<Binding>,
    _watches: [Subscription; 2],
    dialog: Option<DialogId>,
    format: Format,
    preset: Preset,
    phase: Phase,
}

impl Export {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !matches!(self.phase, Phase::Ready(_)) {
            return;
        }
        if !self.binding.current(cx) {
            self.changed(cx);
            return;
        }
        let Some(home) = platform::home_dir() else {
            self.phase = Phase::Ready(Some(
                "Couldn't open the save dialog. Check your home folder.".into(),
            ));
            cx.notify();
            return;
        };
        let format = self.format;
        let name = format.suggested_name();
        // HeadlessAppContext queues the local prompt but exposes no responder.
        let _prompt = cx.prompt_for_new_path(&home, Some(name));
        let picked = (cx.global::<Mount>().picker)(name);
        let limit = cx.global::<Mount>().byte_limit;
        let task = cx.spawn_in(window, async move |this, cx| {
            let Some(path) = picked.await else {
                let _ = this.update(cx, |form, cx| form.done(None, cx));
                return;
            };
            let stage = cx
                .background_spawn(async move {
                    rho_ui_core::transcript_file::Download::start(path, format, limit)
                })
                .await;
            let stage = match stage {
                Ok(stage) => stage,
                Err(err) => {
                    let _ = this.update(cx, |form, cx| form.done(Some(err.to_string()), cx));
                    return;
                }
            };
            let Ok(Some(download)) = this.update(cx, Self::begin) else {
                return;
            };
            let result = match download.await {
                Ok(payload) => cx
                    .background_spawn(async move {
                        let size =
                            u64::try_from(payload.bytes.len()).expect("fixture length fits u64");
                        stage.append(payload.bytes)?.verify(size, payload.digest)
                    })
                    .await
                    .map_err(|err| err.to_string()),
                Err(Failure::Unsupported) => {
                    Err("Update Rho on the session’s machine to export conversations.".into())
                }
                Err(Failure::Interrupted) => Err("Download interrupted. Try again.".into()),
            };
            let _ = this.update_in(cx, |form, window, cx| form.finish(result, window, cx));
        });
        self.phase = Phase::Saving { _task: task };
        cx.notify();
    }

    fn begin(
        &mut self,
        cx: &mut Context<'_, Self>,
    ) -> Option<LocalBoxFuture<'static, Result<Payload, Failure>>> {
        if !self.pending(cx) {
            return None;
        }
        Some((cx.global::<Mount>().download)(Request {
            daemon: self.binding.daemon.clone(),
            session: self.binding.session.clone(),
            workspace: self.binding.workspace.clone(),
            format: self.format,
            include: self.preset.fields(),
        }))
    }

    fn pending(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if !matches!(self.phase, Phase::Saving { .. }) {
            return false;
        }
        if self.binding.current(cx) {
            return true;
        }
        self.changed(cx);
        false
    }

    fn invalidate(&mut self, cx: &mut Context<'_, Self>) {
        if matches!(self.phase, Phase::Saving { .. } | Phase::Ready(_)) && !self.binding.current(cx)
        {
            self.changed(cx);
        }
    }

    fn changed(&mut self, cx: &mut Context<'_, Self>) {
        self.phase = Phase::Invalidated;
        cx.notify();
    }

    fn done(&mut self, error: Option<String>, cx: &mut Context<'_, Self>) {
        if matches!(self.phase, Phase::Saving { .. } | Phase::Ready(_)) {
            self.phase = Phase::Ready(error);
            cx.notify();
        }
    }

    fn finish(
        &mut self,
        result: Result<Verified, String>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.pending(cx) {
            return;
        }
        // All writes and syncs are done. Claim the name in the same turn
        // as the final binding check so cancellation cannot race a worker.
        match result.and_then(|file| file.publish().map_err(|err| err.to_string())) {
            Ok(()) => {
                self.phase = Phase::Closed;
                if let Some(id) = self.dialog {
                    window.close_dialog_by_id(id, cx);
                }
            }
            Err(error) => self.done(Some(error), cx),
        }
    }
}

/// Hold the old subscription's completion while the UI reopens its session.
pub(crate) fn hold_detach(
    app: &mut RhoApp,
    id: &SessionKey,
    cx: &mut Context<'_, RhoApp>,
) -> futures::channel::oneshot::Sender<()> {
    let open = app
        .sessions
        .iter_mut()
        .find(|open| &open.id == id)
        .expect("open session");
    let detach = open.let_go.take().expect("released");
    let (release, wait) = futures::channel::oneshot::channel();
    open.let_go = Some(cx.spawn(async move |_, _| {
        detach.await;
        let _ = wait.await;
    }));
    release
}

/// Deliver a detach independently of any following socket closure.
pub(crate) fn detached(
    reason: rho_ui_core::Detached,
    app: &mut RhoApp,
    key: &SessionKey,
    window: &mut Window,
    cx: &mut Context<'_, RhoApp>,
) {
    app.route_event(
        &key.machine,
        rho_ui_core::DaemonEvent::Detached {
            session: key.id.clone(),
            reason,
        },
        window,
        cx,
    );
}

/// Probe the menu in the same event turn as deletion, before any daemon answer.
pub(crate) fn offer_during_delete(
    app: &gpui_kit::Entity<RhoApp>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let view = app.read(cx).active_session().expect("session still open");
    let key = view.read(cx).key();
    app.update(cx, |app, cx| app.delete_session(key, window, cx));
    Binding::capture(&view.downgrade(), cx).is_some()
}
