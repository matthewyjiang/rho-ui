use std::{fs, io::ErrorKind, path::Path};

use base64::{Engine, engine::general_purpose::STANDARD};
use rho_mobile_core::PairedMachine;
use serde_json::json;
use uuid::Uuid;

use super::SavedMachine;

#[derive(Debug)]
pub(crate) struct KeepError;
type Result<T> = std::result::Result<T, KeepError>;

pub(crate) trait Keychain {
    fn token(&self, account: &str) -> Result<Option<String>>;
    fn save(&self, account: &str, token: &str) -> Result<()>;
    fn delete(&self, account: &str) -> Result<()>;
    fn delete_push(&self, id: &str) -> Result<()>;
    fn push(&self, id: &str) -> Result<Option<Vec<u8>>>;
    fn create(&self, id: &str, data: &[u8]) -> Result<()>;
    fn replace(&self, id: &str, data: &[u8]) -> Result<()>;
}

pub(crate) fn read(path: &Path) -> Result<Vec<SavedMachine>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(_) => return Err(KeepError),
    };
    let rows: Vec<SavedMachine> = serde_json::from_slice(&bytes).map_err(|_| KeepError)?;
    if !rows.iter().all(SavedMachine::readable) {
        return Err(KeepError);
    }
    Ok(rows)
}

fn uuid() -> String {
    Uuid::new_v4().to_string().to_ascii_uppercase()
}

pub(crate) fn prepare(
    path: &Path,
    needs_id: bool,
    exclude: impl FnOnce(&Path) -> Result<()>,
) -> Result<String> {
    read(path)?;
    if !needs_id {
        return Ok(String::new());
    }
    let dir = path.with_file_name("Pairing");
    fs::create_dir_all(&dir).map_err(|_| KeepError)?;
    exclude(&dir)?;
    let file = dir.join("client-id");
    match fs::read_to_string(&file) {
        Ok(id) => Ok(id),
        Err(err) if err.kind() == ErrorKind::NotFound => {
            let id = uuid();
            write(&file, id.as_bytes())?;
            Ok(id)
        }
        Err(_) => Err(KeepError),
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    commit(path, bytes, || Ok(()))
}

fn commit(path: &Path, bytes: &[u8], before_rename: impl FnOnce() -> Result<()>) -> Result<()> {
    let dir = path.parent().ok_or(KeepError)?;
    fs::create_dir_all(dir).map_err(|_| KeepError)?;
    let tmp = path.with_extension("new");
    fs::write(&tmp, bytes).map_err(|_| KeepError)?;
    before_rename()?;
    fs::rename(tmp, path).map_err(|_| KeepError)
}

pub(crate) fn forget(path: &Path, keys: &impl Keychain, id: &str) -> Result<()> {
    let mut rows = read(path)?;
    let Some(index) = rows.iter().position(|row| row.id == id) else {
        return Ok(());
    };
    let machine = rows.remove(index);
    let bytes = serde_json::to_vec(&rows).map_err(|_| KeepError)?;
    // Leave the row available for retry until every deletion succeeds.
    // Delete the active token last, so a locked shared group can't strand it.
    commit(path, &bytes, || {
        let alternate = format!("{id}.alternate");
        let (inactive, active) = if machine.alternate_token {
            (id, alternate.as_str())
        } else {
            (alternate.as_str(), id)
        };
        keys.delete(inactive)?;
        keys.delete_push(id)?;
        keys.delete(active)
    })
}

pub(crate) fn recover(keys: &impl Keychain, machine: &SavedMachine) -> Result<Option<[u8; 32]>> {
    let Some(bytes) = keys.push(&machine.id)? else {
        return Ok(None);
    };
    let key = machine.committed_key(&bytes).ok_or(KeepError)?;
    if bytes.len() != key.len() {
        keys.replace(&machine.id, &key)?;
    }
    Ok(Some(key))
}

pub(crate) enum Change {
    Enable(bool),
    Receipt(super::Receipt),
}

pub(crate) fn change(
    path: &Path,
    keys: &impl Keychain,
    id: &str,
    credential: &str,
    change: Change,
) -> Result<()> {
    let mut rows = read(path)?;
    let machine = rows.iter_mut().find(|m| m.id == id).ok_or(KeepError)?;
    let token = keys.token(&machine.token_account())?.ok_or(KeepError)?;
    if super::fingerprint(&token) != credential {
        return Err(KeepError);
    }
    match change {
        Change::Enable(on) => machine.push_on = on,
        Change::Receipt(super::Receipt::Idle) if !machine.ownership(&token).cleanup_due => {
            return Ok(());
        }
        Change::Receipt(receipt) => machine.receipt(&token, receipt),
    }
    write(path, &serde_json::to_vec(&rows).map_err(|_| KeepError)?)
}

pub(crate) fn public_key(
    path: &Path,
    keys: &impl Keychain,
    id: &str,
    credential: &str,
) -> Result<String> {
    use x25519_dalek::{PublicKey, StaticSecret};
    let machine = read(path)?
        .into_iter()
        .find(|m| m.id == id && m.push_on)
        .ok_or(KeepError)?;
    let token = keys.token(&machine.token_account())?.ok_or(KeepError)?;
    if super::fingerprint(&token) != credential {
        return Err(KeepError);
    }
    let key = match recover(keys, &machine)? {
        Some(key) => StaticSecret::from(key),
        None => {
            let mut bytes = zeroize::Zeroizing::new([0; 32]);
            getrandom::fill(&mut *bytes).map_err(|_| KeepError)?;
            keys.create(id, &*bytes)?;
            StaticSecret::from(*bytes)
        }
    };
    if machine.ownership(&token).redeemed && !machine.ownership(&token).cleanup_due {
        change(
            path,
            keys,
            id,
            credential,
            Change::Receipt(super::Receipt::Attempted),
        )?;
    }
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(PublicKey::from(&key).as_bytes()))
}

