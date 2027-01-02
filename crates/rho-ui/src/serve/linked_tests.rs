//! `wire::LINKED` as a page uses it: a server in this process with a
//! keychain in memory, and fake bridges to fake daemons.

use std::{
    io::{Read as _, Write as _},
    net::{Shutdown, TcpListener, TcpStream},
    sync::atomic::{AtomicBool, Ordering},
};

use futures::{executor::block_on, StreamExt as _};
use rho_ui_core::{
    fake_bridge::{self, FakeBridge},
    fake_daemon::{FakeDaemon, FakeUpdate, MeshMethods, Script},
    server::{LinkedError, SharedNews},
    DaemonEvents, DaemonUpdate, LinkedTarget, ServerTarget,
};

use super::{super::in_process::InProcess, *};
use crate::key_watch::KeyWatch;

/// The key a machine's bridge takes without a code.
const KEY: &str = "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The longest a test waits for what should come.
const WAIT: Duration = Duration::from_secs(10);

/// A machine's fake daemon behind its bridge.
struct Machine {
    bridge: FakeBridge,
    daemon: FakeDaemon,
}

impl Machine {
    fn start() -> Self {
        // It names itself, as rho does from 3.16 on.
        let daemon = FakeDaemon::start(Script {
            mesh: MeshMethods::Served,
            ..Script::default()
        });
        Self {
            bridge: FakeBridge::set_up(&daemon, KEY),
            daemon,
        }
    }

    fn code(&self, name: &str) -> String {
        code(&self.bridge, name)
    }
}

fn code(bridge: &FakeBridge, name: &str) -> String {
    bridge.pairing_code(bridge.address().as_str(), name)
}

fn add(pairing: String) -> LinkedAsk {
    LinkedAsk::Add {
        pairing,
        trust: None,
    }
}

fn remove(id: &MachineId) -> LinkedAsk {
    LinkedAsk::Remove {
        id: id.clone(),
        told: KeyThere::Gone,
    }
}

fn renew(id: &MachineId, pairing: String) -> LinkedAsk {
    LinkedAsk::Renew {
        id: id.clone(),
        pairing,
        trust: None,
    }
}

/// Has `server` do `ask`, and returns the machine it was about.
fn ask(server: &InProcess, ask: LinkedAsk) -> Result<MachineId, LinkedProblem> {
    answer(server, ask).map(|done| done.id)
}

fn answer(server: &InProcess, ask: LinkedAsk) -> LinkedAnswer {
    let answer = match block_on(server.target.ask_linked(ask)) {
        Ok(done) => Ok(Ok(done)),
        Err(LinkedError::Problem(problem)) => Ok(Err(problem)),
        Err(LinkedError::Server(error)) => Err(error),
    };
    answer.expect("the server answers")
}

/// Machine `id` as `page` reaches it, which says nothing of where it is.
fn linked(page: &ServerTarget, id: &MachineId) -> LinkedTarget {
    let nowhere = BridgeAddress::parse("ws://127.0.0.1:1").expect("an address");
    page.linked(id.clone(), (nowhere, Vec::new()))
}

/// Connects to machine `id` as a page does.
fn connect(server: &InProcess, id: &MachineId) -> Result<(Daemon, DaemonEvents), DaemonError> {
    let target = linked(&server.target, id);
    block_on(Daemon::connect(DaemonTarget::Linked(target)))
}

fn key(server: &InProcess, id: &MachineId) -> Option<String> {
    let listed = settings::machines(&server.text()).into_iter();
    let account = listed
        .filter(|m| m.id == *id)
        .find_map(|m| m.token_account())?;
    let kept = server.keychain.token(&account);
    kept.expect("a memory keychain")
}

/// Carries what `near` sends to the bridge at `bridge`, and back.
fn carry(near: TcpStream, bridge: &BridgeAddress) {
    let far = TcpStream::connect(bridge.authority()).expect("the bridge");
    let streams = |stream: &TcpStream| stream.try_clone().expect("a stream");
    for (mut from, mut to) in [(streams(&near), streams(&far)), (far, near)] {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut from, &mut to);
            let _ = to.shutdown(Shutdown::Write);
        });
    }
}

fn wait_closed(mut events: DaemonEvents) {
    block_on(async { while events.recv().await.is_some() {} });
}

