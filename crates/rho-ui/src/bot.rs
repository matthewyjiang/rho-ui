//! Each connected machine's bot, which its person chats with and people @ on
//! Discord, kept as its daemon pushes it, for Settings → Bot and the look of
//! its sessions: its private chat and those that answer in a channel.
//!
//! The bot's names are other people's text: drawn as one line, never as
//! Markdown, and told apart by their ids.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    rc::{Rc, Weak},
};

use gpui_kit::{Context, SharedString, Task, Window};
use rho_ui_core::{
    Bot, BotChannel, BotChannelChange, BotClient, BotFace, BotId, BotLevel, BotState, Daemon,
    DaemonError, DaemonId, PermissionMode, RowPlace, SessionId, WorkAsker,
};

use crate::{
    bot_face::{Portrait, FACES},
    failure,
    machines::{MachineId, SessionKey},
    pull_requests,
    store::{Key, StateDb},
};

pub(crate) const CANT_MOVE: &str = "Couldn't move the bot";

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct BotKey {
    pub(crate) machine: MachineId,
    pub(crate) id: Option<BotId>,
}

impl BotKey {
    pub(crate) fn element(&self, name: &str) -> SharedString {
        match &self.id {
            Some(id) => format!("{name}-{}-{}", self.machine, id.as_str()).into(),
            None => name.to_owned().into(),
        }
    }
}

pub(crate) fn ending(id: &str, ids: &[&str]) -> String {
    let mut ends = id.char_indices().rev().skip(3).map(|(at, _)| &id[at..]);
    let one = |end: &&str| ids.iter().filter(|id| id.ends_with(*end)).count() == 1;
    let end = ends.find(one).unwrap_or(id);
    if end == id {
        id.to_owned()
    } else {
        format!("…{end}")
    }
}

pub(crate) struct Entry {
    /// Expires on any change to this bot, even if the machine later reports the same snapshot.
    revision: Rc<()>,
    pub(crate) bot: Option<Bot>,
    pub(crate) removal_waits: Option<String>,
}

type Roster = BTreeMap<Option<BotId>, Entry>;

fn roster(state: BotState, daemon: &Daemon) -> Roster {
    if daemon.info().multiple_bots() {
        state
            .bots
            .into_iter()
            .map(|entry| {
                (
                    Some(entry.id),
                    Entry {
                        revision: Rc::new(()),
                        bot: entry.bot,
                        removal_waits: entry.removal_waits,
                    },
                )
            })
            .collect()
    } else if state.bot.is_some() || state.removal_waits.is_some() {
        BTreeMap::from([(
            None,
            Entry {
                revision: Rc::new(()),
                bot: state.bot,
                removal_waits: state.removal_waits,
            },
        )])
    } else {
        BTreeMap::new()
    }
}

/// Do not let a duplicate session acquire one bot's parent and another's open action.
fn remove_disputed_sessions(roster: &mut Roster) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut disputed = BTreeSet::new();
    for bot in roster.values().filter_map(|entry| entry.bot.as_ref()) {
        let channels = bot.discord.iter().flat_map(|on| &on.channels);
        for id in bot
            .chat
            .iter()
            .chain(channels.filter_map(|channel| channel.session.as_ref()))
        {
            if !seen.insert(id.as_str()) {
                disputed.insert(id.as_str().to_owned());
            }
        }
    }
    if !disputed.is_empty() {
        for bot in roster.values_mut().filter_map(|entry| entry.bot.as_mut()) {
            let channels = bot.discord.iter_mut().flat_map(|on| &mut on.channels);
            for seat in
                std::iter::once(&mut bot.chat).chain(channels.map(|channel| &mut channel.session))
            {
                if seat
                    .as_ref()
                    .is_some_and(|id| disputed.contains(id.as_str()))
                {
                    *seat = None;
                }
            }
        }
    }
    disputed
}

