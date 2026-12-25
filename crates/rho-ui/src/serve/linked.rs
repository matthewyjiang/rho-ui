//! `wire::LINKED`: the machines this computer reaches over their WebSocket
//! bridges, for a page. This computer's keychain keeps their keys and its
//! settings file says where they are, as for its desktop app. A page names
//! a machine by its ID and never sees a key: the server redeems a one-time
//! code, opens each connection and relays its bytes.
//!
//! An address comes in only within a one-time code ([`OneTime`]). Which
//! network `ws://` may cross is this computer's to say, so a page can only
//! approve the one the server just named ([`crossing`]).

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Response,
};
use futures::Future;
use rho_ui_core::{
    redeem,
    server::{
        settings::with_changes,
        wire::{LinkedAnswer, LinkedAsk, LinkedProblem, SettingsFile},
    },
    BridgeAddress, BridgePaste, BridgeRefusal, BridgeRoute, BridgeTarget, BridgeToken, Daemon,
    DaemonError, DaemonId, DaemonTarget, Keychain, KeychainError, LocalNetwork, MachineId,
    PairError, PairingCode, TokenAccount,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{watch, Mutex},
    task::{JoinError, JoinHandle},
    time::{error::Elapsed, timeout},
};

use super::{
    socket,
    state::{Shared, LOOK},
    update::Count,
};
use crate::{
    machines::{hostname, Reach, RemoteMachine},
    settings,
};

/// How long the keychain may take to answer before a page hears that it
/// doesn't: macOS asks on the server's screen whether a new version of
/// rho-ui may use it, and waits for good. As long as connecting may take,
/// which can wait on a person too.
const KEYCHAIN_LIMIT: Duration = rho_ui_core::CONNECT_TIMEOUT;

/// Whether the keychain made a change.
type Kept = Result<(), KeychainError>;

/// Where each linked machine on the list is.
type List = HashMap<MachineId, BridgeAddress>;

/// What a blank settings file says to [`Linked::look`]. An editor may empty
/// the file just before it writes it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Blank {
    /// Nothing yet.
    Passing,
    /// That there are no machines.
    NoMachines,
}

/// The linked machines, as the server reaches them for its pages.
pub(super) struct Linked {
    shared: Arc<Shared>,
    keychain: Keychain,
    /// Held while a code is redeemed and its machine listed, so codes go one
    /// by one, with the key that the last one got while nothing keeps it.
    pairing: Mutex<Option<Unkept>>,
    /// Held while a machine's key and its settings change together. Nothing
    /// waits on another machine meanwhile, so a removal doesn't either.
    changing: Mutex<()>,
    /// Held by each change of a key until the keychain is done with it, even
    /// past [`KEYCHAIN_LIMIT`]: a late one never undoes a newer one.
    turn: Arc<Mutex<()>>,
    /// The list as last read, for the connections to machines no longer on
    /// it to end ([`Self::follow_list`]).
    list: watch::Sender<List>,
}

/// A one-time code to redeem at `address`, for the machine called `name`,
/// wherever the server has it from.
struct OneTime {
    address: BridgeAddress,
    code: PairingCode,
    name: String,
}

/// The key a code got before something failed. The bridge spent the code, so
/// trying it again takes this key.
struct Unkept {
    address: BridgeAddress,
    code: PairingCode,
    key: BridgeToken,
}

/// What a code got: a key that opened a connection.
struct Paired {
    key: BridgeToken,
    /// The daemon it opened, from rho 3.16 on.
    daemon: Option<DaemonId>,
    trusted: Vec<LocalNetwork>,
}