/// A code adds the machine and connects to it, with a key that only the
/// keychain has: not the settings, which every page gets. Removing the
/// machine ends its connections and forgets the key.
#[test]
fn a_machine_added_by_a_code_connects_until_it_is_removed() {
    let (server, devbox) = (InProcess::start(), Machine::start());
    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let kept = key(&server, &id).expect("the keychain has its key");
    assert_ne!(kept, KEY, "a key of this computer's own");
    let text = server.text();
    assert!(
        text.contains(&format!("machine.{id}.label = devbox")),
        "{text}"
    );
    assert!(!text.contains(&kept), "{text}");
    let (_daemon, events) = connect(&server, &id).expect("the page connects");
    let mut other_page = block_on(server.target.open_state()).expect("the state loads");

    let removed = answer(&server, remove(&id));
    assert_eq!(removed, Ok(done(id.clone())));
    let left = devbox.bridge.devices();
    assert_eq!(left, [fake_bridge::DEVICE], "its key is ended there");
    wait_closed(events);
    let account = id.token_account(&devbox.bridge.address());
    assert_eq!(server.keychain.token(&account), Ok(None));
    // The last machine leaves an empty file, which the pages hear of too.
    assert_eq!(server.text(), settings::EMPTY);
    let empty = |news: &SharedNews| matches!(news, SharedNews::Settings { text, .. } if text == settings::EMPTY);
    block_on(async { while !other_page.news.next().await.as_ref().is_some_and(empty) {} });
    assert!(connect(&server, &id).is_err());
    let again = ask(&server, remove(&id));
    assert_eq!(again, Ok(id), "gone already, as another page removed it");
}

/// A key that can't be ended, as the machine is away or another app may
/// hold it too, holds up no removal, and the page hears that it stays.
#[test]
fn a_removal_goes_on_where_the_key_stays() {
    let (server, shared, away) = (InProcess::start(), Machine::start(), Machine::start());
    let first = ask(&server, add(shared.code("shared"))).expect("the code adds it");
    let account = first.token_account(&shared.bridge.address());
    let whole = server.keychain.in_another_process();
    whole.keep_token(&account, KEY).expect("a memory keychain");
    let second = ask(&server, add(away.code("away"))).expect("the code adds it");
    let devices = shared.bridge.devices();
    drop(away);
    for id in [first, second] {
        let removed = LinkedDone {
            id: id.clone(),
            old_key: KeyThere::Stays,
        };
        assert_eq!(answer(&server, remove(&id)), Ok(removed));
        assert_eq!(key(&server, &id), None);
    }
    assert_eq!(server.text(), settings::EMPTY);
    assert_eq!(shared.bridge.devices(), devices);
}

/// A page updates Rho on a linked machine through its daemon, as the
/// desktop app does over the bridge.
#[test]
fn a_page_updates_rho_on_a_linked_machine() {
    let (server, devbox) = (InProcess::start(), Machine::start());
    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let answer = FakeUpdate::installs("10.0.0", &["Compiling"]);
    devbox.daemon.answer_updates(answer);
    let (progress, _said) = futures::channel::mpsc::unbounded();
    let target = linked(&server.target, &id);
    let update = block_on(rho_ui_core::update_through_bridge(target, None, progress));
    assert!(
        matches!(&update, Ok(DaemonUpdate::Installed { to, .. }) if to == "10.0.0"),
        "{update:?}"
    );
    assert_eq!(devbox.daemon.updates(), 1);
}

/// Another app on the server's computer removes a machine by writing the
/// settings file. That ends the connections to it, and to no other.
#[test]
fn a_removal_by_another_app_ends_the_connections() {
    let server = InProcess::start();
    let (one, two) = (Machine::start(), Machine::start());
    let first = ask(&server, add(one.code("one"))).expect("the code adds it");
    let second = ask(&server, add(two.code("two"))).expect("the code adds it");
    let (_gone, events) = connect(&server, &first).expect("the page connects");
    let (stays, _events) = connect(&server, &second).expect("the page connects");

    settings::change(&server.settings, |text| {
        let kept = text.lines().filter(|line| !line.contains(first.as_str()));
        kept.flat_map(|line| [line, "\n"]).collect()
    })
    .expect("the file is written");
    wait_closed(events);
    block_on(stays.list_sessions()).expect("the other goes on");
}

/// A keychain that can't keep a key says so before the code is spent, and
/// the same code works once it can. A key that was got but opened nothing is
/// kept for the next try, as its code is spent.
#[test]
fn a_code_is_spent_once_and_only_if_its_key_can_be_kept() {
    let server = InProcess::start();
    let daemon = FakeDaemon::start(Script::default());
    let folder = tempfile::tempdir().expect("a folder");
    // Its daemon isn't there until the link leads to it.
    let socket = folder.path().join("rho.sock");
    let bridge = FakeBridge::start(&socket, KEY);
    let pairing = code(&bridge, "devbox");

    server.keychain.fail_with(Some(KeychainError::Locked));
    let locked = LinkedProblem::Refused(BridgeRefusal::Keychain(KeychainError::Locked));
    assert_eq!(ask(&server, add(pairing.clone())), Err(locked));
    assert_eq!(bridge.paired().len(), 0, "the code isn't spent");

    server.keychain.fail_with(None);
    let failed = ask(&server, add(pairing.clone()));
    assert!(
        matches!(failed, Err(LinkedProblem::Offline | LinkedProblem::Failed)),
        "{failed:?}"
    );
    assert_eq!(server.text(), "");
    std::os::unix::fs::symlink(daemon.socket(), &socket).expect("a link to the daemon");
    let id = ask(&server, add(pairing)).expect("trying again adds it");
    assert_eq!(bridge.paired().len(), 1, "one key for one code");
    connect(&server, &id).expect("the page connects");
}

