//! A page's part in the update of the `rho-ui serve` it came from
//! (`app/page.rs`, `app_update/server.rs`): the server is played by the
//! test, which says each status and reads what the page asks. The server
//! itself is `tests/serve.rs`'s.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use futures::{
    channel::mpsc::{self, UnboundedReceiver},
    FutureExt as _,
};
use rho_ui_core::{
    fake_sshd::FakeSshd,
    server::{
        wire::{Check, Holds, RestartState, UpdateAsk, UpdateStatus},
        NoUpdate,
    },
    AppOffer, OfferState, RESTART_DEADLINE,
};

use super::{
    configured::{retype, wait_gone},
    machines::open_add_machine,
    prompts::open_file,
    updates::{older_daemon, write_updatable_rho},
    *,
};
use crate::{
    app::{Kept, Tab, RESTART_RETRY},
    link_menu::copy,
    store::{Key, SCHEMA_VERSION, UNSENT, UNSENT_MESSAGES, UNSENT_TEXT},
    updates::{Hold, RESTART_COUNTDOWN},
};

/// A browser's tab, for a page.
#[derive(Clone)]
pub(super) struct Browser {
    /// What it has room for.
    pub(super) room: Rc<Cell<Kept>>,
    /// How often the page loaded itself anew.
    pub(super) reloads: Rc<Cell<usize>>,
    /// The database's image, as it last kept it.
    kept: Rc<RefCell<Vec<u8>>>,
    /// The session its address names.
    pub(super) address: Rc<RefCell<Option<SessionKey>>>,
}

impl Browser {
    /// The database a page finds as it loads.
    fn kept(&self) -> StateDb {
        StateDb::from_image(&self.kept.borrow()).expect("the page had its tab keep it")
    }
}

/// A tab whose page has the state database `db`.
pub(super) fn browser_tab(db: StateDb) -> (Tab, Browser) {
    browser_tab_at(db, None)
}

/// The same, whose address named session `asked` as the page loaded.
pub(super) fn browser_tab_at(db: StateDb, asked: Option<SessionKey>) -> (Tab, Browser) {
    let browser = Browser {
        room: Rc::new(Cell::new(Kept::All)),
        reloads: Rc::default(),
        kept: Rc::default(),
        address: Rc::new(RefCell::new(asked.clone())),
    };
    let Browser {
        room,
        reloads,
        kept,
        address,
    } = browser.clone();
    let tab = Tab {
        db,
        keep: Rc::new(move |db| {
            let unsent = match room.get() {
                Kept::All => UNSENT,
                Kept::WithoutFiles => UNSENT_TEXT,
                Kept::WithoutEdits => UNSENT_MESSAGES,
                Kept::Nothing => return Kept::Nothing,
            };
            kept.replace(db.image(unsent).expect("an image"));
            room.get()
        }),
        reload: Rc::new(move || reloads.set(reloads.get() + 1)),
        asked,
        show: Rc::new(move |session| {
            address.replace(session);
        }),
    };
    (tab, browser)
}

/// A page, its tab, and what it asks of its server.
struct Page {
    ui: Harness,
    browser: Browser,
    asks: RefCell<UnboundedReceiver<UpdateAsk>>,
}

impl Page {
    /// Opens on its tab's own database, `own`, with a draft on screen.
    fn open(name: &'static str, own: &StateDb) -> Self {
        Self::open_with(name, own, FakeDaemon::start(Script::default()), None)
    }

    /// Also on a server whose machine runs `daemon` and has the program
    /// `rho`.
    fn open_with(
        name: &'static str,
        own: &StateDb,
        daemon: FakeDaemon,
        rho: Option<PathBuf>,
    ) -> Self {
        let machines = Machines {
            rho,
            ..Machines::default()
        };
        Self::open_on(name, own, daemon, machines)
    }

    /// Also with `machines`.
    fn open_on(name: &'static str, own: &StateDb, daemon: FakeDaemon, machines: Machines) -> Self {
        let (tab, browser) = browser_tab(own.clone());
        let machines = Machines {
            dir: Some(LaunchDir::Default(None)),
            tab: Some(tab),
            ..machines
        };
        let mut ui = Harness::open_with(name, daemon.target(), Some(daemon), machines);
        ui.choose_new("Session");
        ui.wait_until("a draft", |_, _, app| app.draft().is_some());
        let (asks, asked) = mpsc::unbounded();
        let update = Self::update(&mut ui);
        ui.cx
            .update(|cx| update.update(cx, |update, _| update.pretend_server(asks)));
        let page = Self {
            ui,
            browser,
            asks: RefCell::new(asked),
        };
        let nothing = UpdateAsk::Holds(Holds::default());
        assert_eq!(page.asked(), [nothing], "said as it connects");
        page
    }

