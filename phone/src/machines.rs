use rho_mobile_core::BridgeRefusal;

#[cfg(target_os = "android")]
mod android;
#[cfg(all(test, target_os = "linux"))]
#[path = "machines/android/files.rs"]
mod android_files;
#[cfg(target_os = "android")]
pub(crate) use android::{forget, keep, load, prepare, private_dir};

#[derive(Clone, PartialEq)]
#[cfg_attr(target_os = "android", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct SavedMachine {
    pub id: String,
    pub address: String,
    pub label: String,
    #[cfg(target_os = "ios")]
    pub push_on: bool,
    #[cfg(target_os = "ios")]
    pub credential: String,
    #[cfg(target_os = "ios")]
    pub ownership: rho_mobile_core::PushOwnership,
}

#[cfg_attr(
    not(any(target_os = "ios", target_os = "android")),
    allow(dead_code, reason = "only phones read saved credentials")
)]
pub(crate) enum Token {
    Kept(String),
    Refused(BridgeRefusal),
}

pub(crate) type Listing = Vec<(SavedMachine, Token)>;

#[cfg(target_os = "ios")]
pub(crate) static STORE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(target_os = "ios")]
pub(crate) fn forget(id: &str) -> Result<(), ()> {
    use crate::phone;
    let _store = STORE.lock().map_err(|_| ())?;
    let path = phone::machines_path();
    let alternate = phone::keep::read(&path)
        .map_err(|_| ())?
        .iter()
        .any(|machine| machine.id == id && machine.alternate_token);
    crate::saved::forget(id, alternate, || {
        phone::keep::forget(&path, &phone::keychain::Device, id).map_err(|_| ())
    })
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(crate) fn forget(_: &str) -> Result<(), ()> {
    Ok(())
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(crate) fn load() -> Result<Listing, ()> {
    Ok(Vec::new())
}

#[cfg(target_os = "ios")]
pub(crate) fn load() -> Result<Listing, ()> {
    use crate::phone;
    use phone::keep::Keychain;
    let _store = STORE.lock().map_err(|_| ())?;
    Ok(phone::keep::read(&phone::machines_path())
        .map_err(|_| ())?
        .into_iter()
        .map(|machine| {
            let mut credential = String::new();
            let mut ownership = rho_mobile_core::PushOwnership::default();
            let token = match phone::keychain::Device.token(&machine.token_account()) {
                Ok(Some(value)) => {
                    let _ = phone::keep::recover(&phone::keychain::Device, &machine);
                    credential = phone::fingerprint(&value);
                    ownership = machine.ownership(&value);
                    Token::Kept(value)
                }
                Ok(None) => Token::Refused(BridgeRefusal::NoToken),
                Err(_) => Token::Refused(BridgeRefusal::Keychain(
                    rho_mobile_core::KeychainError::Locked,
                )),
            };
            (
                SavedMachine {
                    id: machine.id,
                    address: machine.address,
                    label: machine.label,
                    ownership,
                    credential,
                    push_on: machine.push_on,
                },
                token,
            )
        })
        .collect())
}

#[cfg(target_os = "ios")]
pub(crate) fn prepare(needs_id: bool) -> Result<String, crate::phone::keep::KeepError> {
    use crate::phone;
    phone::keep::prepare(
        &phone::machines_path(),
        needs_id,
        phone::exclude_from_backup,
    )
}

#[cfg(target_os = "ios")]
pub(crate) fn keep(
    paired: &rho_mobile_core::PairedMachine,
) -> Result<SavedMachine, crate::phone::keep::KeepError> {
    use crate::phone;
    let _store = STORE.lock().map_err(|_| phone::keep::KeepError)?;
    let machine = phone::keep::keep(&phone::machines_path(), &phone::keychain::Device, paired)?;
    Ok(SavedMachine {
        push_on: machine.push_on,
        credential: phone::fingerprint(&paired.token),
        ownership: machine.ownership(&paired.token),
        id: machine.id,
        address: machine.address,
        label: machine.label,
    })
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(crate) fn prepare(_: bool) -> Result<String, ()> {
    #[cfg(test)]
    return Ok("phone".into());
    #[cfg(not(test))]
    Err(())
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(crate) fn keep(paired: &rho_mobile_core::PairedMachine) -> Result<SavedMachine, ()> {
    Ok(SavedMachine {
        id: paired.address.clone(),
        address: paired.address.clone(),
        label: paired.name.clone(),
    })
}
