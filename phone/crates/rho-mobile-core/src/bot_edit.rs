//! What the phone's bot editor opens on, and its one save.

use std::future::Future;

use rho_ui_core::{
    Bot, BotClient, BotId, BotPicture, Daemon, DiscordPicture, LookColor, LookDepth, LookId,
    RowPlace,
};

use crate::{
    bot::{BotFace, BotLook, Bots, Roster},
    client::{Client, WriteLease},
    event::ClientError,
    lock,
};

/// A bot as its machine's page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedBot {
    /// Its id among the machine's bots.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its face, drawn while `look` is absent or unknown.
    pub face: BotFace,
    /// Its custom look.
    pub look: Option<BotLook>,
    /// Why its latest picture isn't on Discord yet, in Rho's words.
    pub picture_waits: Option<String>,
}

impl ListedBot {
    fn new(id: &BotId, bot: &Bot) -> Self {
        Self {
            id: id.as_str().to_owned(),
            name: bot.name.clone(),
            face: bot.face.into(),
            look: BotLook::of(bot),
            picture_waits: bot.discord.as_ref().and_then(|on| on.picture_waits.clone()),
        }
    }
}

/// The bots of a connected machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineBots {
    /// Rho hasn't answered yet.
    Reading,
    /// Rho couldn't read them.
    Failed,
    /// They are known, in the order of the start page.
    Known(Vec<ListedBot>),
}

/// Which bot an editor opens on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BotTarget {
    /// One to be added.
    New,
    /// The machine's bot of this id.
    Kept(String),
}

/// The bot as an editor opened on it, to tell what changed elsewhere since.
#[derive(Clone, Debug)]
pub struct BotEditor {
    machine: String,
    pairing: u64,
    opened: Option<Opened>,
}

#[derive(Clone, Debug)]
struct Opened {
    id: BotId,
    bot: Bot,
    /// The Discord account whose picture can be replaced.
    application: Option<String>,
}

impl BotEditor {
    /// The machine the bot is on.
    pub fn machine(&self) -> &str {
        &self.machine
    }

    /// The bot it opened on, or `None` for a new one.
    pub fn bot(&self) -> Option<ListedBot> {
        let opened = self.opened.as_ref()?;
        Some(ListedBot::new(&opened.id, &opened.bot))
    }

    /// Whether the bot has a Discord picture to replace.
    pub fn on_discord(&self) -> bool {
        (self.opened.as_ref()).is_some_and(|opened| opened.application.is_some())
    }
}

/// What an editor saves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotChange {
    /// The bot's name, whether changed or not.
    pub name: String,
    /// Its look, if that is to be saved: always for a new bot.
    pub look: Option<BotLook>,
    /// Whether the picture of `look` also replaces the one on Discord.
    pub on_discord: bool,
}

/// How a save ended well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotSaved {
    /// With everything asked for.
    Whole,
    /// Without the picture for Discord, which couldn't be made.
    WithoutPicture,
}

/// Why nothing was saved, in words for the person.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BotSaveError {
    /// The machine isn't connected, or hasn't said which bots it has.
    #[error("not connected")]
    NotConnected,
    /// The machine was paired anew.
    #[error("The connection changed. Open the page again.")]
    Reconnected,
    /// The bot was deleted.
    #[error("This bot is no longer available.")]
    Gone,
    /// A field to be saved has another value now.
    #[error("This bot changed elsewhere. Open it again to edit it.")]
    ChangedElsewhere,
    /// Rho refused, or the answer got lost.
    #[error("{0}")]
    Failed(String),
}

impl From<ClientError> for BotSaveError {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::NotConnected { .. } => Self::NotConnected,
            ClientError::UnknownMachine { .. } => Self::Reconnected,
            error => Self::Failed(error.to_string()),
        }
    }
}

impl BotLook {
    fn to_wire(&self) -> Result<rho_ui_core::BotLook, &'static str> {
        Ok(rho_ui_core::BotLook::new(
            LookId::parse(&self.shape)?,
            LookColor::parse(&self.body)?,
            LookColor::parse(&self.eyes)?,
            LookId::parse(&self.material)?,
            LookDepth::new(self.depth)?,
        ))
    }
}

impl Bots {
    fn listed(&self, machine: &str) -> Option<MachineBots> {
        let state = self.machines.get(machine)?;
        let roster = match &state.roster {
            Roster::Reading => return Some(MachineBots::Reading),
            Roster::Failed(_) => return Some(MachineBots::Failed),
            Roster::Known(roster) => roster,
        };
        let mut bots: Vec<_> = roster
            .iter()
            .filter_map(|(id, (bot, _))| Some((id, bot.as_ref()?)))
            .collect();
        bots.sort_by_cached_key(|(id, bot)| {
            let since = || RowPlace::since(0, id.as_str());
            bot.place.clone().unwrap_or_else(since)
        });
        let bots = bots.into_iter().map(|(id, bot)| ListedBot::new(id, bot));
        Some(MachineBots::Known(bots.collect()))
    }

    fn kept(&self, machine: &str, id: &BotId) -> Option<&Bot> {
        let Roster::Known(roster) = &self.machines.get(machine)?.roster else {
            return None;
        };
        roster.get(id)?.0.as_ref()
    }