/// What is known of one connected machine's bot.
pub(crate) enum Listing {
    /// Its daemon is from before bots.
    TooOld,
    Reading,
    /// Why it couldn't be read.
    Failed(SharedString),
    /// The bot, if the machine has one, and why something of it isn't
    /// deleted yet.
    Read(Roster),
}

struct MachineBot {
    id: MachineId,
    daemon: Daemon,
    listing: Listing,
    ambiguous: BTreeSet<String>,
    /// The changes with no answer yet, each with its channel's id.
    asked: Vec<(Option<BotId>, String, BotChannelChange)>,
    /// Where the user put its bots, in turn, that its daemon hasn't
    /// answered. What it says of them meanwhile may be from before.
    placing: VecDeque<(Option<BotId>, RowPlace)>,
    /// The leads read, each by its bot and channel.
    leads: HashMap<(Option<BotId>, String), ChannelLead>,
}

/// A channel's designated lead, which its daemon tells only when asked.
struct ChannelLead {
    /// The channel's work approval revision as it was asked. Rho makes a new
    /// one with every change of the lead, so another means to ask again.
    revision: String,
    /// The last answer, which stays while it is asked again.
    read: Option<Result<Option<SessionId>, SharedString>>,
    /// Only the last one asked for may answer.
    _reading: Task<()>,
}

/// A bot as its machine last showed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KnownBot {
    pub(crate) name: SharedString,
    pub(crate) face: BotFace,
    pub(crate) look: Option<rho_ui_core::BotLook>,
}

/// Offline names and faces are for display only, never routing.
#[derive(Debug)]
struct KnownBots {
    bots: BTreeMap<BotKey, KnownBot>,
    db: StateDb,
}

impl KnownBots {
    fn load(db: StateDb) -> Self {
        let text = db.get(Key::KnownBots).unwrap_or_default();
        let bots = text.lines().filter_map(|line| {
            let mut parts = line.split('\t');
            let (machine, face, name) = (parts.next()?, parts.next()?, parts.next()?);
            let (face, _) = FACES.into_iter().find(|(_, called)| *called == face)?;
            let key = BotKey {
                machine: MachineId::remote(machine),
                id: parts.next().filter(|v| !v.is_empty()).map(BotId::new),
            };
            Some((
                key,
                KnownBot {
                    name: name.to_owned().into(),
                    face,
                    look: parts.next().and_then(|s| serde_json::from_str(s).ok()),
                },
            ))
        });
        Self {
            bots: bots.collect(),
            db,
        }
    }

    fn set(&mut self, machine: &MachineId, roster: &Roster) {
        let mut next = self.bots.clone();
        next.retain(|key, _| key.machine != *machine);
        for (id, entry) in roster {
            if let Some(bot) = &entry.bot {
                let key = BotKey {
                    machine: machine.clone(),
                    id: id.clone(),
                };
                next.insert(
                    key,
                    KnownBot {
                        name: bot.name.replace(['\n', '\r', '\t'], " ").into(),
                        face: bot.face,
                        look: bot.look.clone(),
                    },
                );
            }
        }
        if self.bots == next {
            return;
        }
        self.bots = next;
        let lines = self.bots.iter().map(|(key, bot)| {
            let face = FACES.iter().find(|(face, _)| *face == bot.face);
            let (_, face) = face.unwrap_or(&FACES[0]);
            let id = key
                .id
                .as_ref()
                .map_or_default(|id| format!("\t{}", id.as_str()));
            let look = bot.look.as_ref().map_or_default(|look| {
                let separator = if key.id.is_none() { "\t\t" } else { "\t" };
                format!(
                    "{separator}{}",
                    serde_json::to_string(look).expect("bot look")
                )
            });
            format!("{}\t{face}\t{}{id}{look}", key.machine, bot.name)
        });
        self.db
            .set(Key::KnownBots, &lines.collect::<Vec<_>>().join("\n"));
    }
}

/// Every connected machine's bot.
pub(crate) struct Bots {
    machines: Vec<MachineBot>,
    known: KnownBots,
    /// Whether the chats show what the bot did for its answers.
    details: Details,
}

