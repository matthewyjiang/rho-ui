//! The daemon owns the grant. Only the creating dialog ever holds its URL.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{SelectableText, TestSupportExt as _};
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    dialog::DialogEntrance,
    h_flex,
    input::{Input, InputState},
    v_flex, ActiveTheme as _, IconName, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
};

use chrono::{DateTime, Local};
use gpui_kit::{App, Global, Subscription};
use rho_ui_core::{
    Daemon, DaemonError, GuestAccess as Access, GuestCreateResponse, GuestGrant, GuestPackError,
    GuestStatusResponse, SessionId,
};

use super::{Link, SessionView};
use crate::{
    confirm::{Confirmation, Stakes},
    design::space,
    keys::in_page,
    machines::SessionKey,
    store::StateDb,
};

mod pack;

pub(crate) struct GuestOrigins(pub(crate) StateDb);
impl Global for GuestOrigins {}

struct Host {
    machine: String,
    daemon: String,
}

impl Host {
    fn origin(&self, db: &StateDb) -> Option<String> {
        db.query(
            "SELECT origin FROM guest_origins WHERE machine = ? AND daemon = ?",
            [&self.machine, &self.daemon],
            |row| row.get(0),
        )
        .pop()
    }

    fn remember(&self, db: &StateDb, origin: &str) {
        db.execute(
            "INSERT OR REPLACE INTO guest_origins (machine, daemon, origin) VALUES (?, ?, ?)",
            [self.machine.as_str(), self.daemon.as_str(), origin],
        );
    }
}

enum Panel {
    Pending,
    Copying(String),
    Invalidated,
    Error(String),
    Setup,
    Active(GuestGrant, LinkCopy),
    /// The machine downloads the page guests open.
    Downloading,
    /// A person installs the page there, with this command.
    ByHand(&'static str),
    /// It has no page to share with; why.
    NoPack(String),
}

enum LinkCopy {
    Available(String),
    /// In a page, once asked to copy: the link as text ([`Form::copy_in_page`]).
    Shown(String),
    Copied,
    Unavailable,
}

enum Request {
    Status,
    Create(String, Access),
    Copy(String),
    Revoke(String),
}

enum Reply {
    Status(GuestStatusResponse),
    Created(GuestCreateResponse),
    Copy(GuestGrant),
}

impl Request {
    async fn send(
        self,
        daemon: &Daemon,
        session: &SessionId,
        downloading: impl FnOnce(),
    ) -> Result<Reply, GuestPackError> {
        match self {
            Self::Status => daemon
                .prepare_guest(&pack::source(), downloading)
                .await
                .map(Reply::Status),
            Self::Create(origin, access) => Ok(Reply::Created(
                daemon.guest_create(session, origin, access).await?,
            )),
            Self::Revoke(id) => {
                daemon.guest_revoke(id.clone()).await?;
                let status = daemon.guest_status().await?;
                if status.active.as_ref().is_some_and(|grant| grant.id != id) {
                    return Err(DaemonError::Refused(
                        "A different link is now active. Check it before revoking.".into(),
                    )
                    .into());
                }
                Ok(Reply::Status(status))
            }
            Self::Copy(id) => {
                let status = daemon.guest_status().await?;
                match status.active {
                    Some(grant) if grant.id == id => Ok(Reply::Copy(grant)),
                    _ => Err(DaemonError::Refused(
                        "That link ended or was replaced. It won’t work.".into(),
                    )
                    .into()),
                }
            }
        }
    }
}

struct Form {
    title: SharedString,
    view: WeakEntity<SessionView>,
    daemon: Daemon,
    session: SessionId,
    host: Option<Host>,
    origin: Entity<InputState>,
    access: Access,
    panel: Panel,
    /// The dialog's keyboard focus until the user moves it to a control.
    focus: FocusHandle,
    focus_origin: bool,
    _watch: Subscription,
}

impl SessionView {
    pub(super) fn open_share(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let title = self
            .machines
            .read(cx)
            .control_name("Share", &self.cwd.machine);
        let host = self.daemon.info().identity().map(|identity| Host {
            machine: self.cwd.machine.to_string(),
            daemon: identity.id.to_string(),
        });
        let saved = host
            .as_ref()
            .and_then(|host| host.origin(&cx.global::<GuestOrigins>().0))
            .unwrap_or_default();
        let origin = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://guests.example.com")
                .default_value(saved)
        });
        let view = cx.entity();
        let content = cx.new(|cx| Form {
            title: title.clone(),
            view: view.downgrade(),
            daemon: self.daemon.clone(),
            session: self.session.id().clone(),
            host,
            origin,
            access: Access::View,
            panel: Panel::Pending,
            focus: cx.focus_handle(),
            focus_origin: true,
            _watch: cx.observe(&view, |form: &mut Form, _, cx| {
                if !form.connected(cx) {
                    form.panel = Panel::Invalidated;
                }
                cx.notify();
            }),
        });
        content.update(cx, |form, cx| form.request(Request::Status, cx));
        let focus = content.read(cx).focus.clone();
        crate::confirm::open_dialog(window, cx, move |dialog, window, _| {
            let content = content.clone();
            let closing = content.clone();
            let dialog = dialog
                .on_close(move |_, _, cx| {
                    closing.update(cx, |form, _| form.panel = Panel::Invalidated);
                })
                .entrance(DialogEntrance::Fade)
                .centered()
                .w(window.rem_size() * 34.);
            crate::confirm::titled(dialog, title.clone(), content)
        });
        // Else Kit focuses the first control, which is Stop sharing if the status
        // arrives before the first frame.
        window.focus(&focus, cx);
    }
}

