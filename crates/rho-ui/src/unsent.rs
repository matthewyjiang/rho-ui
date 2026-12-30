//! What the user typed and hasn't sent, kept across runs in the state
//! database (`unsent`, `unsent_attachments` and `unsent_inputs` in
//! [`crate::store`]): each draft of a new session, with where it starts and
//! its settings, the message in each session's composer, and what was entered
//! on each session's surfaces ([`Entered`]). The app writes it as it changes
//! ([`crate::app`]), and a row goes once what it holds is sent or cleared, or
//! its draft, session or machine is deleted.
//!
//! An attachment is kept as it would be sent: an image's bytes, a text
//! file's text. A file that goes by its path is kept as that path and read
//! again when its message comes back, so one that is gone says so there.
//!
//! In a browser each tab keeps its own, in a database apart from the one it
//! shares with the desktop app, which may be open on the same drafts.

use std::{
    borrow::Cow,
    collections::HashMap,
    fmt,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use gpui_kit::SharedString;
use rho_ui_core::{
    chat::{self, PromptAbout},
    platform,
    surface::Entered,
    AttachedFile, Attachment, DaemonId, Image, ImageFormat, Prompt, SessionListing,
};
use web_time::{SystemTime, UNIX_EPOCH};

use crate::{
    draft::SavedDraft,
    machines::{MachineId, SessionKey},
    store::StateDb,
};

/// A message as it stands before it is sent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Message {
    /// The quotes and the text, as they would be sent.
    pub(crate) text: String,
    pub(crate) reply: Option<Box<PromptAbout>>,
    pub(crate) attachments: Vec<Attached>,
    /// It was sent, and nothing says whether it arrived.
    pub(crate) maybe_sent: bool,
}

/// Something attached to a [`Message`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Attached {
    /// It holds all that is sent of it.
    Whole(Attachment),
    /// A file here that goes by its path, or hasn't been read yet.
    ByPath(PathBuf),
}

impl From<&Attachment> for Attached {
    fn from(attachment: &Attachment) -> Self {
        match attachment {
            Attachment::File(file) if file.needs_upload() => match file.path() {
                Some(path) => Self::ByPath(path),
                None => Self::Whole(attachment.clone()),
            },
            Attachment::File(_) | Attachment::Image(_) => Self::Whole(attachment.clone()),
        }
    }
}

impl Attached {
    /// Whether the database keeps it: not a file that its browser only
    /// lends the page.
    pub(crate) fn is_kept(&self) -> bool {
        columns(self).is_some()
    }

    /// A file's name; `None` for a picture.
    pub(crate) fn name(&self) -> Option<SharedString> {
        match self {
            Self::Whole(Attachment::File(file)) => Some(crate::attachments::file_label(file)),
            Self::Whole(Attachment::Image(_)) => None,
            Self::ByPath(path) => Some(path.file_name()?.to_string_lossy().into_owned().into()),
        }
    }
}

impl From<&Prompt> for Message {
    fn from(prompt: &Prompt) -> Self {
        Self {
            text: prompt.text().to_owned(),
            reply: chat::quote(prompt.about()).cloned().map(Box::new),
            attachments: prompt.attachments().iter().map(Attached::from).collect(),
            maybe_sent: false,
        }
    }
}

impl Message {
    /// This, then `later`, as one message.
    pub(crate) fn then(mut self, later: Self) -> Self {
        if !self.text.is_empty() && !later.text.is_empty() {
            self.text.push_str("\n\n");
        }
        self.text.push_str(&later.text);
        self.attachments.extend(later.attachments);
        // The composer comes last. Keep its choice when two replies meet.
        self.reply = later.reply.or(self.reply);
        self.maybe_sent |= later.maybe_sent;
        self
    }
}

/// Names a draft across runs.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct DraftId(String);

impl DraftId {
    /// One no other draft has, of this run or another: the time it was
    /// made, to the nanosecond, and a count.
    pub(crate) fn generate() -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Self(format!("{:x}-{made}", now.as_nanos()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whose message it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Owner {
    Draft(DraftId),
    Session(SessionKey),
}

/// As the database names it.
impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Draft(DraftId(id)) => write!(f, "draft/{id}"),
            Self::Session(key) => write!(f, "session/{}/{}", key.machine, key.id),
        }
    }
}

