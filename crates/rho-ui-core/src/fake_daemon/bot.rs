//! The fake daemon's bot (`rho/bot/*`), which signs in nowhere: it takes
//! any token but [`REFUSED_BOT_TOKEN`], and sees the channels of one server
//! of its own making. A test edits the bot as Discord or another client
//! would ([`FakeDaemon::edit_bot`]).

use std::{collections::BTreeMap, sync::Arc};

use rho_protocol::{
    Bot, BotAccount, BotAddParams, BotApprovalSetting, BotChangeResponse, BotChannel,
    BotChannelApprovalParams, BotChannelCanReadParams, BotChannelDefaultModeParams,
    BotChannelLeadParams, BotChannelLeadResponse, BotChannelLevelParams, BotChannelOpenResponse,
    BotChannelParams, BotChannelShellAccessParams, BotChannelShellAccessResponse,
    BotChannelWebAccessParams, BotChannelWritersResponse, BotChannelsParams, BotChannelsResponse,
    BotConnection, BotDiscord, BotDiscordAddParams, BotDiscordRemoveParams, BotEntry, BotFolder,
    BotGetParams, BotId, BotLevel, BotOpenParams, BotOpenResponse, BotPart, BotRemoval,
    BotRemovalParams, BotRemoveParams, BotServer, BotService, BotSetParams, BotSetResponse,
    BotState, BotVisibleChannel, BotWatch, DaemonIdentity, ErrorCode, RpcError, SessionId,
};
use tokio::sync::watch;

use super::{
    hold::{released, Answers},
    host::failed,
    service::Fake,
    FakeDaemon, FakeSession, State,
};
use crate::PermissionMode;

/// The token the fake daemon's Discord refuses.
pub const REFUSED_BOT_TOKEN: &str = "refused-token";

/// Why a lead in a turn can't be designated, in rho's words.
const BUSY_LEAD: &str = "The lead is busy. Try again when it is idle.";

/// Why a session that isn't a built-in lead can't, in rho's words.
const INELIGIBLE_LEAD: &str = "Choose an existing local session running the built-in lead.";

/// The files someone put in the bot's folder.
const BOT_FILES: [&str; 2] = ["papers.csv", "notes.md"];

/// The channels the bot can see, by id and name.
const CHANNELS: [(&str, &str); 4] = [
    ("c-agents", "agents"),
    ("c-announcements", "announcements"),
    ("c-general", "general"),
    ("c-papers", "papers"),
];

/// Whether the fake daemon keeps a bot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BotMethods {
    /// It doesn't name the feature.
    #[default]
    Missing,
    /// It does, and has none until a client adds one or a test edits it.
    Served,
    /// A roster with custom looks whose calls require an explicit bot id.
    Multiple,
    /// As [`Self::Served`], but from before a bot could use folders of
    /// linked machines.
    Alone,
    /// It does, but can't read it: `rho/bot/get` is refused.
    Refused,
}

/// The machine's bot, and who writes in its channels.
#[derive(Debug)]
pub(super) struct FakeBot {
    last_picture: Option<rho_protocol::methods::BotPicture>,
    on_discord: bool,
    pub(super) methods: BotMethods,
    pub(super) pictures: bool,
    state: watch::Sender<Arc<BotState>>,
    next_id: u64,
    /// Each channel's designated lead, by its bot and id.
    leads: BTreeMap<(BotId, String), SessionId>,
    /// Why no work starts, if a test says so.
    pub(super) work_fails: Option<&'static str>,
    /// Why no channel's default mode changes, if a test says so.
    mode_fails: Option<&'static str>,
    /// Why no channel's session opens, if a test says so.
    open_fails: Option<&'static str>,
}

impl FakeBot {
    pub(super) fn new(script: &super::Script) -> Self {
        Self {
            methods: script.bot,
            pictures: !script.without_bot_pictures,
            last_picture: None,
            on_discord: false,
            state: watch::Sender::new(Arc::new(BotState::new(None, None))),
            next_id: 1,
            leads: BTreeMap::new(),
            work_fails: None,
            mode_fails: None,
            open_fails: None,
        }
    }