/// Does what the page asks ([`LinkedAsk`]), one of `scripts` meanwhile, but
/// for a connection, which a restart may end.
pub(super) fn open(
    linked: Result<Arc<Linked>, String>,
    upgrade: WebSocketUpgrade,
    scripts: Count,
) -> Response {
    upgrade.on_upgrade(async move |mut socket| {
        let Some(Ok(Message::Text(json))) = socket.recv().await else {
            return;
        };
        let Ok(ask) = serde_json::from_str::<LinkedAsk>(&json) else {
            return;
        };
        let answer = match (linked, ask) {
            (Err(_), _) => Err(LinkedProblem::Unsaved),
            (Ok(linked), LinkedAsk::Open { id }) => return linked.relay(id, socket).await,
            (Ok(linked), ask) => {
                let _running = scripts.one();
                linked.change(ask).await
            }
        };
        tell(&mut socket, &answer).await;
    })
}

/// Sends `answer`, and says whether it went.
async fn tell(socket: &mut WebSocket, answer: &LinkedAnswer) -> bool {
    let json = serde_json::to_string(answer).expect("a LinkedAnswer is plain JSON");
    socket.send(Message::Text(json.into())).await.is_ok()
}

impl Linked {
    pub(super) fn new(shared: Arc<Shared>, keychain: Keychain) -> Self {
        Self {
            shared,
            keychain,
            pairing: Mutex::default(),
            changing: Mutex::default(),
            turn: Arc::default(),
            list: watch::Sender::default(),
        }
    }

    /// Ends the connections to machines that another app removes or moves:
    /// one look at the settings file for all of them, as often as a page's
    /// connection looks at it, and none while there is no connection.
    /// A page's own removals end them at once ([`Self::write`]).
    pub(super) async fn follow_list(self: Arc<Self>) {
        let mut look = tokio::time::interval(LOOK);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut blank = Blank::Passing;
        loop {
            look.tick().await;
            if self.list.receiver_count() > 0 {
                blank = self.look(blank);
            }
        }
    }

    /// Reads the list again for the connections that follow it, with a blank
    /// settings file taken as `blank`, and returns how the next look takes
    /// one: as real if this one was blank too. A file that can't be read
    /// changes nothing.
    fn look(&self, blank: Blank) -> Blank {
        let mut next = Blank::Passing;
        // Read under the list's lock, so an older one never replaces it.
        self.list.send_if_modified(|list| {
            let Ok(text) = self.text() else {
                return false;
            };
            if text.trim().is_empty() {
                next = Blank::NoMachines;
                if blank == Blank::Passing {
                    return false;
                }
            }
            let machines = settings::machines(&text).into_iter();
            let now: List = machines
                .filter_map(|machine| match machine.reach {
                    Reach::Bridge { address, .. } => Some((machine.id, address)),
                    Reach::Ssh { .. } => None,
                })
                .collect();
            let changed = *list != now;
            *list = now;
            changed
        });
        next
    }

    /// The settings file's text, or why it can't be read.
    fn text(&self) -> Result<String, String> {
        let path = self.shared.settings().ok_or("there is no config folder")?;
        match settings::read(path) {
            SettingsFile::Text { text } => Ok(text),
            SettingsFile::Missing => Ok(String::new()),
            SettingsFile::Unreadable { why } => Err(why),
        }
    }

    fn machines(&self) -> Result<Vec<RemoteMachine>, LinkedProblem> {
        Ok(settings::machines(&self.text().map_err(unsaved)?))
    }

    /// The linked machine `id`, with where it is.
    fn machine(&self, id: &MachineId) -> Result<(BridgeAddress, Vec<LocalNetwork>), LinkedProblem> {
        let mut machines = self.machines()?.into_iter();
        machines
            .find(|machine| machine.id == *id)
            .and_then(|machine| match machine.reach {
                Reach::Bridge { address, trusted } => Some((address, trusted)),
                Reach::Ssh { .. } => None,
            })
            .ok_or(LinkedProblem::Unlisted)
    }