/// Whose message it is, with what is kept beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Whose {
    /// A draft, on its machine.
    Draft {
        id: DraftId,
        machine: MachineId,
        draft: Box<SavedDraft>,
    },
    /// A session, the daemon that has it, if that names itself, and what the
    /// user entered on its surfaces.
    Session {
        key: SessionKey,
        daemon: Option<DaemonId>,
        inputs: Vec<Entered>,
    },
}

impl Whose {
    fn owner(&self) -> Owner {
        match self {
            Self::Draft { id, .. } => Owner::Draft(id.clone()),
            Self::Session { key, .. } => Owner::Session(key.clone()),
        }
    }

    fn machine(&self) -> &MachineId {
        match self {
            Self::Draft { machine, .. } => machine,
            Self::Session { key, .. } => &key.machine,
        }
    }

    fn inputs(&self) -> &[Entered] {
        match self {
            Self::Draft { .. } => &[],
            Self::Session { inputs, .. } => inputs,
        }
    }
}

/// A row, as last read or written.
struct Row {
    whose: Whose,
    /// `None` for a session's not read yet, nor its inputs.
    message: Option<Message>,
    /// Whether this run asked its daemon if the session is still there.
    asked: bool,
}

/// A draft from an earlier run.
pub(crate) struct KeptDraft {
    pub(crate) id: DraftId,
    pub(crate) machine: MachineId,
    pub(crate) draft: SavedDraft,
    pub(crate) message: Message,
}

/// What an earlier run left in a session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeptSession {
    pub(crate) message: Message,
    pub(crate) inputs: Vec<Entered>,
}

/// How much the database holds of what wasn't sent.
#[derive(Default)]
pub(crate) struct Held {
    pub(crate) messages: usize,
    /// How long their texts are, with what was entered on surfaces.
    pub(crate) text: i64,
    /// What is attached to them: each one's name, `None` for a picture, and
    /// how many bytes it has.
    pub(crate) attached: Vec<(Option<SharedString>, i64)>,
}

/// The messages kept in the state database.
#[derive(Default)]
pub(crate) struct Unsent {
    /// `None` until [`Self::load`].
    db: Option<StateDb>,
    /// Every row this run read or wrote, to write only what changed.
    rows: HashMap<Owner, Row>,
}

impl Unsent {
    /// Reads whose messages `db` holds; [`Self::drafts`] and
    /// [`Self::session`] read the messages.
    pub(crate) fn load(db: StateDb) -> Self {
        let sessions = db.query(
            "SELECT machine, session, daemon FROM unsent WHERE session IS NOT NULL",
            [],
            |row| {
                let machine = MachineId::from(row.get::<_, String>(0)?.as_str());
                let session = row.get::<_, String>(1)?.as_str().into();
                let daemon = row.get::<_, Option<String>>(2)?.map(DaemonId::new);
                Ok((SessionKey::new(machine, session), daemon))
            },
        );
        let rows = sessions.into_iter().map(|(key, daemon)| {
            let owner = Owner::Session(key.clone());
            let daemon = daemon.and_then(Result::ok);
            let row = Row {
                whose: Whose::Session {
                    key,
                    daemon,
                    inputs: Vec::new(),
                },
                message: None,
                asked: false,
            };
            (owner, row)
        });
        let rows = rows.collect();
        Self { db: Some(db), rows }
    }