/// Whether a bot's session shows its steps, times and other output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Details {
    #[default]
    Hidden,
    Shown,
}

/// A session of a machine's bot: its private chat, or one that answers in a
/// Discord channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BotSession {
    /// Its bot's, while that is known.
    pub(crate) name: Option<SharedString>,
    owner: Option<BotKey>,
    pub(crate) face: Portrait,
    pub(crate) seat: Seat,
    pub(crate) details: Details,
}

/// Where the bot speaks in a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Seat {
    /// To its person alone.
    Private,
    Channel {
        id: SharedString,
        /// `#agents`, while it is known.
        name: Option<SharedString>,
        url: Option<SharedString>,
        /// Another session answers there now, or none does.
        over: bool,
    },
}

impl BotSession {
    pub(crate) fn owner(&self) -> Option<&BotKey> {
        self.owner.as_ref()
    }
}

impl Bots {
    /// No machine's yet, but for those `db` remembers.
    pub(crate) fn new(db: StateDb) -> Self {
        Self {
            machines: Vec::new(),
            known: KnownBots::load(db),
            details: Details::default(),
        }
    }

    pub(crate) fn keys<'a>(&'a self, machine: &'a MachineId) -> impl Iterator<Item = &'a BotKey> {
        self.known
            .bots
            .keys()
            .filter(move |key| key.machine == *machine)
    }

    pub(crate) fn last_known(&self, key: &BotKey) -> Option<&KnownBot> {
        self.known.bots.get(key)
    }

    pub(crate) fn label(&self, machine: &MachineId, id: Option<&BotId>, name: &str) -> String {
        let Some(id) = id else { return name.to_owned() };
        let peers: Vec<_> = self
            .known
            .bots
            .iter()
            .filter(|(key, bot)| key.machine == *machine && bot.name.as_ref() == name)
            .filter_map(|(key, _)| key.id.as_ref().map(BotId::as_str))
            .collect();
        if peers.len() > 1 {
            format!("{name} · {}", ending(id.as_str(), &peers))
        } else {
            name.to_owned()
        }
    }

    pub(crate) fn owner(&self, session: &SessionKey) -> Option<BotKey> {
        let mut owners = self.live(&session.machine).filter(|(_, bot)| {
            let channels = bot.discord.iter().flat_map(|on| &on.channels);
            bot.chat
                .iter()
                .chain(channels.filter_map(|ch| ch.session.as_ref()))
                .any(|id| id.as_str() == session.id.as_str())
        });
        let (id, _) = owners.next()?;
        owners.next().is_none().then(|| BotKey {
            machine: session.machine.clone(),
            id: id.clone(),
        })
    }