    pub(super) fn now(&self) -> Option<Bot> {
        self.state.borrow().bot.clone()
    }

    pub(super) fn is_chat(&self, session: &SessionId) -> bool {
        let state = self.state.borrow();
        state
            .bot
            .iter()
            .chain(state.bots.iter().filter_map(|entry| entry.bot.as_ref()))
            .any(|bot| bot.chat.as_ref() == Some(session))
    }

    fn insert(&mut self, bot: Bot) -> BotEntry {
        assert_eq!(
            self.methods,
            BotMethods::Multiple,
            "a roster needs multiple bot support"
        );
        let id = BotId::new(format!("fake-{}", self.next_id));
        self.next_id += 1;
        let entry = BotEntry::new(id, Some(bot), None);
        self.state
            .send_modify(|state| Arc::make_mut(state).bots.push(entry.clone()));
        entry
    }

    fn bot(&self, id: Option<&BotId>) -> Result<Bot, RpcError> {
        let state = self.state.borrow();
        match (self.methods, id) {
            (BotMethods::Multiple, Some(id)) => state
                .bots
                .iter()
                .find(|entry| &entry.id == id)
                .and_then(|entry| entry.bot.clone()),
            (BotMethods::Multiple, None) => return Err(failed("Choose a bot by id.")),
            (_, Some(_)) => return Err(failed("This machine doesn't support bot ids.")),
            (_, None) => state.bot.clone(),
        }
        .ok_or_else(|| failed("There is no bot."))
    }

    // Called under the daemon lock, after resolving the id. A held removal
    // keeps its own row even when the bot itself is gone.
    fn edit_entry(&self, id: &BotId, edit: impl FnOnce(&mut BotEntry)) {
        self.state.send_modify(|state| {
            let bots = &mut Arc::make_mut(state).bots;
            let index = bots
                .iter()
                .position(|entry| &entry.id == id)
                .expect("unknown bot id");
            let entry = &mut bots[index];
            edit(entry);
            if entry.bot.is_none() && entry.removal_waits.is_none() {
                bots.remove(index);
            }
        });
    }

    fn set(&self, id: Option<&BotId>, bot: Option<Bot>) {
        if let Some(id) = id {
            self.edit_entry(id, |entry| entry.bot = bot);
        } else {
            assert_ne!(self.methods, BotMethods::Multiple, "a bot id is required");
            self.state
                .send_modify(|state| Arc::make_mut(state).bot = bot);
        }
    }

    /// Has `change` made to the bot on Discord.
    fn change_discord<T>(
        &self,
        id: Option<&BotId>,
        change: impl FnOnce(&mut BotDiscord) -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        let mut bot = self.bot(id)?;
        let discord = bot.discord.as_mut();
        let changed = change(discord.ok_or_else(|| failed("The bot isn't on Discord."))?)?;
        self.set(id, Some(bot));
        Ok(changed)
    }

    /// Has `lead` get the work of `channel`. As rho does, gives the channel
    /// another work approval revision if that changes it.
    fn set_lead(
        &mut self,
        bot: &BotId,
        channel: &str,
        lead: Option<SessionId>,
    ) -> Result<(), RpcError> {
        let of = (bot.clone(), channel.to_owned());
        if self.leads.get(&of) == lead.as_ref() {
            return Ok(());
        }
        self.change(Some(bot), channel, |channel| {
            if let Some(approval) = &mut channel.work_approval {
                approval.revision = format!("next-{}", approval.revision);
            }
            Ok(())
        })?;
        match lead {
            Some(lead) => self.leads.insert(of, lead),
            None => self.leads.remove(&of),
        };
        Ok(())
    }

    /// Changes the approval that `of` picks, unless it changed since the
    /// client read it.
    fn set_approval(
        &self,
        params: &BotChannelApprovalParams,
        of: impl FnOnce(&mut BotChannel) -> Option<&mut BotApprovalSetting>,
    ) -> Result<BotChangeResponse, RpcError> {
        self.change(Some(&params.bot_id), &params.channel, |channel| {
            let approval = of(channel)
                .filter(|approval| approval.revision == params.revision)
                .ok_or_else(|| failed("The approval setting changed."))?;
            approval.required = params.required;
            approval.revision = format!("next-{}", params.revision);
            Ok(())
        })?;
        Ok(BotChangeResponse::default())
    }

