//! A machine's bot heads the list with a row of its own, always there and
//! where the user put it among the bots: its private chat's. The sessions that answer in
//! its Discord channels fold under it, as those a session started do under
//! that one, though Rho names them no starter and lists them only while they
//! have a job or a pin. What no list has gets a row that stands in for it, of
//! what the daemon says of the bot.

use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    sync::Arc,
};

use super::{Activity, Ended, Parent, Row, SessionList, Source, Status};
use crate::{Bot, BotId, Child, MachineId, SessionKey};

/// The id of the row of a bot whose private chat was never opened. No
/// session's: rho names one by a UUID, which holds no colon.
const NO_CHAT: &str = "bot:";

pub(super) fn chat_key(machine: &MachineId, owner: Option<&BotId>, bot: &Bot) -> SessionKey {
    let id = match &bot.chat {
        Some(chat) => chat.clone().into(),
        None => format!("{NO_CHAT}{}", owner.map_or("", BotId::as_str))
            .as_str()
            .into(),
    };
    SessionKey::new(machine.clone(), id)
}

/// A destination on a machine, before Rho opens the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotSeat {
    /// Absent only on a machine from before multiple bots.
    pub owner: Option<BotId>,
    /// Absent for a private chat.
    pub channel: Option<String>,
}

/// What a bot does, as its row's mascot shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotDoes {
    /// Nothing.
    Rests,
    /// A turn of its own or in a channel runs, or waits for a slot.
    Works,
    /// It writes its person a reply. Only an open chat knows.
    Types,
}

impl BotDoes {
    /// How a screen reader says it.
    pub fn word(self) -> Option<&'static str> {
        match self {
            Self::Rests => None,
            Self::Works => Some("Working"),
            Self::Types => Some("Typing"),
        }
    }
}

/// How a bot's row and notifications say [`Status::Done`]: a message waits.
pub const UNREAD: &str = "Unread";

impl Row {
    /// Whether it is of a session: not of a bot's private chat before it was
    /// first opened.
    pub fn is_session(&self) -> bool {
        !self.id.id.as_str().starts_with(NO_CHAT)
    }

    /// Where its machine's bot speaks in its session, if only what the
    /// machine says of the bot tells of that. It opens through the bot
    /// ([`crate::BotClient::open_bot`], [`crate::BotClient::open_bot_channel`]):
    /// Rho starts another where the session is gone, and there may be none.
    pub fn opens_through_bot(&self) -> Option<&BotSeat> {
        match &self.source {
            Source::Bot(seat) => Some(seat),
            Source::Session => None,
        }
    }

    /// Whether it answers in a channel of the bot it folds under, which
    /// names it.
    pub fn is_channels(&self) -> bool {
        self.in_channel && self.parent.is_some()
    }
}

impl SessionList {
    /// The roster entry behind a private chat, including a placeholder chat.
    pub fn chat_bot(&self, row: &Row) -> Option<&Bot> {
        row.bot?;
        self.bots.get(&row.id.machine)?.get(&row.bot_id)
    }

    /// What bot `row` does, itself or in a channel.
    pub fn bot_does(&self, row: &Row) -> BotDoes {
        let types = |open: &super::Open| open.live.id == row.id && open.live.typing;
        match row.activity {
            Activity::Working(_) if self.live.iter().any(types) => BotDoes::Types,
            Activity::Working(_) | Activity::Queued(_) => BotDoes::Works,
            _ => match self.agent_counts(&row.id) {
                Some(channels) if channels.working > 0 => BotDoes::Works,
                _ => BotDoes::Rests,
            },
        }
    }

    /// Why bot `row` has a dot, in words: it needs the person, or its turn
    /// failed or left a message they haven't seen.
    pub fn bot_calls(&self, row: &Row) -> Option<Arc<str>> {
        let headline = self.headline(row);
        match (headline.status(), row.ended) {
            (Some(Status::NeedsYou(_) | Status::CantRestore | Status::Failed), _) => {
                headline.word()
            }
            // Whatever it does since, such as wait on background work.
            (_, Ended::Failed { unseen: true }) => Some(Status::Failed.word()),
            (_, Ended::Done) => Some(UNREAD.into()),
            _ => None,
        }
    }

    /// Replace one machine's roster. Rebuild the list if it changed.
    pub fn set_bots(&mut self, machine: &MachineId, roster: BTreeMap<Option<BotId>, Bot>) -> bool {
        if roster.is_empty() {
            return self.bots.remove(machine).is_some();
        }
        if self.bots.get(machine) == Some(&roster) {
            return false;
        }
        self.bots.insert(machine.clone(), roster);
        true
    }