    /// The drafts earlier runs left on the machines `known` says are
    /// there, the one changed last at the end. One on a machine that isn't,
    /// as while the settings file can't be read, stays in the database.
    pub(crate) fn drafts(&mut self, known: impl Fn(&MachineId) -> bool) -> Vec<KeptDraft> {
        let Some(db) = self.db.clone() else {
            return Vec::new();
        };
        let rows = db.query(
            "SELECT owner, machine, draft FROM unsent WHERE session IS NULL ORDER BY rowid",
            [],
            |row| {
                let machine = MachineId::from(row.get::<_, String>(1)?.as_str());
                Ok((row.get::<_, String>(0)?, machine, row.get(2)?))
            },
        );
        let mut drafts = Vec::new();
        for (owner, machine, draft) in rows {
            let draft: Option<String> = draft;
            let Some(id) = owner.strip_prefix("draft/") else {
                continue;
            };
            if !known(&machine) {
                continue;
            }
            let id = DraftId(id.to_owned());
            let owner = Owner::Draft(id.clone());
            let Some(KeptSession { message, .. }) = said(read(&db, &owner)) else {
                continue;
            };
            // Settings that don't read, as a newer rho-ui's may not, cost
            // the draft its place, never its message.
            let draft: SavedDraft = draft
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_default();
            let row = Row {
                whose: Whose::Draft {
                    id: id.clone(),
                    machine: machine.clone(),
                    draft: Box::new(draft.clone()),
                },
                message: Some(message.clone()),
                asked: false,
            };
            self.rows.insert(owner, row);
            drafts.push(KeptDraft {
                id,
                machine,
                draft,
                message,
            });
        }
        drafts
    }

    /// What is kept for session `key`, as the database has it now: another
    /// rho-ui may have written it since this one started. What can't be read
    /// now stays there.
    pub(crate) fn session(&mut self, key: &SessionKey) -> Option<KeptSession> {
        let owner = Owner::Session(key.clone());
        let read = read(self.db.as_ref()?, &owner);
        if read.is_err() {
            self.rows.remove(&owner);
        }
        let kept = said(read)?;
        let row = self.rows.entry(owner).or_insert_with(|| Row {
            whose: Whose::Session {
                key: key.clone(),
                daemon: None,
                inputs: Vec::new(),
            },
            message: None,
            asked: false,
        });
        row.message = Some(kept.message.clone());
        if let Whose::Session { inputs, .. } = &mut row.whose {
            inputs.clone_from(&kept.inputs);
        }
        Some(kept)
    }

    /// What the database holds, with the messages of sessions not opened
    /// since the last run, which only it has.
    pub(crate) fn held(&self) -> Held {
        let Some(db) = &self.db else {
            return Held::default();
        };
        let texts = db.query("SELECT length(text) FROM unsent", [], |row| row.get(0));
        let inputs: Vec<i64> = db.query("SELECT length(inputs) FROM unsent_inputs", [], |row| {
            row.get(0)
        });
        // Only a path is its name.
        let attached = db.query(
            "SELECT kind, name, length(data), iif(kind = 'path', data, x'') \
             FROM unsent_attachments",
            [],
            |row| {
                let (kind, name): (String, String) = (row.get(0)?, row.get(1)?);
                let named = attached(&kind, name, row.get(3)?);
                Ok((named.as_ref().and_then(Attached::name), row.get(2)?))
            },
        );
        Held {
            messages: texts.len(),
            text: texts.iter().chain(&inputs).sum(),
            attached,
        }
    }

    /// Keeps `message` as `whose`, unless it is kept already. One that
    /// can't be written is tried again with the next change.
    pub(crate) fn put(&mut self, whose: Whose, message: Message) {
        let Some(db) = &self.db else {
            return;
        };
        let owner = whose.owner();
        let kept = self.rows.get(&owner);
        let known = kept.and_then(|row| row.message.as_ref());
        if known == Some(&message) && kept.is_some_and(|row| row.whose == whose) {
            return;
        }
        let same_attachments = known.is_some_and(|kept| kept.attachments == message.attachments);
        let same_inputs =
            known.is_some() && kept.is_some_and(|row| row.whose.inputs() == whose.inputs());
        let asked = kept.is_some_and(|row| row.asked);
        let written = db.together(|db| {
            write_message(db, &whose, &message)?;
            if !same_inputs {
                write_inputs(db, &whose)?;
            }
            if same_attachments {
                return Ok(());
            }
            write_attachments(db, &whose, &message)
        });
        if written {
            let row = Row {
                whose,
                message: Some(message),
                asked,
            };
            self.rows.insert(owner, row);
        }
    }

