//! Where rho-ui keeps a secret it must send again, such as a WebSocket
//! bridge's token: the OS keychain (macOS Keychain, Windows Credential
//! Manager, or the Secret Service on Linux, which gnome-keyring and
//! `KWallet` serve), never a file. Every call may wait on the keychain, as
//! for the user to unlock it, so call it off the UI thread. [`KeychainError`]
//! is here without the `keychain` feature too, as a bridge's refusals
//! name it.

/// Why the keychain couldn't be used.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeychainError {
    /// There is none to use, as on a Linux desktop without a Secret
    /// Service.
    #[error("no keychain: install gnome-keyring or KWallet")]
    Missing,
    /// It is locked, or the user dismissed its prompt to unlock it.
    #[error("the keychain is locked")]
    Locked,
    /// It refused or failed otherwise. Holds why,
    /// in the keychain's words.
    #[error("the keychain failed: {0}")]
    Failed(String),
}

#[cfg(all(keychain, feature = "test-support"))]
pub use self::native::Moment as KeychainMoment;
#[cfg(keychain)]
pub use self::native::{Keychain, TokenAccount};

/// The OS keychain, through keyring: behind the `keychain` feature. An app
/// that keeps a bridge's token itself, as the iOS app does, builds without
/// it and hands the token in (`BridgeTarget::with_token`).
#[cfg(keychain)]
mod native {
    use std::{
        collections::HashMap,
        sync::{Mutex, OnceLock},
    };

    #[cfg(feature = "test-support")]
    use std::sync::Arc;

    use super::KeychainError;
    use crate::{BridgeAddress, MachineId};

