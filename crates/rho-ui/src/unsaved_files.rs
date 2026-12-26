//! What the user typed in files and hasn't saved. It belongs to the file, on
//! its machine, and not to the tab it was typed in: every Files tab that
//! shows the file shows it, and closing the file, its tab or its session
//! leaves it here. It is kept across runs in the state database
//! (`unsaved_files` in [`crate::store`]), and in a browser in the tab's own.
//!
//! An edit knows the version of the file it was typed over ([`Version`]), so
//! a save never replaces another one unasked.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use gpui_kit::component::input::Rope;
use gpui_kit::{BackgroundExecutor, Context, Entity, EventEmitter, SharedString, Task};
use rho_ui_core::{file_digest, FsWriteOver, Host, HostFile, HostWrite};

use crate::{
    app::Kept,
    app_update::{AppUpdate, Server},
    folders::{read_file, NoHost, ReadError},
    line_ends::LineEnds,
    machines::{MachineId, Place},
    path_links,
    store::StateDb,
    typed::{waits_while, Waits},
    workspaces::{HostConnected, Workspaces},
};

/// The largest text file that opens, in bytes. Kit's editor is made for up
/// to about 50,000 lines: 2 MiB of rho-ui's own Rust is 55,000, which the
/// editor took in 215 ms in a debug build.
pub(crate) const FILE_LIMIT: usize = 2 << 20;

/// How long after a change it is written, with every other change since: what
/// a crash, or a page that stops, can lose.
const SAVE_AFTER: Duration = Duration::from_secs(1);

const MARK: char = '\u{feff}';

/// A file on a machine, by its absolute path.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FileKey {
    pub(crate) machine: MachineId,
    pub(crate) path: String,
}

/// What a file holds around the text an editor shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Form {
    /// Whether it starts with a byte order mark.
    mark: bool,
    ends: LineEnds,
}

impl Form {
    fn saved(self, shown: &str) -> String {
        let text = self.ends.saved(shown);
        if self.mark {
            format!("{MARK}{text}")
        } else {
            text
        }
    }
}

/// The texts an editor held on each side of a change of form, which undo and
/// redo go back to: the text alone doesn't say how its file ended its lines.
#[derive(Debug, Default)]
pub(crate) struct Forms(Vec<(Arc<str>, Form)>);

impl Forms {
    /// The editor's text goes from `before` to `after`.
    pub(crate) fn passed(&mut self, before: (&Arc<str>, Form), after: (&Arc<str>, Form)) {
        if before.1 != after.1 {
            let sides = [before, after].map(|(text, form)| (Arc::clone(text), form));
            self.0.extend(sides);
        }
    }

    /// The form of `text`, if it is one of them.
    fn of(&self, text: &Rope) -> Option<Form> {
        let known = self.0.iter().rev();
        let mut same = known.filter(|(known, _)| same_text(text, known));
        same.next().map(|&(_, form)| form)
    }
}

/// Whether `typed`, an editor's text, is `text`, a file's as an editor shows
/// it. Pasted text may end lines in `\r\n`, which a save doesn't keep in a
/// file that has none.
pub(crate) fn same_text(typed: &Rope, text: &str) -> bool {
    if typed.len() == text.len() {
        return *typed == *text;
    }
    typed.chunks().any(|chunk| chunk.contains('\r'))
        && !text.contains('\r')
        && typed.to_string().replace("\r\n", "\n") == text
}

/// One version of a file: what a save over it names, and how to write it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Version {
    pub(crate) sha256: String,
    pub(crate) form: Form,
}

/// A whole text file as read, which is what may be edited.
#[derive(Clone, Debug)]
pub(crate) struct Loaded {
    /// As an editor shows it.
    pub(crate) text: Arc<str>,
    pub(crate) version: Version,
}

impl Loaded {
    /// `file`, all of a file's text. It hashes it, so call it off the UI
    /// thread.
    pub(crate) fn new(file: &str) -> Self {
        let sha256 = file_digest(file.as_bytes());
        let mark = file.starts_with(MARK);
        let text = file.strip_prefix(MARK).unwrap_or(file);
        let ends = LineEnds::of(text);
        Self {
            text: ends.shown(text).into(),
            version: Version {
                sha256,
                form: Form { mark, ends },
            },
        }
    }

