//! A Discord writer's server picture, then their global picture, then initials.

use std::{future::Future, sync::Arc};

use gpui_kit::component::{avatar::Avatar, Sizable as _};
use gpui_kit::{
    App, Asset, Entity, Image, IntoElement, RenderOnce, SharedString, WeakEntity, Window,
};
use rho_ui_core::DiscordMessage;

use crate::{bot_face, forge::picture, path_links::PathLinks};

pub(super) fn sender(said: &DiscordMessage, links: &Entity<PathLinks>) -> impl IntoElement {
    Sender {
        name: said.name.clone().into(),
        links: links.clone(),
        member: said.member_avatar_url.clone(),
        user: said.avatar_url.clone(),
    }
}

#[derive(IntoElement)]
struct Sender {
    name: SharedString,
    links: Entity<PathLinks>,
    member: Option<String>,
    user: Option<String>,
}

impl RenderOnce for Sender {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let avatar = Avatar::new()
            .name(self.name)
            .with_size(bot_face::BESIDE.to_pixels(window.rem_size()));
        let Some(epoch) = self.links.read(cx).epoch(cx) else {
            return avatar;
        };
        for url in [self.member, self.user]
            .into_iter()
            .flatten()
            .filter(|url| canonical(url))
        {
            let picture = Picture {
                links: self.links.downgrade(),
                epoch,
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
    links: WeakEntity<PathLinks>,
    epoch: u64,
    url: String,
}

impl Asset for Picture {
    type Source = Self;
    type Output = Option<Arc<Image>>;

    fn load(source: Self, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let host = source.links.upgrade().and_then(|links| {
            let key = source.clone();
            cx.observe_release(&links, move |_, cx| cx.remove_asset::<Self>(&key))
                .detach();
            links.read(cx).host(cx).ok()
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
        let Some(epoch) = self.links.read(cx).epoch(cx) else {
            return avatar;
        };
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