    /// What the keychain keeps a bridge machine's token as: an entry for each
    /// address it has, so that one line of the settings, its address, says
    /// which token goes there. However the changes of several apps interleave,
    /// and wherever one stops, a token never goes to an address it isn't for.
    ///
    /// A change of the machine's token or address goes in this order:
    /// [`Keychain::settle_token`], [`Keychain::keep_token`] at the new
    /// address, that address in the settings, then
    /// [`Keychain::discard_token`] at the old one.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct TokenAccount {
        /// The entry for the machine at this address.
        own: String,
        /// The entry rho-ui before 0.31 kept, for whatever address the
        /// machine had. It counts only while `own` is missing, and this
        /// version changes nothing before it is gone, so the address is
        /// still the one it is for.
        before: String,
    }

    impl TokenAccount {
        /// That of the machine `id` at `address`. An ID has no spaces.
        pub(crate) fn new(id: &MachineId, address: &BridgeAddress) -> Self {
            let before = format!("bridge-token/{id}");
            Self {
                own: format!("{before} {address}"),
                before,
            }
        }
    }

    /// What the keychain names rho-ui's secrets under.
    const SERVICE: &str = "rho-ui";

    /// The secrets' store: the OS keychain, or for tests, memory.
    #[derive(Clone)]
    pub enum Keychain {
        /// The OS keychain.
        Os,
        /// A map in memory, shared by its clones, and what this process read
        /// from it: for tests.
        #[cfg(feature = "test-support")]
        Memory(Arc<Mutex<Memory>>, Arc<Cache>),
    }

    /// A keychain in memory: its secrets, and how every call fails while
    /// [`Keychain::fail_with`] says so.
    #[cfg(feature = "test-support")]
    #[derive(Debug, Default)]
    pub struct Memory {
        secrets: HashMap<String, String>,
        failing: Option<KeychainError>,
        watcher: Option<Watcher>,
    }

    /// What a test does as a memory keychain changes ([`Keychain::watch`]).
    #[cfg(feature = "test-support")]
    #[derive(Clone)]
    struct Watcher(Arc<dyn Fn(Moment) -> Result<(), KeychainError> + Send + Sync>);

    #[cfg(feature = "test-support")]
    impl std::fmt::Debug for Watcher {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Watcher")
        }
    }

    /// When a [`Keychain::watch`] is called.
    #[cfg(feature = "test-support")]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Moment {
        /// Before a change, which fails if the watcher does.
        Before,
        /// After a change was made.
        After,
    }

    #[cfg(feature = "test-support")]
    impl Memory {
        fn secrets(&mut self) -> Result<&mut HashMap<String, String>, KeychainError> {
            match &self.failing {
                Some(error) => Err(error.clone()),
                None => Ok(&mut self.secrets),
            }
        }
    }

    impl std::fmt::Debug for Keychain {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::Os => f.write_str("Keychain::Os"),
                #[cfg(feature = "test-support")]
                Self::Memory(..) => f.write_str("Keychain::Memory"),
            }
        }
    }

    /// Keychains are equal when their secrets are the same ones.
    impl PartialEq for Keychain {
        fn eq(&self, other: &Self) -> bool {
            match (self, other) {
                (Self::Os, Self::Os) => true,
                #[cfg(feature = "test-support")]
                (Self::Memory(one, _), Self::Memory(other, _)) => Arc::ptr_eq(one, other),
                #[cfg(feature = "test-support")]
                _ => false,
            }
        }
    }

    impl Eq for Keychain {}

    impl Keychain {
        /// A keychain in memory, empty, for tests.
        #[cfg(feature = "test-support")]
        pub fn memory() -> Self {
            Self::Memory(Arc::default(), Arc::default())
        }

        /// This memory keychain as another process has it, which has read
        /// nothing yet: for tests.
        ///
        /// # Panics
        ///
        /// On the OS keychain.
        #[cfg(feature = "test-support")]
        #[must_use]
        pub fn in_another_process(&self) -> Self {
            let Self::Memory(memory, _) = self else {
                panic!("only a memory keychain has other processes");
            };
            Self::Memory(Arc::clone(memory), Arc::default())
        }

        /// Makes every call to this memory keychain fail with `error`, as
        /// one that is locked does, until `None`: for tests.
        ///
        /// # Panics
        ///
        /// On the OS keychain.
        #[cfg(feature = "test-support")]
        pub fn fail_with(&self, error: Option<KeychainError>) {
            let Self::Memory(memory, _) = self else {
                panic!("only a memory keychain fails on demand");
            };
            lock(memory).failing = error;
        }

        /// Calls `watcher` before and after each change to this memory
        /// keychain: for tests, which look at what an app that stops there
        /// leaves, or have another write meanwhile.
        ///
        /// # Panics
        ///
        /// On the OS keychain.
        #[cfg(feature = "test-support")]
        pub fn watch(
            &self,
            watcher: impl Fn(Moment) -> Result<(), KeychainError> + Send + Sync + 'static,
        ) {
            let Self::Memory(memory, _) = self else {
                panic!("only a memory keychain is watched");
            };
            lock(memory).watcher = Some(Watcher(Arc::new(watcher)));
        }

        /// The token kept as `account`, if any. The keychain is read once per
        /// address and process, so a reconnect doesn't wait on it again.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn token(&self, account: &TokenAccount) -> Result<Option<String>, KeychainError> {
            if let Some(known) = self.cache().get(&account.own) {
                return Ok(Some(known));
            }
            let mut token = None;
            // `own` again: another may have settled it between the two.
            for entry in [&account.own, &account.before, &account.own] {
                token = self.get(entry)?;
                if token.is_some() {
                    break;
                }
            }
            if let Some(token) = &token {
                // For this address alone, whichever entry it was: `before`
                // says nothing about another.
                self.cache().insert(account.own.clone(), token.clone());
            }
            Ok(token)
        }

        /// Has the token of a machine that the settings name at the address of
        /// `account` kept for that address alone, where rho-ui before 0.31
        /// kept it for any. Nothing about the machine may change before.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn settle_token(&self, account: &TokenAccount) -> Result<(), KeychainError> {
            // Another app may have changed it since it was read.
            self.cache().remove(&account.own);
            if self.get(&account.own)?.is_none() {
                if let Some(token) = self.get(&account.before)? {
                    self.keep_token(account, &token)?;
                }
            }
            self.delete(&account.before)
        }

        /// Keeps `token` as `account`. The settings may then name its
        /// address.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn keep_token(&self, account: &TokenAccount, token: &str) -> Result<(), KeychainError> {
            self.set(&account.own, token)?;
            // Over an old one that a reconnect read meanwhile.
            self.cache().insert(account.own.clone(), token.to_owned());
            Ok(())
        }

        /// Forgets the token kept as `account`, whose address the settings
        /// don't name.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn discard_token(&self, account: &TokenAccount) -> Result<(), KeychainError> {
            self.delete(&account.own)
        }

        /// Forgets every token of a machine that is removed at the address of
        /// `account`, or not listed yet.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn forget_token(&self, account: &TokenAccount) -> Result<(), KeychainError> {
            // First: were it left alone, it would count.
            self.delete(&account.before)?;
            self.delete(&account.own)
        }

        /// The secret kept as `account` now, if any.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn get(&self, account: &str) -> Result<Option<String>, KeychainError> {
            match self {
                Self::Os => match entry(account)?.get_password() {
                    Ok(secret) => Ok(Some(secret)),
                    Err(keyring::Error::NoEntry) => Ok(None),
                    Err(error) => Err(failed(&error)),
                },
                #[cfg(feature = "test-support")]
                Self::Memory(memory, _) => Ok(lock(memory).secrets()?.get(account).cloned()),
            }
        }

        /// Keeps `secret` as `account`, over what was there.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn set(&self, account: &str, secret: &str) -> Result<(), KeychainError> {
            // Forgotten first: a write that fails may have changed it.
            self.cache().remove(account);
            match self {
                Self::Os => entry(account)?
                    .set_password(secret)
                    .map_err(|error| failed(&error)),
                #[cfg(feature = "test-support")]
                Self::Memory(memory, _) => change(memory, |secrets| {
                    secrets.insert(account.to_owned(), secret.to_owned());
                }),
            }
        }

        /// Forgets the secret kept as `account`; nothing kept is no error.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn delete(&self, account: &str) -> Result<(), KeychainError> {
            self.cache().remove(account);
            match self {
                Self::Os => match entry(account)?.delete_credential() {
                    Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                    Err(error) => Err(failed(&error)),
                },
                #[cfg(feature = "test-support")]
                Self::Memory(memory, _) => change(memory, |secrets| {
                    secrets.remove(account);
                }),
            }
        }

        /// The tokens this process read.
        fn cache(&self) -> &Cache {
            static OS: OnceLock<Cache> = OnceLock::new();
            match self {
                Self::Os => OS.get_or_init(Cache::default),
                #[cfg(feature = "test-support")]
                Self::Memory(_, cache) => cache,
            }
        }
    }

    /// Makes `change` to `memory`, and tells its watcher, which may use the
    /// keychain itself.
    #[cfg(feature = "test-support")]
    fn change(
        memory: &Mutex<Memory>,
        change: impl FnOnce(&mut HashMap<String, String>),
    ) -> Result<(), KeychainError> {
        let watcher = lock(memory).watcher.clone();
        let tell = |moment| watcher.as_ref().map_or(Ok(()), |watcher| watcher.0(moment));
        tell(Moment::Before)?;
        change(lock(memory).secrets()?);
        tell(Moment::After)
    }

    /// The OS keychain's entry for `account`.
    fn entry(account: &str) -> Result<keyring::Entry, KeychainError> {
        // The keyring finds its store once per process, and keeps the outcome.
        if keyring::Entry::store_status().is_err() {
            return Err(KeychainError::Missing);
        }
        keyring::Entry::new(SERVICE, account).map_err(|error| failed(&error))
    }

    /// `error`, as [`KeychainError`] tells it. A keychain that isn't there
    /// fails before this, in [`entry`].
    fn failed(error: &keyring::Error) -> KeychainError {
        match error {
            keyring::Error::NoDefaultStore => KeychainError::Missing,
            keyring::Error::NoStorageAccess(why) if is_locked(why.as_ref()) => {
                KeychainError::Locked
            }
            other => KeychainError::Failed(other.to_string()),
        }
    }

    /// Whether the Secret Service refused as it is locked, or as the user
    /// dismissed its prompt to unlock it. Its store also refuses access
    /// for want of a default keyring, which unlocking doesn't fix.
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    fn is_locked(why: &(dyn std::error::Error + 'static)) -> bool {
        use secret_service::Error;
        matches!(
            why.downcast_ref::<Error>(),
            Some(Error::Locked | Error::Prompt)
        )
    }

    /// macOS and Windows refuse access for reasons unlocking doesn't fix:
    /// another app's item, a read-only or missing keychain, no logon
    /// session. A locked macOS keychain asks the user itself.
    #[cfg(not(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    )))]
    fn is_locked(_: &(dyn std::error::Error + 'static)) -> bool {
        false
    }

    /// The tokens a process read from its keychain, by [`TokenAccount::own`].
    #[derive(Default)]
    pub struct Cache(Mutex<HashMap<String, String>>);

    /// Without the tokens.
    impl std::fmt::Debug for Cache {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Cache")
        }
    }

    impl Cache {
        fn get(&self, account: &str) -> Option<String> {
            lock(&self.0).get(account).cloned()
        }

        fn insert(&self, account: String, secret: String) {
            lock(&self.0).insert(account, secret);
        }

        fn remove(&self, account: &str) {
            lock(&self.0).remove(account);
        }
    }

    fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        // A map whose writer panicked is still a map.
        mutex
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The Secret Service locked, or its prompt dismissed, reads as
        /// locked; its other refusal, no default keyring, as a failure.
        #[cfg(all(
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        #[test]
        fn only_a_lock_reads_as_locked() {
            let refused = |why: secret_service::Error| {
                failed(&keyring::Error::NoStorageAccess(Box::new(why)))
            };
            assert_eq!(
                refused(secret_service::Error::Locked),
                KeychainError::Locked
            );
            assert_eq!(
                refused(secret_service::Error::Prompt),
                KeychainError::Locked
            );
            assert!(matches!(
                refused(secret_service::Error::NoResult),
                KeychainError::Failed(_)
            ));
        }

        /// An address has one entry, however it is spelled, and in a pairing
        /// string too.
        #[test]
        fn an_address_has_one_token() {
            let id = MachineId::remote("devbox");
            let of = |address: BridgeAddress| id.token_account(&address).own;
            let parsed = |text| of(BridgeAddress::parse(text).expect("an address"));
            let one = parsed("wss://host.example/ws");
            for text in [
                "wss://Host.Example",
                "wss://host.example/",
                " wss://HOST.example:443/ws ",
            ] {
                assert_eq!(parsed(text), one, "{text}");
                let rhos: rho_protocol::BridgeUrl = text.trim().parse().expect("a bridge's URL");
                assert_eq!(of(rhos.into()), one, "{text}");
            }
            assert_ne!(parsed("wss://host.example:8766"), one);
        }

        /// What a process has read is for the address it read it for, also
        /// once another process has moved the machine.
        #[test]
        fn a_token_read_before_a_move_goes_to_no_other_address() {
            let id = MachineId::remote("devbox");
            let at = |text| id.token_account(&BridgeAddress::parse(text).expect("an address"));
            let (a, b) = (at("ws://127.0.0.1:1/ws"), at("ws://127.0.0.1:2/ws"));
            let one = Keychain::memory();
            one.set(&a.before, "a's").expect("a memory keychain");
            assert_eq!(one.token(&a), Ok(Some("a's".to_owned())));

            let two = one.in_another_process();
            two.settle_token(&a).expect("a memory keychain");
            two.keep_token(&b, "b's").expect("a memory keychain");
            two.discard_token(&a).expect("a memory keychain");
            assert_eq!(one.token(&b), Ok(Some("b's".to_owned())));

            // Nor does it come back as the one kept.
            one.settle_token(&a).expect("a memory keychain");
            assert_eq!(one.get(&a.own), Ok(None));
        }
    }
}
