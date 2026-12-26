//! A Discord writer's server picture, then their global picture, then initials.

use std::{cell::RefCell, future::Future, rc::Rc, sync::Arc};

use gpui_kit::component::{avatar::Avatar, Sizable as _};
use gpui_kit::{
    App, AppContext as _, Asset, Entity, Image, IntoElement, RenderOnce, SharedString, WeakEntity,
    Window,
};
use rho_ui_core::{DiscordMessage, Host};

use crate::{bot_face, forge::picture, machines::MachineId, workspaces::Workspaces};

/// Each connection owns the pictures fetched through it. Replacing it drops
/// the old requests and cached images, including any failed attempts.
pub(in crate::transcript) struct Avatars {
    machine: MachineId,
    workspaces: Entity<Workspaces>,
    connection: RefCell<Option<(u64, Entity<Host>)>>,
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

    fn host(&self, cx: &mut App) -> Option<WeakEntity<Host>> {
        let workspaces = self.workspaces.read(cx);
        let epoch = workspaces.epoch(&self.machine)?;
        let mut connection = self.connection.borrow_mut();
        if let Some((old, host)) = &*connection {
            if *old == epoch {
                return Some(host.downgrade());
            }
        }
        let host = workspaces.host(&self.machine).ok()?;
        let host = cx.new(|_| host);
        let weak = host.downgrade();
        *connection = Some((epoch, host));
        Some(weak)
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
        let Some(host) = self.avatars.host(cx) else {
            return avatar;
        };
        for url in [self.member, self.user]
            .into_iter()
            .flatten()
            .filter(|url| canonical(url))
        {
            let picture = Picture {
                host: host.clone(),
                url,
            };
            match window.use_asset::<Picture>(&picture, cx) {
                Some(Some(image)) => return avatar.src(crate::decoded::source(&image)),
                Some(None) => {}
                None => break,
            }
        }
        avatar
    }
}

/// GPUI shares the request and its result across rows of this session.
#[derive(Clone, Hash)]
struct Picture {
    host: WeakEntity<Host>,
    url: String,
}

impl Asset for Picture {
    type Source = Self;
    type Output = Option<Arc<Image>>;

    fn load(source: Self, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let host = source.host.upgrade().map(|host| {
            let key = source.clone();
            cx.observe_release(&host, move |_, cx| cx.remove_asset::<Self>(&key))
                .detach();
            host.read(cx).clone()
        });
        async move {
            // Older daemons refuse this host. New ones never sign or follow redirects for it.
            let bytes = host?
                .fetch(&source.url, "discord-avatar", None)
                .await
                .ok()?;
            picture::drawn(bytes).ok()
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