    /// What `session` is of its machine's bot, if anything: it answers in
    /// `channel`, by id, if the list says one. It stays what it `was` while
    /// the bot isn't known, as its machine is away.
    pub(crate) fn session(
        &self,
        session: &SessionKey,
        channel: Option<&str>,
        was: Option<&BotSession>,
    ) -> Option<BotSession> {
        let known = matches!(
            self.listing(&session.machine),
            Some(Listing::Read(_) | Listing::TooOld)
        );
        let previous = match was.map(|was| &was.seat) {
            Some(Seat::Channel { id, .. }) => Some(id.as_ref()),
            _ => None,
        };
        if let Some(was) = was.filter(|_| !known && (channel.is_none() || channel == previous)) {
            return Some(BotSession {
                details: self.details,
                ..was.clone()
            });
        }
        let prior = was.and_then(|was| was.owner.as_ref());
        let current = self.owner(session);
        let owner = current
            .as_ref()
            .filter(|key| prior.is_none_or(|before| before.id.is_none() || before == *key));
        let bot = owner.and_then(|key| self.bot(key));
        let chat = bot.and_then(|bot| bot.chat.as_ref());
        let is_chat = chat.is_some_and(|chat| chat.as_str() == session.id.as_str());
        let now = bot.and_then(|bot| bot.discord.as_ref()).and_then(|on| {
            on.channels.iter().find(|ch| {
                ch.session
                    .as_ref()
                    .is_some_and(|id| id.as_str() == session.id.as_str())
            })
        });
        let id = channel.or_else(|| now.map(|channel| channel.id.as_str()));
        let seat = if let Some(id) = id.or(previous.filter(|_| !is_chat)) {
            let active = now.filter(|active| active.id == id);
            let disputed = self
                .entry(&session.machine)
                .is_some_and(|on| on.ambiguous.contains(session.id.as_str()));
            let destination = active.or_else(|| {
                let prior = prior.filter(|key| {
                    key.id.is_some()
                        && previous == Some(id)
                        && current.is_none()
                        && !disputed
                        && matches!(
                            was.map(|was| &was.seat),
                            Some(Seat::Channel { url: Some(_), .. })
                        )
                })?;
                self.channel(prior, id)
            });
            Seat::Channel {
                id: id.to_owned().into(),
                name: destination.map(|channel| format!("#{}", channel.name).into()),
                url: destination
                    .and_then(rho_ui_core::discord::channel_url)
                    .map(Into::into),
                over: known && active.is_none(),
            }
        } else if is_chat {
            Seat::Private
        } else {
            return None;
        };
        Some(BotSession {
            name: bot
                .zip(owner)
                .map(|(bot, key)| self.label(&key.machine, key.id.as_ref(), &bot.name).into()),
            owner: owner.or(prior).cloned(),
            face: bot.map_or_else(|| BotFace::default().into(), Portrait::from),
            seat,
            details: self.details,
        })
    }

    pub(crate) fn toggle_details(&mut self, cx: &mut Context<'_, Self>) {
        self.details = match self.details {
            Details::Hidden => Details::Shown,
            Details::Shown => Details::Hidden,
        };
        cx.notify();
    }

    fn entry(&self, machine: &MachineId) -> Option<&MachineBot> {
        self.machines.iter().find(|entry| entry.id == *machine)
    }

    fn entry_mut(&mut self, machine: &MachineId) -> Option<&mut MachineBot> {
        self.machines.iter_mut().find(|entry| entry.id == *machine)
    }

    /// What is known of `machine`'s bot, while it is connected.
    pub(crate) fn listing(&self, machine: &MachineId) -> Option<&Listing> {
        self.entry(machine).map(|entry| &entry.listing)
    }

    /// Whether `machine` said what bot it has, if any, or can't.
    pub(crate) fn is_read(&self, machine: &MachineId) -> bool {
        !matches!(self.listing(machine), Some(Listing::Reading) | None)
    }

    pub(crate) fn live(&self, machine: &MachineId) -> impl Iterator<Item = (&Option<BotId>, &Bot)> {
        let roster = match self.listing(machine) {
            Some(Listing::Read(roster)) => Some(roster),
            _ => None,
        };
        roster
            .into_iter()
            .flatten()
            .filter_map(|(id, entry)| Some((id, entry.bot.as_ref()?)))
    }

    pub(crate) fn known(&self) -> impl Iterator<Item = &MachineId> {
        self.machines
            .iter()
            .filter(|entry| matches!(entry.listing, Listing::Read(_) | Listing::TooOld))
            .map(|entry| &entry.id)
    }

    /// Each machine asked for its bot, with no answer yet.
    pub(crate) fn asked(&self) -> impl Iterator<Item = &MachineId> {
        let asked = (self.machines.iter()).filter(|it| matches!(it.listing, Listing::Reading));
        asked.map(|entry| &entry.id)
    }

    pub(crate) fn bot(&self, key: &BotKey) -> Option<&Bot> {
        let Listing::Read(roster) = self.listing(&key.machine)? else {
            return None;
        };
        roster.get(&key.id)?.bot.as_ref()
    }

    pub(crate) fn revision(&self, key: &BotKey) -> Weak<()> {
        let Some(Listing::Read(roster)) = self.listing(&key.machine) else {
            return Weak::new();
        };
        roster
            .get(&key.id)
            .map_or_default(|entry| Rc::downgrade(&entry.revision))
    }