    /// Relays a connection to machine `id`'s daemon over `socket`, until
    /// either side closes, it stalls, or the machine leaves the list.
    async fn relay(&self, id: MachineId, mut socket: WebSocket) {
        let opened = self.connect(&id).await;
        let answer = opened.as_ref().map(|_| id).map_err(Clone::clone);
        if !tell(&mut socket, &answer).await {
            return;
        }
        let Ok((stream, over)) = opened else {
            return;
        };
        tokio::select! {
            () = socket::relay(socket, stream) => {}
            () = over => {}
        }
    }

    /// Opens a connection to machine `id`'s daemon. The second resolves once
    /// it is over though neither side closed it.
    async fn connect(
        &self,
        id: &MachineId,
    ) -> Result<
        (
            impl AsyncRead + AsyncWrite + Send + 'static,
            impl Future<Output = ()> + Send + 'static,
        ),
        LinkedProblem,
    > {
        // Before the list is read: a removal from then on ends it.
        let mut list = self.list.subscribe();
        self.look(Blank::Passing);
        let (address, trusted) = self.machine(id)?;
        let account = id.token_account(&address);
        let key = self
            .keychain(move |keychain| keychain.read_token(&account))
            .await?
            .ok_or(LinkedProblem::Refused(BridgeRefusal::NoToken))?;
        // As kept by `keep`, or by the desktop app, which checks it too.
        let key = key.parse().map_err(|_| BridgeRefusal::Token);
        let key = key.map_err(LinkedProblem::Refused)?;
        let route = BridgeRoute::new(address.clone()).trusting(trusted);
        let target = BridgeTarget::with_token(route, key);
        let (stream, stalled) = target.open_relay().await.map_err(problem)?;
        let id = id.clone();
        let over = async move {
            tokio::select! {
                () = stalled => {}
                _ = list.wait_for(|list| list.get(&id) != Some(&address)) => {}
            }
        };
        Ok((stream, over))
    }

    async fn change(self: &Arc<Self>, ask: LinkedAsk) -> LinkedAnswer {
        match ask {
            LinkedAsk::Open { .. } => unreachable!("`open` relays it"),
            LinkedAsk::Add { pairing, trust } => self.add(OneTime::read(&pairing)?, trust).await,
            LinkedAsk::Renew { id, pairing, trust } => {
                self.renew(id, OneTime::read(&pairing)?, trust).await
            }
            LinkedAsk::Trust { id, network } => self.trust(id, network).await,
            LinkedAsk::Remove { id } => self.remove(id).await,
        }
    }

    /// Adds the machine `code` is for. Its key is kept before it is listed,
    /// as nothing asks for the key of a machine not on the list.
    async fn add(self: &Arc<Self>, code: OneTime, trust: Option<LocalNetwork>) -> LinkedAnswer {
        let mut unkept = self.pairing.lock().await;
        let listed = |machines: &[RemoteMachine]| {
            let address = code.address.as_str();
            machines.iter().any(|m| m.reach.address() == address)
        };
        let machines = self.machines()?;
        if listed(&machines) {
            return Err(LinkedProblem::Duplicate);
        }
        let Paired {
            key,
            daemon,
            trusted,
        } = self.pair(&code, Vec::new(), trust, &mut unkept).await?;
        let _changing = self.changing.lock().await;
        // Another app may have added one by now.
        let machines = self.machines()?;
        let taken = |id: &str| machines.iter().any(|machine| machine.id.as_str() == id);
        let known = self.shared.known_daemons();
        let known = known.iter().any(|(machine, known)| {
            Some(known) == daemon.as_ref() && (machine.is_local() || taken(machine.as_str()))
        });
        if known {
            *unkept = None;
            return Err(LinkedProblem::Duplicate);
        }
        let id = match &daemon {
            Some(daemon) if !taken(daemon.as_str()) => MachineId::remote(daemon.as_str()),
            Some(_) => {
                *unkept = None;
                return Err(LinkedProblem::Duplicate);
            }
            None if code.name.is_empty() => MachineId::new_remote(&code.address.host(), taken),
            None => MachineId::new_remote(&code.name, taken),
        };
        // One of a machine that had this ID before may be left.
        self.forget(id.token_account(&code.address)).await?;
        self.keep(&id, &code.address, key).await?;
        let machine = RemoteMachine {
            label: code.name.clone(),
            ..RemoteMachine::bridge(id.clone(), code.address.clone(), trusted)
        };
        let mut added = false;
        let written = self.write(|file| {
            let there = settings::machines(file);
            let taken = listed(&there) || there.iter().any(|m| m.id == machine.id);
            added = !taken;
            added.then(|| (String::new(), settings::lines(&machine)))
        });
        if written.is_ok() {
            *unkept = None;
            if added {
                return Ok(id);
            }
        }
        self.discard_unlisted(&id, &code.address).await;
        written.and(Err(LinkedProblem::Duplicate))
    }

