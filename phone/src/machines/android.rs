mod files;
mod keystore;
pub(crate) use keystore::private_dir;

use files::{Secret, identity, write};

use super::{BridgeRefusal, Listing, SavedMachine, Token};
use rho_mobile_core::PairedMachine;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path, sync::Mutex};
use uuid::Uuid;

static STORE: Mutex<()> = Mutex::new(());
const IDENTITY: &[u8] = b"rho-installation";
const STORAGE_ERROR: &str = "Can't access saved machines. Try again.";

impl Secret {
    fn new(key: &str, aad: &[u8], value: &str) -> Result<Self, ()> {
        let secret = Self {
            key: key.to_owned(),
            sealed: keystore::seal(key, aad, value.as_bytes())?,
        };
        if secret.read(aad)? != value {
            return Err(());
        }
        Ok(secret)
    }

    fn read(&self, aad: &[u8]) -> Result<String, ()> {
        String::from_utf8(keystore::open(&self.key, aad, &self.sealed)?).map_err(|_| ())
    }
}

#[derive(Serialize, Deserialize)]
struct Row {
    machine: SavedMachine,
    token: Secret,
}

fn binding(machine: &SavedMachine) -> Result<Vec<u8>, ()> {
    serde_json::to_vec(machine).map_err(|_| ())
}

impl Row {
    fn token(&self) -> Result<String, ()> {
        self.token.read(&binding(&self.machine)?)
    }
}

fn rows(dir: &Path) -> Result<Vec<Row>, ()> {
    let bytes = fs::read(dir.join("machines")).map_err(|_| ())?;
    serde_json::from_slice(&bytes).map_err(|_| ())
}

fn unlock(secret: &Secret) -> Result<String, ()> {
    secret.read(IDENTITY)
}

pub(crate) fn load() -> Result<Listing, ()> {
    let _lock = STORE.lock().map_err(|_| ())?;
    let dir = keystore::directory()?;
    if !dir.try_exists().map_err(|_| ())? {
        return Ok(Vec::new());
    }
    let unlocked = identity(&dir, unlock).is_ok();
    Ok(rows(&dir)?
        .into_iter()
        .map(|row| {
            let token = match unlocked.then(|| row.token()).transpose() {
                Ok(Some(token)) => Token::Kept(token),
                _ => Token::Refused(BridgeRefusal::NoToken),
            };
            (row.machine, token)
        })
        .collect())
}

pub(crate) fn forget(id: &str) -> Result<(), ()> {
    let _lock = STORE.lock().map_err(|_| ())?;
    let dir = keystore::directory()?;
    let mut saved = rows(&dir)?;
    saved.retain(|row| row.machine.id != id);
    write(&dir, "machines", &saved)
}

pub(crate) fn keep(paired: &PairedMachine) -> Result<SavedMachine, ()> {
    let _lock = STORE.lock().map_err(|_| ())?;
    let dir = keystore::directory()?;
    let (key, _) = identity(&dir, unlock)?;
    let mut saved = rows(&dir)?;
    let id = saved
        .iter()
        .find(|row| row.machine.address == paired.address)
        .map_or_else(|| Uuid::new_v4().to_string(), |row| row.machine.id.clone());
    let machine = SavedMachine {
        id,
        address: paired.address.clone(),
        label: paired.name.clone(),
    };
    let token = Secret::new(&key, &binding(&machine)?, &paired.token)?;
    saved.retain(|row| row.machine.id != machine.id);
    saved.push(Row {
        machine: machine.clone(),
        token,
    });
    write(&dir, "machines", &saved)?;
    Ok(machine)
}

#[derive(Clone, Copy, PartialEq)]
enum Recovery {
    Identity,
    Credential,
    Both,
}

enum Preparation {
    Ready(String),
    Unreadable(Recovery),
}

fn create_identity(dir: &Path) -> Result<String, ()> {
    // A fresh alias never overwrites a temporarily inaccessible key used by other rows.
    let key = format!("rho.pairing.{}", Uuid::new_v4());
    keystore::generate(&key)?;
    let id = Uuid::new_v4().to_string();
    let secret = Secret::new(&key, IDENTITY, &id)?;
    write(dir, "identity", &secret)?;
    Ok(identity(dir, unlock)?.1)
}

fn check(address: &str, confirmed: Option<Recovery>) -> Result<Preparation, ()> {
    let _lock = STORE.lock().map_err(|_| ())?;
    let dir = keystore::directory()?;
    let existing = files::existing(&dir, unlock);
    if matches!(existing, Ok(None)) {
        return files::provision(&dir, |tmp| {
            write(tmp, "machines", &Vec::<Row>::new())?;
            create_identity(tmp)
        })
        .map(Preparation::Ready);
    }
    let saved = rows(&dir)?;
    let unreadable = saved
        .iter()
        .any(|row| row.machine.address == address && row.token().is_err());
    let recovery = match (existing.is_err(), unreadable) {
        (true, true) => Some(Recovery::Both),
        (true, false) => Some(Recovery::Identity),
        (false, true) => Some(Recovery::Credential),
        (false, false) => None,
    };
    if let Some(reason) = recovery
        && confirmed != Some(reason)
    {
        return Ok(Preparation::Unreadable(reason));
    }
    // Check atomic replacement before spending a one-time code.
    write(&dir, "machines", &saved)?;
    let id = match existing {
        Ok(Some((key, id))) => {
            Secret::new(&key, IDENTITY, &id)?;
            id
        }
        Err(()) => create_identity(&dir)?,
        Ok(None) => return Err(()),
    };
    Ok(Preparation::Ready(id))
}

pub(crate) async fn prepare(address: &str) -> Result<String, &'static str> {
    let recovery = match check(address, None).map_err(|_| STORAGE_ERROR)? {
        Preparation::Ready(id) => return Ok(id),
        Preparation::Unreadable(recovery) => recovery,
    };
    let message = match recovery {
        Recovery::Both => {
            "Can’t read this phone’s identity or this machine’s credentials. Pairing again replaces both."
        }
        Recovery::Identity => "Can't read this phone's identity. Pairing again creates a new one.",
        Recovery::Credential => {
            "Can't read this machine's credentials. Pairing again replaces them."
        }
    };
    let confirmed = nsh_base::alert_dialog()
        .title("Pair again?")
        .description(message)
        .cancel("cancel", "Cancel")
        .destructive("pair", "Pair again")
        .show()
        .await
        .is_ok_and(|answer| answer.action.as_deref() == Some("pair"));
    if confirmed && let Ok(Preparation::Ready(id)) = check(address, Some(recovery)) {
        return Ok(id);
    }
    Err(STORAGE_ERROR)
}