    /// Forgets `owner`'s message, if one is kept.
    pub(crate) fn remove(&mut self, owner: &Owner) {
        let Some(db) = self.db.as_ref().filter(|_| self.rows.contains_key(owner)) else {
            return;
        };
        let id = owner.to_string();
        let gone = db.together(|db| {
            db.try_execute("DELETE FROM unsent WHERE owner = ?1", [&id])?;
            db.try_execute("DELETE FROM unsent_inputs WHERE owner = ?1", [&id])?;
            db.try_execute("DELETE FROM unsent_attachments WHERE owner = ?1", [&id])
        });
        if gone {
            self.rows.remove(owner);
        }
    }

    /// Forgets the message typed in session `key`, and keeps what was entered
    /// on its surfaces.
    pub(crate) fn remove_message(&mut self, key: &SessionKey) {
        let owner = Owner::Session(key.clone());
        let kept = self.session(key);
        let row = self.rows.get(&owner);
        match row.filter(|_| kept.is_some_and(|kept| !kept.inputs.is_empty())) {
            Some(row) => self.put(row.whose.clone(), Message::default()),
            None => self.remove(&owner),
        }
    }

    /// Forgets the message of each owner `keep` turns down.
    pub(crate) fn retain(&mut self, keep: impl Fn(&Owner) -> bool) {
        let gone: Vec<Owner> = (self.rows.keys())
            .filter(|owner| !keep(owner))
            .cloned()
            .collect();
        for owner in &gone {
            self.remove(owner);
        }
    }

    /// Forgets everything on `machine`, as it is gone from the settings.
    pub(crate) fn forget_machine(&mut self, machine: &MachineId) {
        self.rows.retain(|_, row| row.whose.machine() != machine);
        if let Some(db) = &self.db {
            let machine = machine.as_str();
            db.together(|db| {
                for attached in ["unsent_attachments", "unsent_inputs"] {
                    db.try_execute(
                        &format!(
                            "DELETE FROM {attached} WHERE owner IN \
                             (SELECT owner FROM unsent WHERE machine = ?1)"
                        ),
                        [machine],
                    )?;
                }
                db.try_execute("DELETE FROM unsent WHERE machine = ?1", [machine])
            });
        }
    }

    /// Takes out everything this run knows of on `machine`, the drafts in the
    /// order they were made. What can't be read now stays.
    pub(crate) fn take_machine(&mut self, machine: &MachineId) -> Vec<(Whose, Message)> {
        let theirs = self.rows.iter();
        let theirs = theirs.filter(|(_, row)| row.whose.machine() == machine);
        let mut owners: Vec<Owner> = theirs.map(|(owner, _)| owner.clone()).collect();
        owners.sort_by_cached_key(Owner::to_string);
        let mut taken = Vec::new();
        for owner in owners {
            if let Owner::Session(key) = &owner {
                if self
                    .rows
                    .get(&owner)
                    .is_some_and(|row| row.message.is_none())
                {
                    self.session(key);
                }
            }
            if let Some(row) = self.rows.get(&owner) {
                let whose = row.whose.clone();
                taken.extend(row.message.clone().map(|message| (whose, message)));
            }
            self.remove(&owner);
        }
        taken
    }

    /// Keeps again what [`Self::take_machine`] took, unless another app wrote
    /// something there since. Returns the message that is kept now, if the
    /// database takes one.
    pub(crate) fn put_back(&mut self, whose: &Whose, message: &Message) -> Option<Message> {
        let owner = whose.owner();
        if let Some(there) = read(self.db.as_ref()?, &owner).ok()? {
            self.rows.entry(owner).or_insert_with(|| Row {
                whose: whose.clone(),
                message: None,
                asked: false,
            });
            return Some(there.message);
        }
        self.put(whose.clone(), message.clone());
        self.rows.contains_key(&owner).then(|| message.clone())
    }