    /// `file`, just written in `form`, which its text alone may not tell. It
    /// hashes it, so call it off the UI thread.
    fn written(file: &str, form: Form) -> Self {
        let text = file.strip_prefix(MARK).filter(|_| form.mark);
        Self {
            text: form.ends.shown(text.unwrap_or(file)).into(),
            version: Version {
                sha256: file_digest(file.as_bytes()),
                form,
            },
        }
    }
}

/// What a file is now, as a read of all of it found it.
#[derive(Clone, Debug)]
pub(crate) enum Now {
    /// Text, which may be edited.
    Text(Arc<Loaded>),
    /// Something else, with its SHA-256; none if it is too large to read.
    Other(Option<String>),
    /// No file.
    Gone,
}

impl Now {
    /// What `bytes`, all of a file, are. It hashes them, so call it off the
    /// UI thread.
    pub(crate) fn of(bytes: &[u8]) -> Self {
        match std::str::from_utf8(bytes) {
            Ok(text) => Self::Text(Arc::new(Loaded::new(text))),
            Err(_) => Self::Other(Some(file_digest(bytes))),
        }
    }

    /// The text to edit, if it is some.
    pub(crate) fn text(&self) -> Option<&Arc<Loaded>> {
        match self {
            Self::Text(loaded) => Some(loaded),
            Self::Other(_) | Self::Gone => None,
        }
    }

    fn sha256(&self) -> Option<&str> {
        match self {
            Self::Text(loaded) => Some(&loaded.version.sha256),
            Self::Other(sha256) => sha256.as_deref(),
            Self::Gone => None,
        }
    }
}

/// What stands between an edit and its file.
#[derive(Clone, Debug)]
pub(crate) enum Trouble {
    /// The last save was refused, in Rho's words.
    Refused(SharedString),
    /// The last save had no connection to go through.
    Unconnected,
    /// The answer to the last save was lost: the file may hold it, which a
    /// read says once the machine is connected again.
    Lost,
    /// The file is no longer what was edited, but this.
    Changed(Now),
}

impl Trouble {
    /// Whether the user has to say what becomes of the file before a save.
    pub(crate) fn asks(&self) -> bool {
        matches!(self, Self::Changed(_))
    }
}

/// What a save replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Over {
    /// The version the edit was typed over.
    Edited,
    /// What [`Trouble::Changed`] says is there.
    Changed,
}

/// Text typed in a file and not saved.
pub(crate) struct Unsaved {
    /// The session's folder it was typed in, or last saved from.
    folder: PathBuf,
    pub(crate) base: Version,
    /// The text of [`Self::base`], unless it is from an earlier run and the
    /// file hasn't been read since.
    base_text: Option<Arc<str>>,
    pub(crate) text: Rope,
    /// Tells one state of the text from another.
    pub(crate) revision: u64,
    pub(crate) trouble: Option<Trouble>,
    /// What each save whose answer was lost wrote, until one is known to have
    /// landed: it may still, after a read.
    lost: Vec<Arc<Loaded>>,
    saving: Option<Task<()>>,
    /// Whether to save again once that save is over, as the user asked
    /// meanwhile.
    again: bool,
}

impl Unsaved {
    pub(crate) fn is_saving(&self) -> bool {
        self.saving.is_some()
    }
}

/// How a save ended.
enum Ended {
    /// This was written, the text at this revision.
    Written(Arc<Loaded>, u64),
    /// Nothing was written, as the file is this now.
    Moved(Now),
    Refused(SharedString),
    /// Nothing was written, as the machine is away.
    Unconnected,
    /// This may have been written.
    Lost(Arc<Loaded>),
}

impl Ended {
    /// Nothing was written, for `why`.
    fn unwritten(why: &ReadError) -> Self {
        if why.is_away() {
            Self::Unconnected
        } else {
            Self::Refused(why.to_string().into())
        }
    }
}

/// Writes `text`, an editor's at a revision, to the file at `path` as `form`
/// says, in place of `over`.
async fn write(
    host: Result<Host, NoHost>,
    (folder, path): (&Path, &str),
    (text, revision, form): (Rope, u64, Form),
    over: FsWriteOver,
    executor: &BackgroundExecutor,
) -> Ended {
    let writing = executor.spawn(async move {
        let text = form.saved(&text.to_string());
        let sent = Arc::new(Loaded::written(&text, form));
        (text, sent)
    });
    let (text, sent) = writing.await;
    // It wouldn't open again.
    if text.len() > FILE_LIMIT {
        let why = format!(
            "Files can be up to {} MiB here. This one would be {} bytes.",
            FILE_LIMIT >> 20,
            text.len()
        );
        return Ended::Refused(why.into());
    }
    let connected = match &host {
        Ok(host) => host,
        Err(why) => return Ended::unwritten(&why.clone().into()),
    };
    match connected.write(folder, path, text, over).await {
        Ok(HostWrite::Written) => Ended::Written(sent, revision),
        Ok(HostWrite::Changed | HostWrite::Gone) => {
            match read_now(host, folder, path, executor).await {
                Ok(now) => Ended::Moved(now),
                Err(why) => Ended::unwritten(&why),
            }
        }
        Err(why) if why.loses_answer() => Ended::Lost(sent),
        Err(why) => Ended::Refused(why.to_string().into()),
    }
}