/// Settings that can't be read are no empty list: nothing is spent on them,
/// and a removal says that it didn't happen.
#[test]
fn unreadable_settings_change_nothing() {
    let (server, devbox) = (InProcess::start(), Machine::start());
    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let (listed, kept) = (server.text(), key(&server, &id));
    let aside = server.settings.with_extension("aside");
    std::fs::rename(&server.settings, &aside).expect("the file moves");
    std::fs::create_dir(&server.settings).expect("a folder in its place");

    let unsaved = Err(LinkedProblem::Unsaved);
    assert_eq!(ask(&server, remove(&id)), unsaved);
    assert_eq!(ask(&server, add(devbox.code("other"))), unsaved);
    assert_eq!(devbox.bridge.paired().len(), 1, "no second code is spent");

    std::fs::remove_dir(&server.settings).expect("the folder goes");
    std::fs::rename(&aside, &server.settings).expect("the file is back");
    assert_eq!((server.text(), key(&server, &id)), (listed, kept));
    connect(&server, &id).expect("the page connects");
}

/// A page names a machine by its ID, and only a one-time code brings an
/// address: not a string with a key in it, nor a network of its own
/// choosing.
#[test]
fn a_page_says_neither_where_a_machine_is_nor_what_opens_it() {
    let (server, devbox) = (InProcess::start(), Machine::start());
    let at = devbox.bridge.address();
    let ssh = "machine.workstation.ssh = workstation\n";
    std::fs::write(&server.settings, ssh).expect("settings");
    for id in ["workstation", at.as_str(), "nobody"] {
        let open = LinkedAsk::Open {
            id: MachineId::remote(id),
        };
        assert_eq!(ask(&server, open), Err(LinkedProblem::Unlisted), "{id}");
    }
    let whole = FakeBridge::pairing(at.as_str(), KEY, "devbox");
    for pairing in [whole, KEY.to_owned(), at.to_string()] {
        assert_eq!(ask(&server, add(pairing)), Err(LinkedProblem::NotACode));
    }
    assert_eq!(server.text(), ssh);

    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let listed = server.text();
    let network = LocalNetwork::parse("10.0.0.0/8").expect("a network");
    assert_eq!(
        ask(
            &server,
            LinkedAsk::Trust {
                id: id.clone(),
                network
            }
        ),
        Ok(id)
    );
    assert_eq!(
        server.text(),
        listed,
        "its connection crosses no such network"
    );
}

/// The network a person trusts counts only if it is the one the server
/// would cross now.
#[test]
fn only_the_network_in_the_way_is_trusted() {
    let network = |text| LocalNetwork::parse(text).expect("a network");
    let (home, other) = (network("192.168.1.0/24"), network("10.0.0.0/8"));
    let refusal = || {
        Err(DaemonError::Bridge(BridgeRefusal::Untrusted {
            host: "192.168.1.5".to_owned(),
            network: Some(network("192.168.1.0/24")),
        }))
    };
    let trusted = approve(refusal(), vec![other.clone()], Some(&home));
    assert_eq!(trusted, Ok(vec![other.clone(), home]));
    for approved in [None, Some(&other)] {
        let refused = approve(refusal(), Vec::new(), approved);
        assert!(matches!(
            refused,
            Err(LinkedProblem::Refused(BridgeRefusal::Untrusted { .. }))
        ));
    }
}

/// A machine is on the list once, whatever its address. A code for it leaves
/// it as it was, and no key behind there but the one that works.
#[test]
fn a_code_for_a_listed_machine_adds_nothing() {
    let (server, devbox) = (InProcess::start(), Machine::start());
    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let (listed, kept) = (server.text(), key(&server, &id));
    let devices = devbox.bridge.devices();
    let duplicate = Err(LinkedProblem::Duplicate(KeyThere::Gone));
    assert_eq!(ask(&server, add(devbox.code("devbox"))), duplicate);
    assert_eq!(devbox.bridge.paired().len(), 1, "found before it is spent");

    let way = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let elsewhere = format!("ws://{}/ws", way.local_addr().expect("its address"));
    let at = devbox.bridge.address();
    std::thread::spawn(move || {
        for near in way.incoming() {
            carry(near.expect("a connection"), &at);
        }
    });
    let pairing = devbox.bridge.pairing_code(&elsewhere, "devbox");
    assert_eq!(ask(&server, add(pairing)), duplicate);
    assert_eq!(devbox.bridge.paired().len(), 2, "found by what answers");
    assert_eq!(devbox.bridge.devices(), devices);
    assert_eq!((server.text(), key(&server, &id)), (listed, kept));
    connect(&server, &id).expect("the page connects");
}