    /// Takes a new key for machine `id`, and its address, from `code`, if the
    /// same daemon answers there. It takes both or neither.
    async fn renew(
        self: &Arc<Self>,
        id: MachineId,
        code: OneTime,
        trust: Option<LocalNetwork>,
    ) -> LinkedAnswer {
        let mut unkept = self.pairing.lock().await;
        let (address, mut trusted) = self.machine(&id)?;
        // As the desktop app forgets them: another host is on another way.
        if address.host() != code.address.host() {
            trusted.clear();
        }
        let machines = self.machines()?;
        let there = |m: &RemoteMachine| m.reach.address() == code.address.as_str();
        if machines.iter().any(|m| m.id != id && there(m)) {
            return Err(LinkedProblem::Duplicate);
        }
        // macOS may ask on its screen about this key alone, which it does as
        // it is replaced too: before the code is spent.
        let account = id.token_account(&address);
        self.keychain(move |keychain| keychain.read_token(&account))
            .await?;
        let paired = self.pair(&code, trusted, trust, &mut unkept).await?;
        let known = self.shared.known_daemons();
        let known = known.into_iter().find(|(machine, _)| *machine == id);
        let known = known
            .map(|(_, daemon)| daemon)
            .or_else(|| DaemonId::new(id.as_str()).ok());
        if known.is_some() && known != paired.daemon {
            *unkept = None;
            return Err(LinkedProblem::OtherMachine);
        }
        let _changing = self.changing.lock().await;
        let (address, _) = self.machine(&id)?;
        let account = id.token_account(&address);
        let settling = self.change_key(move |keychain| keychain.settle_token(&account));
        answered(timeout(KEYCHAIN_LIMIT, settling).await)?;
        self.keep(&id, &code.address, paired.key).await?;
        // The switch: the address says which key is the machine's.
        let mut was = None;
        let moved = self.reach(&id, |machine| {
            was = machine.bridge_address().cloned();
            machine.set_address(code.address.clone());
            cross(machine, &paired.trusted);
            true
        });
        let (Ok(true), Some(was)) = (&moved, was) else {
            self.discard_unlisted(&id, &code.address).await;
            return moved.and(Err(LinkedProblem::Unlisted));
        };
        *unkept = None;
        self.discard_unlisted(&id, &was).await;
        Ok(id)
    }

    /// The person trusts `network` for machine `id`.
    async fn trust(&self, id: MachineId, network: LocalNetwork) -> LinkedAnswer {
        let (address, trusted) = self.machine(&id)?;
        let trusted = crossing(&address, trusted, Some(network)).await?;
        // Not of the place it moved to meanwhile.
        let there = self.reach(&id, |machine| {
            let there = machine.reach.address() == address.as_str();
            if there {
                cross(machine, &trusted);
            }
            there
        })?;
        there.then_some(id).ok_or(LinkedProblem::Offline)
    }