    fn update(ui: &mut Harness) -> Entity<crate::app_update::AppUpdate> {
        let app = ui.app.clone();
        ui.cx
            .update(|cx| app.read(cx).updates().read(cx).app_update().clone())
    }

    /// The server says `status`, or its connection ends as it says.
    fn hears(&mut self, status: Result<UpdateStatus, NoUpdate>) {
        let update = Self::update(&mut self.ui);
        self.ui
            .cx
            .update(|cx| update.update(cx, |update, cx| update.pretend_status(status, cx)));
        self.ui.frame();
    }

    /// Waits until the page told the server that it `holds` this.
    fn tells(&mut self, holds: Holds) {
        let told = UpdateAsk::Holds(holds);
        let asks = &self.asks;
        self.ui.poll(
            WAIT,
            &format!("{told:?}"),
            |ui| {
                ui.cx.advance_clock(Duration::from_secs(1));
                ui.frame();
                let mut asks = asks.borrow_mut();
                std::iter::from_fn(|| asks.try_recv().ok()).last() == Some(told)
            },
            Harness::labels_seen,
        );
    }

    /// What the page asked since last time.
    fn asked(&self) -> Vec<UpdateAsk> {
        let mut asks = self.asks.borrow_mut();
        std::iter::from_fn(|| asks.try_recv().ok()).collect()
    }

    /// Goes on for longer than the countdown to a restart.
    fn wait_out_a_countdown(&mut self) {
        for _ in 0..2 {
            self.ui.cx.advance_clock(RESTART_COUNTDOWN);
            self.ui.frame();
        }
    }

    fn entry(&mut self) -> Option<UpdatesEntry> {
        let app = self.ui.app.clone();
        self.ui.cx.update(|cx| entry(app.read(cx), cx))
    }

    fn notices(&mut self) -> usize {
        let window = self.ui.window;
        let count = |_, window: &mut Window, cx: &mut App| window.notifications(cx).len();
        (self.ui.cx.update_window(window, count)).expect("window is open")
    }

    /// Installs the update, which a page can restart into then.
    fn install(&mut self, installed: UpdateStatus) {
        self.hears(Ok(status(OfferState::Available)));
        open_updates(&mut self.ui);
        assert_eq!(self.asked(), [UpdateAsk::Check], "opening it asks for news");
        self.ui.click("updates-update");
        assert_eq!(self.asked(), [UpdateAsk::Install]);
        self.hears(Ok(installed));
    }
}

/// A tab's database with a message of a session that isn't open: `text`,
/// and a picture.
fn unsent_elsewhere(text: &str) -> StateDb {
    let own = StateDb::in_memory();
    let owner = "session/local/elsewhere";
    own.execute(
        "INSERT INTO unsent (owner, machine, session, text, maybe_sent) \
         VALUES (?1, 'local', 'elsewhere', ?2, 0)",
        (owner, text),
    );
    own.execute(
        "INSERT INTO unsent_attachments (owner, place, kind, name, data) \
         VALUES (?1, 0, 'image', 'image/png', x'00')",
        [owner],
    );
    own
}

fn status(state: OfferState) -> UpdateStatus {
    UpdateStatus {
        check: Check::Done,
        schema: (state == OfferState::Installed).then_some(SCHEMA_VERSION),
        offer: Some(AppOffer {
            latest: "0.29.0".to_owned(),
            needs_rho: None,
            state,
        }),
        ..UpdateStatus::default()
    }
}

fn restarting(restart: RestartState) -> UpdateStatus {
    UpdateStatus {
        restart,
        ..status(OfferState::Installed)
    }
}

const UPDATED: NoUpdate = NoUpdate::Updated {
    schema: Some(SCHEMA_VERSION),
};