    /// `machines` were asked for their bot and haven't answered. Until then
    /// its private chat, which would look like any other session, has no
    /// row. Returns whether the machines changed; the list needs a rebuild
    /// after it.
    pub fn await_bots(&mut self, machines: HashSet<MachineId>) -> bool {
        let changed = self.bots_awaited != machines;
        self.bots_awaited = machines;
        changed
    }

    /// Whether `row` is a bot's private chat, as its folder tells, whose
    /// machine hasn't said yet what bot it has.
    pub(super) fn awaits_bot(&self, row: &Row) -> bool {
        self.bots_awaited.contains(&row.id.machine) && is_chat_folder(&row.cwd)
    }

    /// Gives each bot and the sessions of its channels their rows. A session
    /// that answers in a channel no more stays by itself, as `#agents` until
    /// its daemon's next list.
    pub(super) fn merge_bots(&mut self) {
        let was: HashSet<SessionKey> = (self.rows.iter())
            .filter(|row| row.bot.is_some())
            .map(|row| row.id.clone())
            .collect();
        self.rows.retain(|row| row.source == Source::Session);
        for row in &mut self.rows {
            if row.bot.take().is_some() {
                row.bot_look = None;
                row.bot_id = None;
                row.element_id = element_id(&row.id);
            }
            // Laid by the last merge.
            if row.parent_id().is_some_and(|parent| was.contains(parent)) && row.in_channel {
                row.parent = None;
            }
            row.in_channel = self.bot_channels.contains_key(&row.id);
        }
        for (machine, roster) in &self.bots {
            for (owner, bot) in roster {
                let seat = |channel| BotSeat {
                    owner: owner.clone(),
                    channel,
                };
                let chat = chat_key(machine, owner.as_ref(), bot);
                let row = row_of(&mut self.rows, &chat, seat(None));
                row.element_id = match owner {
                    Some(id) => format!("bot-{machine}:{}", id.as_str()).into(),
                    None => format!("bot-{machine}").into(),
                };
                row.title = Some(bot.name.as_str().into());
                row.bot = Some(bot.face);
                row.bot_look.clone_from(&bot.look);
                row.bot_id.clone_from(owner);
                let channels = bot.discord.iter().flat_map(|discord| &discord.channels);
                for channel in channels {
                    let Some(session) = &channel.session else {
                        continue;
                    };
                    let id = SessionKey::new(machine.clone(), session.clone().into());
                    let row = row_of(&mut self.rows, &id, seat(Some(channel.id.clone())));
                    row.title = Some(format!("#{}", channel.name).into());
                    row.in_channel = true;
                    row.parent = Some(Parent {
                        id: chat.clone(),
                        child: Child::started(None),
                    });
                }
            }
        }
    }
}

/// The row of session `id`, or one that stands in for it.
fn row_of<'a>(rows: &'a mut Vec<Row>, id: &SessionKey, seat: BotSeat) -> &'a mut Row {
    if let Some(ix) = rows.iter().position(|row| row.id == *id) {
        return &mut rows[ix];
    }
    rows.push_mut(Row {
        source: Source::Bot(seat),
        ..Row::bare(id.clone(), element_id(id))
    })
}

/// Whether `cwd`, on a machine of any system, is the folder of a bot's
/// private chat: `bot` in Rho's own, where nothing else works. Only a Rho
/// home named `.rho` is known: with another, the chat shows as any session
/// until its machine answers.
fn is_chat_folder(cwd: &Path) -> bool {
    let cwd = cwd.to_string_lossy();
    let mut parts = cwd.rsplit(['/', '\\']);
    let leaf = parts.next();
    match (leaf, parts.next()) {
        (Some("bot"), Some(".rho")) => true,
        (Some(_), Some("bots")) => parts.next() == Some(".rho"),
        _ => false,
    }
}

/// Whether `cwd`, on a machine of any system, is in a bot's folder, its
/// private chat's or a channel's, where Rho lets no one start a session.
/// As for the chat's, only a Rho home named `.rho` is known.
pub fn is_in_bot_folder(cwd: &Path) -> bool {
    let cwd = cwd.to_string_lossy();
    let parts: Vec<&str> = cwd.split(['/', '\\']).collect();
    parts
        .windows(2)
        .any(|pair| matches!(pair, [".rho", "bot" | "bots"]))
}

fn element_id(session: &SessionKey) -> Arc<str> {
    format!("session-{session}").into()
}

#[cfg(test)]
mod tests {
    use rho_protocol::{BotChannel, BotDiscord, BotFace, BotServer};

    use super::super::tests::{ended, here, id, job, live, rebuild, saved, shown};
    use super::*;
    use crate::{
        session_list::{Busy, Filter, Headline, Shelf},
        JobActivity, Place, SessionMark, TurnInstant,
    };

