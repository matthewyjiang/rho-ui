use serde::{Deserialize, Serialize};
use std::{fs, path::Path};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
pub(super) struct Secret {
    pub(super) key: String,
    pub(super) sealed: Vec<u8>,
}

pub(super) fn write(dir: &Path, name: &str, value: &impl Serialize) -> Result<(), ()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| ())?;
    serde_json::to_writer(&mut tmp, value).map_err(|_| ())?;
    tmp.as_file().sync_all().map_err(|_| ())?;
    tmp.persist(dir.join(name)).map_err(|_| ())?;
    Ok(())
}

pub(super) fn identity(
    dir: &Path,
    unlock: impl FnOnce(&Secret) -> Result<String, ()>,
) -> Result<(String, String), ()> {
    let bytes = fs::read(dir.join("identity")).map_err(|_| ())?;
    let secret: Secret = serde_json::from_slice(&bytes).map_err(|_| ())?;
    let id = unlock(&secret)?;
    Uuid::parse_str(&id).map_err(|_| ())?;
    Ok((secret.key, id))
}

pub(super) fn provision(
    dir: &Path,
    prepare: impl FnOnce(&Path) -> Result<String, ()>,
) -> Result<String, ()> {
    let tmp = tempfile::tempdir_in(dir.parent().ok_or(())?).map_err(|_| ())?;
    let id = prepare(tmp.path())?;
    fs::rename(tmp.path(), dir).map_err(|_| ())?;
    Ok(id)
}

pub(super) fn existing(
    dir: &Path,
    unlock: impl FnOnce(&Secret) -> Result<String, ()>,
) -> Result<Option<(String, String)>, ()> {
    if dir.try_exists().map_err(|_| ())? {
        identity(dir, unlock).map(Some)
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_key_or_identity_is_not_a_new_install() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("pairing");
        let locked = |_: &Secret| Err(());
        let interrupted = provision(&dir, |tmp| {
            write(tmp, "machines", &Vec::<String>::new())?;
            Err(())
        });
        assert!(interrupted.is_err());
        assert!(matches!(existing(&dir, locked), Ok(None)));
        fs::create_dir(&dir).unwrap();
        assert!(existing(&dir, locked).is_err());
        let secret = Secret {
            key: String::new(),
            sealed: Vec::new(),
        };
        write(&dir, "identity", &secret).unwrap();
        assert!(existing(&dir, locked).is_err());
        assert!(existing(&dir, |_| Ok(String::new())).is_err());
        assert!(matches!(
            existing(&dir, |_| Ok(Uuid::new_v4().to_string())),
            Ok(Some(_))
        ));
    }

    #[test]
    fn interrupted_replacement_leaves_the_last_listing() {
        struct Interrupted;
        impl Serialize for Interrupted {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("interrupted"))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "machines", &[1, 2]).unwrap();
        assert!(write(dir.path(), "machines", &(3, Interrupted)).is_err());
        assert_eq!(fs::read(dir.path().join("machines")).unwrap(), b"[1,2]");
    }
}