/// A new code renews a machine's key, and moves it to the code's address,
/// but only if the same machine answers there. The key without a use, the
/// old one or another machine's, is ended.
#[test]
fn a_new_code_renews_only_its_own_machine() {
    let server = InProcess::start();
    let (devbox, other) = (Machine::start(), Machine::start());
    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let (listed, kept) = (server.text(), key(&server, &id));
    let refused = ask(&server, renew(&id, other.code("other")));
    assert_eq!(refused, Err(LinkedProblem::OtherMachine(KeyThere::Gone)));
    assert_eq!(other.bridge.devices(), [fake_bridge::DEVICE]);
    assert_eq!((server.text(), key(&server, &id)), (listed, kept.clone()));

    let renewed = answer(&server, renew(&id, devbox.code("devbox")));
    assert_eq!(renewed, Ok(done(id.clone())));
    assert_ne!(key(&server, &id), kept);
    assert_eq!(devbox.bridge.paired().len(), 2);
    assert_eq!(devbox.bridge.devices().len(), 2, "the new key and setup's");
    connect(&server, &id).expect("the new key opens it");

    let moved = FakeBridge::set_up(&devbox.daemon, KEY);
    // As the desktop app keeps one pasted whole.
    let account = id.token_account(&devbox.bridge.address());
    let old = server
        .keychain
        .in_another_process()
        .keep_token(&account, KEY);
    old.expect("a memory keychain");
    let renewed = answer(&server, renew(&id, code(&moved, "devbox")));
    let stays = LinkedDone {
        id: id.clone(),
        old_key: KeyThere::Stays,
    };
    assert_eq!(renewed, Ok(stays), "it may be another app's");
    let (text, address) = (server.text(), moved.address());
    assert!(
        text.contains(&format!("machine.{id}.bridge = {address}\n")),
        "{text}"
    );
    assert_ne!(key(&server, &id), kept);
    connect(&server, &id).expect("the page connects there");
}

/// Two servers of one user add different machines at once, both of which have
/// a Rho too old to say which machine it is, so they get the same ID. The one
/// that is listed has its own key, and the other's goes.
#[test]
fn machines_added_at_once_never_share_a_key() {
    let old = [(); 2].map(|()| FakeDaemon::start(Script::default()));
    let bridges = [0, 1].map(|n| Arc::new(FakeBridge::start(old[n].socket(), KEY)));
    let one = InProcess::start();
    let two = one.beside();

    // The second adds its machine just before the first keeps its key.
    let (paired, page) = (Arc::clone(&bridges[0]), two.target);
    let pairing = code(&bridges[1], "devbox");
    let began = AtomicBool::new(false);
    one.keychain.watch(move |_| {
        if !paired.paired().is_empty() && !began.swap(true, Ordering::Relaxed) {
            let added = block_on(page.ask_linked(add(pairing.clone())));
            assert_eq!(added.ok(), Some(done(MachineId::remote("devbox"))));
        }
        Ok(())
    });
    let first = ask(&one, add(code(&bridges[0], "devbox")));
    let duplicate = LinkedProblem::Duplicate(KeyThere::Stays);
    assert_eq!(first, Err(duplicate), "that Rho can't say whose the key is");

    let watch = KeyWatch::start(&one.settings, &one.keychain, &bridges.each_ref(), None);
    watch.assert_each_address_had_its_token();
    let unused = MachineId::remote("devbox").token_account(&bridges[0].address());
    assert_eq!(one.keychain.token(&unused), Ok(None), "it goes");
}