    /// "helper", whose private chat is session `chat` and who answers in
    /// #agents with session "agents".
    fn bot(chat: Option<&str>) -> Bot {
        let mut discord = BotDiscord::new("app", "matt", "https://discord.com/x");
        let server = BotServer::new("s-1", "lab");
        let mut channel = BotChannel::new("c-1", "agents", server, "/bot/agents".into());
        channel.session = Some(rho_protocol::SessionId::new("agents"));
        discord.channels = vec![channel];
        let chat = chat.map(rho_protocol::SessionId::new);
        Bot::new("helper", BotFace::Cat, chat, Some(discord))
    }

    fn list(chat: Option<&str>) -> SessionList {
        let mut list = SessionList::default();
        list.set_saved(&here(), vec![saved("a", Some("a"), 30)]);
        assert!(list.set_bots(&here(), BTreeMap::from([(None, bot(chat))])));
        rebuild(&mut list, 40);
        list
    }

    /// It heads the list before its chat was ever opened, as it is of no
    /// session until then, and as the chat's own row from then on.
    #[test]
    fn a_bot_has_one_row_before_and_after_its_chat_opens() {
        let mut list = list(None);
        assert_eq!(shown(&list), ["helper", "a"]);
        assert_eq!(list.rows().filter(|row| row.bot.is_some()).count(), 0);
        assert_eq!(list.row_at_first().updated, None, "nothing dates it yet");
        let seat = list.row_at_first().opens_through_bot();
        assert_eq!(
            seat,
            Some(&BotSeat {
                owner: None,
                channel: None
            })
        );

        list.set_bots(&here(), BTreeMap::from([(None, bot(Some("chat")))]));
        list.set_live(
            live("chat", Some("First words"), Activity::Idle),
            0,
            None,
            40,
        );
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["helper", "a"]);
        assert_eq!(list.row_at_first().opens_through_bot(), None);