    /// Has `change` made to `channel`, one the bot answers in.
    fn change<T>(
        &self,
        id: Option<&BotId>,
        channel: &str,
        change: impl FnOnce(&mut BotChannel) -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        self.change_discord(id, |discord| {
            let mut channels = discord.channels.iter_mut();
            let channel = channels.find(|added| added.id == channel);
            change(channel.ok_or_else(|| failed("The bot doesn't answer in this channel."))?)
        })
    }
}

fn server() -> BotServer {
    BotServer::new("s-lab", "Lunar Lab")
}

fn owner() -> BotAccount {
    let mut owner = BotAccount::new("u-matt", "matt", BotLevel::Work);
    owner.owner = true;
    owner
}

/// Who wrote in every channel, but the owner. Two share a name.
fn writers() -> Vec<BotAccount> {
    let mut helper = BotAccount::new("u-helper", "helper-bot", BotLevel::None);
    helper.bot = true;
    vec![
        BotAccount::new("u-alex", "alex", BotLevel::None),
        BotAccount::new("u-alex-2", "alex", BotLevel::None),
        helper,
        BotAccount::new("u-sam", "sam", BotLevel::None),
    ]
}

impl State {
    fn bot_conversations<'a>(
        &'a self,
        bot: &'a BotId,
        part: &'a BotPart,
    ) -> impl Iterator<Item = (&'a String, &'a FakeSession)> {
        self.sessions.iter().filter(move |(_, session)| {
            session.bot_id.as_ref() == Some(bot)
                && match part {
                    BotPart::Whole => true,
                    BotPart::Discord => session.bot_channel.is_some(),
                    BotPart::Channel { channel } => session.bot_channel.as_ref() == Some(channel),
                    _ => false,
                }
        })
    }

    fn delete_bot_conversations(&mut self, bot: &BotId, part: &BotPart) {
        let ids: Vec<_> = self
            .bot_conversations(bot, part)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.delete_conversation(&id);
        }
    }

    /// Whether saved session `id` answered in a channel that has another
    /// session now, or none.
    pub(super) fn left_channel(&self, id: &str, session: &FakeSession) -> bool {
        let state = self.bot.state.borrow();
        let mut channels = state
            .bot
            .iter()
            .chain(state.bots.iter().filter_map(|entry| entry.bot.as_ref()))
            .filter_map(|bot| bot.discord.as_ref())
            .flat_map(|discord| &discord.channels);
        let is_now = |channel: &BotChannel| {
            let now = channel.session.as_ref();
            now.is_some_and(|now| now.as_str() == id)
        };
        session.bot_channel.is_some() && !channels.any(is_now)
    }

    fn bot_folder(&self, id: Option<&BotId>) -> Result<std::path::PathBuf, RpcError> {
        let root = &self.host.rho_home;
        let Some(id) = id else {
            return Ok(root.join("bot"));
        };
        let state = self.bot.state.borrow();
        let entry = state
            .bots
            .iter()
            .find(|entry| &entry.id == id)
            .ok_or_else(|| failed("There is no bot."))?;
        Ok(root.join("bots").join(entry.id.as_str()))
    }

    /// Refuses a client's new session in a bot's `folder`, as rho does.
    pub(super) fn check_bot_folder(&self, folder: &std::path::Path) -> Result<(), RpcError> {
        let home = &self.host.rho_home;
        if folder.starts_with(home.join("bot")) || folder.starts_with(home.join("bots")) {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "That folder is the bot's. `rho bot chat` opens its one session.",
            ));
        }
        Ok(())
    }

    /// The session of the bot's private chat, saved now if there is none.
    pub(super) fn open_chat(
        &mut self,
        target: Option<&BotId>,
    ) -> Result<BotOpenResponse, RpcError> {
        let mut bot = self.bot.bot(target)?;
        let folder = self.bot_folder(target)?;
        if let Some(chat) = bot.chat {
            return Ok(BotOpenResponse::new(chat, folder));
        }
        let date = self.next_date();
        let id = SessionId::new(format!("bot-{date}"));
        let mut session = FakeSession::new(&folder.to_string_lossy(), Some(&bot.name), date);
        session.bot_id = target.cloned();
        self.sessions.insert(id.as_str().to_owned(), session);
        bot.chat = Some(id.clone());
        self.bot.set(target, Some(bot));
        Ok(BotOpenResponse::new(id, folder))
    }

    /// The session that answers in `channel`, saved now if there is none.
    fn open_bot_channel(
        &mut self,
        target: Option<&BotId>,
        channel: &str,
    ) -> Result<SessionId, RpcError> {
        let date = self.next_date();
        let (id, session) = self.bot.change(target, channel, |channel| {
            let opened = channel.session.is_none();
            let id = channel
                .session
                .get_or_insert_with(|| SessionId::new(format!("bot-{date}")))
                .clone();
            let session = opened.then(|| {
                let mut session = FakeSession::new(
                    &channel.folder.to_string_lossy(),
                    Some(&format!("#{}", channel.name)),
                    date,
                );
                session.bot_id = target.cloned();
                session.bot_channel = Some(channel.id.clone());
                session
            });
            Ok((id, session))
        })?;
        if let Some(session) = session {
            self.sessions.insert(id.as_str().to_owned(), session);
        }
        Ok(id)
    }
}