/// A new key that the keychain doesn't keep moves the machine nowhere: it
/// goes on with the key and the address it had, and the same code works once
/// the keychain does.
#[test]
fn a_renewal_that_keeps_no_key_moves_nothing() {
    let (server, devbox) = (InProcess::start(), Machine::start());
    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let (listed, kept) = (server.text(), key(&server, &id));

    // The keychain fails as the new key, already redeemed, opens the machine.
    let way = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let moved = format!("ws://{}/ws", way.local_addr().expect("its address"));
    let (keychain, bridge) = (server.keychain.clone(), devbox.bridge.address());
    std::thread::spawn(move || {
        for (nth, near) in way.incoming().enumerate() {
            if nth == 1 {
                keychain.fail_with(Some(KeychainError::Locked));
            }
            carry(near.expect("a connection"), &bridge);
        }
    });
    let again = renew(&id, devbox.bridge.pairing_code(&moved, "devbox"));
    let locked = LinkedProblem::Refused(BridgeRefusal::Keychain(KeychainError::Locked));
    assert_eq!(ask(&server, again.clone()), Err(locked));
    server.keychain.fail_with(None);
    assert_eq!((server.text(), key(&server, &id)), (listed, kept.clone()));
    connect(&server, &id).expect("the page still connects");

    assert_eq!(ask(&server, again), Ok(id.clone()));
    assert_eq!(devbox.bridge.paired().len(), 2, "one key for one code");
    assert_ne!(key(&server, &id), kept);
    assert!(server.text().contains(&moved), "{}", server.text());
    connect(&server, &id).expect("the page connects there");
}

/// Another app removes a machine while a page's code gets a new key for it.
/// That key has no use, so it is ended.
#[test]
fn a_new_key_for_a_machine_removed_meanwhile_is_ended() {
    let (server, devbox) = (InProcess::start(), Arc::new(Machine::start()));
    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let had = devbox.bridge.devices();
    let (settings, there) = (server.settings.clone(), Arc::clone(&devbox));
    server.keychain.watch(move |_| {
        if there.bridge.paired().len() == 2 {
            std::fs::write(&settings, settings::EMPTY).expect("settings");
        }
        Ok(())
    });
    let renewed = ask(&server, renew(&id, devbox.code("devbox")));
    assert_eq!(renewed, Err(LinkedProblem::Removed(KeyThere::Gone)));
    assert_eq!(devbox.bridge.devices(), had, "the first code's stays");
    let account = id.token_account(&devbox.bridge.address());
    assert_eq!(server.keychain.token(&account), Ok(None));
}

/// Adds `machine`, whose Rho no code has paired with yet, but the keychain
/// refuses the key the code got: it is held for a retry with the code, which
/// this returns.
fn hold_key(server: &InProcess, machine: &Arc<Machine>) -> String {
    let there = Arc::clone(machine);
    server.keychain.watch(move |_| {
        if there.bridge.paired().is_empty() {
            Ok(())
        } else {
            Err(KeychainError::Locked)
        }
    });
    let code = machine.code("devbox");
    let added = ask(server, add(code.clone()));
    assert!(added.is_err(), "{added:?}");
    assert_eq!(machine.bridge.devices().len(), 2, "its key and setup's");
    server.keychain.watch(|_| Ok(()));
    code
}

/// A key held for a retry is ended once its code has no use: as another code
/// takes its place, or as its machine is on the list by then.
#[test]
fn a_key_held_for_a_retry_is_ended_without_one() {
    let (server, devbox) = (InProcess::start(), Arc::new(Machine::start()));
    hold_key(&server, &devbox);
    let id = ask(&server, add(devbox.code("devbox"))).expect("another code adds it");
    assert_eq!(devbox.bridge.devices().len(), 2, "the held key is ended");
    connect(&server, &id).expect("the key kept opens it");

    let other = Arc::new(Machine::start());
    let again = hold_key(&server, &other);
    let line = format!("machine.other.bridge = {}\n", other.bridge.address());
    let listed = settings::write_changes(&server.settings, "", &line);
    listed.expect("another app lists it");
    let duplicate = Err(LinkedProblem::Duplicate(KeyThere::Gone));
    assert_eq!(ask(&server, add(again)), duplicate);
    assert_eq!(other.bridge.devices(), [fake_bridge::DEVICE]);
}

/// The keychain says it failed though it has a machine's new key, as where it
/// answers late. The key held for a retry is the machine's then, and is never
/// ended.
#[test]
fn a_held_key_that_the_machine_has_is_not_ended() {
    let (server, devbox) = (InProcess::start(), Machine::start());
    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let had = key(&server, &id);
    let account = id.token_account(&devbox.bridge.address());
    let kept = server.keychain.in_another_process();
    server
        .keychain
        .watch(move |_| match kept.read_token(&account) {
            Ok(now) if now != had => Err(KeychainError::Locked),
            _ => Ok(()),
        });
    let renewed = ask(&server, renew(&id, devbox.code("devbox")));
    assert!(renewed.is_err(), "{renewed:?}");
    server.keychain.watch(|_| Ok(()));

    let devices = devbox.bridge.devices();
    let duplicate = Err(LinkedProblem::Duplicate(KeyThere::Gone));
    assert_eq!(ask(&server, add(devbox.code("devbox"))), duplicate);
    assert_eq!(devbox.bridge.devices(), devices);
    connect(&server, &id).expect("its key opens it");
}

