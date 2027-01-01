//! Private composer text, independent of the lifetime of a session page.

use nsh_core::prelude::*;
use rho_mobile_core::{Client, ConnectionState, PromptKey, Reply};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum BoxId {
    New,
    Session { machine: String, session: String },
}

impl BoxId {
    pub fn unconfirmed(&self) -> bool {
        store().is_some_and(|s| {
            s.with(|drafts| {
                drafts
                    .iter()
                    .any(|d| &d.target == self && d.pending.as_ref().is_some_and(|p| !p.live))
            })
            .unwrap_or_default()
        })
    }

    pub fn restore(&self) -> (String, bool, Option<Reply>) {
        store().map(|s| s.restore(self)).unwrap_or_default()
    }

    pub fn sending(
        &self,
        send: &crate::session::Submission,
        later: &str,
        attached: bool,
        reply: Option<Reply>,
    ) -> Result<(), ()> {
        store().map_or(Ok(()), |s| s.sending(self, send, later, attached, reply))
    }

    pub fn uploading(&self, send: &crate::session::Submission) -> Result<(), ()> {
        store().map_or(Ok(()), |s| s.uploading(self, send))
    }

    /// The upload of `send`, saved by [`Self::uploading`] or [`Self::first`],
    /// goes out now as `key`: from here a restart has to ask what became of it.
    pub fn dispatching(
        &self,
        send: &crate::session::Submission,
        key: &PromptKey,
    ) -> Result<(), ()> {
        store().map_or(Ok(()), |s| s.dispatching(self, send, key))
    }

    pub fn first(&self, send: &crate::session::Submission, upload: bool) -> Result<(), ()> {
        store().map_or(Ok(()), |s| s.first(self, send, upload))
    }

    pub fn settle(&self, send: &crate::session::Submission, accepted: bool) -> Result<(), ()> {
        store().map_or(Ok(()), |s| s.settle(self, send, accepted))
    }

    pub fn return_held(&self, text: &str, reply: Option<Reply>) -> Result<(), ()> {
        store().map_or(Ok(()), |s| s.return_held(self, text, reply))
    }

    pub fn save(&self, text: &str, attached: bool, reply: Option<Reply>) -> Result<(), ()> {
        store().map_or(Ok(()), |s| s.write(self, text, attached, reply, None))
    }
}

#[cfg(target_os = "ios")]
fn store() -> Option<&'static Store> {
    static SAVED: std::sync::OnceLock<Store> = std::sync::OnceLock::new();
    Some(SAVED.get_or_init(|| {
        Store::open(
            crate::phone::machines_path()
                .with_file_name("Drafts")
                .join("text.json"),
        )
    }))
}

#[cfg(not(any(target_os = "ios", test)))]
fn store() -> Option<&'static Store> {
    None
}

#[cfg(all(test, not(target_os = "ios")))]
use tests::store;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Pending {
    #[serde(skip)]
    live: bool,
    #[serde(default)]
    attached: bool,
    text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "read_reply"
    )]
    reply: Option<Reply>,
    // A damaged receipt must not make the text unreadable.
    #[serde(default)]
    key: serde_json::Value,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Draft {
    target: BoxId,
    #[serde(skip)]
    upload: Option<PromptKey>,
    #[serde(default)]
    attached: bool,
    text: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "read_reply"
    )]
    reply: Option<Reply>,
    pending: Option<Pending>,
}

// A damaged or newer quote must not make the whole draft file unreadable.
fn read_reply<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Reply>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(deserializer)?).ok())
}

impl Draft {
    fn upload(target: &BoxId, send: &crate::session::Submission) -> Self {
        Self {
            target: target.clone(),
            text: send.text.clone(),
            reply: send.reply.clone(),
            attached: true,
            pending: None,
            upload: Some(send.key.clone()),
        }
    }

    fn visible(&self) -> String {
        match &self.pending {
            Some(send) => crate::session::joined(send.text.clone(), &self.text),
            None => self.text.clone(),
        }
    }
}