impl Fake {
    /// Waits while a test holds [`Answers::BotCalls`].
    async fn bot_call(&self) -> Result<(), RpcError> {
        let wait = self.lock().answer_holds.of(Answers::BotCalls).arrive();
        released(wait).await
    }
}

impl BotService for Fake {
    async fn get(&self, _: BotGetParams) -> Result<BotWatch, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        match state.bot.methods {
            BotMethods::Served | BotMethods::Alone | BotMethods::Multiple => {
                Ok(BotWatch::new(state.bot.state.subscribe()))
            }
            BotMethods::Refused => Err(failed("The bot's file can't be read.")),
            BotMethods::Missing => Err(RpcError::new(
                ErrorCode::MethodNotFound,
                "this daemon keeps no bot",
            )),
        }
    }

    async fn add(&self, params: BotAddParams) -> Result<BotState, RpcError> {
        self.bot_call().await?;
        let mut state = self.lock();
        state.bot.last_picture = params.picture;
        state.bot.on_discord = false;
        let mut bot = Bot::new(params.name, params.face, None, None);
        if let Some(look) = params.look {
            bot.face = look.face();
            bot.look = Some(look);
        }
        if state.bot.methods == BotMethods::Multiple {
            if !params.additional && state.bot.next_id != 1 {
                return Err(failed("Adding another bot requires multiple bot support."));
            }
            let mut response = BotState::new(None, None);
            response.bots.push(state.bot.insert(bot));
            return Ok(response);
        }
        if state.bot.now().is_some() {
            return Err(failed("This machine has a bot."));
        }
        state.bot.set(None, Some(bot.clone()));
        Ok(BotState::new(Some(bot), None))
    }

    async fn set(&self, params: BotSetParams) -> Result<BotSetResponse, RpcError> {
        self.bot_call().await?;
        let mut state = self.lock();
        let mut bot = state.bot.bot(params.bot_id.as_ref())?;
        state.bot.last_picture = params.picture;
        state.bot.on_discord = params.on_discord;
        bot.name = params.name.unwrap_or(bot.name);
        if let Some(look) = params.look {
            bot.face = look.face();
            bot.look = Some(look);
            if let Some(discord) = &mut bot.discord {
                discord.picture_waits = None;
            }
        } else if let Some(face) = params.face {
            bot.face = face;
            bot.look = None;
        }
        let place = params.place.filter(|_| state.keeps_order());
        bot.place = place.or(bot.place);
        state.bot.set(params.bot_id.as_ref(), Some(bot));
        Ok(BotSetResponse::default())
    }

    async fn open(&self, params: BotOpenParams) -> Result<BotOpenResponse, RpcError> {
        self.bot_call().await?;
        self.lock().open_chat(params.bot_id.as_ref())
    }

    async fn add_discord(&self, params: BotDiscordAddParams) -> Result<BotState, RpcError> {
        self.bot_call().await?;
        if params.token.expose() == REFUSED_BOT_TOKEN {
            return Err(failed("Discord refused this token."));
        }
        let state = self.lock();
        let mut bot = state.bot.bot(params.bot_id.as_ref())?;
        let discord = bot.discord.get_or_insert_with(|| {
            let app = params
                .bot_id
                .as_ref()
                .map_or_else(|| "app-1".to_owned(), |id| format!("app-{}", id.as_str()));
            let invite = format!("https://discord.com/oauth2/authorize?client_id={app}");
            let mut discord = BotDiscord::new(app, "matt", invite);
            discord.servers = vec![server()];
            discord
        });
        discord.connection = BotConnection::Connected;
        state.bot.set(params.bot_id.as_ref(), Some(bot));
        let snapshot = state.bot.state.borrow();
        let mut response = BotState::new(snapshot.bot.clone(), None);
        if let Some(id) = params.bot_id {
            response
                .bots
                .extend(snapshot.bots.iter().find(|entry| entry.id == id).cloned());
        }
        Ok(response)
    }

    async fn removal(&self, params: BotRemovalParams) -> Result<BotRemoval, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        let bot = state.bot.bot(params.bot_id.as_ref())?;
        let goes = |channel: &&BotChannel| match &params.part {
            BotPart::Channel { channel: id } => channel.id == *id,
            _ => true,
        };
        let channels = bot.discord.iter().flat_map(|discord| &discord.channels);
        let talks = channels.filter(goes);
        let talks = talks.filter(|channel| channel.session.is_some());
        let talks = match &params.bot_id {
            Some(id) => state
                .bot_conversations(id, &params.part)
                .filter(|(_, session)| session.bot_channel.is_some())
                .map(|_| 1)
                .sum(),
            None => talks.map(|_| 1).sum(),
        };
        let files = BOT_FILES.map(str::to_owned).to_vec();
        let count = files.iter().map(|_| 1).sum();
        let whole = params.part == BotPart::Whole;
        let token = (whole || (params.bot_id.is_some() && params.part == BotPart::Discord))
            && bot.discord.is_some();
        let chat = whole && (params.bot_id.is_none() || bot.chat.is_some());
        Ok(BotRemoval::new(chat, talks, whole, token, files, count))
    }

    async fn remove(&self, params: BotRemoveParams) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        let mut state = self.lock();
        state.bot.bot(params.bot_id.as_ref())?;
        if let Some(id) = &params.bot_id {
            state.delete_bot_conversations(id, &BotPart::Whole);
        }
        state.bot.set(params.bot_id.as_ref(), None);
        Ok(BotChangeResponse::default())
    }

    async fn remove_discord(
        &self,
        params: BotDiscordRemoveParams,
    ) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        let mut state = self.lock();
        let id = params.bot_id.as_ref().ok_or_else(|| {
            RpcError::new(
                ErrorCode::MethodNotFound,
                "this daemon cannot remove Discord",
            )
        })?;
        let mut bot = state.bot.bot(Some(id))?;
        bot.discord = None;
        state.delete_bot_conversations(id, &BotPart::Discord);
        state.bot.set(Some(id), Some(bot));
        Ok(BotChangeResponse::default())
    }

    async fn channels(&self, params: BotChannelsParams) -> Result<BotChannelsResponse, RpcError> {
        self.bot_call().await?;
        self.lock()
            .bot
            .change_discord(params.bot_id.as_ref(), |_| Ok(()))?;
        let visible = CHANNELS.map(|(id, name)| BotVisibleChannel::new(id, name, server()));
        Ok(BotChannelsResponse::new(visible.into()))
    }

    async fn add_channel(&self, params: BotChannelParams) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        let (id, name) = CHANNELS
            .into_iter()
            .find(|(id, _)| *id == params.channel)
            .ok_or_else(|| failed("The bot can't see this channel."))?;
        let folder = state.bot_folder(params.bot_id.as_ref())?.join(name);
        state
            .bot
            .change_discord(params.bot_id.as_ref(), |discord| {
                if discord.channels.iter().all(|channel| channel.id != id) {
                    let mut channel = BotChannel::new(id, name, server(), folder);
                    channel.accounts = vec![owner()];
                    discord.channels.push(channel);
                    discord.channels.sort_by(|a, b| a.name.cmp(&b.name));
                }
                Ok(())
            })?;
        Ok(BotChangeResponse::default())
    }

    async fn open_channel(
        &self,
        params: BotChannelParams,
    ) -> Result<BotChannelOpenResponse, RpcError> {
        self.bot_call().await?;
        let mut state = self.lock();
        if let Some(why) = state.bot.open_fails {
            return Err(failed(why));
        }
        let session = state.open_bot_channel(params.bot_id.as_ref(), &params.channel)?;
        Ok(BotChannelOpenResponse::new(session))
    }

    async fn remove_channel(
        &self,
        params: BotChannelParams,
    ) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        let mut state = self.lock();
        state
            .bot
            .change_discord(params.bot_id.as_ref(), |discord| {
                let channels = &mut discord.channels;
                channels.retain(|channel| channel.id != params.channel);
                Ok(())
            })?;
        if let Some(id) = &params.bot_id {
            state.delete_bot_conversations(
                id,
                &BotPart::Channel {
                    channel: params.channel,
                },
            );
        }
        Ok(BotChangeResponse::default())
    }

    async fn set_work_approval(
        &self,
        params: BotChannelApprovalParams,
    ) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        self.lock()
            .bot
            .set_approval(&params, |channel| channel.work_approval.as_mut())
    }

    async fn set_post_approval(
        &self,
        params: BotChannelApprovalParams,
    ) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        self.lock()
            .bot
            .set_approval(&params, |channel| channel.post_approval.as_mut())
    }

    async fn set_web_access(
        &self,
        params: BotChannelWebAccessParams,
    ) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        self.lock()
            .bot
            .change(Some(&params.bot_id), &params.channel, |channel| {
                channel.web_access = Some(params.allowed);
                Ok(())
            })?;
        Ok(BotChangeResponse::default())
    }

    async fn set_shell_access(
        &self,
        params: BotChannelShellAccessParams,
    ) -> Result<BotChannelShellAccessResponse, RpcError> {
        self.bot_call().await?;
        self.lock()
            .bot
            .change(Some(&params.bot_id), &params.channel, |channel| {
                channel.shell_access = params.allowed.or(channel.shell_access);
                Ok(())
            })?;
        Ok(BotChannelShellAccessResponse::new(None))
    }

    async fn set_default_mode(
        &self,
        params: BotChannelDefaultModeParams,
    ) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        if let Some(why) = state.bot.mode_fails {
            return Err(failed(why));
        }
        state
            .bot
            .change(Some(&params.bot_id), &params.channel, |channel| {
                channel.default_mode = Some(params.mode);
                Ok(())
            })?;
        Ok(BotChangeResponse::default())
    }

    async fn channel_lead(
        &self,
        params: BotChannelLeadParams,
    ) -> Result<BotChannelLeadResponse, RpcError> {
        self.bot_call().await?;
        let mut state = self.lock();
        let of = match params {
            BotChannelLeadParams::Status { bot_id, channel } => (bot_id, channel),
            BotChannelLeadParams::Remove { bot_id, channel } => {
                state.bot.set_lead(&bot_id, &channel, None)?;
                (bot_id, channel)
            }
            BotChannelLeadParams::Set {
                bot_id,
                channel,
                session,
            } => {
                let lead = state.sessions.get(session.as_str());
                let lead = lead.filter(|lead| lead.agent == crate::LEAD_AGENT);
                let lead =
                    lead.ok_or_else(|| RpcError::new(ErrorCode::InvalidParams, INELIGIBLE_LEAD))?;
                if lead.turn.is_some() {
                    return Err(RpcError::new(ErrorCode::SessionBusy, BUSY_LEAD));
                }
                state.bot.set_lead(&bot_id, &channel, Some(session))?;
                (bot_id, channel)
            }
            _ => return Err(failed("unknown lead action")),
        };
        Ok(BotChannelLeadResponse::new(
            state.bot.leads.get(&of).cloned(),
        ))
    }

    async fn writers(
        &self,
        params: BotChannelParams,
    ) -> Result<BotChannelWritersResponse, RpcError> {
        self.bot_call().await?;
        let mut accounts =
            (self.lock().bot).change(params.bot_id.as_ref(), &params.channel, |channel| {
                Ok(channel.accounts.clone())
            })?;
        for writer in writers() {
            if accounts.iter().all(|account| account.id != writer.id) {
                accounts.push(writer);
            }
        }
        Ok(BotChannelWritersResponse::new(accounts))
    }

    /// As rho does, has another session answer once someone new has a
    /// level.
    async fn set_level(
        &self,
        params: BotChannelLevelParams,
    ) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        state
            .bot
            .change(params.bot_id.as_ref(), &params.channel, |channel| {
                let accounts = &mut channel.accounts;
                let known = accounts.iter().position(|has| has.id == params.account);
                match known {
                    Some(ix) if accounts[ix].owner => {
                        return Err(failed("The owner's level can't be changed."));
                    }
                    Some(ix) if params.level == BotLevel::None => {
                        accounts.remove(ix);
                    }
                    Some(ix) => accounts[ix].level = params.level,
                    None => {
                        let mut writer = writers()
                            .into_iter()
                            .find(|writer| writer.id == params.account)
                            .ok_or_else(|| failed("Nobody of this id wrote here."))?;
                        writer.level = params.level;
                        accounts.push(writer);
                        channel.session = None;
                    }
                }
                Ok(())
            })?;
        Ok(BotChangeResponse::default())
    }

    async fn set_can_read(
        &self,
        params: BotChannelCanReadParams,
    ) -> Result<BotChangeResponse, RpcError> {
        self.bot_call().await?;
        let state = self.lock();
        state
            .bot
            .change(params.bot_id.as_ref(), &params.channel, |channel| {
                channel.can_read.retain(|folder| {
                    let on = folder.machine.as_ref().map(|machine| &machine.id);
                    folder.path != params.path || on != params.machine.as_ref()
                });
                if params.allowed {
                    let folder = BotFolder::new(params.path.clone(), None);
                    channel.can_read.push(match params.machine.clone() {
                        Some(machine) => folder.on(DaemonIdentity::new(machine, "workstation")),
                        None => folder,
                    });
                }
                Ok(())
            })?;
        Ok(BotChangeResponse::default())
    }
}