/// Wherever a new code for a machine at another address stops, be it the
/// server or the keychain at any change of a key, the machine's address has a
/// key of its own, and the page connects. So too for a key kept as rho-ui once
/// did, which goes.
#[test]
fn an_address_has_its_own_key_wherever_a_new_code_stops() {
    for before in [false, true] {
        // The last round refuses none, so it says how many there are.
        let mut refused = 0;
        loop {
            let server = InProcess::start();
            let daemon = FakeDaemon::start(Script::default());
            let [from, to] = [(); 2].map(|()| Arc::new(FakeBridge::start(daemon.socket(), KEY)));
            let id = ask(&server, add(code(&from, "devbox"))).expect("the code adds it");
            let was = id.token_account(&from.address());
            let old = format!("bridge-token/{id}");
            if before {
                let key = key(&server, &id).expect("its key");
                server.keychain.set(&old, &key).expect("a memory keychain");
                let moved = server.keychain.discard_token(&was);
                moved.expect("a memory keychain");
            }
            let watch = KeyWatch::start(
                &server.settings,
                &server.keychain,
                &[&from, &to],
                Some(refused),
            );
            let renewed = ask(&server, renew(&id, code(&to, "devbox")));
            watch.assert_each_address_had_its_token();
            connect(&server, &id).expect("the page connects");
            if watch.changes() <= refused {
                assert_eq!(renewed, Ok(id));
                assert_eq!(server.keychain.token(&was), Ok(None), "the old key goes");
                assert_eq!(server.keychain.get(&old), Ok(None));
                break;
            }
            refused += 1;
        }
        assert!(refused > 2, "it goes on after the keychain is tried");
    }
}

/// A server runs on while another app moves a machine whose key it has used,
/// as rho-ui once kept it, and moves it once more itself. Each time
/// its pages connect, with the key of the address the machine is at.
#[test]
fn a_server_takes_the_key_of_where_another_app_moved_the_machine() {
    let one = InProcess::start();
    let daemon = FakeDaemon::start(Script::default());
    let [from, to, last] = [(); 3].map(|()| FakeBridge::start(daemon.socket(), KEY));
    let id = ask(&one, add(code(&from, "devbox"))).expect("the code adds it");
    let key = key(&one, &id).expect("its key");
    let old = one.keychain.set(&format!("bridge-token/{id}"), &key);
    old.expect("a memory keychain");
    let moved = one
        .keychain
        .discard_token(&id.token_account(&from.address()));
    moved.expect("a memory keychain");
    connect(&one, &id).expect("the page connects");

    let two = one.beside();
    for (server, bridge) in [(&two, &to), (&one, &last)] {
        let renewed = ask(server, renew(&id, code(bridge, "devbox")));
        assert_eq!(renewed, Ok(id.clone()));
        for server in [&one, &two] {
            assert!(server.text().contains(bridge.address().as_str()));
            connect(server, &id).expect("the page connects there");
        }
    }
}

/// Another app moves the machine as a page removes it: no key of it stays.
#[test]
fn a_removal_takes_the_key_of_where_another_app_moves_the_machine() {
    let (server, devbox) = (InProcess::start(), Machine::start());
    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let from = devbox.bridge.address();
    let there = id.token_account(&address(1));
    let first = AtomicBool::new(true);
    let (other, settings) = (
        server.keychain.in_another_process(),
        server.settings.clone(),
    );
    server.keychain.watch({
        let there = there.clone();
        move |_| {
            if first.swap(false, Ordering::Relaxed) {
                other.keep_token(&there, KEY)?;
                let text = std::fs::read_to_string(&settings).expect("the settings");
                let moved = text.replace(from.as_str(), address(1).as_str());
                std::fs::write(&settings, moved).expect("the settings");
            }
            Ok(())
        }
    });
    let removed = LinkedDone {
        id: id.clone(),
        old_key: KeyThere::Stays,
    };
    assert_eq!(answer(&server, remove(&id)), Ok(removed), "none is there");
    assert_eq!(server.text(), settings::EMPTY);
    let kept = server.keychain.in_another_process().token(&there);
    assert_eq!(kept, Ok(None));
}