/// Reads what the file at `path` is now.
async fn read_now(
    host: Result<Host, NoHost>,
    folder: &Path,
    path: &str,
    executor: &BackgroundExecutor,
) -> Result<Now, ReadError> {
    Ok(match read_file(host, folder, path, FILE_LIMIT).await? {
        HostFile::Bytes(bytes) => executor.spawn(async move { Now::of(&bytes) }).await,
        HostFile::TooLarge => Now::Other(None),
        HostFile::Gone => Now::Gone,
    })
}

/// The file holds this, which the user wrote or typed.
pub(crate) struct Saved {
    pub(crate) key: FileKey,
    pub(crate) now: Arc<Loaded>,
}

/// What the user has unsaved in an editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Typed {
    /// Only a word still being composed, which may yet be canceled.
    Word,
    Text,
}

/// Every file with unsaved text.
pub(crate) struct UnsavedFiles {
    db: StateDb,
    workspaces: Entity<Workspaces>,
    files: HashMap<FileKey, Unsaved>,
    revisions: u64,
    /// The files changed since the last write to the database.
    unwritten: Vec<FileKey>,
    timer: Option<Task<()>>,
    /// How many saves of each file are over, for a read to tell that it
    /// may be from before one ([`Self::saves`]).
    saves: HashMap<FileKey, u64>,
    /// What a page's tab last kept. The desktop's database keeps all.
    tab: Kept,
    _waits: Waits,
}

impl EventEmitter<Saved> for UnsavedFiles {}

impl UnsavedFiles {
    /// Those earlier runs left in `db`, of files on the machines of
    /// `workspaces`. rho-ui's restart into its update waits for a save under
    /// way, and for text that a page's tab wouldn't have after it.
    pub(crate) fn load(
        db: StateDb,
        workspaces: &Entity<Workspaces>,
        app_update: &Entity<AppUpdate>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let app_update = app_update.clone();
        let waits = waits_while(cx, move |this: &Self, cx| {
            let server = app_update.read(cx).server();
            let kept = this.kept() && !server.is_some_and(Server::empties_tab);
            (this.files.values()).any(|file| file.is_saving() || !kept)
        });
        cx.subscribe(workspaces, |this, _, HostConnected(machine), cx| {
            this.settle_on(machine, cx);
        })
        .detach();
        cx.on_app_quit(|this, _| {
            this.write();
            async {}
        })
        .detach();
        cx.on_release(|this, _| this.write()).detach();
        let rows = db.query(
            "SELECT machine, path, folder, base, mark, ends, text FROM unsaved_files",
            [],
            |row| {
                let key = FileKey {
                    machine: MachineId::from(row.get::<_, String>(0)?.as_str()),
                    path: row.get(1)?,
                };
                let ends: String = row.get(5)?;
                let form = Form {
                    mark: row.get(4)?,
                    ends: match ends.as_str() {
                        "crlf" => LineEnds::CrLf,
                        "mixed" => LineEnds::Mixed,
                        _ => LineEnds::Lf,
                    },
                };
                Ok((
                    key,
                    row.get::<_, String>(2)?,
                    Version {
                        sha256: row.get(3)?,
                        form,
                    },
                    row.get::<_, String>(6)?,
                ))
            },
        );
        let mut revisions = 0;
        let files = rows.into_iter().map(|(key, folder, base, text)| {
            revisions += 1;
            let file = Unsaved {
                folder: folder.into(),
                base,
                base_text: None,
                text: Rope::from(text.as_str()),
                revision: revisions,
                trouble: None,
                lost: Vec::new(),
                saving: None,
                again: false,
            };
            (key, file)
        });
        let files = files.collect();
        Self {
            db,
            workspaces: workspaces.clone(),
            files,
            revisions,
            unwritten: Vec::new(),
            timer: None,
            saves: HashMap::new(),
            tab: Kept::All,
            _waits: waits,
        }
    }