// Only check keys loaded at startup, never a live submission.
pub(crate) fn recover(
    live: crate::live::Live,
    update: impl Fn(u64, &str, &str, String) + Copy + 'static,
) {
    let Some(store) = store() else { return };
    for draft in store.pending() {
        let BoxId::Session { machine, session } = draft.target.clone() else {
            continue;
        };
        let target = draft.target;
        let owner = Owner::current();
        let id = machine.clone();
        let connected = computed(move || {
            live.machines().with(|rows| {
                rows.iter()
                    .any(|r| r.saved.id == id && r.state == ConnectionState::Connected)
            })
        });
        effect(move || {
            if !connected.get() {
                return;
            }
            let client = live.client.get();
            let Some(pairing) = client.machine_pairing(&machine) else {
                return;
            };
            let Some(draft) = store
                .with(|drafts| {
                    drafts
                        .iter()
                        .find(|d| d.target == target && d.pending.as_ref().is_some_and(|p| !p.live))
                        .cloned()
                })
                .ok()
                .flatten()
            else {
                return;
            };
            let (machine, session) = (machine.clone(), session.clone());
            owner.run(|| {
                spawn(async move {
                    if let Some(text) = store.check(&client, &draft).await
                        && client.machine_pairing(&machine) == Some(pairing)
                    {
                        update(pairing, &machine, &session, text);
                    }
                })
            });
        });
    }
}

#[cfg(target_os = "ios")]
pub(crate) fn forget(
    machine: &str,
    alternate: bool,
    commit: impl FnOnce() -> Result<(), ()>,
) -> Result<(), ()> {
    store().ok_or(())?.forget(machine, alternate, commit)
}

#[cfg(any(test, target_os = "ios"))]
// The machine file selects the active keychain slot, even after a crash.
#[derive(Serialize, Deserialize)]
struct Rotation {
    machine: String,
    alternate: bool,
    drafts: Vec<Draft>,
}

#[cfg(any(test, target_os = "ios"))]
impl Rotation {
    fn finish(mut self, active: Option<bool>) -> Vec<Draft> {
        if active != Some(self.alternate) {
            self.drafts.retain(|draft| {
                !matches!(&draft.target, BoxId::Session { machine, .. } if *machine == self.machine)
            });
        }
        self.drafts
    }
}

pub(crate) struct Store {
    file: PathBuf,
    drafts: Mutex<Option<Vec<Draft>>>,
}

