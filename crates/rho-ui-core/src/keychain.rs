//! Where rho-ui keeps a secret it must send again, such as a WebSocket
//! bridge's token: the OS keychain (macOS Keychain, Windows Credential
//! Manager, or the Secret Service on Linux, which gnome-keyring and
//! `KWallet` serve), never a file. Every call may wait on the keychain, as
//! for the user to unlock it, so call it off the UI thread. [`KeychainError`]
//! is here without the `keychain` feature too, as a bridge's refusals
//! name it.

use serde::{Deserialize, Serialize};

/// Why the keychain couldn't be used.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "type", content = "why", rename_all = "snake_case")]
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
        /// The entry rho-ui once kept, for whatever address the machine had.
        /// It counts only while `own` is missing, and this version changes
        /// nothing before it is gone, so the address is still the one it is
        /// for.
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

    /// The account of the entry [`Keychain::check`] tries: no machine's, as
    /// those begin with `bridge-token/` ([`TokenAccount`]).
    const CHECK: &str = "keychain-check";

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
            let token = self.find(account)?;
            if let Some(token) = &token {
                // For this address alone, whichever entry it was: `before`
                // says nothing about another.
                self.cache().insert(account.own.clone(), token.clone());
            }
            Ok(token)
        }

        /// As [`Self::token`], but not one this process read before.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn token_again(&self, account: &TokenAccount) -> Result<Option<String>, KeychainError> {
            self.cache().remove(&account.own);
            self.token(account)
        }

        /// The token kept as `account` now, not one this process read before:
        /// another app may have replaced or removed it. It asks nobody to
        /// unlock a locked Secret Service: for `rho-ui serve`, whose screen
        /// nobody may watch.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn read_token(&self, account: &TokenAccount) -> Result<Option<String>, KeychainError> {
            self.unlocked()?;
            self.find(account)
        }

        fn find(&self, account: &TokenAccount) -> Result<Option<String>, KeychainError> {
            // `own` again: another may have settled it between the two.
            for entry in [&account.own, &account.before, &account.own] {
                let token = self.get(entry)?;
                if token.is_some() {
                    return Ok(token);
                }
            }
            Ok(None)
        }

        /// Fails if the Secret Service is locked, and doesn't ask the user to
        /// unlock it.
        fn unlocked(&self) -> Result<(), KeychainError> {
            match self {
                Self::Os => os::unlocked(),
                #[cfg(feature = "test-support")]
                Self::Memory(..) => Ok(()),
            }
        }

        /// Whether the keychain keeps, gives back and forgets a secret now,
        /// tried on an entry of its own, [`CHECK`]. Like
        /// [`Self::read_token`], it asks nobody to unlock a Secret Service.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn check(&self) -> Result<(), KeychainError> {
            self.unlocked()?;
            self.set(CHECK, "check")?;
            let kept = self.get(CHECK);
            self.delete(CHECK)?;
            match kept?.as_deref() {
                Some("check") => Ok(()),
                _ => Err(KeychainError::Failed(
                    "it didn't keep a test entry".to_owned(),
                )),
            }
        }

        /// Has the token of a machine that the settings name at the address of
        /// `account` kept for that address alone, where rho-ui once kept it
        /// for any. Nothing about the machine may change before.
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
                Self::Os => match os::with_entry(account, os::Entry::get_password) {
                    Ok(secret) => Ok(Some(secret)),
                    Err(keyring::Error::NoEntry) => Ok(None),
                    Err(error) => Err(os::failed(&error)),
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
                Self::Os => os::with_entry(account, |entry| entry.set_password(secret))
                    .map_err(|error| os::failed(&error)),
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
                Self::Os => match os::with_entry(account, os::Entry::delete_credential) {
                    Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                    Err(error) => Err(os::failed(&error)),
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

    /// The Secret Service, over a connection of rho-ui's own rather than
    /// keyring's, which is made once per process: the service may start after
    /// rho-ui does, and one that starts again knows no session of the old
    /// one's.
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    mod os {
        use std::sync::{Arc, Mutex};

        use keyring::{Error, Result};
        use keyring_core::CredentialStore;
        pub(super) use keyring_core::Entry;
        use secret_service::{blocking::SecretService, EncryptionType, Error as ServiceError};
        use zbus_secret_service_keyring_store::Store;

        use super::{lock, KeychainError, SERVICE};

        /// The connection, while it works.
        static STORE: Mutex<Option<Arc<CredentialStore>>> = Mutex::new(None);

        /// What `call` makes of the entry for `account`. Once more over a new
        /// connection if the one there was no longer works.
        pub(super) fn with_entry<T>(
            account: &str,
            call: impl Fn(&Entry) -> Result<T>,
        ) -> Result<T> {
            let called = entry(account).and_then(|entry| call(&entry));
            match called {
                Err(error) if is_cut(&error) => {
                    *lock(&STORE) = None;
                    entry(account).and_then(|entry| call(&entry))
                }
                called => called,
            }
        }

        fn entry(account: &str) -> Result<Entry> {
            let mut kept = lock(&STORE);
            let store = if let Some(store) = &*kept {
                Arc::clone(store)
            } else {
                let store: Arc<CredentialStore> = Store::new()?;
                Arc::clone(kept.insert(store))
            };
            drop(kept);
            Entry::new_in_store(&store, SERVICE, account)
        }

        /// Whether D-Bus or the service failed the call, as for a session it
        /// doesn't know, rather than refused it.
        fn is_cut(error: &Error) -> bool {
            match service_error(error) {
                Some(ServiceError::Zbus(why)) => !answers(why, IS_LOCKED),
                Some(ServiceError::ZbusFdo(_)) => true,
                _ => false,
            }
        }

        /// What a locked item answers, where secret-service didn't find it
        /// locked just before.
        const IS_LOCKED: &str = "org.freedesktop.Secret.Error.IsLocked";

        /// Whether `error` is the D-Bus error `name`.
        fn answers(error: &zbus::Error, name: &str) -> bool {
            matches!(error, zbus::Error::MethodError(is, ..) if is.as_str() == name)
        }

        fn service_error(error: &Error) -> Option<&ServiceError> {
            match error {
                Error::NoStorageAccess(why) | Error::PlatformFailure(why) => why.downcast_ref(),
                _ => None,
            }
        }

        /// Whether the default keyring is unlocked, asked without a prompt to
        /// unlock it.
        pub(super) fn unlocked() -> std::result::Result<(), KeychainError> {
            let locked = || {
                let service = SecretService::connect(EncryptionType::Plain)?;
                let collection = service.get_default_collection()?;
                collection.is_locked()
            };
            match locked() {
                Ok(false) => Ok(()),
                Ok(true) => Err(KeychainError::Locked),
                Err(error) => Err(refused(&error)),
            }
        }

        /// `error`, as [`KeychainError`] tells it.
        pub(super) fn failed(error: &Error) -> KeychainError {
            service_error(error).map_or_else(|| KeychainError::Failed(error.to_string()), refused)
        }

        /// A keyring that is locked, or whose prompt to unlock it the user
        /// dismissed, is [`KeychainError::Locked`]; its other refusal, for
        /// want of a default keyring, isn't, as unlocking doesn't fix that.
        fn refused(error: &ServiceError) -> KeychainError {
            match error {
                ServiceError::Locked | ServiceError::Prompt => KeychainError::Locked,
                ServiceError::Zbus(why) if answers(why, IS_LOCKED) => KeychainError::Locked,
                ServiceError::Unavailable => KeychainError::Missing,
                ServiceError::Zbus(why) if is_missing(why) => KeychainError::Missing,
                other => KeychainError::Failed(other.to_string()),
            }
        }

        /// Whether there is no session bus, or nothing on it that keeps
        /// secrets, which secret-service passes on as any other failure.
        fn is_missing(error: &zbus::Error) -> bool {
            use std::io::ErrorKind::{ConnectionRefused, NotFound};
            match error {
                zbus::Error::Connection(why, _) => {
                    matches!(why.kind(), NotFound | ConnectionRefused)
                }
                why => answers(why, "org.freedesktop.DBus.Error.ServiceUnknown"),
            }
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            /// The Secret Service locked, or its prompt dismissed, reads as
            /// locked; its other refusal, no default keyring, as a failure.
            #[test]
            fn only_a_lock_reads_as_locked() {
                let refused = |why| failed(&Error::NoStorageAccess(Box::new(why)));
                assert_eq!(refused(ServiceError::Locked), KeychainError::Locked);
                assert_eq!(refused(ServiceError::Prompt), KeychainError::Locked);
                assert!(matches!(
                    refused(ServiceError::NoResult),
                    KeychainError::Failed(_)
                ));
            }
        }
    }

    /// The keychain of macOS or Windows, which asks the user itself, and
    /// can't be asked first whether it is locked.
    #[cfg(not(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    )))]
    mod os {
        pub(super) use keyring::Entry;
        use keyring::{Error, Result};

        use super::{KeychainError, SERVICE};

        /// What `call` makes of the entry for `account`.
        pub(super) fn with_entry<T>(
            account: &str,
            call: impl Fn(&Entry) -> Result<T>,
        ) -> Result<T> {
            call(&Entry::new(SERVICE, account)?)
        }

        #[expect(clippy::unnecessary_wraps, reason = "as the Secret Service's")]
        pub(super) fn unlocked() -> std::result::Result<(), KeychainError> {
            Ok(())
        }

        /// `error`, as [`KeychainError`] tells it. They refuse access for
        /// reasons that unlocking doesn't fix: another app's item, a
        /// read-only or missing keychain, no logon session.
        pub(super) fn failed(error: &Error) -> KeychainError {
            match error {
                Error::NoDefaultStore => KeychainError::Missing,
                other => KeychainError::Failed(other.to_string()),
            }
        }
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
