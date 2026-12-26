//! A Discord writer's server picture, then their global picture, then initials.

use std::{
    cell::RefCell,
    collections::HashSet,
    future::Future,
    rc::Rc,
    sync::{Arc, OnceLock},
};

use gpui_kit::component::{avatar::Avatar, Sizable as _};
use gpui_kit::{
    App, AppContext as _, Asset, Entity, Image, IntoElement, RenderOnce, SharedString, WeakEntity,
    Window,
};
use rho_ui_core::{DiscordMessage, ForgeFetchError, Host};
use web_time::Instant;

use crate::{
    bot_face, forge::picture, machines::MachineId, transcript::AVATAR_RETRY, workspaces::Workspaces,
};

/// Each connection owns the pictures fetched through it. Replacing it drops
/// the old requests and cached images, including any failed attempts.
pub(in crate::transcript) struct Avatars {
    machine: MachineId,
    workspaces: Entity<Workspaces>,
    connection: RefCell<Option<Entity<Connection>>>,
}

struct Connection {
    epoch: u64,
    host: Host,
    requested: RefCell<HashSet<String>>,
}

impl Avatars {
    pub(in crate::transcript) fn new(machine: &MachineId, workspaces: &Entity<Workspaces>) -> Self {
        Self {
            machine: machine.clone(),
            workspaces: workspaces.clone(),
            connection: RefCell::default(),
        }
    }

    pub(super) fn sender(self: &Rc<Self>, said: &DiscordMessage) -> impl IntoElement {
        Sender {
            name: said.name.clone().into(),
            avatars: Rc::clone(self),
            member: said.member_avatar_url.clone(),
            user: said.avatar_url.clone(),
        }
    }

    fn connection(&self, cx: &mut App) -> Option<Entity<Connection>> {
        let workspaces = self.workspaces.read(cx);
        let epoch = workspaces.epoch(&self.machine)?;
        let mut current = self.connection.borrow_mut();
        if let Some(connection) = current.as_ref().filter(|c| c.read(cx).epoch == epoch) {
            return Some(connection.clone());
        }
        let host = workspaces.host(&self.machine).ok()?;
        let connection = cx.new(|cx| {
            let owner = cx.weak_entity();
            cx.on_release(move |this: &mut Connection, cx| {
                for url in this.requested.get_mut().drain() {
                    cx.remove_asset::<Picture>(&Picture {
                        owner: owner.clone(),
                        url,
                    });
                }
            })
            .detach();
            Connection {
                epoch,
                host,
                requested: RefCell::default(),
            }
        });
        *current = Some(connection.clone());
        Some(connection)
    }
}

#[derive(IntoElement)]
struct Sender {
    name: SharedString,
    avatars: Rc<Avatars>,
    member: Option<String>,
    user: Option<String>,
}

impl RenderOnce for Sender {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let avatar = Avatar::new()
            .name(self.name)
            .with_size(bot_face::BESIDE.to_pixels(window.rem_size()));
        let Some(connection) = self.avatars.connection(cx) else {
            return avatar;
        };
        let mut pending = false;
        for url in [self.member, self.user]
            .into_iter()
            .flatten()
            .filter(|url| canonical(url))
        {
            // Don't request the global picture speculatively, but keep it
            // on screen while retrying a failed server picture.
            if pending && !connection.read(cx).requested.borrow().contains(&url) {
                break;
            }
            let picture = Picture {
                owner: connection.downgrade(),
                url,
            };
            match window.use_asset::<Picture>(&picture, cx) {
                Some(Loaded::Image(image)) => return avatar.src(crate::decoded::source(&image)),
                Some(Loaded::Retry(at)) if !pending => {
                    // Start the wait when the row first sees the failure, so
                    // a window returning from the background tries the fallback first.
                    let now = cx.background_executor().now();
                    if now >= *at.get_or_init(|| now + AVATAR_RETRY) {
                        cx.remove_asset::<Picture>(&picture);
                        window.use_asset::<Picture>(&picture, cx);
                        pending = true;
                    }
                }
                Some(Loaded::Retry(_) | Loaded::Unavailable) => {}
                None => pending = true,
            }
        }
        avatar
    }
}

/// GPUI shares the request and its result across rows of this session.
#[derive(Clone, Hash)]
struct Picture {
    owner: WeakEntity<Connection>,
    url: String,
}

#[derive(Clone)]
enum Loaded {
    Image(Arc<Image>),
    Unavailable,
    Retry(Arc<OnceLock<Instant>>),
}

impl Asset for Picture {
    type Source = Self;
    type Output = Loaded;

    fn load(source: Self, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let connection = source
            .owner
            .upgrade()
            .expect("the sender holds its connection");
        let connection = connection.read(cx);
        let first = connection.requested.borrow_mut().insert(source.url.clone());
        let host = connection.host.clone();
        async move {
            // Older daemons refuse this host. New ones never sign or follow redirects for it.
            match host.fetch(&source.url, "discord-avatar", None).await {
                Ok(bytes) => picture::drawn(bytes).map_or(Loaded::Unavailable, Loaded::Image),
                Err(ForgeFetchError::Failed(_)) if first => Loaded::Retry(Arc::default()),
                Err(ForgeFetchError::Failed(_) | ForgeFetchError::Refused(_)) => {
                    Loaded::Unavailable
                }
            }
        }
    }
}

/// The daemon and saved sessions supply URLs, never permission to fetch arbitrary addresses.
fn canonical(url: &str) -> bool {
    let Some(path) = url
        .strip_prefix("https://cdn.discordapp.com/")
        .and_then(|s| s.strip_suffix(".png"))
    else {
        return false;
    };
    let id = |s: &str| {
        !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u64>().is_ok()
    };
    let hash = match path.splitn(7, '/').collect::<Vec<_>>().as_slice() {
        ["avatars", user, hash] if id(user) => *hash,
        ["guilds", guild, "users", user, "avatars", hash] if id(guild) && id(user) => *hash,
        _ => return false,
    };
    let digits = hash.strip_prefix("a_").unwrap_or(hash);
    digits.len() == 32 && digits.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_discord_picture_paths_can_leave_the_app() {
        let hash = "0123456789abcdef0123456789abcdef";
        for url in [
            format!("https://cdn.discordapp.com@other.test/avatars/1/{hash}.png"),
            format!("https://cdn.discordapp.com/avatars/1/{hash}.png?token=secret"),
            format!("https://cdn.discordapp.com/avatars/../{hash}.png"),
            format!("https://cdn.discordapp.com/guilds/1/users/0/avatars/{hash}.png"),
            "https://cdn.discordapp.com/avatars/1/a_bad.png".to_owned(),
        ] {
            assert!(!super::canonical(&url), "{url}");
        }
    }
}
