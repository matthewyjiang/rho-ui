//! Where rho-ui keeps what it saves: the settings the user chooses, in a
//! text file in the config directory (see [`crate::settings`]), and
//! everything it remembers between runs, in one SQLite database,
//! [`StateDb`].

use std::{cell::RefCell, fmt::Write as _, rc::Rc};
#[cfg(not(target_family = "wasm"))]
use std::{io, path::Path};

#[cfg(not(target_family = "wasm"))]
use rho_ui_core::platform::{self, AppDir};
use rusqlite::{Connection, Params, Row, TransactionBehavior};

/// Writes `text` to a temporary file next to `path` and renames it over
/// `path`, so a crash never leaves half a file.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)
}

/// Bump when any table, in [`SCHEMA`] or [`ADDED`], changes or goes: a
/// database of another version starts over empty, as rho-ui writes no
/// migrations. A new table goes in [`ADDED`] instead, with no bump, so a
/// database keeps its data.
pub(crate) const SCHEMA_VERSION: i32 = 15;

/// The tables as of [`SCHEMA_VERSION`]; see also [`ADDED`]. Each belongs
/// to the module that reads and writes it.
/// Tables keyed by text are `WITHOUT ROWID`, so the key is stored once
/// rather than in the table and again in its index.
const SCHEMA: &str = "
    -- The user's projects, in the order added (rowid); see crate::projects.
    -- The path's bytes, as a path needn't be UTF-8.
    CREATE TABLE projects (
        machine TEXT NOT NULL,
        path BLOB NOT NULL,
        UNIQUE (machine, path)
    ) STRICT;
    -- The sidebar filter's hidden machines, and the projects it keeps to
    -- (the path's bytes); see crate::sidebar::SavedFilter.
    CREATE TABLE filter_machines (machine TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
    CREATE TABLE filter_projects (
        machine TEXT NOT NULL,
        path BLOB NOT NULL,
        PRIMARY KEY (machine, path)
    ) STRICT, WITHOUT ROWID;
    -- The last settings sync to each computer, which `machine` names, as
    -- JSON, kept so Revert can put back what it overwrote; see
    -- crate::settings_sync.
    CREATE TABLE sync_snapshots (
        machine TEXT PRIMARY KEY,
        snapshot TEXT NOT NULL
    ) STRICT, WITHOUT ROWID;
    -- One-off values, by Key.
    CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;
";

/// Tables added since [`SCHEMA_VERSION`] last changed, made where missing
/// on every open, so a database keeps its data as it gains them. They move
/// into [`SCHEMA`] at the next bump, as `CREATE TABLE IF NOT EXISTS` never
/// changes a table that is there. Name each in [`SHARED`] or
/// [`UNSENT`] too.
const ADDED: &str = "
    CREATE TABLE IF NOT EXISTS guest_origins (
        machine TEXT PRIMARY KEY,
        daemon TEXT NOT NULL,
        origin TEXT NOT NULL
    ) STRICT, WITHOUT ROWID;

    -- Where each card of the Machines graph was put, by node: its centre,
    -- in thousandths of a rem; see crate::settings_view::machines::places.
    CREATE TABLE IF NOT EXISTS graph_positions (
        node TEXT PRIMARY KEY,
        x INTEGER NOT NULL,
        y INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID;

    -- Each message typed and not sent, in the order last changed (rowid):
    -- draft holds JSON: for a new session, where it starts and its settings;
    -- for an existing session, the message being replied to, if any.
    -- See crate::unsent.
    CREATE TABLE IF NOT EXISTS unsent (
        owner TEXT NOT NULL UNIQUE,
        machine TEXT NOT NULL,
        session TEXT,
        daemon TEXT,
        draft TEXT,
        text TEXT NOT NULL,
        maybe_sent INTEGER NOT NULL
    ) STRICT;
    -- What is attached to each, in order: an image's or a text's bytes, or
    -- only a file's path.
    CREATE TABLE IF NOT EXISTS unsent_attachments (
        owner TEXT NOT NULL,
        place INTEGER NOT NULL,
        kind TEXT NOT NULL,
        name TEXT NOT NULL,
        data BLOB NOT NULL,
        UNIQUE (owner, place)
    ) STRICT;
    -- What was entered on the surfaces of each session and not sent, as JSON.
    CREATE TABLE IF NOT EXISTS unsent_inputs (
        owner TEXT NOT NULL UNIQUE,
        inputs TEXT NOT NULL
    ) STRICT;

    -- What was typed in each file and not saved, over which version of it,
    -- and how that ends its lines; see crate::unsaved_files.
    CREATE TABLE IF NOT EXISTS unsaved_files (
        machine TEXT NOT NULL,
        path TEXT NOT NULL,
        folder TEXT NOT NULL,
        base TEXT NOT NULL,
        mark INTEGER NOT NULL,
        ends TEXT NOT NULL,
        text TEXT NOT NULL,
        UNIQUE (machine, path)
    ) STRICT;

    -- The sessions whose notice that their project's hooks are off was
    -- closed, in that order (rowid); see
    -- crate::session_view::ClosedHooksNotices, which keeps the last few.
    CREATE TABLE IF NOT EXISTS closed_hooks_notices (
        session TEXT NOT NULL UNIQUE
    ) STRICT;

    -- What the user chose in each custom panel, by the name its view gives
    -- the value, as JSON; see crate::panels::Kept.
    CREATE TABLE IF NOT EXISTS panels (
        panel TEXT NOT NULL,
        name TEXT NOT NULL,
        value TEXT NOT NULL,
        PRIMARY KEY (panel, name)
    ) STRICT, WITHOUT ROWID;
";

/// How the file is kept, set on every connection. Sizes measured with rows
/// shaped like rho's (UUID sessions, 46-character prompt IDs); times with
/// one-row writes on an `NVMe` disk.
///
/// - `page_size`, before the first table: with 1 KiB pages the file is
///   6 KiB empty and 116 KiB with 300 sessions and 5,000 turns, against 24
///   and 132 KiB with SQLite's 4 KiB default, and about the same (445 KiB)
///   at 1,000 sessions and 20,000 turns. Each write adds one page to the
///   WAL, so it shrinks by the same factor.
/// - `synchronous = NORMAL`: a commit stops waiting on fsync, which took
///   writes from 5 ms to 0.02 ms at the median on the UI thread. A power
///   cut can lose the last writes; the file stays whole.
/// - `wal_autocheckpoint`: the WAL peaks at 108 KiB, 100 one-page writes,
///   where SQLite's default of 1,000 lets it reach about 1 MiB. The
///   checkpoint every 100 writes takes about 10 ms.
/// - `secure_delete`: what is deleted is zeroed in the file, so a message
///   sent or discarded doesn't stay in it. Measured in a debug build, text
///   writes cost the same as without it (about 10 µs), and deleting a 2 MB
///   image takes 8 ms rather than 0.6 ms.
const PRAGMAS: &str = "
    PRAGMA page_size = 1024;
    PRAGMA journal_mode = WAL;
    PRAGMA synchronous = NORMAL;
    PRAGMA wal_autocheckpoint = 100;
    PRAGMA secure_delete = ON;
";

/// A value in the `kv` table. One enum, so no two modules share a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    /// The desktop window's display, normal bounds and maximization, as JSON.
    #[cfg(not(target_family = "wasm"))]
    WindowGeometry,
    /// The session last on screen and its machine and daemon IDs, as JSON.
    LastSession,
    /// The tab that shows in the right panel, and its session, as JSON; see
    /// `crate::right_panel::last_tab`.
    LastTab,
    /// The draft on screen, by its ID, in a page's own database.
    LastDraft,
    /// The version of the page that last loaded itself anew for its server's
    /// update, in a page's own database.
    Reloaded,
    /// What that lost, in words, for the page after it to say; as above.
    LostInUpdate,
    /// `open` or `collapsed`; see [`crate::sidebar::SidebarLayout`].
    SidebarLayout,
    /// The open sidebar's width in rems; see
    /// [`crate::sidebar::SidebarLayout`].
    SidebarWidth,
    /// `open` or `folded`; see [`crate::sidebar::SectionFolds`].
    LeadsFold,
    /// `open` or `folded`; see [`crate::sidebar::SectionFolds`].
    SessionsFold,
    /// `shown` or `hidden`; see [`crate::right_panel::PanelLayout`].
    RightPanel,
    /// The right panel's width in rems; see
    /// [`crate::right_panel::PanelLayout`].
    RightPanelWidth,
    /// `local` or `new-worktree`; see
    /// [`crate::project_picker::LastCheckout`].
    Checkout,
    /// Theme names, newest first; see [`crate::themes::RecentThemes`].
    RecentThemes,
    /// rho's provider IDs in the model list's order, one a line; see
    /// [`crate::session_settings::ModelGroups`].
    ModelProviderOrder,
    /// The provider IDs whose model groups are folded, one a line.
    FoldedModelProviders,
    /// The runtimes whose model list sections are folded, one a line.
    FoldedModelRuntimes,
    /// `list` or `graph`; see [`crate::settings_view::MachinesView`].
    MachinesView,
    /// The daemon each machine's hello last named, a line per machine; see
    /// [`crate::machines::KnownDaemons`].
    MachineDaemons,
    /// Each machine's bot, a line per bot; see [`crate::bot::KnownBots`].
    KnownBots,
    /// The agent each machine's onboarding ended with, a line per machine;
    /// see [`crate::onboarding::SetupAgents`].
    SetupAgents,
    /// This client's id, which every redeem sends; see
    /// `crate::machines::ClientId`. A browser has none.
    #[cfg(not(target_family = "wasm"))]
    ClientId,
    /// The machines each join waits on, a line per machine; see
    /// [`crate::machines::JoinStore`].
    PendingJoins,
    /// The setups of machines just added that aren't finished, as JSON; see
    /// [`crate::machines::Setups`].
    MachineSetups,
    /// The Machines graph's default canvas when a card was first put
    /// somewhere, in thousandths of a rem, `width height`; see
    /// [`crate::settings_view::Places`].
    MachinesGraphWorld,
}

impl Key {
    fn name(self) -> &'static str {
        match self {
            #[cfg(not(target_family = "wasm"))]
            Key::WindowGeometry => "window-geometry",
            Key::LastSession => "last-session",
            Key::LastTab => "last-tab",
            Key::LastDraft => "last-draft",
            Key::Reloaded => "reloaded",
            Key::LostInUpdate => "lost-in-update",
            Key::SidebarLayout => "sidebar-layout",
            Key::SidebarWidth => "sidebar-width",
            Key::LeadsFold => "leads-fold",
            Key::SessionsFold => "sessions-fold",
            Key::RightPanel => "right-panel",
            Key::RightPanelWidth => "right-panel-width",
            Key::Checkout => "checkout",
            Key::RecentThemes => "recent-themes",
            Key::ModelProviderOrder => "model-provider-order",
            Key::FoldedModelProviders => "folded-model-providers",
            Key::FoldedModelRuntimes => "folded-model-runtimes",
            Key::MachinesView => "machines-view",
            Key::MachineDaemons => "machine-daemons",
            Key::KnownBots => "known-bots",
            Key::SetupAgents => "setup-agents",
            #[cfg(not(target_family = "wasm"))]
            Key::ClientId => "client-id",
            Key::PendingJoins => "pending-joins",
            Key::MachineSetups => "machine-setups",
            Key::MachinesGraphWorld => "machines-graph-world",
        }
    }
}

/// rho-ui's state database, `state.sqlite3` in its state folder
/// ([`AppDir::State`]: by default `~/.local/state/rho-ui`), or one in memory when
/// that can't be opened, and in tests. Owners load their rows once and
/// write each change as it happens. Writes are best effort: a failed one
/// loses one change and says so on stderr.
///
/// In a browser it is a copy, in memory, of the one on the server's
/// machine, as `rho-ui serve` shares it ([`Self::from_image`]), which sends
/// each write on to that one ([`Self::forwarding`]).
///
/// Cloning shares the one connection. GPUI runs everything that touches it
/// on the main thread.
#[derive(Clone)]
pub(crate) struct StateDb {
    /// Borrowed mutably only to make its image.
    connection: Rc<RefCell<Connection>>,
    /// Where each write goes besides, as SQL with its values in it.
    forward: Option<Rc<dyn Fn(String)>>,
}

impl std::fmt::Debug for StateDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StateDb")
            .field("path", &self.connection.borrow().path())
            .field("forwards", &self.forward.is_some())
            .finish()
    }
}