impl FakeDaemon {
    /// Has the work the bot's person lets it start fail for `why`, or start
    /// again.
    pub fn fail_work(&self, why: Option<&'static str>) {
        self.service.lock().bot.work_fails = why;
    }

    /// The PNG and upload choice in the most recent add or edit request.
    pub fn bot_picture(&self) -> (Option<rho_protocol::methods::BotPicture>, bool) {
        let state = self.service.lock();
        (state.bot.last_picture.clone(), state.bot.on_discord)
    }

    /// Adds a bot to a [`BotMethods::Multiple`] daemon, returning its fresh id.
    ///
    /// # Panics
    /// If the fixture is not in multiple-bot mode.
    pub fn add_bot(&self, bot: Bot) -> BotId {
        self.service.lock().bot.insert(bot).id
    }

    /// The full roster, including pending removals, in creation order.
    pub fn bots(&self) -> Vec<BotEntry> {
        self.service.lock().bot.state.borrow().bots.clone()
    }

    /// A live bot, if it still exists.
    pub fn bot_by_id(&self, id: &BotId) -> Option<Bot> {
        self.service.lock().bot.bot(Some(id)).ok()
    }

    /// The id of the lead designated for `channel` of this bot.
    pub fn channel_lead(&self, bot: &BotId, channel: &str) -> Option<String> {
        let state = self.service.lock();
        let lead = state.bot.leads.get(&(bot.clone(), channel.to_owned()));
        lead.map(|lead| lead.as_str().to_owned())
    }