/// The whole way: installed, counted down, restarted once no script runs
/// or the user says so, and loaded anew once the new server answers, not
/// again if that gave the same page.
#[test]
fn a_page_updates_its_server_and_loads_itself_anew_once() {
    let mut page = Page::open("page-update", &StateDb::in_memory());
    page.ui.type_in("a message I am writing");
    page.hears(Ok(status(OfferState::Available)));
    shots(&mut page.ui, "available");
    page.install(status(OfferState::Installing));
    shots(&mut page.ui, "installing");
    page.hears(Ok(UpdateStatus {
        others: Holds {
            unsaved: false,
            terminal: true,
        },
        ..status(OfferState::Installed)
    }));
    assert_eq!(page.entry(), Some(UpdatesEntry::Restarting { seconds: 5 }));
    shots(&mut page.ui, "countdown");
    page.ui.cx.advance_clock(RESTART_COUNTDOWN);
    page.ui.frame();
    assert_eq!(page.asked(), [UpdateAsk::Restart { now: false }]);

    page.hears(Ok(restarting(RestartState::Waiting { scripts: 1 })));
    shots(&mut page.ui, "waits-for-a-script");
    page.ui.click("update-restart-now-app");
    shots(&mut page.ui, "waits-confirm");
    page.ui.click("update-restart-confirm-app");
    assert_eq!(page.asked(), [UpdateAsk::Restart { now: true }]);
    page.hears(Ok(restarting(RestartState::Restarting)));
    assert_eq!(page.entry(), Some(UpdatesEntry::RestartingNow));
    shots(&mut page.ui, "restarting");
    assert_eq!(page.asked(), [UpdateAsk::Ready]);
    let text = |db: &StateDb| db.query("SELECT text FROM unsent", [], |row| row.get(0));
    let kept: Vec<String> = text(&page.browser.kept());
    assert_eq!(kept, ["a message I am writing"], "before it said so");

    let mut tried = Duration::ZERO;
    page.hears(Err(NoUpdate::Away));
    while tried < RESTART_DEADLINE {
        page.hears(Err(NoUpdate::Away));
        tried += RESTART_RETRY;
    }
    let app = page.ui.app.clone();
    let state = (page.ui.cx).update(|cx| row_state(app.read(cx), &UpdateItem::App, cx));
    let why = "rho-ui serve didn't come back after its update. Start it again on its computer, \
               then open the address it prints.";
    assert_eq!(state, Some(RowState::NotBack { why: why.into() }));
    shots(&mut page.ui, "not-back");
    assert_eq!(page.browser.reloads.get(), 0, "nothing answers yet");
    page.hears(Err(UPDATED));
    page.hears(Err(UPDATED));
    assert_eq!(page.browser.reloads.get(), 1);
    let own = page.browser.kept();
    drop(page);

    let mut page = Page::open("page-update", &own);
    page.hears(Err(UPDATED));
    assert_eq!(page.browser.reloads.get(), 0, "that gave this page again");
    drop(page);

    let mut page = Page::open("page-update", &own);
    page.hears(Ok(status(OfferState::Available)));
    page.hears(Err(UPDATED));
    let reloads = page.browser.reloads.get();
    assert_eq!(reloads, 1, "a server took this version since");
}

/// A page says that nothing is out only once its server found that out.
#[test]
fn nothing_to_update_is_said_only_after_a_check() {
    let mut page = Page::open("page-update-check", &StateDb::in_memory());
    let says = |page: &mut Page| {
        let app = page.ui.app.clone();
        (page.ui.cx).update(|cx| app.read(cx).updates().read(cx).none_out(cx))
    };
    assert_eq!(says(&mut page), "Checking for updates…");
    for (check, said) in [
        (Check::Pending, "Checking for updates…"),
        (Check::Failed, "Couldn't check for updates"),
        (Check::Never, "This Rho UI doesn't update itself"),
        (Check::Done, "Nothing to update"),
    ] {
        page.hears(Ok(UpdateStatus {
            check,
            ..UpdateStatus::default()
        }));
        assert_eq!(says(&mut page), said);
    }
    page.hears(Err(NoUpdate::Away));
    page.hears(Err(NoUpdate::Away));
    assert_eq!(says(&mut page), "Couldn't check for updates");
}