    /// Whether they outlive a reload of the page, or the app.
    pub(crate) fn kept(&self) -> bool {
        self.tab.has_edits()
    }

    /// Takes what the page's tab just kept.
    pub(crate) fn tab_kept(&mut self, kept: Kept, cx: &mut Context<'_, Self>) {
        if std::mem::replace(&mut self.tab, kept) != kept {
            cx.notify();
        }
    }

    pub(crate) fn get(&self, key: &FileKey) -> Option<&Unsaved> {
        self.files.get(key)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// How long all of it is, in bytes.
    pub(crate) fn text_len(&self) -> usize {
        self.files.values().map(|file| file.text.len()).sum()
    }

    /// The files with unsaved text that a session in `place` lists: those in
    /// its folder, by their paths from it, and those typed in from it.
    pub(crate) fn listed_in(&self, place: &Place) -> Vec<String> {
        let root = path_links::slashed_root(&place.path);
        let theirs = self
            .files
            .iter()
            .filter(|(key, _)| key.machine == place.machine);
        theirs
            .filter_map(|(key, file)| match path_links::within(&root, &key.path) {
                Some(inside) => Some(inside.to_owned()),
                None => (file.folder == place.path).then(|| key.path.clone()),
            })
            .collect()
    }

    /// The user changed the text of `key` to `text`, in a session in
    /// `folder`, from `held`, the version of the file the editor held, or by
    /// an undo to one of `forms`. Gives its revision, or `None` once it is as
    /// that version is.
    pub(crate) fn typed(
        &mut self,
        key: &FileKey,
        folder: &Path,
        (held, forms): (Option<&Arc<Loaded>>, &Forms),
        text: &Rope,
        typed: Typed,
        cx: &mut Context<'_, Self>,
    ) -> Option<u64> {
        if let Some(file) = self.files.get_mut(key) {
            if file.text == *text {
                return Some(file.revision);
            }
            // While a save is under way, its answer is lost, or the file
            // changed, it may hold another text than the one edited. A canceled
            // word leaves no old text to want back, so the file needn't go on
            // asking.
            let settled = file.saving.is_none()
                && (file.lost.is_empty() || file.trouble.is_none())
                && (typed == Typed::Word || !file.trouble.as_ref().is_some_and(Trouble::asks));
            let base = file.base_text.as_deref();
            if settled && base.is_some_and(|base| same_text(text, base)) {
                self.forget(key, cx);
                return None;
            }
            self.revisions += 1;
            file.text = text.clone();
            file.revision = self.revisions;
            file.base.form = forms.of(text).unwrap_or(file.base.form);
        } else {
            let held = held?;
            if same_text(text, &held.text) {
                return None;
            }
            self.revisions += 1;
            let file = Unsaved {
                folder: folder.to_path_buf(),
                base: Version {
                    sha256: held.version.sha256.clone(),
                    form: forms.of(text).unwrap_or(held.version.form),
                },
                base_text: Some(Arc::clone(&held.text)),
                text: text.clone(),
                revision: self.revisions,
                trouble: None,
                lost: Vec::new(),
                saving: None,
                again: false,
            };
            self.files.insert(key.clone(), file);
            cx.notify();
        }
        self.write_soon(key, cx);
        Some(self.revisions)
    }

    /// How many saves of `key` are over. A read that saw another count as it
    /// began may have found the file as it was before one.
    pub(crate) fn saves(&self, key: &FileKey) -> u64 {
        self.saves.get(key).copied().unwrap_or_default()
    }

    /// Takes what a read of `key` found, which says what became of the file
    /// under the edit, and settles a save whose answer was lost.
    pub(crate) fn found(&mut self, key: &FileKey, now: &Now, cx: &mut Context<'_, Self>) {
        let Some(file) = self.files.get_mut(key) else {
            return;
        };
        // The save under way says itself what it found.
        if file.is_saving() {
            return;
        }
        cx.notify();
        if let Now::Text(now) = now {
            // A save whose answer was lost landed.
            let landed = (file.lost.iter())
                .find(|sent| sent.version.sha256 == now.version.sha256)
                .cloned();
            let holds = landed.as_ref().unwrap_or(now);
            let saved = same_text(&file.text, &holds.text);
            if landed.is_some() || saved {
                cx.emit(Saved {
                    key: key.clone(),
                    now: Arc::clone(holds),
                });
            }
            if saved {
                return self.forget(key, cx);
            }
            if landed.is_some() {
                file.lost.clear();
                file.base.sha256.clone_from(&holds.version.sha256);
            }
            if holds.version.sha256 == file.base.sha256 {
                file.base_text = Some(Arc::clone(&holds.text));
                file.trouble
                    .take_if(|trouble| !matches!(trouble, Trouble::Refused(_)));
                if landed.is_some() {
                    self.write_soon(key, cx);
                }
                return;
            }
        }
        file.trouble = Some(Trouble::Changed(now.clone()));
    }

    /// Drops the edit of `key`.
    pub(crate) fn forget(&mut self, key: &FileKey, cx: &mut Context<'_, Self>) {
        if self.files.remove(key).is_some() {
            self.write_soon(key, cx);
            cx.notify();
        }
    }

    /// Drops the edits of the files on `machine`, which is gone from the
    /// settings.
    pub(crate) fn forget_machine(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let theirs: Vec<FileKey> = (self.files.keys())
            .filter(|key| key.machine == *machine)
            .cloned()
            .collect();
        for key in theirs {
            self.forget(&key, cx);
        }
    }

    /// Takes out the edits of the files on `machine`, by their paths.
    pub(crate) fn take_machine(
        &mut self,
        machine: &MachineId,
        cx: &mut Context<'_, Self>,
    ) -> Vec<(FileKey, Unsaved)> {
        let theirs = self.files.extract_if(|key, _| key.machine == *machine);
        let mut taken: Vec<_> = theirs.collect();
        taken.sort_by(|(one, _), (other, _)| one.path.cmp(&other.path));
        for (key, file) in &mut taken {
            // Nobody hears how the save under way ends.
            if file.saving.take().is_some() {
                file.again = false;
                file.trouble = Some(Trouble::Lost);
            }
            self.write_soon(key, cx);
        }
        cx.notify();
        taken
    }

    /// Keeps again what [`Self::take_machine`] took.
    pub(crate) fn put_back(&mut self, taken: Vec<(FileKey, Unsaved)>, cx: &mut Context<'_, Self>) {
        for (key, file) in taken {
            self.write_soon(&key, cx);
            self.files.entry(key).or_insert(file);
        }
        cx.notify();
    }

    /// Reads the files on `machine`, just connected again, whose last save
    /// got no answer or was never sent, to go on from what they hold.
    fn settle_on(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let theirs: Vec<FileKey> = (self.files.iter())
            .filter(|(key, file)| {
                let waits = matches!(file.trouble, Some(Trouble::Unconnected | Trouble::Lost))
                    || !file.lost.is_empty();
                key.machine == *machine && !file.is_saving() && waits
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in theirs {
            self.settle(key, cx);
        }
    }

    /// Reads the file of `key` for [`Self::found`]. If it can't be read, that
    /// is why the edit isn't saved, unless a save may have landed.
    fn settle(&mut self, key: FileKey, cx: &mut Context<'_, Self>) {
        let Some(file) = self.files.get(&key) else {
            return;
        };
        let folder = file.folder.clone();
        let host = self.workspaces.read(cx).host(&key.machine);
        let saves = self.saves(&key);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let read = read_now(host, &folder, &key.path, &executor).await;
            let _ = this.update(cx, |this, cx| {
                // It may be from before a save that ended meanwhile.
                if this.saves(&key) != saves {
                    return;
                }
                match read {
                    Ok(now) => this.found(&key, &now, cx),
                    Err(why) if why.is_away() => {}
                    Err(why) => {
                        let file = this.files.get_mut(&key);
                        let trouble = file.and_then(|file| file.trouble.as_mut());
                        if let Some(away @ Trouble::Unconnected) = trouble {
                            *away = Trouble::Refused(why.to_string().into());
                            cx.notify();
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// Writes the edit of `key` to its file, from a session in `folder`, in
    /// place of `over`. One asked for while another is under way follows it.
    pub(crate) fn save(
        &mut self,
        key: &FileKey,
        folder: &Path,
        over: Over,
        cx: &mut Context<'_, Self>,
    ) {
        let host = self.workspaces.read(cx).saves_files(&key.machine);
        let Some(file) = self.files.get_mut(key) else {
            return;
        };
        if file.is_saving() {
            file.again |= over == Over::Edited;
            return;
        }
        let replaces = match (&file.trouble, over) {
            (Some(Trouble::Changed(now)), Over::Changed) => match (now, now.sha256()) {
                (Now::Gone, _) => FsWriteOver::Nothing,
                (_, Some(sha256)) => FsWriteOver::File {
                    sha256: sha256.to_owned(),
                },
                // Too large to say what a save would replace.
                (_, None) => return,
            },
            // The user has yet to say what becomes of the file.
            (Some(trouble), Over::Edited) if trouble.asks() => return,
            (_, Over::Changed) => return,
            (_, Over::Edited) => FsWriteOver::File {
                sha256: file.base.sha256.clone(),
            },
        };
        // As the text was typed, whatever it replaces.
        let form = file.base.form;
        let text = (file.text.clone(), file.revision, form);
        // The one it was typed in may be gone, and Rho saves from none such.
        folder.clone_into(&mut file.folder);
        let folder = file.folder.clone();
        let executor = cx.background_executor().clone();
        let key = key.clone();
        file.saving = Some(cx.spawn(async move |this, cx| {
            let ended = write(host, (&folder, &key.path), text, replaces, &executor).await;
            let _ = this.update(cx, |this, cx| {
                this.answered(&key, ended, cx);
                // It may be connected again already, which passed over a file
                // being saved. If not, this changes nothing.
                this.settle_on(&key.machine, cx);
            });
        }));
        cx.notify();
    }

    fn answered(&mut self, key: &FileKey, ended: Ended, cx: &mut Context<'_, Self>) {
        *self.saves.entry(key.clone()).or_default() += 1;
        let Some(file) = self.files.get_mut(key) else {
            return;
        };
        file.saving = None;
        let again = std::mem::take(&mut file.again);
        let folder = file.folder.clone();
        cx.notify();
        match ended {
            Ended::Written(sent, revision) => {
                file.trouble = None;
                file.lost.clear();
                file.base.sha256.clone_from(&sent.version.sha256);
                file.base_text = Some(Arc::clone(&sent.text));
                // What was typed since isn't saved.
                let saved = file.revision == revision || same_text(&file.text, &sent.text);
                if saved {
                    self.forget(key, cx);
                } else {
                    self.write_soon(key, cx);
                }
                cx.emit(Saved {
                    key: key.clone(),
                    now: sent,
                });
                if again && !saved {
                    self.save(key, &folder, Over::Edited, cx);
                }
            }
            Ended::Moved(now) => {
                // Why an earlier save failed is past.
                file.trouble = None;
                self.found(key, &now, cx);
                // It holds what the edit is over after all: what a save
                // whose answer was lost had written, or what it held before.
                let settled = (self.files.get(key)).is_some_and(|file| file.trouble.is_none());
                if settled {
                    self.save(key, &folder, Over::Edited, cx);
                }
            }
            Ended::Refused(why) => file.trouble = Some(Trouble::Refused(why)),
            // An earlier one may still have landed.
            Ended::Unconnected if matches!(file.trouble, Some(Trouble::Lost)) => {}
            Ended::Unconnected => file.trouble = Some(Trouble::Unconnected),
            Ended::Lost(sent) => {
                file.lost.push(sent);
                file.trouble = Some(Trouble::Lost);
            }
        }
    }

    fn write_soon(&mut self, key: &FileKey, cx: &mut Context<'_, Self>) {
        if !self.unwritten.contains(key) {
            self.unwritten.push(key.clone());
        }
        if self.timer.is_none() {
            self.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAVE_AFTER).await;
                let _ = this.update(cx, |this, _| this.write());
            }));
        }
    }

    /// Writes what changed to the database.
    pub(crate) fn write(&mut self) {
        self.timer = None;
        for key in std::mem::take(&mut self.unwritten) {
            let machine = key.machine.to_string();
            let Some(file) = self.files.get(&key) else {
                self.db.execute(
                    "DELETE FROM unsaved_files WHERE machine = ?1 AND path = ?2",
                    (machine, &key.path),
                );
                continue;
            };
            let ends = match file.base.form.ends {
                LineEnds::Lf => "lf",
                LineEnds::CrLf => "crlf",
                LineEnds::Mixed => "mixed",
            };
            self.db.execute(
                "INSERT OR REPLACE INTO unsaved_files \
                 (machine, path, folder, base, mark, ends, text) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                (
                    machine,
                    &key.path,
                    file.folder.to_string_lossy(),
                    &file.base.sha256,
                    file.base.form.mark,
                    ends,
                    file.text.to_string(),
                ),
            );
        }
    }
}