        list.set_bots(&here(), BTreeMap::new());
        rebuild(&mut list, 40);
        assert!(list.rows().all(|row| row.bot.is_none()));
    }

    /// Its private chat never shows as a session among others first, and
    /// every other session shows at once.
    #[test]
    fn only_a_private_chat_waits_for_the_bot() {
        let mut list = SessionList::default();
        list.await_bots(HashSet::from([here()]));
        let chat = |cwd: &str| crate::session_list::SavedSession {
            cwd: cwd.into(),
            ..saved("chat", Some("chat"), 39)
        };
        for (cwd, waits) in [
            ("/home/me/.rho/bot", true),
            (r"C:\Users\me\.rho\bot", true),
            ("/home/me/.rho/bots/abc", true),
            (r"C:\Users\me\.rho\bots\abc", true),
            ("/home/me/.rho/bots/abc/123", false),
            ("/home/me/code/bot", false),
        ] {
            list.set_saved(&here(), vec![saved("a", Some("a"), 30), chat(cwd)]);
            rebuild(&mut list, 40);
            let shows: &[&str] = if waits { &["a"] } else { &["chat", "a"] };
            assert_eq!(shown(&list), shows, "{cwd}");
        }
    }

    /// Whatever it does and however it is marked, unlike any other session.
    #[test]
    fn a_bots_row_never_moves() {
        let mut list = list(Some("chat"));
        for mark in [SessionMark::Done { at: 39 }, SessionMark::Pinned { at: 39 }] {
            let chat = crate::session_list::SavedSession {
                mark: Some(mark),
                ..saved("chat", None, 1)
            };
            list.set_saved(&here(), vec![saved("a", Some("a"), 30), chat]);
            rebuild(&mut list, 40);
            assert_eq!(shown(&list), ["helper", "a"]);
            let row = list.row(&id("chat")).expect("its row");
            assert_eq!((row.shelf, &row.pinned), (Shelf::Active, &None));
        }
        let now = Some(TurnInstant::now());
        list.set_live(live("chat", None, Activity::Working(now)), 0, None, 40);
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["helper", "a"]);
        assert_eq!(list.moves_in(), None, "nor later");
    }

    /// How a turn of its private chat or in a channel ended is not counted;
    /// that one asks is.
    #[test]
    fn only_what_asks_counts() {
        let mut list = list(Some("chat"));
        let bots = vec![saved("chat", None, 20), saved("agents", None, 20)];
        list.set_saved(&here(), bots);
        for failed in [false, true] {
            let mut turns = ended(&["chat", "agents"]);
            for turn in turns.values_mut() {
                turn.failed = failed;
            }
            list.set_last_turns(&here(), turns);
            rebuild(&mut list, 40);
            let says = list.row(&id("chat")).expect("its row").ended;
            assert_ne!(says, Ended::Nothing, "its row says so");
            assert_eq!(list.busy(), Busy::default());
        }
        for asks in ["chat", "agents"] {
            let waits = job(asks, JobActivity::Waiting, None);
            list.set_jobs(&here(), vec![waits], TurnInstant::now(), 40);
            rebuild(&mut list, 40);
            assert_eq!(list.busy().waiting, 1, "{asks}");
        }
    }

    /// Its row shows what it does beside why it calls: a message waits as it
    /// works in one channel, and it asks in another.
    #[test]
    fn a_bot_works_in_a_channel_whatever_it_calls_for() {
        let mut list = list(Some("chat"));
        let bots = vec![saved("chat", None, 20), saved("agents", None, 20)];
        list.set_saved(&here(), bots);
        list.set_last_turns(&here(), ended(&["chat"]));
        for (jobs, calls, does) in [
            (vec![], Some(UNREAD), BotDoes::Rests),
            (
                vec![job("agents", JobActivity::Working, None)],
                Some(UNREAD),
                BotDoes::Works,
            ),
            (
                vec![job("chat", JobActivity::Background, None)],
                Some(UNREAD),
                BotDoes::Rests,
            ),
            (
                vec![job("agents", JobActivity::Waiting, None)],
                Some("1 needs you"),
                BotDoes::Rests,
            ),
            (
                vec![
                    job("agents", JobActivity::Waiting, None),
                    job("chat", JobActivity::Working, None),
                ],
                Some("1 needs you"),
                BotDoes::Works,
            ),
        ] {
            list.set_jobs(&here(), jobs, TurnInstant::now(), 40);
            rebuild(&mut list, 40);
            let row = list.row(&id("chat")).expect("its row");
            let shows = (list.bot_calls(row), list.bot_does(row));
            assert_eq!((shows.0.as_deref(), shows.1), (calls, does));
        }
    }

    /// Rho lists a channel's session only while it has a job or a pin: it is
    /// under the bot either way, once, and one that needs the person is
    /// reached from the bot's row.
    #[test]
    fn a_channels_session_is_under_the_bot() {
        let mut list = list(None);
        let bots = list.row_at_first().id.clone();
        let under = |list: &SessionList| {
            let rows = list.children_of(&bots);
            rows.map(|row| (row.id.clone(), row.title().to_string()))
                .collect::<Vec<_>>()
        };
        let one = [(id("agents"), "#agents".to_owned())];
        assert_eq!(under(&list), one, "at rest");
        let seat = |list: &SessionList| {
            let row = list.row(&id("agents")).expect("its row");
            row.opens_through_bot().cloned()
        };
        assert_eq!(
            seat(&list),
            Some(BotSeat {
                owner: None,
                channel: Some("c-1".to_owned())
            })
        );

        list.note_bot_channels([(id("agents"), "c-1".to_owned())]);
        let waits = job("agents", JobActivity::Waiting, None);
        list.set_jobs(&here(), vec![waits], TurnInstant::now(), 40);
        rebuild(&mut list, 40);
        assert_eq!(under(&list), one, "as it asks");
        assert_eq!(seat(&list), None);
        assert_eq!(shown(&list), ["helper", "a"]);
        assert_eq!(list.headline(list.row_at_first()), Headline::Asks(1));
        assert_eq!(list.only_request(&bots), Some(id("agents")));
        let mut filter = Filter::default();
        filter.toggle_project(&Place::new(here(), "/w"));
        list.set_filter(filter);
        rebuild(&mut list, 40);
        assert_eq!(shown(&list), ["helper", "a"], "under a filter");
        let counts = list.family_counts(|_, _, _| Vec::new());
        assert_eq!(counts.machines[&here()], 1, "of what a filter lists");
        list.set_filter(Filter::default());

        // Another took its place: Rho lists it, settled.
        let mut now = bot(None);
        let discord = now.discord.as_mut().expect("on Discord");
        discord.channels[0].session = Some(rho_protocol::SessionId::new("agents-2"));
        list.set_bots(&here(), BTreeMap::from([(None, now)]));
        rebuild(&mut list, 40);
        let new = [(id("agents-2"), "#agents".to_owned())];
        assert_eq!(under(&list), new);
        list.set_jobs(&here(), Vec::new(), TurnInstant::now(), 40);
        let old = saved("agents", Some("old"), 20);
        list.set_saved(&here(), vec![saved("a", Some("a"), 30), old]);
        rebuild(&mut list, 40);
        assert_eq!(under(&list), new);
        assert_eq!(shown(&list), ["helper", "a", "~", "[Settled 1]"]);
    }
}