/// Why an update failed shows in its row. Copy takes that, or only the
/// command that puts the old version back. Retry installs it again.
#[test]
fn a_failed_update_of_the_server_says_why() {
    let mut page = Page::open("page-update-failed", &StateDb::in_memory());
    let why = "the Rho UI installed doesn't start here: no such library";
    let command = "curl -fsSL https://matthewyjiang.github.io/rho-ui/install.sh | \
                   RHO_UI_VERSION=0.28.0 RHO_UI_INSTALL_DIR='/home/me/.local/bin' sh";
    let failed = |command: Option<&str>| {
        status(OfferState::Failed {
            why: why.to_owned(),
            command: command.map(str::to_owned),
        })
    };
    page.install(failed(None));
    for (command, copies) in [(None, why), (Some(command), command)] {
        page.hears(Ok(failed(command)));
        page.ui.click("update-copy-app");
        let copied = page.ui.cx.update(|cx| cx.read_from_clipboard());
        assert_eq!(copied.and_then(|item| item.text()).as_deref(), Some(copies));
    }
    shots(&mut page.ui, "failed");
    page.ui.click("update-retry-app");
    assert_eq!(page.asked(), [UpdateAsk::Install]);
    // Without a server there is nobody to ask.
    page.hears(Err(NoUpdate::Away));
    page.hears(Ok(status(OfferState::Available)));
    page.hears(Err(NoUpdate::Away));
    page.ui.click("updates-update");
    assert_eq!(page.asked(), []);
    let app = page.ui.app.clone();
    let state = (page.ui.cx).update(|cx| row_state(app.read(cx), &UpdateItem::App, cx));
    assert!(matches!(state, Some(RowState::Failed { .. })), "{state:?}");
}

/// After an install failed here, another tab's may work. That tab then says
/// when the server restarts, not this one too.
#[test]
fn a_page_whose_install_failed_doesnt_restart_into_anothers() {
    let mut page = Page::open("page-update-failed-here", &StateDb::in_memory());
    page.install(status(OfferState::Failed {
        why: "no such host".to_owned(),
        command: None,
    }));
    page.hears(Ok(status(OfferState::Installed)));
    page.wait_out_a_countdown();
    assert_eq!(page.asked(), []);

    // An ask that got lost with its connection is no install either.
    close_dialogs(&mut page.ui);
    page.install(status(OfferState::Installing));
    page.hears(Err(NoUpdate::Away));
    page.hears(Ok(status(OfferState::Available)));
    page.hears(Ok(status(OfferState::Installed)));
    assert_eq!(page.entry(), Some(UpdatesEntry::RestartToFinish));
}

/// Retrying the server's install alone still waits for the Rho updated with
/// it, which failed too.
#[test]
fn a_retried_install_still_waits_for_the_rho_updated_with_it() {
    let dir = tempfile::tempdir().expect("a folder for the fake rho");
    let rho = write_updatable_rho(dir.path());
    std::fs::write(dir.path().join("fail"), "").expect("the failure");
    let own = StateDb::in_memory();
    let mut page = Page::open_with("page-update-rho", &own, older_daemon(), Some(rho));
    page.hears(Ok(status(OfferState::Available)));
    page.ui.wait_until("two updates out", |_, cx, app| {
        entry(app, cx) == Some(UpdatesEntry::Available { count: 2 })
    });
    open_updates(&mut page.ui);
    page.ui.click("updates-update");
    page.hears(Ok(status(OfferState::Failed {
        why: "no such host".to_owned(),
        command: None,
    })));
    let row = UpdateItem::Rho(MachineId::local());
    page.ui
        .wait_until("Rho's update failed", move |_, cx, app| {
            matches!(row_state(app, &row, cx), Some(RowState::Failed { .. }))
        });
    page.ui.click("update-retry-app");
    page.hears(Ok(status(OfferState::Installed)));
    page.wait_out_a_countdown();
    let installs = [UpdateAsk::Install, UpdateAsk::Install];
    assert_eq!(page.asked()[1..], installs, "after the check");
}