    /// The sessions with a message here that `daemon`, which `machine`
    /// runs, had and doesn't list, as when another client deleted them.
    /// Each once a run: one may only be left out of the list
    /// ([`rho_ui_core::Daemon::has_session`]).
    pub(crate) fn unlisted(
        &mut self,
        machine: &MachineId,
        daemon: &DaemonId,
        listing: &SessionListing,
    ) -> Vec<SessionKey> {
        let mut unlisted = Vec::new();
        for row in self.rows.values_mut().filter(|row| !row.asked) {
            if let Whose::Session {
                key,
                daemon: Some(on),
                ..
            } = &row.whose
            {
                let listed = || listing.sessions.iter().any(|known| *known.id() == key.id);
                if key.machine == *machine && on == daemon && !listed() {
                    row.asked = true;
                    unlisted.push(key.clone());
                }
            }
        }
        unlisted
    }
}

/// What `read` found, saying so on stderr if it failed.
#[expect(
    clippy::print_stderr,
    reason = "rho-ui has no log; stderr reaches the terminal or the journal"
)]
fn said(read: rusqlite::Result<Option<KeptSession>>) -> Option<KeptSession> {
    read.unwrap_or_else(|error| {
        eprintln!("rho-ui: couldn't read an unsent message: {error}");
        None
    })
}

/// `owner`'s message and inputs in `db`, if it has a row. What doesn't read of its
/// attachments and inputs, as a newer rho-ui's may not, is left out.
fn read(db: &StateDb, owner: &Owner) -> rusqlite::Result<Option<KeptSession>> {
    let owner = owner.to_string();
    let mut messages = db.try_query(
        "SELECT text, maybe_sent, CASE WHEN session IS NOT NULL THEN draft END \
         FROM unsent WHERE owner = ?1",
        [&owner],
        |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, Option<String>>(2)?)),
    )?;
    let Some((text, maybe_sent, reply)) = messages.pop() else {
        return Ok(None);
    };
    let attachments = db.try_query(
        "SELECT kind, name, data FROM unsent_attachments WHERE owner = ?1 ORDER BY place",
        [&owner],
        |row| {
            let (kind, name): (String, String) = (row.get(0)?, row.get(1)?);
            Ok(attached(&kind, name, row.get(2)?))
        },
    )?;
    let inputs = db.try_query(
        "SELECT inputs FROM unsent_inputs WHERE owner = ?1",
        [&owner],
        |row| row.get::<_, String>(0),
    )?;
    let inputs = inputs
        .first()
        .and_then(|json| serde_json::from_str(json).ok());
    let message = Message {
        text,
        reply: reply.and_then(|json| serde_json::from_str(&json).ok()),
        attachments: attachments.into_iter().flatten().collect(),
        maybe_sent,
    };
    Ok(Some(KeptSession {
        message,
        inputs: inputs.unwrap_or_default(),
    }))
}

/// What [`columns`] kept as `kind`, `name` and `data`.
fn attached(kind: &str, name: String, data: Vec<u8>) -> Option<Attached> {
    let whole = match kind {
        "path" => return Some(Attached::ByPath(platform::path_from_bytes(&data))),
        "image" => Attachment::Image(Image::new(ImageFormat::from_mime_type(&name)?, data)),
        "picked-text" => Attachment::File(AttachedFile::picked_text(
            name,
            String::from_utf8(data).ok()?,
        )),
        "text" => Attachment::File(AttachedFile::resource(name, String::from_utf8(data).ok()?)),
        "daemon" => Attachment::File(AttachedFile::on_daemon(
            name,
            std::str::from_utf8(&data).ok()?,
        )),
        _ => return None,
    };
    Some(Attached::Whole(whole))
}

/// `attached` as its row's kind, name and data; `None` for a link that says
/// no path, which nothing could read again.
fn columns(attached: &Attached) -> Option<(&'static str, &str, Cow<'_, [u8]>)> {
    Some(match attached {
        Attached::ByPath(path) => ("path", "", platform::path_to_bytes(path.as_os_str()).into()),
        Attached::Whole(Attachment::Image(image)) => {
            ("image", image.format().mime_type(), image.bytes().into())
        }
        Attached::Whole(Attachment::File(file)) => match (file.text(), file.daemon_path()) {
            (Some(text), _) => {
                let kind = if file.has_literal_name() {
                    "picked-text"
                } else {
                    "text"
                };
                (kind, file.uri(), text.as_bytes().into())
            }
            (None, Some(path)) => ("daemon", file.uri(), path.as_bytes().into()),
            (None, None) => return None,
        },
    })
}