    pub(crate) fn can_edit_look(&self, key: &BotKey) -> bool {
        self.entry(&key.machine)
            .is_some_and(|on| on.daemon.info().bot_look())
    }

    pub(crate) fn edit_label(&self, key: &BotKey) -> &'static str {
        if self.can_edit_look(key) {
            "Edit…"
        } else {
            "Rename…"
        }
    }

    pub(crate) fn client(&self, key: &BotKey) -> Option<BotClient> {
        self.bot(key)?;
        self.entry(&key.machine)?.daemon.bot_client(key.id.clone())
    }

    pub(crate) fn removal_waits(&self, key: &BotKey) -> Option<&str> {
        let Listing::Read(roster) = self.listing(&key.machine)? else {
            return None;
        };
        roster.get(&key.id)?.removal_waits.as_deref()
    }

    /// The name and the face of each known bot.
    pub(crate) fn faces(&self) -> Vec<(SharedString, Portrait)> {
        let bots = self
            .known()
            .flat_map(|machine| self.live(machine).map(|(_, bot)| bot));
        bots.map(|bot| (bot.name.clone().into(), Portrait::from(bot)))
            .collect()
    }

    /// What the Discord channels of `machine`'s bots, and the accounts there,
    /// are called, by id; `None` while its bots aren't known.
    pub(crate) fn discord_names(&self, machine: &MachineId) -> Option<HashMap<String, String>> {
        let Listing::Read(roster) = self.listing(machine)? else {
            return None;
        };
        let bots = roster.values().filter_map(|entry| entry.bot.as_ref());
        let channels = bots
            .filter_map(|bot| bot.discord.as_ref())
            .flat_map(|on| &on.channels);
        let names = channels.flat_map(|channel| {
            let accounts = channel.accounts.iter();
            accounts
                .map(|account| (account.id.clone(), account.name.clone()))
                .chain([(channel.id.clone(), format!("#{}", channel.name))])
        });
        Some(names.collect())
    }

    /// The daemon of each connected machine that names itself.
    pub(crate) fn reached(&self) -> Vec<DaemonId> {
        let identities = (self.machines.iter()).filter_map(|on| on.daemon.info().identity());
        identities.map(|identity| identity.id.clone()).collect()
    }

    /// The channels `key`'s bot answers in, while it is known.
    pub(crate) fn channels(&self, key: &BotKey) -> impl Iterator<Item = &BotChannel> {
        let discord = self.bot(key).and_then(|bot| bot.discord.as_ref());
        discord.into_iter().flat_map(|on| &on.channels)
    }

    pub(crate) fn channel(&self, key: &BotKey, id: &str) -> Option<&BotChannel> {
        self.channels(key).find(|channel| channel.id == id)
    }

    /// What tells `asker` from every account in the channels of `machine`'s
    /// bot: its name, with its id where another has that name too, or the
    /// bot isn't known.
    pub(crate) fn called(&self, machine: &MachineId, asker: &WorkAsker) -> String {
        let WorkAsker { id, name, .. } = asker;
        let is_only = self.live(machine).next().is_some()
            && self.live(machine).all(|(_, bot)| {
                let channels = bot.discord.iter().flat_map(|discord| &discord.channels);
                let mut accounts = channels.flat_map(|channel| &channel.accounts);
                !accounts.any(|account| account.name == *name && account.id != *id)
            });
        if is_only {
            name.clone()
        } else {
            format!("{name} ({id})")
        }
    }

    /// The daemon of `machine`, while it is connected.
    pub(crate) fn daemon(&self, machine: &MachineId) -> Option<Daemon> {
        self.entry(machine).map(|entry| entry.daemon.clone())
    }

    /// The level asked for `account` in `channel`, until its answer comes.
    pub(crate) fn asked_level(
        &self,
        key: &BotKey,
        channel: &str,
        account: &str,
    ) -> Option<BotLevel> {
        self.asked_of(key, channel).find_map(|asked| match asked {
            BotChannelChange::Level { account: of, level } if of == account => Some(*level),
            _ => None,
        })
    }

    /// The default mode asked for in `channel`, until its answer comes.
    pub(crate) fn asked_mode(&self, key: &BotKey, channel: &str) -> Option<PermissionMode> {
        self.asked_of(key, channel).find_map(|asked| match asked {
            BotChannelChange::DefaultMode(mode) => Some(*mode),
            _ => None,
        })
    }

    /// The lead asked for in `channel`, or that there be none, until its
    /// answer comes.
    pub(crate) fn asked_lead<'a>(
        &'a self,
        key: &BotKey,
        channel: &'a str,
    ) -> Option<&'a Option<SessionId>> {
        self.asked_of(key, channel).find_map(|asked| match asked {
            BotChannelChange::Lead(lead) => Some(lead),
            _ => None,
        })
    }

    /// The lead of `channel`, if it has one, or why that couldn't be read;
    /// `None` until it is.
    pub(crate) fn lead(
        &self,
        key: &BotKey,
        channel: &str,
    ) -> Option<&Result<Option<SessionId>, SharedString>> {
        let leads = &self.entry(&key.machine)?.leads;
        leads
            .get(&(key.id.clone(), channel.to_owned()))?
            .read
            .as_ref()
    }

    /// Reads the lead of each of `channels` that may have changed since it
    /// was read, or never was.
    pub(crate) fn follow_leads(
        &mut self,
        channels: &HashSet<(BotKey, String)>,
        cx: &mut Context<'_, Self>,
    ) {
        for (key, channel) in channels {
            let of = (key.id.clone(), channel.clone());
            let asked = (self.entry(&key.machine)).and_then(|entry| entry.leads.get(&of));
            let asked = asked.map(|lead| lead.revision.as_str());
            if asked != self.lead_revision(key, channel) {
                self.read_lead(key, channel, cx);
            }
        }
    }

    /// What changes with `channel`'s lead; `None` for a Rho without leads.
    fn lead_revision(&self, key: &BotKey, channel: &str) -> Option<&str> {
        let approval = self.channel(key, channel)?.work_approval.as_ref()?;
        Some(&approval.revision)
    }

    /// Asks for the lead of `channel`.
    pub(crate) fn read_lead(&mut self, key: &BotKey, channel: &str, cx: &mut Context<'_, Self>) {
        let revision = self.lead_revision(key, channel).map(str::to_owned);
        let (Some(revision), Some(client)) = (revision, self.client(key)) else {
            return;
        };
        let (machine, channel) = (key.machine.clone(), channel.to_owned());
        let of = (key.id.clone(), channel.clone());
        let reading = cx.spawn({
            let of = of.clone();
            async move |this, cx| {
                let read = client.bot_channel_lead(&channel).await;
                let _ = this.update(cx, |this, cx| {
                    let entry = this.entry_mut(&machine);
                    if let Some(lead) = entry.and_then(|entry| entry.leads.get_mut(&of)) {
                        lead.read = Some(read.map_err(|error| error.to_string().into()));
                        cx.notify();
                    }
                });
            }
        });
        if let Some(entry) = self.entry_mut(&key.machine) {
            let read = entry.leads.remove(&of).and_then(|lead| lead.read);
            let lead = ChannelLead {
                revision,
                read,
                _reading: reading,
            };
            entry.leads.insert(of, lead);
        }
    }

    /// The channels being added, by machine and id.
    pub(crate) fn channels_adding(&self) -> impl Iterator<Item = (BotKey, String)> + '_ {
        self.machines.iter().flat_map(|entry| {
            let adding =
                (entry.asked.iter()).filter(|(_, _, asked)| *asked == BotChannelChange::Add);
            adding.map(|(id, channel, _)| {
                (
                    BotKey {
                        machine: entry.id.clone(),
                        id: id.clone(),
                    },
                    channel.clone(),
                )
            })
        })
    }

    pub(crate) fn pending(&self, key: &BotKey, channel: &str, change: &BotChannelChange) -> bool {
        self.asked_of(key, channel).any(|asked| asked == change)
    }

    fn asked_of<'a>(
        &'a self,
        key: &BotKey,
        channel: &'a str,
    ) -> impl Iterator<Item = &'a BotChannelChange> {
        let asked = self
            .entry(&key.machine)
            .map_or(&[][..], |entry| &entry.asked);
        let id = key.id.clone();
        let of_channel = asked
            .iter()
            .filter(move |(owner, of, _)| *owner == id && of == channel);
        of_channel.map(|(_, _, change)| change)
    }

    /// `machine` connected to `daemon`: follows its bot.
    pub(crate) fn connected(
        &mut self,
        machine: &MachineId,
        daemon: Daemon,
        cx: &mut Context<'_, Self>,
    ) {
        self.forget(machine, cx);
        let keeps = daemon.info().keeps_bot();
        self.machines.push(MachineBot {
            id: machine.clone(),
            daemon: daemon.clone(),
            ambiguous: BTreeSet::new(),
            listing: if keeps {
                Listing::Reading
            } else {
                Listing::TooOld
            },
            asked: Vec::new(),
            placing: VecDeque::new(),
            leads: HashMap::new(),
        });
        if keeps {
            Self::follow(machine, daemon, cx);
        }
    }

    /// Asks again each machine whose bot couldn't be read.
    pub(crate) fn read_failed_again(&mut self, cx: &mut Context<'_, Self>) {
        for entry in &mut self.machines {
            if matches!(entry.listing, Listing::Failed(_)) {
                entry.listing = Listing::Reading;
                Self::follow(&entry.id, entry.daemon.clone(), cx);
            }
        }
        cx.notify();
    }

    /// Asks `daemon` for `machine`'s bot, and to push it from then on.
    fn follow(machine: &MachineId, daemon: Daemon, cx: &mut Context<'_, Self>) {
        let machine = machine.clone();
        cx.spawn(async move |this, cx| {
            let read = daemon.bot().await;
            let _ = this.update(cx, |this, cx| this.read(&machine, &daemon, read, cx));
        })
        .detach();
    }

    /// `daemon` answered with `machine`'s bot, unless a change, which is
    /// newer, came first.
    fn read(
        &mut self,
        machine: &MachineId,
        daemon: &Daemon,
        read: Result<BotState, DaemonError>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(entry) = self.entry_mut(machine) else {
            return;
        };
        if !entry.daemon.is_same_connection(daemon) || !matches!(entry.listing, Listing::Reading) {
            return;
        }
        match read {
            Ok(state) => self.changed(machine, state, cx),
            Err(error) => {
                entry.listing = Listing::Failed(error.to_string().into());
                cx.notify();
            }
        }
    }

    /// `machine`'s daemon pushed its bot.
    pub(crate) fn changed(
        &mut self,
        machine: &MachineId,
        state: BotState,
        cx: &mut Context<'_, Self>,
    ) {
        let mut machines = self.machines.iter_mut();
        if let Some(entry) = machines.find(|entry| entry.id == *machine) {
            let mut roster = roster(state, &entry.daemon);
            entry.ambiguous = remove_disputed_sessions(&mut roster);
            if let Listing::Read(old) = &entry.listing {
                for (id, new) in &mut roster {
                    if let Some(old) = old.get(id).filter(|old| old.bot == new.bot) {
                        new.revision = Rc::clone(&old.revision);
                    }
                }
            }
            self.known.set(machine, &roster);
            entry.listing = Listing::Read(roster);
            cx.notify();
        }
    }

    /// `machine` was removed from the settings, and its bot isn't expected
    /// back.
    pub(crate) fn removed(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.known.set(machine, &Roster::new());
        self.forget(machine, cx);
    }

    /// `machine`'s connection is gone.
    pub(crate) fn forget(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        self.machines.retain(|entry| entry.id != *machine);
        cx.notify();
    }

    /// Puts bot `key` at `place` among the bots: at once, and back if its Rho
    /// refuses.
    pub(crate) fn place(
        &mut self,
        key: &BotKey,
        place: RowPlace,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let client = self.client(key);
        let entry = self.entry_mut(&key.machine);
        let Some((mut client, entry)) = client.zip(entry) else {
            let why = pull_requests::not_connected(&key.machine);
            failure::tell(CANT_MOVE, why, window, cx);
            return;
        };
        entry.placing.push_back((key.id.clone(), place.clone()));
        cx.notify();
        // One at a time: the daemon runs what it is asked at once in any
        // order.
        if entry.placing.len() > 1 {
            return;
        }
        let (machine, daemon) = (key.machine.clone(), entry.daemon.clone());
        let mut place = place;
        cx.spawn_in(window, async move |this, cx| loop {
            let answer = client.place_bot(place).await;
            let next = this.update_in(cx, |this, window, cx| {
                this.placed(&machine, &daemon, answer, window, cx)
            });
            let Ok(Some(next)) = next else {
                return;
            };
            (client, place) = next;
        })
        .detach();
    }

    /// `daemon` answered the first move of `machine`'s bots it was asked
    /// for. Returns the next to ask for.
    fn placed(
        &mut self,
        machine: &MachineId,
        daemon: &Daemon,
        answer: Result<(), DaemonError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<(BotClient, RowPlace)> {
        let saved = answer.is_ok();
        if let Err(error) = answer {
            failure::tell(CANT_MOVE, error.to_string(), window, cx);
        }
        let entry = self.entry_mut(machine)?;
        if !entry.daemon.is_same_connection(daemon) {
            return None;
        }
        let (id, place) = entry.placing.pop_front()?;
        if let Listing::Read(roster) = &mut entry.listing {
            let bot = roster.get_mut(&id).and_then(|entry| entry.bot.as_mut());
            if let Some(bot) = bot.filter(|_| saved) {
                bot.place = Some(place);
            }
        }
        cx.notify();
        let (id, place) = entry.placing.front()?;
        Some((entry.daemon.bot_client(id.clone())?, place.clone()))
    }

    /// Where the user put `machine`'s bot `id`, until its daemon answers.
    pub(crate) fn placing(&self, machine: &MachineId, id: Option<&BotId>) -> Option<&RowPlace> {
        let mut moves = self.entry(machine)?.placing.iter().rev();
        moves
            .find(|(of, _)| of.as_ref() == id)
            .map(|(_, place)| place)
    }

    /// Asks for `change` of `channel`, unless just that is on its way. What
    /// it changes comes with the bot; a refusal is told as `failed`.
    pub(crate) fn change(
        &mut self,
        key: &BotKey,
        channel: &str,
        change: BotChannelChange,
        failed: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.pending(key, channel, &change) {
            return;
        }
        let failed = failed.into();
        let machine = &key.machine;
        let Some(client) = self.client(key) else {
            // It went while a menu or a question was open.
            failure::tell(failed, pull_requests::not_connected(machine), window, cx);
            return;
        };
        let owner = key.id.clone();
        if let Some(entry) = self.entry_mut(machine) {
            entry
                .asked
                .push((owner.clone(), channel.to_owned(), change.clone()));
        }
        let (machine, channel) = (machine.clone(), channel.to_owned());
        cx.spawn_in(window, async move |this, cx| {
            let answer = client.change_bot_channel(&channel, change.clone()).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(entry) = this
                    .entry_mut(&machine)
                    .filter(|entry| client.is_current(&entry.daemon))
                else {
                    return;
                };
                entry
                    .asked
                    .retain(|(id, of, asked)| *id != owner || *of != channel || *asked != change);
                match (answer, change) {
                    (Err(error), _) => failure::tell(failed, error.to_string(), window, cx),
                    // Until the change is read, the lead before it would show.
                    (Ok(()), BotChannelChange::Lead(now)) => {
                        if let Some(lead) = entry.leads.get_mut(&(owner, channel)) {
                            lead.read = Some(Ok(now));
                        }
                    }
                    (Ok(()), _) => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
