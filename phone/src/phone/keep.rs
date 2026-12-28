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
    fn delete(&self, account: &str);
    fn push(&self, id: &str) -> Result<Option<Vec<u8>>>;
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
    let dir = path.parent().ok_or(KeepError)?;
    fs::create_dir_all(dir).map_err(|_| KeepError)?;
    let tmp = path.with_extension("new");
    fs::write(&tmp, bytes).map_err(|_| KeepError)?;
    fs::rename(tmp, path).map_err(|_| KeepError)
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
        let result = write(path, &bytes);
        if let Some(key) = if result.is_ok() { after } else { push } {
            let _ = keys.replace(&machine.id, &key);
        }
        result
    };
    if let Err(e) = commit() {
        keys.delete(&account);
        return Err(e);
    }
    if let Some(old) = previous {
        keys.delete(&old);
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
        push: RefCell<Vec<u8>>,
    }
    impl Keychain for Keys {
        fn token(&self, a: &str) -> Result<Option<String>> {
            Ok(self.tokens.borrow().get(a).cloned())
        }
        fn save(&self, a: &str, t: &str) -> Result<()> {
            self.tokens.borrow_mut().insert(a.into(), t.into());
            Ok(())
        }
        fn delete(&self, a: &str) {
            self.tokens.borrow_mut().remove(a);
        }
        fn push(&self, _: &str) -> Result<Option<Vec<u8>>> {
            Ok(Some(self.push.borrow().clone()))
        }
        fn replace(&self, _: &str, data: &[u8]) -> Result<()> {
            self.push.replace(data.to_vec());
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
        assert_eq!(keys.push.borrow().as_slice(), [1; 32]);
        fs::remove_dir(path.with_extension("new")).unwrap();
        let machine = keep(&path, &keys, &pairing()).unwrap();
        assert_eq!(machine.token_account(), "A.alternate");
        assert!(keys.token("A").unwrap().is_none());
        let key = keys.push.borrow().clone();
        assert_ne!(key, [1; 32]);
        keep(&path, &keys, &pairing()).unwrap();
        assert_eq!(*keys.push.borrow(), key);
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