/// Writes the row of `whose` message, moving it to the end.
fn write_message(db: &StateDb, whose: &Whose, message: &Message) -> rusqlite::Result<()> {
    let id = whose.owner().to_string();
    let (session, daemon, draft) = match whose {
        Whose::Session { key, daemon, .. } => {
            let daemon = daemon.as_ref().map(DaemonId::as_str);
            let reply = message
                .reply
                .as_ref()
                .and_then(|r| serde_json::to_string(r).ok());
            (Some(key.id.as_str()), daemon, reply)
        }
        Whose::Draft { draft, .. } => (None, None, serde_json::to_string(draft).ok()),
    };
    db.try_execute(
        "INSERT OR REPLACE INTO unsent \
         (owner, machine, session, daemon, draft, text, maybe_sent) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        (
            &id,
            whose.machine().as_str(),
            session,
            daemon,
            draft,
            &message.text,
            message.maybe_sent,
        ),
    )
}

/// Writes what is attached to `whose` message, in place of what was.
fn write_attachments(db: &StateDb, whose: &Whose, message: &Message) -> rusqlite::Result<()> {
    let id = whose.owner().to_string();
    db.try_execute("DELETE FROM unsent_attachments WHERE owner = ?1", [&id])?;
    for (place, (kind, name, data)) in (0_i64..).zip(message.attachments.iter().filter_map(columns))
    {
        db.try_execute(
            "INSERT INTO unsent_attachments (owner, place, kind, name, data) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            (&id, place, kind, name, data),
        )?;
    }
    Ok(())
}

