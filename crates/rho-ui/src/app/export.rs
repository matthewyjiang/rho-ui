//! The dialog owns the picker and download until the user cancels or the file commits.

mod form;

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    dialog::{DialogEntrance, DialogId},
    menu::{PopupMenu, PopupMenuItem},
    Icon, WindowExt as _,
};
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, ParentElement as _, Subscription, Task, WeakEntity,
    Window,
};
use rho_ui_core::{
    platform,
    transcript_file::{Download, Format, Includes, Verified},
    Daemon, SessionKey,
};

use super::{Pane, RhoApp, SessionView};
use form::Preset;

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
        let entity = view.upgrade()?;
        let source = entity.read(cx);
        let app = source.owner.clone()?;
        let session = source.key();
        let (workspace, attachment) = source.export_attachment()?;
        let (daemon, epoch) = app.upgrade()?.read(cx).ready(&session.machine)?;
        if !daemon.supports_export() {
            return None;
        }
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
                .is_some_and(|c| !c.export_ended && c.redial.is_none())
            && app.opened(&self.session).is_some_and(|open| {
                open.view == view
                    && open.let_go.is_none()
                    && open.follow.get() == super::FollowState::Attached
                    && Rc::strong_count(&open.deletion) == 1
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
                let id = window.open_dialog(cx, move |dialog, window, cx| {
                    let dismissible = form.read(cx).dismissible();
                    let cancel = form.downgrade();
                    let content = form.clone();
                    let closing = form.downgrade();
                    dialog
                        .title("Export conversation")
                        .close_button(dismissible)
                        .overlay_closable(dismissible)
                        .keyboard(dismissible)
                        .entrance(DialogEntrance::Fade)
                        .centered()
                        .w(window.rem_size() * 28.)
                        .on_ok(|_, _, _| false)
                        .on_cancel(move |_, _, cx| {
                            cancel
                                .upgrade()
                                .is_none_or(|form| form.read(cx).dismissible())
                        })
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
    Publishing,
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
    fn dismissible(&self) -> bool {
        !matches!(self.phase, Phase::Publishing)
    }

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
        let prompt = cx.prompt_for_new_path(&home, Some(name));
        let picked = async move { prompt.await.ok().and_then(Result::ok) };
        #[cfg(test)]
        let picked = crate::ui_tests::export::intercept(name, picked, cx);
        let task = cx.spawn_in(window, async move |this, cx| {
            let path = match picked.await {
                Some(Some(path)) => path,
                other => {
                    let error = other
                        .is_none()
                        .then(|| "Couldn’t open the save dialog. Try again.".into());
                    let _ = this.update(cx, |form, cx| form.done(error, cx));
                    return;
                }
            };
            let stage = cx
                .background_spawn(async move { Download::prepare(path, format) })
                .await;
            let stage = match stage {
                Ok(stage) => stage,
                Err(err) => {
                    let _ = this.update(cx, |form, cx| form.done(Some(err.to_string()), cx));
                    return;
                }
            };
            let Ok(Some(download)) = this.update(cx, |form, cx| form.begin(stage, cx)) else {
                return;
            };
            let result = download.await;
            let _ = this.update_in(cx, |form, window, cx| form.finish(result, window, cx));
        });
        self.phase = Phase::Saving { _task: task };
        cx.notify();
    }

    fn begin(
        &mut self,
        file: Download,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<Verified, String>>> {
        if !self.pending(cx) {
            return None;
        }
        let daemon = self.binding.daemon.clone();
        let session = self.binding.session.id.clone();
        let workspace = self.binding.workspace.clone();
        let include = self.preset.fields();
        Some(cx.background_spawn(async move {
            daemon
                .export_session(&session, &workspace, include, file)
                .await
                .map_err(|err| err.to_string())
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
        let file = match result {
            Ok(file) => file,
            Err(error) => return self.done(Some(error), cx),
        };
        // Irrevocable after the last binding check. Never block the window
        // on the filesystem or cancel an already dispatched rename.
        self.phase = Phase::Publishing;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_spawn(async move { file.publish() }).await;
            let _ = this.update_in(cx, |form, window, cx| {
                if !matches!(form.phase, Phase::Publishing) {
                    return;
                }
                match result {
                    Ok(()) => {
                        form.phase = Phase::Closed;
                        if let Some(id) = form.dialog {
                            window.close_dialog_by_id(id, cx);
                        }
                    }
                    Err(err) => {
                        form.phase = Phase::Ready(Some(err.to_string()));
                        form.invalidate(cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
pub(crate) fn delete(
    app: &mut RhoApp,
    key: SessionKey,
    window: &mut Window,
    cx: &mut Context<'_, RhoApp>,
) {
    app.delete_session(key, window, cx);
}

#[cfg(test)]
pub(crate) fn follow_again(
    app: &mut RhoApp,
    key: &SessionKey,
    window: &mut Window,
    cx: &mut Context<'_, RhoApp>,
) {
    app.reattach(key, window, cx);
}