/// The countdown waits while the restart would lose something the user
/// hasn't sent, here or in another tab, and tells the other tabs.
#[test]
fn the_servers_restart_waits_for_what_a_page_cant_keep() {
    let mut page = Page::open("page-update-waits", &StateDb::in_memory());
    let elsewhere = UpdateStatus {
        others: Holds {
            unsaved: true,
            terminal: false,
        },
        ..status(OfferState::Installed)
    };
    page.install(elsewhere);
    assert_eq!(page.entry(), Some(UpdatesEntry::Held(Hold::OtherTab)));
    shots(&mut page.ui, "other-tab");

    let other_schema = UpdateStatus {
        schema: Some(SCHEMA_VERSION + 1),
        ..status(OfferState::Installed)
    };
    page.hears(Ok(other_schema));
    let tick = Duration::from_secs(1);
    page.ui.cx.advance_clock(tick);
    page.ui.frame();
    let counts = matches!(page.entry(), Some(UpdatesEntry::Restarting { .. }));
    assert!(counts, "with nothing typed there is nothing to lose");
    let told = |unsaved| {
        UpdateAsk::Holds(Holds {
            unsaved,
            terminal: false,
        })
    };
    let key = SharedString::from("download local:/report.pdf");
    page.ui.cx.update(|cx| copy::begin(&key, cx));
    page.ui.cx.advance_clock(tick);
    page.ui.frame();
    assert_eq!(page.entry(), Some(UpdatesEntry::Held(Hold::Download)));
    page.ui.act(|window, cx| copy::end_copy(&key, window, cx));
    page.ui.cx.advance_clock(tick);
    page.ui.frame();
    assert_eq!(page.asked(), [told(true), told(false)]);
    close_dialogs(&mut page.ui);
    page.ui.type_in("typed meanwhile");
    page.ui.cx.advance_clock(tick);
    page.ui.frame();
    assert_eq!(page.entry(), Some(UpdatesEntry::Held(Hold::Messages)));
    assert_eq!(page.asked(), [told(true)]);
    open_updates(&mut page.ui);
    shots(&mut page.ui, "messages");
    close_dialogs(&mut page.ui);

    page.ui.paste(pasted_png(4, 3, [40, 40, 200, 255]));
    page.ui.wait_until("the picture", |window, _, _| {
        composer_attachments(window).len() == 1
    });
    page.hears(Ok(status(OfferState::Installed)));
    page.ui.cx.advance_clock(tick);
    page.ui.frame();
    let counts = matches!(page.entry(), Some(UpdatesEntry::Restarting { .. }));
    assert!(counts, "the tab has room for the picture");
    // As much text as a browser's tab leaves no room for beside it.
    page.browser.room.set(Kept::WithoutFiles);
    // Pasted, as typing it draws a frame for each letter.
    let long = ClipboardItem::new_string("typed on ".repeat(6_000));
    page.ui.paste_entries(long.entries);
    page.ui.cx.advance_clock(tick);
    page.ui.frame();
    assert_eq!(page.entry(), Some(UpdatesEntry::Held(Hold::Files)));
    assert_eq!(page.asked(), [told(false), told(true)]);
    open_updates(&mut page.ui);
    shots(&mut page.ui, "files");
    page.ui.cx.advance_clock(RESTART_COUNTDOWN * 2);
    page.ui.frame();
    assert_eq!(page.asked(), [], "it waits however long");
    page.ui.click("updates-restart-app");
    assert_eq!(page.asked(), [UpdateAsk::Restart { now: false }]);
}

/// Text typed in a file and not saved, which the tab keeps, holds no restart
/// of the server. Without room for it the restart waits, and one that comes
/// anyway has the page ask before it loads itself anew.
#[test]
fn unsaved_file_text_holds_the_restart_only_without_room() {
    let own = StateDb::in_memory();
    own.execute(
        "INSERT INTO unsaved_files (machine, path, folder, base, mark, ends, text) \
         VALUES ('local', '/w/notes.txt', '/w', '', 0, 'lf', 'mine')",
        [],
    );
    let mut page = Page::open("page-update-edits", &own);
    page.install(status(OfferState::Installed));
    let counts = matches!(page.entry(), Some(UpdatesEntry::Restarting { .. }));
    assert!(counts, "the tab has room for it");
    page.hears(Err(UPDATED));
    assert_eq!(page.browser.reloads.get(), 1);
    let text = "SELECT text FROM unsaved_files";
    let kept: Vec<String> = page.browser.kept().query(text, [], |row| row.get(0));
    assert_eq!(kept, ["mine"]);
    drop(page);

    let mut page = Page::open("page-update-edits", &own);
    page.browser.room.set(Kept::WithoutEdits);
    page.install(status(OfferState::Installed));
    assert_eq!(page.entry(), Some(UpdatesEntry::Held(Hold::Text)));
    page.hears(Err(UPDATED));
    assert_eq!(page.browser.reloads.get(), 0, "it asks");
    drop(page);

    // The version to load would start the tab's database over.
    let mut page = Page::open("page-update-edits", &own);
    page.install(UpdateStatus {
        schema: Some(SCHEMA_VERSION + 1),
        ..status(OfferState::Installed)
    });
    assert_eq!(page.entry(), Some(UpdatesEntry::Held(Hold::Text)));
}