impl Form {
    fn connected(&self, cx: &App) -> bool {
        self.view.upgrade().is_some_and(|view| {
            let view = view.read(cx);
            view.link == Link::Following
                && view.daemon.is_same_connection(&self.daemon)
                && *view.session.id() == self.session
        })
    }

    /// Whether loading the session could make it [`Self::ready`].
    fn shareable(&self, cx: &App) -> bool {
        self.view
            .upgrade()
            .is_some_and(|view| view.read(cx).is_listed())
    }

    fn ready(&self, cx: &App) -> bool {
        self.view.upgrade().is_some_and(|view| {
            let view = view.read(cx);
            view.holds()
                && view.is_listed()
                && view.export_attachment().is_some()
                && !view.session.is_replaying()
        })
    }

    fn request(&mut self, action: Request, cx: &mut Context<'_, Self>) {
        if matches!(self.panel, Panel::Invalidated) {
            return;
        }
        // The grant whose link a page has copied, and shows on while this
        // checks it.
        let mut shown = None;
        match (&action, &mut self.panel) {
            (Request::Copy(id), Panel::Active(_, LinkCopy::Shown(_))) => shown = Some(id.clone()),
            (Request::Copy(_), Panel::Active(_, LinkCopy::Available(url))) => {
                self.panel = Panel::Copying(std::mem::take(url));
            }
            (Request::Copy(_), _) => return,
            _ => self.panel = Panel::Pending,
        }
        self.access = Access::View;
        cx.notify();
        let daemon = self.daemon.clone();
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            let downloading = || {
                let _ = this.update(&mut cx.clone(), |this, cx| {
                    if matches!(this.panel, Panel::Pending) {
                        this.panel = Panel::Downloading;
                        cx.notify();
                    }
                });
            };
            let result = action.send(&daemon, &session, downloading).await;
            let _ = this.update(cx, |this, cx| {
                if matches!(this.panel, Panel::Invalidated) || !this.connected(cx) {
                    this.panel = Panel::Invalidated;
                    cx.notify();
                    return;
                }
                if let Some(id) = shown {
                    // Only a failure changes what a page shows, unless it
                    // has gone on to something else.
                    let still = matches!(&this.panel, Panel::Active(grant, _) if grant.id == id);
                    if result.is_ok() || !still {
                        return;
                    }
                }
                this.panel = match result {
                    Ok(Reply::Created(created)) => {
                        if let Some(host) = &this.host {
                            host.remember(&cx.global::<GuestOrigins>().0, &created.grant.origin);
                        }
                        Panel::Active(created.grant, LinkCopy::Available(created.url))
                    }
                    Ok(Reply::Copy(grant)) => {
                        let Panel::Copying(url) = &mut this.panel else {
                            return;
                        };
                        cx.write_to_clipboard(ClipboardItem::new_string(std::mem::take(url)));
                        Panel::Active(grant, LinkCopy::Copied)
                    }
                    Ok(Reply::Status(status)) => match (status.active, status.pack_error) {
                        (Some(grant), _) => Panel::Active(grant, LinkCopy::Unavailable),
                        (None, Some(error)) => Panel::NoPack(error),
                        (None, None) => Panel::Setup,
                    },
                    Err(GuestPackError::Daemon(error)) => Panel::Error(error.to_string()),
                    Err(GuestPackError::Bridge {
                        command: Some(command),
                        ..
                    }) => Panel::ByHand(command),
                    Err(error) => Panel::NoPack(error.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn create(&mut self, cx: &mut Context<'_, Self>) {
        if !matches!(self.panel, Panel::Setup) || !self.connected(cx) || !self.ready(cx) {
            return;
        }
        let origin = self.origin.read(cx).value().trim().to_owned();
        self.request(Request::Create(origin, self.access), cx);
    }

    /// Copies the link in a page, before the grant is checked: a browser
    /// allows it only within a few seconds of the click, or during it. It
    /// doesn't say when it refused, so the link stays until the dialog closes.
    fn copy_in_page(&mut self, cx: &mut Context<'_, Self>) {
        let Panel::Active(_, copy) = &mut self.panel else {
            return;
        };
        let (LinkCopy::Available(url) | LinkCopy::Shown(url)) = copy else {
            return;
        };
        let url = std::mem::take(url);
        cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
        *copy = LinkCopy::Shown(url);
    }

    fn setup(&self, cx: &Context<'_, Self>) -> AnyElement {
        let prompt = self.access == Access::Prompt;
        let warning = if prompt {
            "Only invite trusted guests. They can read recent and new messages and make the agent run commands as you or reach linked machines, even while you’re offline."
        } else {
            "Anyone with the link can read recent and new messages. Check for sensitive information."
        };
        let create = Button::new("share-create")
            .primary()
            .icon(Lucide::Link)
            .accessibility_label("Create link for up to 1 hour")
            .tooltip("Create link for up to 1 hour")
            .on_click(cx.listener(|this, _, _, cx| this.create(cx)));
        let hint =
            "Forward a dedicated site to 127.0.0.1:8788 on the session host. Links last up to 1 hour, even if you quit Rho UI.";
        let origin = v_flex()
            .gap(space::PART)
            .child("HTTPS origin")
            .child(
                Input::new(&self.origin)
                    .id("share-origin")
                    .aria_label("HTTPS origin"),
            )
            .child(div().text_color(cx.theme().muted_foreground).child(hint));
        let permission = Checkbox::new("share-prompt")
            .checked(prompt)
            .label("Allow guests to send prompts")
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.access = if *checked {
                    Access::Prompt
                } else {
                    Access::View
                };
                cx.notify();
            }));
        v_flex()
            .gap(space::GROUP)
            .child(origin)
            .child(permission)
            .child(Alert::warning("share-warning", warning).small())
            .child(h_flex().justify_end().child(create))
            .into_any_element()
    }

    fn shared_session(&self, grant: &GuestGrant, cx: &App) -> String {
        if grant.session.as_str() == self.session.as_str() {
            return "Sharing this session".to_owned();
        }
        let title = self.view.upgrade().and_then(|view| {
            let view = view.read(cx);
            let (sidebar, _) = view.session_list.as_ref()?;
            let key = SessionKey::new(
                view.cwd.machine.clone(),
                SessionId::from(grant.session.as_str()),
            );
            sidebar.read(cx).session_title(&key)
        });
        match title {
            Some(title) => format!("Another session is already being shared: {title}."),
            None => "Another session is already being shared.".to_owned(),
        }
    }

    fn stop_button(grant: &GuestGrant, cx: &Context<'_, Self>) -> Button {
        let id = grant.id.clone();
        Button::new("share-revoke")
            .danger()
            .icon(Lucide::Unlink)
            .label("Stop sharing…")
            .on_click(cx.listener(move |_, _, window, cx| {
                let form = cx.weak_entity();
                let id = id.clone();
                Confirmation {
                    icon: Lucide::Unlink,
                    stakes: Stakes::Loss,
                    title: "Stop sharing?".into(),
                    consequence: "Anyone with the link loses access right away.".into(),
                    confirm: "Stop sharing".into(),
                }
                .ask(window, cx, move |_, cx| {
                    let _ = form.update(cx, |this, cx| {
                        if matches!(&this.panel, Panel::Active(active, _) if active.id == id)
                            && this.connected(cx)
                        {
                            this.request(Request::Revoke(id), cx);
                        }
                    });
                });
            }))
    }

    fn active(&self, grant: &GuestGrant, copy: &LinkCopy, cx: &Context<'_, Self>) -> AnyElement {
        let session = self.shared_session(grant, cx);
        let access = match grant.access {
            Access::View => "View only",
            Access::Prompt => "Guests can send prompts",
            _ => "Unknown access",
        };
        let expiry = i64::try_from(grant.expires_at)
            .ok()
            .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
            .map_or_else(
                || "Expiry unknown".to_owned(),
                |at| format!("Expires at {}", at.with_timezone(&Local).format("%H:%M")),
            );
        let mut actions = h_flex()
            .flex_wrap()
            .gap(space::SIBLING)
            .justify_between()
            .child(Self::stop_button(grant, cx));
        let (note, link) = match copy {
            LinkCopy::Available(_) => (
                "Copy the link before closing, because Rho doesn't keep it. Sharing continues after you quit.",
                None,
            ),
            LinkCopy::Shown(url) => (
                "If it didn't copy, select the link before closing. Sharing continues after you quit.",
                Some(
                    div()
                        .id("share-link")
                        .test_support()
                        .aria_label("Guest link")
                        .child(SelectableText::new("share-link-text", url.clone())),
                ),
            ),
            LinkCopy::Copied => ("Copied. Sharing continues after you quit.", None),
            LinkCopy::Unavailable => (
                "Rho doesn't keep a copy of the link. Stop sharing first to make a new one.",
                None,
            ),
        };
        if matches!(copy, LinkCopy::Available(_) | LinkCopy::Shown(_)) {
            actions = actions.child(
                Button::new("share-copy")
                    .primary()
                    .icon(IconName::Copy)
                    .label("Copy link")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.connected(cx) {
                            return;
                        }
                        if in_page(cx) {
                            this.copy_in_page(cx);
                        }
                        if let Panel::Active(grant, _) = &this.panel {
                            this.request(Request::Copy(grant.id.clone()), cx);
                        }
                    })),
            );
        }
        v_flex()
            .gap(space::GROUP)
            .child(
                v_flex()
                    .gap(space::PART)
                    .child(
                        div()
                            .id("shared-session")
                            .test_support()
                            .aria_label(session.clone())
                            .child(session),
                    )
                    .children(link.is_none().then(|| grant.origin.clone()))
                    .child(format!("{access} · {expiry}")),
            )
            .children(link)
            .child(div().text_color(cx.theme().muted_foreground).child(note))
            .child(actions)
            .into_any_element()
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let body = if self.connected(cx) {
            match &self.panel {
                Panel::Invalidated => offline(),
                Panel::Pending | Panel::Copying(_) => {
                    div().child("Contacting host…").into_any_element()
                }
                Panel::Downloading => pack::downloading(),
                Panel::ByHand(command) => pack::by_hand(command, cx),
                Panel::NoPack(why) => pack::failed(why, cx),
                Panel::Error(error) => v_flex()
                    .gap(space::GROUP)
                    .child(Alert::error("share-error", error.clone()).small())
                    .child(
                        Button::new("share-refresh")
                            .outline()
                            .icon(IconName::RotateCw)
                            .accessibility_label("Refresh")
                            .tooltip("Refresh")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.request(Request::Status, cx)),
                            ),
                    )
                    .into_any_element(),
                Panel::Active(grant, copy) => self.active(grant, copy, cx),
                Panel::Setup if !self.ready(cx) => div()
                    .child(if self.shareable(cx) {
                        "Select this session in the sidebar and let it load before sharing it."
                    } else {
                        "Subagent sessions can’t be shared."
                    })
                    .into_any_element(),
                Panel::Setup => {
                    if self.focus_origin {
                        self.focus_origin = false;
                        self.origin.focus_handle(cx).focus(window, cx);
                    }
                    self.setup(cx)
                }
            }
        } else {
            offline()
        };
        v_flex()
            .id("share-form")
            .role(Role::Group)
            .aria_label(self.title.clone())
            .track_focus(&self.focus)
            .text_sm()
            .child(body)
    }
}

fn offline() -> AnyElement {
    Alert::warning("share-offline", "Connection changed. Sharing may still be active. Reconnect and reopen this dialog to check.").small().into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Host, StateDb};

    /// A proxy for one daemon cannot become another machine's default, even after retargeting.
    #[test]
    fn origins_follow_machine_and_daemon() {
        let db = StateDb::in_memory();
        let host = Host {
            machine: "work".into(),
            daemon: "alpha".into(),
        };
        host.remember(&db, "https://work.example");
        let other = Host {
            machine: "home".into(),
            daemon: "alpha".into(),
        };
        assert_eq!(other.origin(&db), None);
        let replaced = Host {
            machine: "work".into(),
            daemon: "beta".into(),
        };
        assert_eq!(replaced.origin(&db), None);
        assert_eq!(host.origin(&db).as_deref(), Some("https://work.example"));
    }
}