impl StateDb {
    /// Opens the database in the state folder, creating it if need
    /// be. When it can't, rho-ui runs on one in memory, remembering nothing
    /// past this run, and says why on stderr. A browser has no folder for
    /// it, and runs on one in memory.
    #[cfg(not(target_family = "wasm"))]
    #[expect(
        clippy::print_stderr,
        reason = "rho-ui has no log; stderr reaches the terminal or the journal"
    )]
    pub(crate) fn open() -> Self {
        let Some(path) = Self::file() else {
            eprintln!("rho-ui: no state directory (set HOME); nothing will be remembered");
            return Self::in_memory();
        };
        Self::open_at(&path).unwrap_or_else(|error| {
            eprintln!(
                "rho-ui: can't open {}: {error}; nothing will be remembered",
                path.display()
            );
            Self::in_memory()
        })
    }

    /// Where the database is: `state.sqlite3` in the state folder.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn file() -> Option<std::path::PathBuf> {
        platform::app_dir(AppDir::State).map(|dir| dir.join("state.sqlite3"))
    }

    /// Opens the database at `path`, making its directory if need be.
    #[cfg(not(target_family = "wasm"))]
    fn open_at(path: &Path) -> rusqlite::Result<Self> {
        Self::connect(path).map(Self::wrap)
    }

    /// A connection to the database at `path`, set up as [`Self::open`]
    /// does: `rho-ui serve`'s, which shares it with a browser.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn connect(path: &Path) -> rusqlite::Result<Connection> {
        if let Some(dir) = path.parent() {
            // A directory that can't be made fails the open, which says so.
            let _ = std::fs::create_dir_all(dir);
        }
        let mut connection = Connection::open(path)?;
        #[cfg(unix)]
        keep_private(path);
        set_up(&mut connection)?;
        Ok(connection)
    }

    /// A copy in memory of the database whose `image` [`image`] made.
    #[cfg_attr(
        not(any(target_family = "wasm", test)),
        expect(dead_code, reason = "only a browser loads an image")
    )]
    pub(crate) fn from_image(image: &[u8]) -> rusqlite::Result<Self> {
        let mut connection = Connection::open_in_memory()?;
        connection.deserialize_read_exact(rusqlite::MAIN_DB, image, image.len(), false)?;
        set_up(&mut connection)?;
        Ok(Self::wrap(connection))
    }

    /// This database, sending each write to `forward` too, as SQL with its
    /// values in it: to the server's, or to the tab's storage.
    #[cfg_attr(
        not(any(target_family = "wasm", test)),
        expect(dead_code, reason = "only a browser's go elsewhere")
    )]
    pub(crate) fn forwarding(self, forward: impl Fn(String) + 'static) -> Self {
        Self {
            forward: Some(Rc::new(forward)),
            ..self
        }
    }

    /// [`image`] of it.
    #[cfg(any(target_family = "wasm", test))]
    pub(crate) fn image(&self, unsent: &[&str]) -> rusqlite::Result<Vec<u8>> {
        image(&mut self.connection.borrow_mut(), unsent)
    }

    /// A database in memory, gone when rho-ui quits.
    pub(crate) fn in_memory() -> Self {
        let mut connection =
            Connection::open_in_memory().expect("SQLite opens a database in memory");
        set_up(&mut connection).expect("SQLite sets up a database in memory");
        Self::wrap(connection)
    }

    fn wrap(connection: Connection) -> Self {
        Self {
            connection: Rc::new(RefCell::new(connection)),
            forward: None,
        }
    }

    /// Runs one write. Best effort; see [`StateDb`].
    #[expect(
        clippy::print_stderr,
        reason = "rho-ui has no log; stderr reaches the terminal or the journal"
    )]
    pub(crate) fn execute(&self, sql: &str, params: impl Params) {
        if let Err(error) = self.try_execute(sql, params) {
            eprintln!("rho-ui: couldn't save state: {error}");
        }
    }

    /// Runs one write, for [`Self::together`].
    pub(crate) fn try_execute(&self, sql: &str, params: impl Params) -> rusqlite::Result<()> {
        let connection = self.connection.borrow();
        let written = connection.prepare_cached(sql).and_then(|mut statement| {
            statement.execute(params)?;
            // The statement with its values in it, as SQLite writes them:
            // integers, text quoted, blobs in hex. The schema has no REAL,
            // which this would round to 15 digits (see the test
            // `no_column_holds_a_real_which_a_shared_copy_would_round`).
            // Made only to be sent on, as it copies every value.
            Ok(self.forward.as_ref().and_then(|_| statement.expanded_sql()))
        })?;
        if let (Some(sql), Some(forward)) = (written, &self.forward) {
            forward(sql);
        }
        Ok(())
    }

    /// Runs the writes `write` makes with [`Self::try_execute`] as one: a
    /// crash, or one that fails, keeps none. Says whether they were kept.
    #[expect(
        clippy::print_stderr,
        reason = "rho-ui has no log; stderr reaches the terminal or the journal"
    )]
    pub(crate) fn together(&self, write: impl FnOnce(&Self) -> rusqlite::Result<()>) -> bool {
        let connection = self.connection.borrow();
        let written = connection.unchecked_transaction().and_then(|all| {
            write(self)?;
            all.commit()
        });
        if let Err(error) = &written {
            eprintln!("rho-ui: couldn't save state: {error}");
        }
        written.is_ok()
    }

    /// Every row `sql` returns, made by `row`. Empty, and said on stderr,
    /// if the query fails.
    #[expect(
        clippy::print_stderr,
        reason = "rho-ui has no log; stderr reaches the terminal or the journal"
    )]
    pub(crate) fn query<T>(
        &self,
        sql: &str,
        params: impl Params,
        row: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Vec<T> {
        self.try_query(sql, params, row).unwrap_or_else(|error| {
            eprintln!("rho-ui: couldn't read state: {error}");
            Vec::new()
        })
    }

    /// [`Self::query`] for an owner to whom no rows and a failure differ.
    pub(crate) fn try_query<T>(
        &self,
        sql: &str,
        params: impl Params,
        row: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<Vec<T>> {
        let connection = self.connection.borrow();
        let mut statement = connection.prepare_cached(sql)?;
        let rows = statement.query_map(params, row)?;
        rows.collect()
    }

    /// The value at `key`, if it was ever set.
    pub(crate) fn get(&self, key: Key) -> Option<String> {
        self.query("SELECT value FROM kv WHERE key = ?1", [key.name()], |row| {
            row.get(0)
        })
        .pop()
    }

    /// The value `connection`'s database keeps at `key`, for `rho-ui serve`.
    #[cfg(unix)]
    pub(crate) fn kept(connection: &Connection, key: Key) -> rusqlite::Result<Option<String>> {
        use rusqlite::OptionalExtension as _;

        let sql = "SELECT value FROM kv WHERE key = ?1";
        let row = connection.query_row(sql, [key.name()], |row| row.get(0));
        row.optional()
    }

    /// Keeps `value` at `key` in `connection`'s database unless it has one,
    /// and returns the one it has: for `rho-ui serve`, beside a desktop app.
    #[cfg(unix)]
    pub(crate) fn keep_first(
        connection: &Connection,
        key: Key,
        value: &str,
    ) -> rusqlite::Result<String> {
        connection.execute(
            "INSERT OR IGNORE INTO kv (key, value) VALUES (?1, ?2)",
            (key.name(), value),
        )?;
        let kept = Self::kept(connection, key)?;
        Ok(kept.unwrap_or_else(|| value.to_owned()))
    }

    pub(crate) fn set(&self, key: Key, value: &str) {
        self.execute(
            "INSERT OR REPLACE INTO kv (key, value) VALUES (?1, ?2)",
            (key.name(), value),
        );
    }

    /// Forgets the value at `key`.
    pub(crate) fn remove(&self, key: Key) {
        self.execute("DELETE FROM kv WHERE key = ?1", [key.name()]);
    }
}

/// Lets only the user read the database at `path`, which holds messages not
/// sent yet. SQLite makes the files beside it with its mode; those another
/// rho-ui has open are there already.
#[cfg(unix)]
fn keep_private(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;

    for beside in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(beside);
        let private = std::fs::Permissions::from_mode(0o600);
        match std::fs::set_permissions(&file, private) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                rho_ui_core::platform::say(format_args!(
                    "rho-ui: couldn't make {} private: {error}",
                    file.display()
                ));
            }
            Ok(()) | Err(_) => {}
        }
    }
}