pub(crate) fn keep(
    path: &Path,
    keys: &impl Keychain,
    paired: &PairedMachine,
) -> Result<SavedMachine> {
    let mut rows = read(path)?;
    let index = rows.iter().position(|row| row.address == paired.address);
    let i = index.unwrap_or_else(|| {
        rows.push(SavedMachine {
            id: uuid(),
            address: paired.address.clone(),
            ..Default::default()
        });
        rows.len() - 1
    });
    let machine = &mut rows[i];
    let previous = index.map(|_| machine.token_account());
    let alternate = machine.alternate_token;
    let push = if previous.is_some() {
        recover(keys, machine)?
    } else {
        None
    };
    let same = if let Some(account) = &previous {
        keys.token(account)?.as_ref() == Some(&paired.token)
    } else {
        false
    };
    machine.label.clone_from(&paired.name);
    machine.push_on &= push.is_some();
    if previous.is_some() && !same {
        machine.alternate_token = !alternate;
    }
    machine.record(&paired.token, paired.redeemed, same);
    let account = machine.token_account();
    let bytes = serde_json::to_vec(&rows).map_err(|_| KeepError)?;
    let machine = rows.swap_remove(i);
    if same {
        write(path, &bytes)?;
        return Ok(machine);
    }
    // The file selects both the token slot and the half of Swift's Rotation.
    keys.save(&account, &paired.token)?;
    let commit = || {
        let after = if let Some(before) = push {
            let mut after = [0; 32];
            getrandom::fill(&mut after).map_err(|_| KeepError)?;
            let rotation = json!({"alternate":alternate,"before":STANDARD.encode(before),"after":STANDARD.encode(after)});
            keys.replace(&machine.id, rotation.to_string().as_bytes())?;
            Some(after)
        } else {
            None
        };
        let save = || write(path, &bytes);
        #[cfg(target_os = "ios")]
        let save = || {
            if previous.is_some() {
                crate::saved::forget(&machine.id, alternate, || save().map_err(|_| ()))
                    .map_err(|_| KeepError)
            } else {
                save()
            }
        };
        let result = save();
        if let Some(key) = if result.is_ok() { after } else { push } {
            let _ = keys.replace(&machine.id, &key);
        }
        result
    };
    if let Err(e) = commit() {
        let _ = keys.delete(&account);
        return Err(e);
    }
    if let Some(old) = previous {
        let _ = keys.delete(&old);
    }
    Ok(machine)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashMap};

    #[derive(Default)]
    struct Keys {
        tokens: RefCell<HashMap<String, String>>,
        push: RefCell<HashMap<String, Vec<u8>>>,
        locked_push: bool,
    }
    impl Keychain for Keys {
        fn token(&self, a: &str) -> Result<Option<String>> {
            Ok(self.tokens.borrow().get(a).cloned())
        }
        fn save(&self, a: &str, t: &str) -> Result<()> {
            self.tokens.borrow_mut().insert(a.into(), t.into());
            Ok(())
        }
        fn delete(&self, a: &str) -> Result<()> {
            self.tokens.borrow_mut().remove(a);
            Ok(())
        }
        fn delete_push(&self, id: &str) -> Result<()> {
            if self.locked_push {
                return Err(KeepError);
            }
            self.push.borrow_mut().remove(id);
            Ok(())
        }
        fn push(&self, id: &str) -> Result<Option<Vec<u8>>> {
            Ok(self.push.borrow().get(id).cloned())
        }
        fn create(&self, id: &str, data: &[u8]) -> Result<()> {
            if self.locked_push || self.push.borrow().contains_key(id) {
                return Err(KeepError);
            }
            self.replace(id, data)
        }
        fn replace(&self, id: &str, data: &[u8]) -> Result<()> {
            self.push.borrow_mut().insert(id.into(), data.to_vec());
            Ok(())
        }
    }

    fn pairing() -> PairedMachine {
        PairedMachine {
            name: "studio".into(),
            address: "a".into(),
            token: "abc".into(),
            redeemed: true,
        }
    }

    /// A late answer cannot claim a replacement credential or restart a removed pairing.
    #[test]
    fn registration_follows_the_credential_and_reuses_the_key() {
        use super::super::{Receipt, fingerprint};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("machines.json");
        let mut keys = Keys::default();
        let mut paired = pairing();
        let id = keep(&path, &keys, &paired).unwrap().id;
        let old = fingerprint(&paired.token);
        let edit = |update| change(&path, &keys, &id, &old, update);
        edit(Change::Enable(true)).unwrap();
        let key = public_key(&path, &keys, &id, &old).unwrap();
        assert!(read(&path).unwrap()[0].ownership(&paired.token).cleanup_due);
        edit(Change::Receipt(Receipt::Registered)).unwrap();
        edit(Change::Enable(false)).unwrap();
        edit(Change::Receipt(Receipt::Idle)).unwrap();
        edit(Change::Enable(true)).unwrap();
        assert_eq!(public_key(&path, &keys, &id, &old).unwrap(), key);
        paired.token = "replacement".into();
        paired.redeemed = false;
        keep(&path, &keys, &paired).unwrap();
        assert!(edit(Change::Receipt(Receipt::Registered)).is_err());
        let new = fingerprint(&paired.token);
        assert_ne!(public_key(&path, &keys, &id, &new).unwrap(), key);
        assert!(!read(&path).unwrap()[0].ownership(&paired.token).cleanup_due);
        keys.locked_push = true;
        assert!(forget(&path, &keys, &id).is_err());
        keys.locked_push = false;
        forget(&path, &keys, &id).unwrap();
        assert!(
            change(
                &path,
                &keys,
                &id,
                &new,
                Change::Receipt(Receipt::Registered)
            )
            .is_err()
        );
    }

    /// A failed shared-key deletion must leave a retryable pairing.
    #[test]
    fn forget_retries_without_touching_the_other_pairing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("machines.json");
        let mut keys = Keys {
            locked_push: true,
            ..Default::default()
        };
        let file = br#"[
            {"id":"A","address":"a","label":"","alternateToken":true},
            {"id":"B","address":"b","label":"","extra":42}
        ]"#;
        fs::write(&path, file).unwrap();
        for id in ["A", "B"] {
            keys.save(id, "first").unwrap();
            keys.save(&format!("{id}.alternate"), "second").unwrap();
            keys.replace(id, &[1; 32]).unwrap();
        }
        assert!(forget(&path, &keys, "A").is_err());
        assert_eq!(fs::read(&path).unwrap(), file);
        assert!(keys.token("A.alternate").unwrap().is_some());
        keys.locked_push = false;
        forget(&path, &keys, "A").unwrap();
        forget(&path, &keys, "A").unwrap();
        assert!(keys.token("A").unwrap().is_none());
        assert!(keys.token("A.alternate").unwrap().is_none());
        assert!(keys.push("A").unwrap().is_none());
        let rows = read(&path).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "B");
        assert_eq!(rows[0].extra["extra"], 42);
        assert!(keys.token("B").unwrap().is_some());
        assert!(keys.token("B.alternate").unwrap().is_some());
        assert!(keys.push("B").unwrap().is_some());
    }

    /// A reusable token needs confirmation, and a replacement inherits nothing.
    #[test]
    fn cleanup_follows_the_receipt_for_the_current_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("machines.json");
        let keys = Keys::default();
        let paired = pairing();
        keys.save("A", &paired.token).unwrap();
        for (receipt, redeemed, due) in [
            ("registered", false, true),
            ("attempted", false, false),
            ("attempted", true, true),
            ("idle", true, false),
        ] {
            let file = json!([{
                "id":"A", "address":"a", "label":"",
                "pushRecord": {
                    "fingerprint": "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=",
                    "redeemed": redeemed, "receipt": receipt
                }
            }]);
            fs::write(&path, file.to_string()).unwrap();
            let saved = read(&path).unwrap().remove(0);
            let stale = saved.ownership("different");
            assert!(!stale.redeemed && !stale.cleanup_due);
            let kept = keep(&path, &keys, &paired).unwrap();
            for row in [saved, kept] {
                let ownership = row.ownership(&paired.token);
                assert_eq!((ownership.redeemed, ownership.cleanup_due), (redeemed, due));
            }
        }
    }

    #[test]
    fn re_pair_commits_both_keys_with_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("machines.json");
        let keys = Keys::default();
        keys.save("A", "old").unwrap();
        keys.replace("A", &[1; 32]).unwrap();
        let swift=br#"[{"id":"A","address":"a","label":"old","daemonId":"d","pushOn":true,"extra":1},{"id":"B","address":"b","label":"second"}]"#;
        fs::write(&path, swift).unwrap();
        fs::create_dir(path.with_extension("new")).unwrap();
        assert!(keep(&path, &keys, &pairing()).is_err());
        assert_eq!(fs::read(&path).unwrap(), swift);
        assert_eq!(keys.token("A").unwrap().as_deref(), Some("old"));
        assert_eq!(keys.push("A").unwrap().unwrap(), [1; 32]);
        fs::remove_dir(path.with_extension("new")).unwrap();
        let machine = keep(&path, &keys, &pairing()).unwrap();
        assert_eq!(machine.token_account(), "A.alternate");
        assert!(keys.token("A").unwrap().is_none());
        let key = keys.push("A").unwrap().unwrap();
        assert_ne!(key, [1; 32]);
        keep(&path, &keys, &pairing()).unwrap();
        assert_eq!(keys.push("A").unwrap().unwrap(), key);
        let rows: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            rows[0],
            json!({"id":"A","address":"a","label":"studio","daemonId":"d","pushOn":true,"extra":1,"alternateToken":true,"pushRecord":{"fingerprint":"ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=","receipt":"idle","redeemed":true}})
        );
        assert_eq!(rows[1]["id"], "B");
    }

    #[test]
    fn new_machine_keeps_the_installation_identity_and_no_token_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("machines.json");
        let client = prepare(&path, true, |_| Ok(())).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("Pairing/client-id")).unwrap(),
            client
        );
        let keys = Keys::default();
        let machine = keep(&path, &keys, &pairing()).unwrap();
        assert_eq!(machine.token_account(), machine.id);
        assert_eq!(keys.token(&machine.id).unwrap().as_deref(), Some("abc"));
        assert_eq!(prepare(&path, true, |_| Ok(())).unwrap(), client);
        let file: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(file[0].get("token").is_none());
        assert_eq!(file[0]["pushOn"], false);
    }

    #[test]
    fn unreadable_file_blocks_redemption_and_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("machines.json");
        fs::write(&path, "[{}").unwrap();
        assert!(read(&path).is_err());
        assert!(prepare(&path, true, |_| Ok(())).is_err());
        let keys = Keys::default();
        assert!(keep(&path, &keys, &pairing()).is_err());
        assert!(keys.tokens.borrow().is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "[{}");
    }
}