    /// Forgets machine `id`: its key first, so that none stays behind a
    /// machine that is gone, then its settings, which ends its connections.
    async fn remove(&self, id: MachineId) -> LinkedAnswer {
        let _changing = self.changing.lock().await;
        let address = match self.machine(&id) {
            Ok((address, _)) => address,
            Err(LinkedProblem::Unlisted) => return Ok(id),
            Err(why) => return Err(why),
        };
        match self.forget(id.token_account(&address)).await {
            Ok(()) => {}
            // Nothing to forget it from, unless the keychain is only away.
            Err(LinkedProblem::Refused(BridgeRefusal::Keychain(KeychainError::Missing))) => {
                super::say(format!(
                    "no keychain, so one that is away may still hold {id}'s key"
                ));
            }
            Err(why) => return Err(why),
        }
        let mut there = None;
        self.write(|file| {
            let linked = |m: &RemoteMachine| m.id == id && matches!(m.reach, Reach::Bridge { .. });
            let machine = settings::machines(file).into_iter().find(linked)?;
            there = machine.bridge_address().cloned();
            Some((settings::lines(&machine), String::new()))
        })?;
        // Another app moved it meanwhile, with a key for there.
        if let Some(there) = there.filter(|there| *there != address) {
            self.discard_unlisted(&id, &there).await;
        }
        Ok(id)
    }

    /// Redeems `code`, unless `unkept` holds the key it got, and connects
    /// with that key. Nothing is redeemed before the keychain is known to
    /// keep keys, nor unless `ws://` may go there.
    async fn pair(
        &self,
        code: &OneTime,
        trusted: Vec<LocalNetwork>,
        trust: Option<LocalNetwork>,
        unkept: &mut Option<Unkept>,
    ) -> Result<Paired, LinkedProblem> {
        let trusted = crossing(&code.address, trusted, trust).await?;
        // In turn too: a change of a key that is stuck would hold up this one.
        answered(timeout(KEYCHAIN_LIMIT, self.change_key(Keychain::check)).await)?;
        let route = BridgeRoute::new(code.address.clone()).trusting(trusted.clone());
        let held = unkept
            .take()
            .filter(|held| held.address == code.address && held.code == code.code);
        let key = if let Some(held) = held {
            held.key
        } else {
            let client = self.shared.client_id().map_err(unsaved)?;
            redeem(route.clone(), code.code.clone(), hostname(), client)
                .await
                .map_err(unpaired)?
        };
        *unkept = Some(Unkept {
            address: code.address.clone(),
            code: code.code.clone(),
            key: key.clone(),
        });
        let target = BridgeTarget::with_token(route, key.clone());
        let (daemon, _events) = Daemon::connect(DaemonTarget::Bridge(target))
            .await
            .map_err(problem)?;
        let identity = daemon.info().identity().map(|identity| identity.id.clone());
        daemon.close();
        Ok(Paired {
            key,
            daemon: identity,
            trusted,
        })
    }

    /// Keeps `key` for machine `id` at `address`, where the settings may then
    /// say it is. If the keychain does so only past [`KEYCHAIN_LIMIT`], the
    /// key goes again unless they do.
    async fn keep(
        self: &Arc<Self>,
        id: &MachineId,
        address: &BridgeAddress,
        key: BridgeToken,
    ) -> Result<(), LinkedProblem> {
        let account = id.token_account(address);
        let mut keeping =
            self.change_key(move |keychain| keychain.keep_token(&account, key.secret()));
        let kept = timeout(KEYCHAIN_LIMIT, &mut keeping).await;
        if kept.is_err() {
            let late = Arc::clone(self).keep_late(id.clone(), address.clone(), keeping);
            tokio::spawn(late);
        }
        answered(kept)
    }

    /// Once `keeping` machine `id`'s key for `address` ends, and no change
    /// that may be about to list it there is under way, forgets the key
    /// unless it is.
    async fn keep_late(
        self: Arc<Self>,
        id: MachineId,
        address: BridgeAddress,
        keeping: JoinHandle<Kept>,
    ) {
        let _ = keeping.await;
        let _changing = self.changing.lock().await;
        self.discard_unlisted(&id, &address).await;
    }

