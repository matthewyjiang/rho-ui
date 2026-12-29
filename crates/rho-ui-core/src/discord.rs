//! Discord addresses supplied by a bot or saved in a session.

use crate::BotChannel;

/// The channel to open in Discord, if both IDs are safe path segments.
pub fn channel_url(channel: &BotChannel) -> Option<String> {
    let server = &channel.server.id;
    let id = &channel.id;
    let valid =
        |id: &str| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    (valid(server) && valid(id)).then(|| format!("https://discord.com/channels/{server}/{id}"))
}

/// Whether this is a Discord account or server avatar on the Discord CDN.
pub fn is_avatar_url(url: &str) -> bool {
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
            assert!(!super::is_avatar_url(&url), "{url}");
        }
    }
}