impl Store {
    #[cfg(any(test, target_os = "ios"))]
    pub fn open(file: PathBuf) -> Self {
        let _ = fs::remove_file(file.with_extension("new"));
        Self {
            file,
            drafts: Mutex::new(None),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut Vec<Draft>) -> T) -> Result<T, ()> {
        let mut cache = self.drafts.lock().map_err(|_| ())?;
        if let Some(drafts) = cache.as_mut() {
            return Ok(f(drafts));
        }
        let drafts = match fs::read(&self.file) {
            Ok(data) => {
                #[cfg(target_os = "ios")]
                if let Ok(rotation) = serde_json::from_slice::<Rotation>(&data) {
                    let rows =
                        crate::phone::keep::read(&crate::phone::machines_path()).map_err(|_| ())?;
                    let active = rows
                        .iter()
                        .find(|row| row.id == rotation.machine)
                        .map(|row| row.alternate_token);
                    let drafts = rotation.finish(active);
                    let _ = self.persist(&drafts);
                    return Ok(f(cache.insert(drafts)));
                }
                serde_json::from_slice(&data).unwrap_or_default()
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return Err(()),
        };
        Ok(f(cache.insert(drafts)))
    }

    #[cfg(test)]
    fn text(&self, target: &BoxId) -> String {
        self.restore(target).0
    }

    fn restore(&self, target: &BoxId) -> (String, bool, Option<Reply>) {
        self.with(|drafts| {
            drafts.iter().find(|d| &d.target == target).map(|d| {
                (
                    d.visible(),
                    d.attached || d.pending.as_ref().is_some_and(|p| p.attached),
                    match target {
                        BoxId::New => None,
                        BoxId::Session { machine, session } => d
                            .pending
                            .as_ref()
                            .and_then(|p| p.reply.as_ref())
                            .or(d.reply.as_ref())
                            .filter(|r| r.belongs_to(machine, session))
                            .cloned(),
                    },
                )
            })
        })
        .ok()
        .flatten()
        .unwrap_or_default()
    }

    #[cfg(test)]
    fn replace(&self, target: &BoxId, text: &str) -> Result<(), ()> {
        self.write(target, text, false, None, None)
    }

    fn sending(
        &self,
        target: &BoxId,
        send: &crate::session::Submission,
        later: &str,
        attached: bool,
        reply: Option<Reply>,
    ) -> Result<(), ()> {
        let pending = Pending {
            live: true,
            attached: !send.attachments.is_empty(),
            text: send.text.clone(),
            reply: send.reply.clone(),
            key: serde_json::to_value(&send.key).map_err(|_| ())?,
        };
        self.write(
            target,
            later,
            attached && !pending.attached,
            reply,
            Some(pending),
        )
    }

    fn uploading(&self, target: &BoxId, send: &crate::session::Submission) -> Result<(), ()> {
        self.change(|drafts| {
            drafts.retain(|draft| &draft.target != target);
            drafts.push(Draft::upload(target, send));
        })
    }

    fn dispatching(
        &self,
        target: &BoxId,
        send: &crate::session::Submission,
        key: &PromptKey,
    ) -> Result<(), ()> {
        let key = serde_json::to_value(key).map_err(|_| ())?;
        self.change(|drafts| {
            if let Some(row) = drafts
                .iter_mut()
                .find(|d| &d.target == target && d.upload.as_ref() == Some(&send.key))
            {
                row.pending = Some(Pending {
                    live: true,
                    attached: std::mem::take(&mut row.attached),
                    text: std::mem::take(&mut row.text),
                    reply: row.reply.take(),
                    key,
                });
            }
        })
    }

    fn first(
        &self,
        target: &BoxId,
        send: &crate::session::Submission,
        upload: bool,
    ) -> Result<(), ()> {
        let key = serde_json::to_value(&send.key).map_err(|_| ())?;
        self.change(|drafts| {
            drafts.retain(|d| d.target != BoxId::New);
            let attached = upload || !send.attachments.is_empty();
            if (attached || !send.text.is_empty()) && !drafts.iter().any(|d| &d.target == target) {
                if upload {
                    drafts.push(Draft::upload(target, send));
                    return;
                }
                drafts.push(Draft {
                    target: target.clone(),
                    upload: None,
                    attached: false,
                    text: String::new(),
                    reply: None,
                    pending: Some(Pending {
                        live: true,
                        attached,
                        text: send.text.clone(),
                        reply: None,
                        key,
                    }),
                });
            }
        })
    }

    fn settle(
        &self,
        target: &BoxId,
        send: &crate::session::Submission,
        accepted: bool,
    ) -> Result<(), ()> {
        let key = serde_json::to_value(&send.key).map_err(|_| ())?;
        self.change(|drafts| {
            if let Some(index) = drafts.iter().position(|d| {
                &d.target == target
                    && (d.upload.as_ref() == Some(&send.key)
                        || d.pending.as_ref().is_some_and(|p| p.key == key))
            }) {
                let original = drafts.remove(index);
                if !accepted && !drafts.iter().any(|d| d.target == BoxId::New) {
                    drafts.push(Draft {
                        target: BoxId::New,
                        upload: None,
                        attached: original.attached
                            || original.pending.is_some_and(|p| p.attached)
                            || !send.attachments.is_empty(),
                        text: send.text.clone(),
                        reply: None,
                        pending: None,
                    });
                }
            }
        })
    }

    fn pending(&self) -> Vec<Draft> {
        self.with(|drafts| {
            drafts
                .iter()
                .filter(|d| d.pending.is_some())
                .cloned()
                .collect()
        })
        .unwrap_or_default()
    }

    async fn check(&self, client: &Client, draft: &Draft) -> Option<String> {
        let BoxId::Session { machine, session } = &draft.target else {
            return None;
        };
        if !self.with(|drafts| drafts.contains(draft)).ok()? {
            return None;
        }
        let pairing = client.machine_pairing(machine)?;
        let key = serde_json::from_value::<PromptKey>(draft.pending.as_ref()?.key.clone()).ok()?;
        let known = client.steer_known(machine, session, &key).await.ok()?;
        if client.machine_pairing(machine) != Some(pairing) {
            return None;
        }
        if !known {
            self.with(|drafts| {
                if let Some(pending) = drafts
                    .iter_mut()
                    .find(|d| d.target == draft.target && d.pending == draft.pending)
                    .and_then(|d| d.pending.as_mut())
                {
                    pending.live = true;
                }
            })
            .ok()?;
            return None;
        }
        self.confirm(draft)
    }

    fn return_held(&self, target: &BoxId, text: &str, reply: Option<Reply>) -> Result<(), ()> {
        self.change(|drafts| {
            if let Some(row) = drafts.iter_mut().find(|d| &d.target == target) {
                row.text = text.to_owned();
                row.reply = reply;
            }
        })
    }

    fn confirm(&self, draft: &Draft) -> Option<String> {
        let mut result = None;
        self.change(|drafts| {
            if let Some(index) = drafts
                .iter()
                .position(|d| d.target == draft.target && d.pending == draft.pending)
            {
                let current = &drafts[index];
                result = Some(current.text.clone());
                if current.text.is_empty() && current.reply.is_none() && !current.attached {
                    drafts.remove(index);
                } else {
                    drafts[index].pending = None;
                }
            }
        })
        .ok()?;
        result
    }

    fn write(
        &self,
        target: &BoxId,
        text: &str,
        attached: bool,
        reply: Option<Reply>,
        pending: Option<Pending>,
    ) -> Result<(), ()> {
        self.change(|drafts| {
            drafts.retain(|draft| &draft.target != target);
            if attached || !text.is_empty() || reply.is_some() || pending.is_some() {
                drafts.push(Draft {
                    target: target.clone(),
                    upload: None,
                    attached,
                    text: text.to_owned(),
                    reply,
                    pending,
                });
            }
        })
    }

    #[cfg(any(test, target_os = "ios"))]
    fn forget(
        &self,
        machine: &str,
        alternate: bool,
        commit: impl FnOnce() -> Result<(), ()>,
    ) -> Result<(), ()> {
        self.with(|current| {
            let rotation = Rotation {
                machine: machine.into(),
                alternate,
                drafts: current.clone(),
            };
            self.persist_json(&rotation)?;
            let result = commit();
            if result.is_ok() {
                *current = rotation.finish(None);
            }
            // If cleanup fails, startup resolves the staged file from the committed slot.
            let _ = self.persist(current);
            result
        })?
    }

    fn change(&self, edit: impl FnOnce(&mut Vec<Draft>)) -> Result<(), ()> {
        self.with(|current| {
            let mut drafts = current.clone();
            edit(&mut drafts);
            if drafts != *current {
                self.persist(&drafts)?;
                *current = drafts;
            }
            Ok(())
        })?
    }
    fn persist(&self, drafts: &[Draft]) -> Result<(), ()> {
        if drafts.is_empty() {
            return match fs::remove_file(&self.file) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err(()),
            };
        }
        self.persist_json(&drafts)
    }

    fn persist_json(&self, drafts: &impl Serialize) -> Result<(), ()> {
        let directory = self.file.parent().ok_or(())?;
        fs::create_dir_all(directory).map_err(|_| ())?;
        #[cfg(target_os = "ios")]
        crate::phone::exclude_from_backup(directory).map_err(|_| ())?;
        let tmp = self.file.with_extension("new");
        let bytes = serde_json::to_vec(drafts).map_err(|_| ())?;
        fs::write(&tmp, bytes)
            .and_then(|()| fs::rename(&tmp, &self.file))
            .map_err(|_| ())
    }
}

#[cfg(test)]
pub(crate) mod tests;