/// Sets up `connection`: [`PRAGMAS`], with WAL so a second rho-ui's reads
/// don't wait on writes, the schema, made afresh when the version differs,
/// and the tables [`ADDED`] since.
fn set_up(connection: &mut Connection) -> rusqlite::Result<()> {
    connection.execute_batch(PRAGMAS)?;
    // Immediate: a second rho-ui starting at the same moment waits here,
    // then finds the schema made.
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i32 = transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version != SCHEMA_VERSION {
        let tables = transaction
            .prepare(
                "SELECT name FROM sqlite_schema \
                 WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // Writing to a String can't fail.
        let mut batch = String::new();
        for table in &tables {
            let _ = write!(batch, "DROP TABLE \"{table}\";");
        }
        let _ = write!(batch, "{SCHEMA} PRAGMA user_version = {SCHEMA_VERSION};");
        transaction.execute_batch(&batch)?;
    }
    transaction.execute_batch(ADDED)?;
    transaction.commit()?;
    Ok(())
}

/// The tables whose rows every [`image`] has.
#[cfg(any(unix, target_family = "wasm", test))]
const SHARED: &[&str] = &[
    "projects",
    "filter_machines",
    "filter_projects",
    "sync_snapshots",
    "kv",
    "guest_origins",
    "graph_positions",
    "closed_hooks_notices",
    "panels",
];

/// The tables of what the user hasn't sent, whose rows an [`image`] has only
/// if asked for: a tab's own, never `rho-ui serve`'s.
#[cfg(any(target_family = "wasm", test))]
pub(crate) const UNSENT: &[&str] = &[
    "unsent",
    "unsent_attachments",
    "unsent_inputs",
    "unsaved_files",
];

/// [`UNSENT`] but for what is attached to messages, which can come to
/// megabytes, and so the messages that are nothing else.
#[cfg(any(target_family = "wasm", test))]
pub(crate) const UNSENT_TEXT: &[&str] = &["unsent", "unsent_inputs", "unsaved_files"];

/// [`UNSENT_TEXT`] but for the text typed in files.
#[cfg(any(target_family = "wasm", test))]
pub(crate) const UNSENT_MESSAGES: &[&str] = &["unsent", "unsent_inputs"];

/// `connection`'s database as one image, as SQLite serializes it, for
/// [`StateDb::from_image`] to load: what `rho-ui serve` sends a browser, or
/// what a page keeps in its tab.
///
/// It is made table by table in a new database in memory, with the rows of
/// the [`SHARED`] tables and of those in `unsent`. Any other is there but
/// empty, costs nothing however large it is, and leaves no trace of its rows
/// in the free space.
#[cfg(any(unix, target_family = "wasm", test))]
pub(crate) fn image(connection: &mut Connection, unsent: &[&str]) -> rusqlite::Result<Vec<u8>> {
    connection.execute_batch("ATTACH ':memory:' AS image")?;
    let image =
        fill_image(connection, unsent).and_then(|()| Ok(connection.serialize("image")?.to_vec()));
    // After a failure too, or the next image finds the name taken.
    let detached = connection.execute_batch("DETACH image");
    let image = image?;
    detached?;
    Ok(image)
}

/// Copies the tables of `connection`'s database into the empty one attached
/// as `image`, with the rows of those [`SHARED`] or in `unsent`.
#[cfg(any(unix, target_family = "wasm", test))]
fn fill_image(connection: &mut Connection, unsent: &[&str]) -> rusqlite::Result<()> {
    let page_size: i64 = connection.query_row("PRAGMA main.page_size", [], |row| row.get(0))?;
    connection.execute_batch(&format!("PRAGMA image.page_size = {page_size}"))?;
    // One transaction, so every table is as of the same moment.
    let transaction = connection.transaction()?;
    let version: i32 = transaction.query_row("PRAGMA main.user_version", [], |row| row.get(0))?;
    let tables = transaction
        .prepare(
            "SELECT s.name, s.sql, t.wr FROM main.sqlite_schema s, pragma_table_list(s.name) t \
             WHERE s.type = 'table' AND s.name NOT LIKE 'sqlite_%'",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(String, String, bool)>>>()?;
    // Writing to a String can't fail.
    let mut batch = format!("PRAGMA image.user_version = {version};");
    for (table, sql, without_rowid) in &tables {
        // SQLite keeps each statement as `CREATE TABLE name ...`.
        let create = sql.replacen("CREATE TABLE ", "CREATE TABLE image.", 1);
        let _ = write!(batch, "{create};");
        let name = table.as_str();
        if !SHARED.contains(&name) && !unsent.contains(&name) {
            continue;
        }
        let _ = write!(
            batch,
            "INSERT INTO image.\"{name}\" SELECT * FROM main.\"{name}\""
        );
        if name == "unsent" && !unsent.contains(&"unsent_attachments") {
            batch.push_str(
                " WHERE text <> '' OR (session IS NOT NULL AND draft IS NOT NULL) \
                 OR owner IN (SELECT owner FROM main.unsent_inputs)",
            );
        }
        // Some tables are in the order their rows were added.
        if !without_rowid {
            batch.push_str(" ORDER BY rowid");
        }
        batch.push(';');
    }
    transaction.execute_batch(&batch)?;
    transaction.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_survives_reopening_the_file() {
        let dir = std::env::temp_dir().join(format!("rho-ui-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("state.sqlite3");
        let db = StateDb::open_at(&path).expect("the database opens");
        db.set(Key::SidebarLayout, "collapsed");
        // A second connection, as a second rho-ui would have, sees it.
        let other = StateDb::open_at(&path).expect("the database opens again");
        assert_eq!(other.get(Key::SidebarLayout).as_deref(), Some("collapsed"));
        let mode = db.query("PRAGMA journal_mode", [], |row| row.get::<_, String>(0));
        assert_eq!(mode, ["wal"]);
        drop((db, other));
        let reopened = StateDb::open_at(&path).expect("the database opens after closing");
        assert_eq!(
            reopened.get(Key::SidebarLayout).as_deref(),
            Some("collapsed")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn another_schema_version_starts_over() {
        let mut connection = Connection::open_in_memory().expect("SQLite opens in memory");
        connection
            .execute_batch("CREATE TABLE old (x); PRAGMA user_version = 99;")
            .expect("an old schema");
        set_up(&mut connection).expect("the schema applies");
        let db = StateDb::wrap(connection);
        db.set(Key::SidebarLayout, "collapsed");
        assert_eq!(db.get(Key::SidebarLayout).as_deref(), Some("collapsed"));
        let old = db.query(
            "SELECT name FROM sqlite_schema WHERE name = 'old'",
            [],
            |row| row.get::<_, String>(0),
        );
        assert!(old.is_empty(), "the old tables are gone");
    }

    /// Messages not sent yet are for the user alone to read, in a database
    /// an older rho-ui made too, and in the WAL beside it.
    #[cfg(unix)]
    #[test]
    fn only_the_user_reads_the_file() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join("state.sqlite3");
        std::fs::write(&path, "").expect("an older database");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
            .expect("one others can read");
        let _open = StateDb::connect(&path).expect("the database opens");
        for name in ["state.sqlite3", "state.sqlite3-wal"] {
            let file = std::fs::metadata(dir.path().join(name)).expect(name);
            assert_eq!(file.permissions().mode() & 0o777, 0o600, "{name}");
        }
    }

    /// A database from the released rho-ui, schema version 15, keeps every
    /// table's data on an update and gains the tables added since. It fails
    /// once `SCHEMA_VERSION` changes: then rewrite it for that version.
    #[test]
    fn a_released_database_keeps_its_data_and_gains_new_tables() {
        let mut connection = Connection::open_in_memory().expect("SQLite opens in memory");
        connection
            .execute_batch(&format!("{SCHEMA} PRAGMA user_version = 15;"))
            .expect("the released schema, before the tables added since");
        connection
            .execute_batch(
                "INSERT INTO projects (machine, path) VALUES ('local', x'2f73726321');
                 INSERT INTO filter_machines (machine) VALUES ('box');
                 INSERT INTO filter_projects (machine, path) VALUES ('local', x'2f73726321');
                 INSERT INTO sync_snapshots (machine, snapshot) VALUES ('box', '{}');
                 INSERT INTO kv (key, value) VALUES ('machines-view', 'graph');",
            )
            .expect("a row in every table");
        set_up(&mut connection).expect("the schema applies");
        let db = StateDb::wrap(connection);
        let kept = db.query(
            "SELECT (SELECT machine FROM projects) || (SELECT machine FROM filter_machines) \
             || (SELECT machine FROM filter_projects) || (SELECT snapshot FROM sync_snapshots) \
             || (SELECT value FROM kv WHERE key = 'machines-view')",
            [],
            |row| row.get::<_, Option<String>>(0),
        );
        assert_eq!(kept, [Some("localboxlocal{}graph".to_owned())]);
        db.execute(
            "INSERT INTO graph_positions (node, x, y) VALUES ('machine:local', 1, 2)",
            [],
        );
        let placed = db.query("SELECT node FROM graph_positions", [], |row| {
            row.get::<_, String>(0)
        });
        assert_eq!(placed, ["machine:local"]);
    }

    /// A browser's copy sends its writes on as SQL that SQLite writes out
    /// (`StateDb::execute`), which rounds a REAL to 15 digits: the server's
    /// database would then hold another number than the page's.
    #[test]
    fn no_column_holds_a_real_which_a_shared_copy_would_round() {
        let db = StateDb::in_memory();
        let reals = db.query(
            "SELECT m.name || '.' || c.name FROM sqlite_schema m, pragma_table_info(m.name) c \
             WHERE m.type = 'table' AND (upper(c.type) LIKE '%REAL%' \
             OR upper(c.type) LIKE '%FLOA%' OR upper(c.type) LIKE '%DOUB%')",
            [],
            |row| row.get::<_, String>(0),
        );
        assert!(reals.is_empty(), "REAL columns: {reals:?}");
    }

    /// A browser's copy starts as the server's database is, writes in its
    /// WAL included, and each write it makes, sent on and applied there,
    /// leaves both with the same rows: quotes, newlines and bytes that
    /// aren't UTF-8 too.
    #[test]
    fn a_shared_copy_starts_as_the_database_and_its_writes_replay_there() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let mut server = StateDb::connect(&dir.path().join("state.sqlite3"))
            .expect("the server's database opens");
        server
            .execute_batch("INSERT INTO kv (key, value) VALUES ('sidebar-layout', 'collapsed')")
            .expect("a row in the WAL");
        let sent = Rc::new(std::cell::RefCell::new(Vec::new()));
        let copy = StateDb::from_image(&image(&mut server, &[]).expect("an image"))
            .expect("the copy loads")
            .forwarding({
                let sent = Rc::clone(&sent);
                move |sql| sent.borrow_mut().push(sql)
            });
        assert_eq!(copy.get(Key::SidebarLayout).as_deref(), Some("collapsed"));

        copy.set(Key::SidebarLayout, "it's\nopen");
        copy.execute(
            "INSERT INTO projects (machine, path) VALUES (?1, ?2)",
            ("local", b"/w/\xff'a".as_slice()),
        );
        for sql in sent.borrow().iter() {
            server
                .execute_batch(sql)
                .expect("the server applies the write");
        }
        let server = StateDb::wrap(server);
        for db in [&copy, &server] {
            assert_eq!(db.get(Key::SidebarLayout).as_deref(), Some("it's\nopen"));
            let projects = db.query("SELECT machine, path FROM projects", [], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
            });
            assert_eq!(projects, [("local".to_owned(), b"/w/\xff'a".to_vec())]);
        }
    }

    /// Two rows for every table, in no order of their keys, and "secret" in
    /// each one that isn't sent.
    const ROWS: &str = "
        INSERT INTO projects VALUES ('local', x'7a'), ('box', x'61');
        INSERT INTO filter_machines VALUES ('b'), ('a');
        INSERT INTO filter_projects VALUES ('local', x'ff'), ('box', x'00');
        INSERT INTO sync_snapshots VALUES ('b', '{}'), ('a', '{\"a\": 1}');
        INSERT INTO kv VALUES ('machines-view', 'graph'), ('checkout', 'local');
        INSERT INTO guest_origins VALUES ('b', 'd1', 'http://b'), ('a', 'd2', 'http://a');
        INSERT INTO graph_positions VALUES ('machine:b', -1, 2), ('machine:a', 3, 4);
        INSERT INTO closed_hooks_notices VALUES ('b'), ('a');
        INSERT INTO panels VALUES ('b', 'tab', '1'), ('a', 'tab', '2');
        INSERT INTO unsent VALUES
            ('draft/2', 'local', NULL, NULL, '{}', 'secret text', 0),
            ('draft/1', 'local', NULL, NULL, '{}', '', 1);
        INSERT INTO unsent_attachments VALUES
            ('draft/2', 0, 'text', 'secret name', x'00'),
            ('draft/1', 0, 'text', 'secret name', x'01');
        INSERT INTO unsent_inputs VALUES
            ('session/b', 'secret choice'), ('session/a', 'secret choice');
        INSERT INTO unsaved_files VALUES
            ('local', '/b', '/', 'v1', 0, 'lf', 'secret file'),
            ('local', '/a', '/', 'v1', 0, 'lf', 'secret file');
    ";

    /// Each table with the SQL that made it, and its rows in the order a
    /// plain read gives them.
    fn contents(db: &StateDb) -> Vec<(String, String, Vec<Vec<rusqlite::types::Value>>)> {
        let tables = db.query(
            "SELECT name, sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY name",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        );
        tables
            .into_iter()
            .map(|(name, sql)| {
                let rows = db.query(&format!("SELECT * FROM {name} NOT INDEXED"), [], |row| {
                    (0..row.as_ref().column_count())
                        .map(|column| row.get(column))
                        .collect()
                });
                (name, sql, rows)
            })
            .collect()
    }

    /// An image loads into the same tables with the same rows in the same
    /// order, but for the unsent ones it wasn't asked for, which are nowhere in
    /// its bytes. A table in neither `SHARED` nor `UNSENT` fails here.
    #[test]
    fn an_image_has_the_shared_rows_and_the_unsent_ones_asked_for() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let mut server = StateDb::connect(&dir.path().join("state.sqlite3"))
            .expect("the server's database opens");
        server.execute_batch(ROWS).expect("rows in every table");
        let images = [UNSENT, UNSENT_TEXT, UNSENT_MESSAGES, &[]]
            .map(|unsent| (unsent, image(&mut server, unsent).expect("an image")));
        let whole = contents(&StateDb::wrap(server));
        for (table, _, rows) in &whole {
            assert_eq!(rows.len(), 2, "give {table} two rows in ROWS");
            assert!(
                SHARED.contains(&table.as_str()) != UNSENT.contains(&table.as_str()),
                "name {table} in SHARED, or in UNSENT if a browser mustn't have it"
            );
        }
        for (unsent, image) in images {
            let mut expected = whole.clone();
            for (table, _, rows) in &mut expected {
                if !SHARED.contains(&table.as_str()) && !unsent.contains(&table.as_str()) {
                    rows.clear();
                } else if table == "unsent" && unsent != UNSENT {
                    // The other is an attachment and nothing else.
                    rows.truncate(1);
                }
            }
            let copy = StateDb::from_image(&image).expect("the image loads");
            assert_eq!(contents(&copy), expected, "with {unsent:?}");
            let secret = image.windows(6).any(|bytes| bytes == b"secret");
            assert_eq!(secret, !unsent.is_empty(), "with {unsent:?}");
        }
    }

    /// What isn't sent can be hundreds of megabytes, so an image without it
    /// never reads it: it works even where those tables can't be read.
    #[test]
    fn an_image_never_reads_the_unsent_tables_it_leaves_out() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join("state.sqlite3");
        let db = StateDb::open_at(&path).expect("the database opens");
        db.connection
            .borrow()
            .execute_batch(ROWS)
            .expect("rows in every table");
        let number = |sql: &str| {
            let row = db.query(sql, [], |row| row.get::<_, u32>(0)).pop();
            usize::try_from(row.expect(sql)).expect("a small number")
        };
        let page_size = number("PRAGMA page_size");
        let roots: Vec<usize> = UNSENT
            .iter()
            .map(|table| {
                number(&format!(
                    "SELECT rootpage FROM sqlite_schema WHERE name = '{table}'"
                ))
            })
            .collect();
        // The last connection to close puts the WAL in the file.
        drop(db);
        let mut file = std::fs::read(&path).expect("the file");
        for root in roots {
            file[(root - 1) * page_size..][..page_size].fill(0);
        }
        std::fs::write(&path, file).expect("the file is written back");

        let mut server = StateDb::connect(&path).expect("the database opens again");
        for table in UNSENT {
            let read = server.query_row(&format!("SELECT * FROM {table}"), [], |_| Ok(()));
            assert!(
                matches!(&read, Err(error) if error.sqlite_error_code()
                    == Some(rusqlite::ErrorCode::DatabaseCorrupt)),
                "{table}: {read:?}"
            );
        }
        image(&mut server, &[]).expect("an image without them");
    }
}