/// An answer to a question, a comment on a pull request and an edit in a
/// file's dialog, which nothing keeps, hold the restart until they are sent
/// or saved. If the server restarts anyway, the page asks before it loads
/// itself anew.
#[test]
fn the_servers_restart_waits_for_text_that_is_no_message() {
    let daemon = FakeDaemon::start(Script::default());
    keep(&daemon, &["s1"]);
    StubGh::new().install(&daemon);
    daemon.open_pull_request(&SessionId::from("s1"), &serve_pictures());
    let mut page = Page::open_with("page-update-text", &StateDb::in_memory(), daemon, None);
    page.ui.click("session-local-s1");
    page.ui
        .wait_for_session("s1 open", |session| session.id().as_str() == "s1");
    page.hears(Ok(status(OfferState::Installed)));
    let unsaved = Holds {
        unsaved: true,
        terminal: false,
    };

    page.ui.send("questions");
    page.ui.wait_until("the question", |window, cx, app| {
        (app.active_session()).is_some_and(|view| !view.read(cx).awaits_answer())
            && is_visible(window, "question-lang-other")
            && is_visible(window, "approval-decline")
    });
    page.ui.cx.advance_clock(Duration::from_secs(1));
    page.ui.frame();
    let last = page.asked().pop();
    assert_ne!(last, Some(UpdateAsk::Holds(unsaved)), "nothing typed yet");
    page.ui.act(|window, cx| {
        window.click("question-lang-other", cx);
        window.input("Zig", cx);
    });
    page.tells(unsaved);
    page.ui.click("approval-decline");
    page.tells(Holds::default());

    show_branch_pr(&mut page.ui);
    show_pr_tab(&mut page.ui, "Conversation");
    page.ui.act(|window, cx| {
        let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.)));
        window.scroll("pull-request-body", down, cx);
    });
    retype(&mut page.ui, "pull-request-comment-box", "half a thought");
    page.tells(unsaved);
    page.ui.click("pull-request-comment");
    page.tells(Holds::default());

    open_settings(&mut page.ui);
    open_settings_page(&mut page.ui, "Agents");
    click_label(&mut page.ui, "Prompts");
    let file = "instructions-file-text";
    open_file(&mut page.ui, "instructions/open", "instructions-file");
    retype(&mut page.ui, file, "be brief");
    page.tells(unsaved);
    page.ui.fake().hold(Answers::GlobalFileWrites);
    page.ui.click("instructions-file-save");
    page.ui.wait_for_daemon("the write asked", |fake| {
        fake.waiting(Answers::GlobalFileWrites) == 1
    });
    page.ui.cx.advance_clock(Duration::from_secs(1));
    page.ui.frame();
    assert_eq!(page.asked(), [], "a save on its way still holds it");
    page.ui.fake().release(Answers::GlobalFileWrites);
    page.tells(Holds::default());
    wait_gone(&mut page.ui, "instructions-file");

    open_file(&mut page.ui, "instructions/open", "instructions-file");
    retype(&mut page.ui, file, "be br");
    page.hears(Err(UPDATED));
    assert_eq!(page.browser.reloads.get(), 0);
    page.ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut page.ui, "asks");
    page.ui.click("reload-updated");
    assert_eq!(page.browser.reloads.get(), 1);
}