    /// Designates `lead` for `channel` of this bot, as `rho bot lead` in a
    /// terminal does.
    ///
    /// # Panics
    /// If the bot doesn't answer in the channel.
    pub fn set_channel_lead(&self, bot: &BotId, channel: &str, lead: Option<&str>) {
        let mut state = self.service.lock();
        let set = state.bot.set_lead(bot, channel, lead.map(SessionId::new));
        set.expect("a channel of the bot's");
    }

    /// Refuses each change of a channel's default mode for `why`, or takes
    /// them again.
    pub fn fail_default_mode(&self, why: Option<&'static str>) {
        self.service.lock().bot.mode_fails = why;
    }

    /// Refuses to open any channel's session for `why`, or opens them again.
    pub fn fail_channel_open(&self, why: Option<&'static str>) {
        self.service.lock().bot.open_fails = why;
    }

    /// Sets the default mode of `channel` of this bot, as `rho bot mode` in a
    /// terminal does; `None` is one only a newer rho knows.
    ///
    /// # Panics
    /// If the bot doesn't answer in the channel.
    pub fn set_channel_mode(&self, bot: &BotId, channel: &str, mode: Option<PermissionMode>) {
        let mode = mode.map_or(
            rho_protocol::PermissionMode::Unknown,
            PermissionMode::to_wire,
        );
        let set = self
            .service
            .lock()
            .bot
            .change(Some(bot), channel, |channel| {
                channel.default_mode = Some(mode);
                Ok(())
            });
        set.expect("a channel of the bot's");
    }

