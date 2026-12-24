//! For tests of what adds, moves and renews bridge machines: that the settings
//! file never names an address with a token that isn't for it.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use rho_ui_core::{fake_bridge::FakeBridge, Keychain, KeychainError, KeychainMoment};

use crate::settings::Settings;

/// Looks before and after each change of the keychain. Between two of those
/// moments an app at most writes the settings file, so they show all that one
/// that stops, or another that connects meanwhile, can find.
pub(crate) struct KeyWatch(Arc<Looks>);

struct Looks {
    settings: PathBuf,
    keychain: Keychain,
    bridges: Vec<Arc<FakeBridge>>,
    changes: AtomicUsize,
    wrong: Mutex<Vec<String>>,
}

impl KeyWatch {
    /// Watches from now on, with the keychain refusing change `refused`, if
    /// it comes to that. The machines have no other bridges than `bridges`.
    pub(crate) fn start(
        settings: &Path,
        keychain: &Keychain,
        bridges: &[&Arc<FakeBridge>],
        refused: Option<usize>,
    ) -> Self {
        let looks = Arc::new(Looks {
            settings: settings.to_owned(),
            keychain: keychain.clone(),
            bridges: bridges.iter().copied().cloned().collect(),
            changes: AtomicUsize::new(0),
            wrong: Mutex::default(),
        });
        let watching = Arc::clone(&looks);
        keychain.watch(move |moment| {
            watching.look();
            if moment == KeychainMoment::Before
                && refused == Some(watching.changes.fetch_add(1, Ordering::Relaxed))
            {
                return Err(KeychainError::Locked);
            }
            Ok(())
        });
        Self(looks)
    }

    /// How many changes the keychain was asked for.
    pub(crate) fn changes(&self) -> usize {
        self.0.changes.load(Ordering::Relaxed)
    }

    /// Asserts that each address had a token that its bridge takes, at every
    /// change and now.
    pub(crate) fn assert_each_address_had_its_token(&self) {
        self.0.look();
        let wrong = self.0.wrong.lock().expect("never held across a panic");
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}

impl Looks {
    fn look(&self) {
        for machine in Settings::load_from(self.settings.clone()).machines {
            let (Some(account), Some(address)) =
                (machine.token_account(), machine.bridge_address())
            else {
                continue;
            };
            let keychain = self.keychain.in_another_process();
            let token = keychain.token(&account).expect("a memory keychain");
            let takes = |token: &str| {
                let there = self.bridges.iter().find(|it| it.address() == *address);
                there.is_some_and(|bridge| bridge.takes(token))
            };
            if !token.as_deref().is_some_and(takes) {
                let mut wrong = self.wrong.lock().expect("never held across a panic");
                wrong.push(format!("{address} has {token:?}"));
            }
        }
    }
}