/// Settings that can't be written keep the machine where it is, with its key.
#[test]
fn a_new_code_that_isnt_saved_leaves_the_machine_its_key() {
    let (server, devbox) = (InProcess::start(), Machine::start());
    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let kept = key(&server, &id);
    let moved = FakeBridge::start(devbox.daemon.socket(), KEY);
    // Where a write puts its text before it renames it into place.
    let blocked = server.settings.with_extension("tmp");
    std::fs::create_dir(&blocked).expect("a folder in the way");
    let again = renew(&id, code(&moved, "devbox"));
    assert_eq!(ask(&server, again.clone()), Err(LinkedProblem::Unsaved));
    assert_eq!(key(&server, &id), kept);
    let unused = id.token_account(&moved.address());
    assert_eq!(server.keychain.token(&unused), Ok(None));
    std::fs::remove_dir(&blocked).expect("nothing in the way");
    assert_eq!(ask(&server, again), Ok(id), "the same code works");
}

/// Pages and the desktop app change the list at once, and every change is
/// in it.
#[test]
fn changes_of_the_list_at_once_all_count() {
    let server = InProcess::start();
    let machines = [Machine::start(), Machine::start(), Machine::start()];
    std::thread::scope(|scope| {
        for machine in &machines {
            scope.spawn(|| ask(&server, add(machine.code("devbox"))).expect("the code adds it"));
        }
        scope.spawn(|| {
            for n in 0..20 {
                let (was, now) = (String::new(), format!("machine.ssh{n}.ssh = host{n}\n"));
                settings::write_changes(&server.settings, &was, &now).expect("the app writes");
            }
        });
    });
    let listed = settings::machines(&server.text());
    let linked = listed
        .iter()
        .filter(|m| matches!(m.reach, Reach::Bridge { .. }));
    assert_eq!((linked.count(), listed.len()), (3, 23));
}

/// A machine that sends back what it was sent, the key among it, gets none
/// of it to the page.
#[test]
fn a_machines_own_words_dont_reach_the_page() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let address = listener.local_addr().expect("its address");
    let (heard, asked) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for (status, stream) in ["403", "500"].into_iter().zip(listener.incoming()) {
            let mut stream = stream.expect("a connection");
            let (mut request, mut byte) = (Vec::new(), [0]);
            while !request.ends_with(b"\r\n\r\n") && matches!(stream.read(&mut byte), Ok(1)) {
                request.push(byte[0]);
            }
            let request = String::from_utf8_lossy(&request).into_owned();
            let length = request.len();
            let answer = format!("HTTP/1.1 {status} {KEY}\r\nContent-Length: {length}\r\n\r\n");
            let _ = stream.write_all(format!("{answer}{request}").as_bytes());
            let _ = heard.send(request);
        }
    });
    let (server, id) = (InProcess::start(), MachineId::remote("echo"));
    let line = format!("machine.echo.bridge = ws://{address}/ws\n");
    std::fs::write(&server.settings, line).expect("settings");
    let at = BridgeAddress::parse(&format!("ws://{address}/ws")).expect("an address");
    let keep = server.keychain.keep_token(&id.token_account(&at), KEY);
    keep.expect("a memory keychain");
    for _ in 0..2 {
        let answer = ask(&server, LinkedAsk::Open { id: id.clone() });
        assert!(
            asked.recv().expect("a request").contains(KEY),
            "it had the key"
        );
        let json = serde_json::to_string(&answer).expect("JSON");
        assert!(answer.is_err() && !json.contains("rho_daemon"), "{json}");
    }
}

/// The entry the keychain is tried with is no machine's, whatever a machine
/// is called, and doesn't stay.
#[test]
fn trying_the_keychain_touches_no_key() {
    let keychain = Keychain::memory();
    let entry = "keychain-check";
    let account = MachineId::remote(entry).token_account(&address(1));
    let kept = keychain.keep_token(&account, KEY);
    kept.expect("a memory keychain");
    keychain.check().expect("it keeps keys");
    assert_eq!(keychain.token(&account), Ok(Some(KEY.to_owned())));
    assert_eq!(keychain.get(entry), Ok(None));
}

/// A guest's page comes from the same server without its key, whatever else
/// it holds. It learns no machine, reaches none and changes none.
#[test]
fn a_guest_gets_nothing() {
    let (server, devbox) = (InProcess::start(), Machine::start());
    let id = ask(&server, add(devbox.code("devbox"))).expect("the code adds it");
    let (listed, kept) = (server.text(), key(&server, &id));
    let asks = [
        LinkedAsk::Open { id: id.clone() },
        add(devbox.code("devbox")),
        remove(&id),
    ];
    for held in ["", "a-guest-links-ticket"] {
        let guest = server.as_held_by(held);
        for ask in &asks {
            let refused = block_on(guest.ask_linked(ask.clone()));
            assert!(
                matches!(refused, Err(LinkedError::Server(_))),
                "{ask:?}: {refused:?}"
            );
        }
        let target = DaemonTarget::Linked(linked(&guest, &id));
        assert!(block_on(Daemon::connect(target)).is_err());
    }
    assert_eq!((server.text(), key(&server, &id)), (listed, kept));
    assert_eq!(devbox.bridge.paired().len(), 1);
}