/// Writes what was entered on the surfaces of `whose` session, in place of
/// what was.
fn write_inputs(db: &StateDb, whose: &Whose) -> rusqlite::Result<()> {
    let (id, inputs) = (whose.owner().to_string(), whose.inputs());
    let json = serde_json::to_string(inputs)
        .ok()
        .filter(|_| !inputs.is_empty());
    match json {
        Some(json) => db.try_execute(
            "INSERT OR REPLACE INTO unsent_inputs (owner, inputs) VALUES (?1, ?2)",
            (&id, json),
        ),
        None => db.try_execute("DELETE FROM unsent_inputs WHERE owner = ?1", [&id]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A saved pick and a resource can have identical URIs but different names.
    #[test]
    fn only_picked_text_keeps_literal_query_and_fragment_characters() {
        let uri = "file:///Küste 2?#.txt";
        let plain = AttachedFile::with_text(std::path::Path::new("/notes.txt"), "notes");
        for (file, kind, label) in [
            (plain, "text", "notes.txt"),
            (
                AttachedFile::picked_text(uri.into(), "notes"),
                "picked-text",
                "Küste 2?#.txt",
            ),
            (
                AttachedFile::resource(uri.into(), "notes"),
                "text",
                "Küste 2",
            ),
        ] {
            let original = Attached::Whole(Attachment::File(file));
            let (stored, name, data) = columns(&original).expect("stored text");
            assert_eq!(stored, kind);
            let restored =
                attached(stored, name.to_owned(), data.into_owned()).expect("restored text");
            assert_eq!(restored, original);
            assert_eq!(restored.name().as_deref(), Some(label));
        }
    }

    /// Each kind of attachment, and a message that may have been sent, read
    /// back as written; one machine's going leaves the other's.
    #[test]
    fn messages_read_back_as_kept_until_their_machine_goes() {
        let db = StateDb::in_memory();
        let inline = AttachedFile::resource("docs://guide".to_owned(), "# Guide");
        let there = AttachedFile::on_daemon("file:///w/my%20log".to_owned(), "/w/my log");
        let message = Message {
            text: "it's\nthis".to_owned(),
            reply: Some(Box::new(PromptAbout::reply(
                chat::SearchLocation::ToolCall {
                    id: serde_json::from_str(r#""call""#).expect("a call id"),
                },
                chat::AboutAuthor::Bot,
                "Which file?",
            ))),
            attachments: vec![
                Attached::ByPath(PathBuf::from("/w/report final.pdf")),
                Attached::Whole(Attachment::Image(Image::new(
                    ImageFormat::Png,
                    vec![0, 1, 255],
                ))),
                Attached::Whole(Attachment::File(inline)),
                Attached::Whole(Attachment::File(there)),
            ],
            maybe_sent: true,
        };
        let keys = ["local", "box"].map(|machine| SessionKey::new(machine.into(), "s1".into()));
        let mut unsent = Unsent::load(db.clone());
        for key in &keys {
            let whose = Whose::Session {
                key: key.clone(),
                daemon: None,
                inputs: Vec::new(),
            };
            unsent.put(whose, message.clone());
        }

        let mut unsent = Unsent::load(db.clone());
        let kept = |message: &Message| KeptSession {
            message: message.clone(),
            inputs: Vec::new(),
        };
        assert_eq!(unsent.session(&keys[0]), Some(kept(&message)));
        unsent.forget_machine(&keys[1].machine);
        let mut unsent = Unsent::load(db.clone());
        let left = keys.each_ref().map(|key| unsent.session(key));
        assert_eq!(left, [Some(kept(&message)), None]);
        let owners = db.query("SELECT DISTINCT owner FROM unsent_attachments", [], |row| {
            row.get::<_, String>(0)
        });
        assert_eq!(owners, ["session/local/s1"]);
    }

    /// What a session's surfaces hold is kept without a message too, also by
    /// a tab without room for files. It stays as the message moves to a draft,
    /// and goes with its session or machine.
    #[test]
    fn inputs_are_kept_until_their_session_or_machine_goes() {
        let left = |db: &StateDb| {
            db.query(
                "SELECT owner FROM unsent_inputs ORDER BY owner",
                [],
                |row| row.get::<_, String>(0),
            )
        };
        let inputs: Vec<Entered> = serde_json::from_value(serde_json::json!([{
            "surface": "board", "place": "/a/q1", "value": ["file"],
            "call": "c1", "replaced": "00", "asked": "00",
        }]))
        .expect("an input");
        let db = StateDb::in_memory();
        let keys = [("local", "s1"), ("local", "s2"), ("box", "s1")]
            .map(|(machine, id)| SessionKey::new(machine.into(), id.into()));
        let mut unsent = Unsent::load(db.clone());
        for (key, text) in keys.iter().zip(["", "typed", ""]) {
            let message = Message {
                text: text.to_owned(),
                ..Message::default()
            };
            let whose = Whose::Session {
                key: key.clone(),
                daemon: None,
                inputs: inputs.clone(),
            };
            unsent.put(whose, message);
        }

        let image = db.image(crate::store::UNSENT_MESSAGES).expect("an image");
        let mut tab = Unsent::load(StateDb::from_image(&image).expect("it loads"));
        for key in &keys {
            let kept = tab.session(key).map(|kept| kept.inputs);
            assert_eq!(kept.as_ref(), Some(&inputs), "{key:?}");
        }

        unsent.remove_message(&keys[1]);
        let kept = KeptSession {
            message: Message::default(),
            inputs,
        };
        assert_eq!(unsent.session(&keys[1]), Some(kept));

        unsent.remove(&Owner::Session(keys[0].clone()));
        assert_eq!(left(&db), ["session/box/s1", "session/local/s2"]);
        unsent.forget_machine(&keys[2].machine);
        assert_eq!(left(&db), ["session/local/s2"]);
        let cleared = Whose::Session {
            key: keys[1].clone(),
            daemon: None,
            inputs: Vec::new(),
        };
        unsent.put(cleared, Message::from(&Prompt::from("typed".to_owned())));
        assert_eq!(left(&db), Vec::<String>::new());
    }
}