    /// Forgets the key kept for machine `id` at `address`, unless the
    /// settings say that it is there, or can't be read. If the keychain
    /// can't, the server's terminal says so: nothing uses that key.
    async fn discard_unlisted(&self, id: &MachineId, address: &BridgeAddress) {
        let listed = match self.machine(id) {
            Ok((there, _)) => there == *address,
            Err(why) => why != LinkedProblem::Unlisted,
        };
        if listed {
            return;
        }
        let account = id.token_account(address);
        let forgetting = self.change_key(move |keychain| keychain.discard_token(&account));
        let forgotten = match timeout(KEYCHAIN_LIMIT, forgetting).await {
            Ok(Ok(Err(why))) => why.to_string(),
            Ok(Ok(Ok(()))) => return,
            Ok(Err(_)) | Err(_) => "no answer".to_owned(),
        };
        super::say(format!(
            "couldn't remove the key {id} had for {address} from the keychain: {forgotten}"
        ));
    }

    /// Forgets every key kept as `account`.
    async fn forget(&self, account: TokenAccount) -> Result<(), LinkedProblem> {
        // Says so if it is locked, where `forget_token` would wait. macOS may
        // ask about this key alone, so other machines' don't wait for that.
        let read = account.clone();
        self.keychain(move |keychain| keychain.read_token(&read))
            .await?;
        let forgetting = self.change_key(move |keychain| keychain.forget_token(&account));
        answered(timeout(KEYCHAIN_LIMIT, forgetting).await)
    }

    /// As [`Self::call`], for a `change` of a machine's key, once those
    /// before it ended.
    fn change_key(
        &self,
        change: impl FnOnce(&Keychain) -> Kept + Send + 'static,
    ) -> JoinHandle<Kept> {
        let turn = Arc::clone(&self.turn);
        self.call(move |keychain| {
            let _turn = turn.blocking_lock();
            change(keychain)
        })
    }

    /// Runs `call` on the keychain, and waits [`KEYCHAIN_LIMIT`] for it.
    async fn keychain<T: Send + 'static>(
        &self,
        call: impl FnOnce(&Keychain) -> Result<T, KeychainError> + Send + 'static,
    ) -> Result<T, LinkedProblem> {
        answered(timeout(KEYCHAIN_LIMIT, self.call(call)).await)
    }

    /// Runs `call` on the keychain, off the runtime's workers.
    fn call<T: Send + 'static>(
        &self,
        call: impl FnOnce(&Keychain) -> Result<T, KeychainError> + Send + 'static,
    ) -> JoinHandle<Result<T, KeychainError>> {
        let keychain = self.keychain.clone();
        tokio::task::spawn_blocking(move || call(&keychain))
    }

    /// Has `change` say anew how machine `id` is reached, unless it returns
    /// `false`. Returns whether it did.
    fn reach(
        &self,
        id: &MachineId,
        change: impl FnOnce(&mut RemoteMachine) -> bool,
    ) -> Result<bool, LinkedProblem> {
        let mut changed = false;
        self.write(|file| {
            let linked = |m: &RemoteMachine| m.id == *id && matches!(m.reach, Reach::Bridge { .. });
            let was = settings::machines(file).into_iter().find(linked)?;
            let mut now = was.clone();
            changed = change(&mut now);
            changed.then(|| (settings::lines(&was), settings::lines(&now)))
        })?;
        Ok(changed)
    }

    /// Writes to the settings file what `change` makes of it: the lines of
    /// one machine before and after, if any change. The connections to a
    /// machine that this removes or moves end.
    fn write(
        &self,
        change: impl FnOnce(&str) -> Option<(String, String)>,
    ) -> Result<(), LinkedProblem> {
        let path = self.shared.settings().ok_or(LinkedProblem::Unsaved)?;
        settings::change(path, |file| match change(file) {
            Some((was, now)) => with_changes(file, &was, &now),
            None => file.to_owned(),
        })
        .map_err(unsaved)?;
        self.look(Blank::NoMachines);
        Ok(())
    }
}

