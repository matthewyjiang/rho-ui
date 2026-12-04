//! Where rho-ui keeps a secret it must send again, such as a WebSocket
//! bridge's token: the OS keychain (macOS Keychain, Windows Credential
//! Manager, or the Secret Service on Linux, which gnome-keyring and
//! `KWallet` serve), never a file. Every call may wait on the keychain, as
//! for the user to unlock it, so call it off the UI thread.

/// Why the keychain couldn't be used.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeychainError {
    /// There is none to use, as on a Linux desktop without a Secret
    /// Service.
    #[error("no keychain: install gnome-keyring or KWallet")]
    Missing,
    /// It refused or failed, as when the user didn't unlock it. Holds why,
    /// in the keychain's words.
    #[error("the keychain failed: {0}")]
    Failed(String),
}

#[cfg(not(target_family = "wasm"))]
pub use self::native::Keychain;

#[cfg(not(target_family = "wasm"))]
mod native {
    use std::{
        collections::HashMap,
        sync::{Mutex, OnceLock},
    };

    #[cfg(feature = "test-support")]
    use std::sync::Arc;

    use super::KeychainError;

    /// What the keychain names rho-ui's secrets under.
    const SERVICE: &str = "rho-ui";

    /// The secrets' store: the OS keychain, or for tests, memory.
    #[derive(Clone)]
    pub enum Keychain {
        /// The OS keychain.
        Os,
        /// A map in memory, shared by its clones: for tests.
        #[cfg(feature = "test-support")]
        Memory(Arc<Mutex<HashMap<String, String>>>),
    }

    impl std::fmt::Debug for Keychain {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::Os => f.write_str("Keychain::Os"),
                #[cfg(feature = "test-support")]
                Self::Memory(_) => f.write_str("Keychain::Memory"),
            }
        }
    }

    /// Keychains are equal when their secrets are the same ones.
    impl PartialEq for Keychain {
        fn eq(&self, other: &Self) -> bool {
            match (self, other) {
                (Self::Os, Self::Os) => true,
                #[cfg(feature = "test-support")]
                (Self::Memory(one), Self::Memory(other)) => Arc::ptr_eq(one, other),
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
            Self::Memory(Arc::default())
        }

        /// The secret kept as `account`, if any. The OS keychain is read once
        /// per account and process, so a reconnect doesn't wait on it again.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn get(&self, account: &str) -> Result<Option<String>, KeychainError> {
            match self {
                Self::Os => {
                    if let Some(known) = cache().get(account) {
                        return Ok(Some(known));
                    }
                    match entry(account)?.get_password() {
                        Ok(secret) => {
                            cache().insert(account.to_owned(), secret.clone());
                            Ok(Some(secret))
                        }
                        Err(keyring::Error::NoEntry) => Ok(None),
                        Err(error) => Err(failed(&error)),
                    }
                }
                #[cfg(feature = "test-support")]
                Self::Memory(map) => Ok(lock(map).get(account).cloned()),
            }
        }

        /// Keeps `secret` as `account`, over what was there.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn set(&self, account: &str, secret: &str) -> Result<(), KeychainError> {
            match self {
                Self::Os => {
                    // Forgotten first: a write that fails may have changed it.
                    cache().remove(account);
                    entry(account)?
                        .set_password(secret)
                        .map_err(|error| failed(&error))?;
                    cache().insert(account.to_owned(), secret.to_owned());
                    Ok(())
                }
                #[cfg(feature = "test-support")]
                Self::Memory(map) => {
                    lock(map).insert(account.to_owned(), secret.to_owned());
                    Ok(())
                }
            }
        }

        /// Forgets the secret kept as `account`; nothing kept is no error.
        ///
        /// # Errors
        ///
        /// As [`KeychainError`] says.
        pub fn delete(&self, account: &str) -> Result<(), KeychainError> {
            match self {
                Self::Os => {
                    cache().remove(account);
                    match entry(account)?.delete_credential() {
                        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                        Err(error) => Err(failed(&error)),
                    }
                }
                #[cfg(feature = "test-support")]
                Self::Memory(map) => {
                    lock(map).remove(account);
                    Ok(())
                }
            }
        }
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
    /// fails before this, in [`entry`]; one that is locked, or whose prompt
    /// the user dismissed, refuses access.
    fn failed(error: &keyring::Error) -> KeychainError {
        match error {
            keyring::Error::NoDefaultStore => KeychainError::Missing,
            keyring::Error::NoStorageAccess(why) => {
                KeychainError::Failed(format!("it is locked, or its prompt was dismissed ({why})"))
            }
            other => KeychainError::Failed(other.to_string()),
        }
    }

    /// The secrets this process read from the OS keychain, or kept there,
    /// by account.
    struct Cache(Mutex<HashMap<String, String>>);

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

    fn cache() -> &'static Cache {
        static CACHE: OnceLock<Cache> = OnceLock::new();
        CACHE.get_or_init(|| Cache(Mutex::default()))
    }

    fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        // A map whose writer panicked is still a map.
        mutex
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