/// A restart waits for an add as for one script, until it fails or is done.
/// One whose page is gone goes on, as its code may be spent.
#[test]
fn an_add_holds_a_restart_until_it_ends() {
    let (server, devbox) = (InProcess::start(), Machine::start());
    // The way to the bridge, which carries nothing until told.
    let way = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let address = format!("ws://{}/ws", way.local_addr().expect("its address"));
    let code = || devbox.bridge.pairing_code(&address, "devbox");
    let (page, pairing) = (server.target.clone(), code());
    let asking = std::thread::spawn(move || block_on(page.ask_linked(add(pairing))).is_ok());
    let (stream, _) = way.accept().expect("the code's redeem");
    assert_eq!(server.scripts.now(), 1, "under way");
    drop(stream);
    assert!(!asking.join().expect("an answer"));
    assert_eq!(server.scripts.now(), 0, "failed");

    let (gone, closed) = futures::channel::oneshot::channel::<()>();
    let (page, pairing) = (server.target.clone(), code());
    let asking = std::thread::spawn(move || {
        let asked = std::pin::pin!(page.ask_linked(add(pairing)));
        let _ = block_on(futures::future::select(asked, closed));
    });
    let (first, _) = way.accept().expect("the code's redeem");
    drop(gone);
    asking.join().expect("the page closes");
    assert_eq!(server.scripts.now(), 1, "its page is gone");
    let bridge = devbox.bridge.address();
    std::thread::spawn(move || {
        for near in std::iter::once(Ok(first)).chain(way.incoming()) {
            carry(near.expect("a connection"), &bridge);
        }
    });
    let ended = super::super::runtime().block_on(async {
        // Made here, as it needs the runtime.
        timeout(WAIT, server.scripts.none()).await
    });
    ended.expect("it lets go");
    assert!(server.text().contains(&address), "the machine is listed");
}

/// A key that the keychain kept too late for its machine to be listed at its
/// address, or after it was removed, goes. The key of one that is stays.
#[test]
fn a_late_key_stays_only_for_a_listed_address() {
    let folder = tempfile::tempdir().expect("a folder");
    let settings = folder.path().join("settings");
    let listed = RemoteMachine::bridge(MachineId::remote("listed"), address(1), Vec::new());
    std::fs::write(&settings, settings::lines(&listed)).expect("settings");
    let state = folder.path().join("state.sqlite3");
    let shared = Shared::at(&state, Some(settings), Arc::default()).expect("a state database");
    let linked = Arc::new(Linked::new(Arc::new(shared), Keychain::memory()));
    let left = super::super::runtime().block_on(async {
        let mut left = Vec::new();
        for (id, port) in [("listed", 1), ("listed", 2), ("gone", 1)] {
            let (id, address) = (MachineId::remote(id), address(port));
            let account = id.token_account(&address);
            let keeps = account.clone();
            let keeping = linked.change_key(move |keychain| keychain.keep_token(&keeps, KEY));
            Arc::clone(&linked).keep_late(id, address, keeping).await;
            left.push(linked.keychain.token(&account));
        }
        left
    });
    assert_eq!(left, [Ok(Some(KEY.to_owned())), Ok(None), Ok(None)]);
}

fn address(port: u16) -> BridgeAddress {
    BridgeAddress::parse(&format!("ws://127.0.0.1:{port}")).expect("an address")
}

/// A change of a key that the keychain holds up ends before a newer one
/// begins, so the newer one stands.
#[test]
fn a_late_change_of_a_key_never_undoes_a_newer_one() {
    let folder = tempfile::tempdir().expect("a folder");
    let state = folder.path().join("state.sqlite3");
    let shared = Shared::at(&state, None, Arc::default()).expect("a state database");
    let linked = Linked::new(Arc::new(shared), Keychain::memory());
    super::super::runtime().block_on(async {
        let (began, begins) = std::sync::mpsc::channel();
        let (go, held) = std::sync::mpsc::channel::<()>();
        let old = linked.change_key(move |keychain| {
            began.send(()).expect("the test waits");
            let _ = held.recv();
            keychain.set("key", "old")
        });
        begins.recv().expect("the old change begins");
        assert!(linked.turn.try_lock().is_err(), "a newer one waits for it");
        let new = linked.change_key(|keychain| {
            assert_eq!(keychain.get("key"), Ok(Some("old".to_owned())));
            keychain.set("key", "new")
        });
        drop(go);
        for change in [old, new] {
            change.await.expect("it runs").expect("a memory keychain");
        }
    });
    assert_eq!(linked.keychain.get("key"), Ok(Some("new".to_owned())));
}