/// A machine being added, which nothing tries again, holds the restart until
/// it fails. If the server restarts anyway, the page says so.
#[test]
fn the_servers_restart_waits_for_a_machine_being_added() {
    let home = tempfile::tempdir().expect("node0's home");
    let sshd = FakeSshd::start(home.path());
    sshd.hold_sessions();
    let machines = Machines {
        remote_ssh: vec![("node0".into(), sshd.target())],
        ..Machines::default()
    };
    let daemon = FakeDaemon::start(Script::default());
    let own = StateDb::in_memory();
    let mut page = Page::open_on("page-update-machine", &own, daemon, machines);
    page.hears(Ok(status(OfferState::Installed)));
    let unsaved = Holds {
        unsaved: true,
        terminal: false,
    };
    open_settings(&mut page.ui);
    open_settings_page(&mut page.ui, "Machines");
    open_add_machine(&mut page.ui);
    retype(&mut page.ui, "new-machine-host", "node0");
    page.ui.click("add-machine");
    page.tells(unsaved);
    let update = Page::update(&mut page.ui);
    let hold = (page.ui.cx).update(|cx| {
        update
            .read(cx)
            .server()
            .and_then(crate::app_update::Server::hold)
    });
    assert_eq!(hold, Some(Hold::Machine));
    // Cut sooner, it would only connect again.
    page.ui.wait_until("the setup asked for", |_, _, _| {
        sshd.sessions_asked(1).now_or_never().is_some()
    });
    sshd.cut();
    page.tells(Holds::default());

    page.ui.click("add-machine");
    page.tells(unsaved);
    page.hears(Err(UPDATED));
    assert_eq!(page.browser.reloads.get(), 1);
    let lost = page.browser.kept().get(Key::LostInUpdate);
    assert_eq!(lost.as_deref(), Some("the machine you were adding"));
}

/// Another tab restarted the server at once. The page can't keep its
/// pictures, one in a session it hasn't opened, and says so after it loaded
/// itself anew.
#[test]
fn a_page_says_what_anothers_restart_lost() {
    let mut page = Page::open("page-update-lost", &unsent_elsewhere("and this"));
    page.browser.room.set(Kept::WithoutFiles);
    page.ui.type_in("look at this");
    page.ui.paste(pasted_png(4, 3, [40, 40, 200, 255]));
    page.ui.wait_until("the picture", |window, _, _| {
        composer_attachments(window).len() == 1
    });
    page.hears(Err(UPDATED));
    assert_eq!(page.browser.reloads.get(), 1);
    let own = page.browser.kept();
    assert_eq!(own.get(Key::LostInUpdate).as_deref(), Some("2 pictures"));
    drop(page);
    let mut page = Page::open("page-update-lost", &own);
    assert_eq!(page.notices(), 1);
    page.ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut page.ui, "after");
    drop(page);
    let mut page = Page::open("page-update-lost", &own);
    assert_eq!(page.notices(), 0, "it says so once");
}

/// A page that slept through an update loads itself anew only once its user
/// agrees, where that costs a message, though it hasn't opened the session
/// with it since it loaded: the version to load starts the tab's database
/// over, or the browser keeps nothing for the page.
#[test]
fn a_page_asks_before_a_reload_that_loses_messages() {
    let cases = [
        (SCHEMA_VERSION + 1, Kept::All),
        (SCHEMA_VERSION, Kept::Nothing),
    ];
    for (schema, room) in cases {
        let own = unsent_elsewhere("typed before it slept");
        let mut page = Page::open("page-update-asks", &own);
        page.browser.room.set(room);
        page.hears(Err(NoUpdate::Updated {
            schema: Some(schema),
        }));
        assert_eq!(page.browser.reloads.get(), 0);
        page.ui.cx.advance_clock(Duration::from_secs(1));
        shots(&mut page.ui, "asks");
        page.ui.click("reload-updated");
        assert_eq!(page.browser.reloads.get(), 1);
    }
}

/// The version to load drops what this page would have it say, so the page
/// says what that costs before it loads itself anew.
#[test]
fn a_page_asks_before_a_reload_that_couldnt_say_what_it_lost() {
    let mut page = Page::open("page-update-asks-sign-in", &StateDb::in_memory());
    let local = MachineId::local();
    page.ui.wait_until("the sign-ins", |_, cx, app| {
        app.auths().read(cx).profiles(&local).is_some()
    });
    let app = page.ui.app.clone();
    page.ui.cx.update(|cx| {
        let auths = app.read(cx).auths().clone();
        auths.update(cx, |auths, cx| auths.login_to(&local, KEY_AUTH, None, cx));
    });
    page.hears(Err(NoUpdate::Updated {
        schema: Some(SCHEMA_VERSION + 1),
    }));
    assert_eq!(page.browser.reloads.get(), 0);
    page.ui.cx.advance_clock(Duration::from_secs(1));
    page.ui.click("reload-updated");
    assert_eq!(page.browser.reloads.get(), 1);
}