    /// The bot that speaks in `session`: in its private chat or a channel.
    fn speaking_in(&self, machine: &str, session: &str) -> Option<BotTarget> {
        let Roster::Known(roster) = &self.machines.get(machine)?.roster else {
            return None;
        };
        roster.iter().find_map(|(id, (bot, _))| {
            let bot = bot.as_ref()?;
            let channels = bot.discord.iter().flat_map(|on| &on.channels);
            let mut sessions = channels
                .filter_map(|channel| channel.session.as_ref())
                .chain(&bot.chat);
            sessions
                .any(|id| id.as_str() == session)
                .then(|| BotTarget::Kept(id.as_str().to_owned()))
        })
    }
}

impl Opened {
    /// Whether what `change` saves is still as the editor opened on it.
    fn unchanged(&self, now: &Bot, change: &BotChange) -> bool {
        let look = now.look == self.bot.look && now.face == self.bot.face;
        let account = now.discord.as_ref().map(|on| &on.application);
        (change.look.is_none() || look)
            && (!self.renames(change) || now.name == self.bot.name)
            && (!change.on_discord || account == self.application.as_ref())
    }

    fn renames(&self, change: &BotChange) -> bool {
        change.name != self.bot.name.trim()
    }
}

/// Where a save goes. The lease makes a suspend wait for it.
struct Write {
    daemon: Daemon,
    bot: Option<BotClient>,
    _lease: WriteLease,
}

impl Client {
    /// The bots of `machine`, or `None` while it isn't connected.
    pub fn machine_bots(&self, machine: &str) -> Option<MachineBots> {
        self.daemon(machine).ok()?;
        lock(&self.inner.machines).bots.listed(machine)
    }

    /// The bot that speaks in `session`, while its machine is connected.
    pub fn bot_in(&self, machine: &str, session: &str) -> Option<BotTarget> {
        self.daemon(machine).ok()?;
        let machines = lock(&self.inner.machines);
        machines.bots.speaking_in(machine, session)
    }

    /// An editor of the bot as it is now, or `None` if it isn't there.
    pub fn bot_editor(&self, machine: &str, target: BotTarget) -> Option<BotEditor> {
        let (pairing, _) = self.daemon_with_pairing(machine).ok()?;
        let opened = match target {
            BotTarget::New => None,
            BotTarget::Kept(id) => {
                let id = BotId::new(id);
                let machines = lock(&self.inner.machines);
                let bot = machines.bots.kept(machine, &id)?;
                Some(Opened {
                    application: bot.discord.as_ref().map(|on| on.application.clone()),
                    bot: bot.clone(),
                    id,
                })
            }
        };
        Some(BotEditor {
            machine: machine.to_owned(),
            pairing,
            opened,
        })
    }

    /// Saves `change`, with the PNG `draw` makes of its look. Sends nothing
    /// when nothing changed.
    ///
    /// # Errors
    ///
    /// Fails if the machine isn't connected or the bot isn't as `editor`
    /// opened on it, both checked again once the picture is there, or if Rho
    /// refuses.
    ///
    /// # Panics
    ///
    /// If a new bot's `change` has no look.
    pub async fn save_bot(
        &self,
        editor: &BotEditor,
        change: BotChange,
        draw: impl Future<Output = Result<Vec<u8>, String>>,
    ) -> Result<BotSaved, BotSaveError> {
        let renames = (editor.opened.as_ref()).is_some_and(|opened| opened.renames(&change));
        if editor.opened.is_some() && !renames && change.look.is_none() {
            return Ok(BotSaved::Whole);
        }
        let look = (change.look.as_ref())
            .map(BotLook::to_wire)
            .transpose()
            .map_err(|why| BotSaveError::Failed(why.to_owned()))?;
        self.bot_write(editor, &change)?;
        let (mut picture, mut saved) = (None, BotSaved::Whole);
        if look.is_some() {
            match draw.await.and_then(BotPicture::new) {
                Ok(png) => picture = Some(png),
                Err(_) => saved = BotSaved::WithoutPicture,
            }
        }
        // The roster or the connection may have changed while it was drawn.
        let write = self.bot_write(editor, &change)?;
        let answer = if let Some(bot) = &write.bot {
            let picture = picture.map(if change.on_discord {
                DiscordPicture::Replace
            } else {
                DiscordPicture::Save
            });
            bot.edit(renames.then_some(change.name), look, picture)
                .await
        } else {
            let look = look.expect("a new bot is saved with its look");
            write.daemon.add_bot(change.name, look, picture).await
        };
        match answer {
            Ok(()) => Ok(saved),
            Err(error) => Err(BotSaveError::Failed(error.to_string())),
        }
    }

    fn bot_write(&self, editor: &BotEditor, change: &BotChange) -> Result<Write, BotSaveError> {
        let machine = &editor.machine;
        let (_, daemon, lease) = self.daemon_for_pairing_write(machine, editor.pairing)?;
        let bot = if let Some(opened) = &editor.opened {
            let machines = lock(&self.inner.machines);
            if !matches!(machines.bots.listed(machine), Some(MachineBots::Known(_))) {
                return Err(BotSaveError::NotConnected);
            }
            let kept = machines.bots.kept(machine, &opened.id);
            let now = kept.ok_or(BotSaveError::Gone)?;
            if !opened.unchanged(now, change) {
                return Err(BotSaveError::ChangedElsewhere);
            }
            Some(daemon.bot_client(opened.id.clone()))
        } else {
            None
        };
        Ok(Write {
            daemon,
            bot,
            _lease: lease,
        })
    }
}