impl OneTime {
    /// The one-time code a person pasted. A string that holds a key itself
    /// is none: it isn't for a page.
    fn read(pairing: &str) -> Result<Self, LinkedProblem> {
        match BridgePaste::read_device(pairing) {
            Ok(BridgePaste::Code {
                address,
                code,
                name,
            }) => Ok(Self {
                address,
                code,
                name,
            }),
            _ => Err(LinkedProblem::NotACode),
        }
    }
}

/// What a keychain call that had [`KEYCHAIN_LIMIT`] came to.
fn answered<T>(
    called: Result<Result<Result<T, KeychainError>, JoinError>, Elapsed>,
) -> Result<T, LinkedProblem> {
    let answer = match called {
        Ok(Ok(answer)) => answer,
        Ok(Err(_)) => Err(KeychainError::Failed("it stopped".to_owned())),
        Err(_) => Err(KeychainError::Failed(format!(
            "no answer within {} s. It may be asking on its screen",
            KEYCHAIN_LIMIT.as_secs()
        ))),
    };
    answer.map_err(|why| LinkedProblem::Refused(why.into()))
}

/// Lets `ws://` to `machine` cross `networks` too.
fn cross(machine: &mut RemoteMachine, networks: &[LocalNetwork]) {
    if let Reach::Bridge { trusted, .. } = &mut machine.reach {
        for network in networks {
            if !trusted.contains(network) {
                trusted.push(network.clone());
            }
        }
    }
}

/// The networks `ws://` to `address` may cross: `trusted`, and `approved` if
/// that is the one this computer finds it would cross now.
async fn crossing(
    address: &BridgeAddress,
    trusted: Vec<LocalNetwork>,
    approved: Option<LocalNetwork>,
) -> Result<Vec<LocalNetwork>, LinkedProblem> {
    let route = BridgeRoute::new(address.clone()).trusting(trusted.clone());
    approve(route.check().await, trusted, approved.as_ref())
}

/// [`crossing`], once `checked` says what is in the way.
fn approve(
    checked: Result<(), DaemonError>,
    mut trusted: Vec<LocalNetwork>,
    approved: Option<&LocalNetwork>,
) -> Result<Vec<LocalNetwork>, LinkedProblem> {
    match checked {
        Ok(()) => Ok(trusted),
        Err(DaemonError::Bridge(BridgeRefusal::Untrusted {
            network: Some(network),
            ..
        })) if approved == Some(&network) => {
            trusted.push(network);
            Ok(trusted)
        }
        Err(why) => Err(problem(why)),
    }
}

/// `error` for a page, without the words of the other side, which may quote
/// the key it was sent.
fn problem(error: DaemonError) -> LinkedProblem {
    match error {
        DaemonError::Bridge(refusal) => LinkedProblem::Refused(refusal),
        DaemonError::Offline(_) => LinkedProblem::Offline,
        _ => LinkedProblem::Failed,
    }
}

/// As [`problem`], for a code's redeem.
fn unpaired(error: PairError) -> LinkedProblem {
    match error {
        PairError::Expired => LinkedProblem::Expired,
        PairError::Unknown => LinkedProblem::Used,
        PairError::TooOld => LinkedProblem::TooOld,
        PairError::Refused(refusal) => LinkedProblem::Refused(refusal),
        PairError::Failed(error) => problem(error),
    }
}

/// Says on the server's terminal `why` it couldn't write its own files.
fn unsaved(why: String) -> LinkedProblem {
    super::say(why);
    LinkedProblem::Unsaved
}

#[cfg(test)]
#[path = "linked_tests.rs"]
mod tests;
