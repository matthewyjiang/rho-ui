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

#[cfg(keychain)]
pub use self::native::Keychain;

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

    /// What the keychain names rho-ui's secrets under.
    const SERVICE: &str = "rho-ui";

    /// The secrets' store: the OS keychain, or for tests, memory.
    #[derive(Clone)]
    pub enum Keychain {
        /// The OS keychain.
        Os,
        /// A map in memory, shared by its clones: for tests.
        #[cfg(feature = "test-support")]
        Memory(Arc<Mutex<Memory>>),
    }

    /// A keychain in memory: its secrets, and how every call fails while
    /// [`Keychain::fail_with`] says so.
    #[cfg(feature = "test-support")]
    #[derive(Debug, Default)]
    pub struct Memory {
        secrets: HashMap<String, String>,
        failing: Option<KeychainError>,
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

        /// Makes every call to this memory keychain fail with `error`, as
        /// one that is locked does, until `None`: for tests.
        ///
        /// # Panics
        ///
        /// On the OS keychain.
        #[cfg(feature = "test-support")]
        pub fn fail_with(&self, error: Option<KeychainError>) {
            let Self::Memory(memory) = self else {
                panic!("only a memory keychain fails on demand");
            };
            lock(memory).failing = error;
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
                Self::Memory(memory) => Ok(lock(memory).secrets()?.get(account).cloned()),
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
                Self::Memory(memory) => {
                    lock(memory)
                        .secrets()?
                        .insert(account.to_owned(), secret.to_owned());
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
                Self::Memory(memory) => {
                    lock(memory).secrets()?.remove(account);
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

    #[cfg(all(
        test,
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    mod tests {
        use super::*;

        /// The Secret Service locked, or its prompt dismissed, reads as
        /// locked; its other refusal, no default keyring, as a failure.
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
    }
}