    /// Changes this bot as another client would. Set it to `None` to remove it.
    ///
    /// # Panics
    /// If the id is not a live bot.
    pub fn edit_bot_by_id(&self, id: &BotId, edit: impl FnOnce(&mut Option<Bot>)) {
        let mut state = self.service.lock();
        let mut bot = Some(state.bot.bot(Some(id)).expect("unknown or removed bot"));
        edit(&mut bot);
        if bot.is_none() {
            state.delete_bot_conversations(id, &BotPart::Whole);
        }
        state.bot.set(Some(id), bot);
    }

    /// Holds this bot's teardown, or completes it when `why` is `None`.
    ///
    /// # Panics
    /// If the id is not in the roster.
    pub fn hold_bot_removal_by_id(&self, id: &BotId, why: Option<&str>) {
        self.service
            .lock()
            .bot
            .edit_entry(id, |entry| entry.removal_waits = why.map(str::to_owned));
    }

    /// Can read its bot from now on, if it couldn't.
    pub fn serve_bot(&self) {
        self.service.lock().bot.methods = BotMethods::Served;
    }

    /// The machine's bot, as it is now.
    pub fn bot(&self) -> Option<Bot> {
        self.service.lock().bot.now()
    }

    /// Has the bot's private chat be session `id`, as a test saved it.
    pub fn set_bot_chat(&self, id: &str) {
        self.edit_bot(|bot| {
            if let Some(bot) = bot {
                bot.chat = Some(SessionId::new(id));
            }
        });
    }

    /// Something removed of the bot can't be deleted yet for the reason
    /// `why`, or is at last.
    ///
    /// # Panics
    /// In multiple-bot mode, use [`Self::hold_bot_removal_by_id`].
    pub fn hold_bot_removal(&self, why: Option<&str>) {
        let state = self.service.lock();
        assert_ne!(state.bot.methods, BotMethods::Multiple, "edit a bot by id");
        let held = BotState::new(state.bot.now(), why.map(str::to_owned));
        state.bot.state.send_replace(Arc::new(held));
    }

    /// Changes the bot, as Discord or another client does.
    pub fn edit_bot(&self, edit: impl FnOnce(&mut Option<Bot>)) {
        let state = self.service.lock();
        let mut bot = state.bot.now();
        edit(&mut bot);
        state.bot.set(None, bot);
    }
}
