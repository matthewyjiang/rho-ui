//! Panels: their programs, which run for the app and for a page alike; when
//! they are asked; and the folder, on the desktop and for a page.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use futures::{channel::oneshot, executor::block_on, FutureExt as _};
#[cfg(unix)]
use futures::{
    future::{select, Either},
    StreamExt as _,
};
use gpui_kit::{Entity, TestAppContext};
use rho_ui_core::panel::{PanelCall, PanelCode, PanelConfig, PanelFolder};
#[cfg(unix)]
use rho_ui_core::{panel::PanelChange, server::SharedNews};
use serde_json::{json, Value};

#[cfg(unix)]
use super::repo_tests::Rig;
use super::{compile, editor, folder, program, Answer, Host, Panel, Panels, View, POLL};
#[cfg(unix)]
use crate::serve::in_process::InProcess;
use crate::{right_panel::Visibility, themes::folder::Watch};

/// Long enough for what is under way to happen on a busy machine, but less
/// than the time limit that ends a `show` too.
const WAIT: Duration = Duration::from_secs(15);

const PYTHON: &str = if cfg!(windows) { "py" } else { "python3" };

fn act(name: &str, args: Value) -> PanelCall {
    let name = name.to_owned();
    PanelCall::Act { name, args }
}

/// Writes the panel `name` in `panels`, whose program is `command`.
fn write_panel(panels: &Path, name: &str, command: &[&str]) {
    let folder = panels.join(name);
    std::fs::create_dir_all(&folder).expect("a folder");
    let config = json!({ "title": name, "command": command });
    std::fs::write(folder.join("panel.json"), config.to_string()).expect("written");
    std::fs::write(folder.join("view.tsx"), "export default 1;").expect("written");
}

/// Writes the panel `it` in `panels`, whose program is `lines` in Python, and
/// answers its folder. The program ends by itself after a minute, should Rho
/// UI not end it. `say` tells the test something, by a file in the folder.
fn write_python(panels: &Path, lines: &str) -> PathBuf {
    let start = "import os, signal, sys, threading, time\n\
                 late = threading.Timer(60, os._exit, [1])\nlate.daemon = True\nlate.start()\n\
                 def say(name, what):\n    open(name + '.new', 'w').write(str(what))\n    \
                 os.replace(name + '.new', name)\n\
                 def wait(name):\n    for _ in range(6000):\n        \
                 if os.path.exists(name): return\n        time.sleep(0.01)\n    os._exit(1)\n";
    let program = format!("{start}{lines}");
    write_panel(panels, "it", &[PYTHON, "-c", &program]);
    panels.join("it")
}

/// A server with the panel [`write_python`] writes, and that one's folder.
#[cfg(unix)]
fn python(lines: &str) -> (InProcess, PathBuf) {
    let server = InProcess::start();
    let dir = write_python(&server.settings.with_file_name(folder::NAME), lines);
    (server, dir)
}

/// What the panel `name` in `panels` answers the app.
fn ask(panels: &Path, name: &str, call: PanelCall) -> Result<Value, String> {
    let here = folder::Here {
        panels: panels.to_owned(),
        path: None,
    };
    block_on(program::run(here, name.to_owned(), call))
}

/// The code of a view, as a panel answers it.
fn code() -> Value {
    let code = Ok::<_, String>(PanelCode {
        view: "code".to_owned(),
        rho_ui: Vec::new(),
    });
    serde_json::to_value(code).expect("plain JSON")
}

/// Waits until `done`, a condition another process makes true.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let limit = std::time::Instant::now() + WAIT;
    while !done() {
        let late = std::time::Instant::now() >= limit;
        assert!(!late, "timed out: {what}");
        // timing-ok: the end of another process's child gives no signal
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The process that wrote its ID to `file`, once it did.
#[cfg(unix)]
fn process(file: &Path) -> libc::pid_t {
    until("the process says who it is", || file.exists());
    let text = std::fs::read_to_string(file).expect("it wrote whole");
    text.parse().expect("an ID")
}

#[cfg(unix)]
fn runs(process: libc::pid_t) -> bool {
    // SAFETY: it takes no pointer, and signal 0 does nothing.
    unsafe { libc::kill(process, 0) == 0 }
}

/// Has `server` start `call`, and leaves as a closed page does once the
/// program said who it is, in `file`.
#[cfg(unix)]
fn leave(server: &InProcess, call: PanelCall, file: PathBuf) -> libc::pid_t {
    let (began, begins) = oneshot::channel();
    std::thread::spawn(move || began.send(process(&file)));
    let asked = server.target.panel("it".to_owned(), call).boxed_local();
    match block_on(select(asked, begins)) {
        Either::Right((it, _)) => it.expect("it runs"),
        Either::Left((answer, _)) => panic!("it answered: {answer:?}"),
    }
}

/// The example's program does what it is asked, and gets a view's words as
/// they are. A path in `command` is one in the panel's folder, and a word of
/// a shell's is a program that isn't there.
#[test]
fn a_panel_runs_in_its_folder_and_no_shell() {
    let dir = tempfile::tempdir().unwrap();
    let panels = dir.path();
    let tickets = panels.join("tickets");
    std::fs::create_dir_all(&tickets).unwrap();
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/panels/tickets");
    for file in ["panel.json", "tickets.py"] {
        std::fs::copy(example.join(file), tickets.join(file)).unwrap();
    }
    write_panel(panels, "shell", &["exit", "0"]);
    write_panel(panels, "path", &["./bin/it.cmd"]);
    std::fs::create_dir(panels.join("path/bin")).unwrap();
    let program = panels.join("path/bin/it.cmd");
    #[cfg(windows)]
    std::fs::write(program, "@echo %1").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/bin/echo", program).unwrap();
    let ask = |panel, call| ask(panels, panel, call);
    let odd = "$(touch hacked) `it` '; \" \\\n";
    let reply = |text: &str| act("reply", json!({ "id": "T-1", "text": text }));
    ask("tickets", reply(odd)).unwrap();
    let shown = ask("tickets", PanelCall::Show).unwrap();
    assert_eq!(shown["tickets"][0]["note"], odd);
    assert!(ask("tickets", reply("fail")).is_err());
    std::fs::copy(example.join("view.tsx"), panels.join("tickets/view.tsx")).unwrap();
    for panel in ["tickets", "shell"] {
        let code = ask(panel, PanelCall::View).unwrap();
        assert!(code["Ok"].is_object(), "it compiles: {code}");
    }
    assert!(ask("shell", PanelCall::Show)
        .unwrap_err()
        .contains("can't run"));
    let printed = ask("path", PanelCall::Show).unwrap_err();
    assert!(printed.contains("gave no answer"), "{printed}");
}

/// A program that exits leaves running what it started, as a browser, and
/// that one's hold on the output keeps no one waiting.
#[cfg(unix)]
#[test]
fn a_program_may_leave_something_running() {
    let (server, dir) = python(
        "if os.fork() == 0:\n    wait('go')\n    say('done', 1)\n    os._exit(0)\n\
         print('{\"data\": 1}')\n",
    );
    let shown = block_on(server.target.panel("it".to_owned(), PanelCall::Show));
    assert_eq!(shown, Ok(json!(1)));
    std::fs::write(dir.join("go"), "").unwrap();
    until("what it left goes on", || dir.join("done").exists());
}

/// A program that prints without end is ended with what it started.
#[cfg(unix)]
#[test]
fn a_program_that_prints_too_much_ends() {
    let (server, dir) = python(
        "child = os.fork()\nif child == 0:\n    time.sleep(60)\n    os._exit(0)\n\
         say('it', child)\ntry:\n    for _ in range(64): sys.stdout.write('x' * (1 << 20))\n\
         except OSError: time.sleep(60)\n",
    );
    let shown = block_on(server.target.panel("it".to_owned(), PanelCall::Show));
    let why = "The panel's program printed more than 2 MiB.";
    assert_eq!(shown, Err(why.to_owned()));
    let it = process(&dir.join("it"));
    until("what it started ends", || !runs(it));
}

/// A closed page ends a `show` and what its program started, though that
/// takes no hint to stop. An act goes on, as half of it done is worse than
/// its end unseen, and a restart waits for it.
#[cfg(unix)]
#[test]
fn a_page_that_goes_ends_all_but_an_act() {
    let (server, dir) = python(
        "signal.signal(signal.SIGTERM, signal.SIG_IGN)\nchild = os.fork()\n\
         if child: say(sys.argv[-1], child)\nwait('go')\nif child: say('done', 1)\n",
    );
    let show = leave(&server, PanelCall::Show, dir.join("show"));
    until("the show ends", || !runs(show));
    assert_eq!(server.running(), 0);
    leave(&server, act("it", Value::Null), dir.join("act"));
    assert_eq!(server.running(), 1);
    std::fs::write(dir.join("go"), "").unwrap();
    until("the act is done", || dir.join("done").exists());
    until("the restart waits no more", || server.running() == 0);
}

/// What people read is the program's own last words, or that nobody knows
/// what became of an act. None of these reads what it is asked, which is more
/// than a pipe holds.
#[test]
fn a_failure_says_what_is_known_of_it() {
    let it = act("it", json!("x".repeat(1 << 20)));
    let answer = |lines: &str, deadline| {
        let mut command = std::process::Command::new(PYTHON);
        command.args(["-c", lines]);
        block_on(program::answer(command, &it, deadline)).unwrap_err()
    };
    let words = "import sys\nprint('no\\nlogin\\n \\n', file=sys.stderr)\nsys.exit(-1)";
    assert_eq!(answer(words, it.deadline()), "login");
    let unknown = "It isn't known whether this was done.";
    if cfg!(unix) {
        let killed = "import os\nos.kill(os.getpid(), 9)";
        assert!(answer(killed, it.deadline()).ends_with(unknown));
    }
    let late = answer("import time\ntime.sleep(60)", Duration::from_millis(1));
    assert!(late.ends_with(unknown));
}

/// A guest's key, the daemon's, opens nothing of the server's: no list of
/// panels, no code, no program and no way to add one.
#[cfg(unix)]
#[test]
fn a_guest_gets_no_panel_and_runs_nothing() {
    let (server, dir) = python("say('ran', 1)\nprint('{\"data\": 1}')\n");
    let guest = server.as_held_by("a-guest-key");
    assert!(block_on(guest.open_state()).is_err());
    for call in [PanelCall::View, PanelCall::Show] {
        assert!(block_on(guest.panel("it".to_owned(), call)).is_err());
    }
    let url = Rig::new().url();
    assert!(block_on(guest.change_panels(PanelChange::Add { url })).is_err());
    let name = "it".to_owned();
    assert!(block_on(guest.change_panels(PanelChange::Remove { name })).is_err());
    assert!(!dir.join("ran").exists());
    let listed = folder::read(dir.parent().unwrap()).unwrap();
    assert_eq!(listed.len(), 1, "it is as it was: {listed:?}");
}

/// A page hears of the panels as it opens, of an edit, and of one removed
/// while its connection was away.
#[cfg(unix)]
#[test]
fn a_page_follows_the_folder() {
    let server = InProcess::start();
    let panels = server.settings.with_file_name(folder::NAME);
    write_panel(&panels, "it", &["true"]);
    let mut page = block_on(server.target.open_state()).unwrap();
    let mut next = || loop {
        // timing-ok: the tripwire
        let limit = async_io::Timer::after(WAIT);
        let news = block_on(select(page.news.next(), limit));
        let Either::Left((Some(news), _)) = news else {
            panic!("no news");
        };
        if let SharedNews::Panels(panels) = news {
            return panels;
        }
    };
    assert_eq!(next().len(), 1);
    assert!(panels.join(".rho-ui/rho-ui.d.ts").exists());
    std::fs::write(panels.join("it/view.tsx"), "export default 23;").unwrap();
    assert_eq!(next().len(), 1);
    server.cut_off();
    std::fs::remove_dir_all(panels.join("it")).unwrap();
    server.reconnect();
    assert_eq!(next(), []);
}

/// What a program writes into its folder is no change of the panel, for a
/// page or the app.
#[test]
fn a_program_may_write_into_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let panels = dir.path();
    let it = write_python(panels, "say('cache', 1)\nprint('{\"data\": 1}')\n");
    let before = folder::read(panels).unwrap();
    assert_eq!(ask(panels, "it", PanelCall::Show), Ok(json!(1)));
    assert!(it.join("cache").exists());
    assert_eq!(folder::read(panels).unwrap(), before);
}

/// React's way to have a form made anew for each item, which nsh ignores: what
/// was typed for one would be saved to the next.
#[test]
fn a_part_with_a_key_says_to_use_each() {
    let view = |parts: &str| {
        let view = format!("import {{ Each, Panel }} from \"rho-ui\";\nconst Edit = () => null;\nexport default () => <Panel>\n{parts}</Panel>;");
        compile::compile(&view)
    };
    let why = view("{picked() && <Edit key={picked().id} item={picked()} />}").expect_err("a key");
    assert!(
        why.contains("line 4: `key`") && why.contains("<Each "),
        "{why}"
    );
    let each =
        view("<Each of={picked()} key={(it) => it.id}>{(it) => <Edit item={it()} />}</Each>");
    assert_eq!(each.map(drop), Ok(()));
}

/// A view's import of anything but `rho-ui`, however it is written, is named
/// with its line: nsh's own modules hold parts that can freeze the app.
#[test]
fn a_view_imports_only_rho_ui() {
    let compile = |line: &str| {
        let view =
            format!("import {{ data }} from \"rho-ui\";\n{line}\nexport default () => null;");
        compile::compile(&view).map(drop)
    };
    for (line, named) in [
        ("import { TextView } from \"nsh/base\";", "\"nsh/base\""),
        ("import 'nsh';", "'nsh'"),
        ("import type { View } from \"nsh\";", "\"nsh\""),
        ("import { look } from \"rho-ui/core\";", "\"rho-ui/core\""),
        ("export { a } from \"./parts\";", "\"./parts\""),
        ("export * from \"nsh/base\";", "\"nsh/base\""),
        (
            "const part = () => import(`nsh/${data()}`);",
            "`nsh/${data()}`",
        ),
        ("import N = require(\"nsh/base\");", "\"nsh/base\""),
    ] {
        let why = compile(line).expect_err(line);
        assert!(
            why.starts_with(&format!("Line 2 of view.tsx imports {named}.")),
            "{why}"
        );
    }
    for line in [
        "import { Panel } from 'rho-ui';",
        "const part = () => import(\"rho-ui\");",
        "// import \"nsh\";\nconst said = 'import \"nsh\"';",
    ] {
        assert_eq!(compile(line), Ok(()), "{line}");
    }
}

/// A panel made for newer components says so, not that it has a field nobody
/// knows.
#[test]
fn a_panel_for_newer_components_says_so() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("it")).unwrap();
    let config = |fields: &str| {
        let text = format!("{{\"title\": \"T\", \"command\": [\"it\"], {fields}}}");
        std::fs::write(dir.path().join("it/panel.json"), text).unwrap();
        folder::read(dir.path()).unwrap().remove(0).config
    };
    assert!(config("\"$schema\": \"s\", \"components\": 2").is_ok());
    let newer = config("\"components\": 3, \"new\": 1").unwrap_err();
    assert!(
        newer.contains("version 3") && newer.contains("version 2"),
        "{newer}"
    );
    assert!(config("\"new\": 1").unwrap_err().contains("unknown field"));
    let goes_along = |fields| config(fields).map(|config| config.show_in_opened_session);
    assert_eq!(goes_along("\"icon\": \"inbox\""), Ok(true));
    assert_eq!(goes_along("\"showInOpenedSession\": false"), Ok(false));
    assert!(goes_along("\"showInOpenedSession\": 0").is_err());
    let none = config("\"windows\": []").err();
    assert_eq!(none.is_some(), cfg!(windows));
    assert!(none.is_none_or(|why| why.contains("\"windows\"")));
}

/// An editor gets the types once there is a panel, and who has none gets no
/// folder. Those of another version, which may run too, stay until the next
/// start. A panel shows where they can't be written.
#[test]
fn an_editor_gets_the_types_once_there_is_a_panel() {
    let dir = tempfile::tempdir().unwrap();
    let panels = dir.path().join(folder::NAME);
    let cx = TestAppContext::single();
    let shown = || {
        cx.update(|cx| {
            folder::show(&panels, cx);
            Panels::all(cx).len()
        })
    };
    assert_eq!(shown(), 0);
    assert!(!panels.exists());

    write_panel(&panels, "it", &["true"]);
    assert_eq!(shown(), 1);
    let types = panels.join(".rho-ui/rho-ui.d.ts");
    let read = || std::fs::read_to_string(&types).unwrap();
    let ours = read();
    std::fs::write(&types, "another version's").unwrap();
    assert_eq!(shown(), 1);
    assert_eq!(read(), "another version's");
    let starts = || editor::write(&panels, &folder::read(&panels).unwrap());
    starts();
    assert_eq!(read(), ours);

    std::fs::remove_dir_all(panels.join(".rho-ui")).unwrap();
    std::fs::write(panels.join(".rho-ui"), "in the way").unwrap();
    starts();
    assert_eq!(shown(), 1);
}

/// The desktop app hears of the first panel, before which there is no folder,
/// and of an edit inside a panel's folder. A wrong
/// `panel.json` says why, and costs no other panel anything.
#[test]
fn the_app_follows_the_folder() {
    thread_local!(static FOLDER: RefCell<PathBuf> = RefCell::default());
    let reload = |cx: &mut gpui_kit::App| {
        folder::show(&FOLDER.with_borrow(Clone::clone), cx);
    };
    let dir = tempfile::tempdir().unwrap();
    let panels = dir.path().join(folder::NAME);
    FOLDER.set(panels.clone());
    let cx = TestAppContext::single();
    cx.update(reload);
    let _watch = cx.update(|cx| {
        Watch::start(&panels, notify::RecursiveMode::Recursive, reload, cx).expect("a watch")
    });
    write_panel(&panels, "a", &["true"]);
    write_panel(&panels, "b", &["true"]);
    let wait = |failed: [bool; 2]| {
        until("the app shows the edit", || {
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.update(|cx| {
                let panels = Panels::all(cx);
                let views = panels.iter().map(|panel| panel.read(cx).view());
                views.map(|view| matches!(view, View::Failed(_))).eq(failed)
            })
        });
    };
    wait([false, false]);
    std::fs::write(panels.join("a/panel.json"), "{\"title\": \"A\"").unwrap();
    wait([true, false]);
    write_panel(&panels, "a", &["true"]);
    wait([false, false]);
}

/// The calls a test is asked for and hasn't answered.
#[derive(Clone, Default)]
struct Made(Rc<RefCell<Vec<Asked>>>);

type Asked = (PanelCall, oneshot::Sender<Result<Value, String>>);

impl Made {
    /// A panel on screen, whose program the test is.
    fn panel(&self, cx: &TestAppContext) -> Entity<Panel> {
        let asked = Rc::clone(&self.0);
        let host = move |_, call| -> Answer {
            let (answer, answered) = oneshot::channel();
            asked.borrow_mut().push((call, answer));
            async move { answered.await.expect("the test answers") }.boxed_local()
        };
        cx.update(|cx| cx.set_global(Host(Rc::new(host))));
        edit("one", cx);
        let panel = cx.update(|cx| Panels::all(cx).remove(0));
        see(&panel, Visibility::Shown, cx);
        self.answers(&PanelCall::View, Ok(code()), cx);
        panel
    }

    /// What it is asked for by someone who still waits.
    fn asked(&self) -> Vec<PanelCall> {
        self.0.borrow_mut().retain(|(_, to)| !to.is_canceled());
        self.0
            .borrow()
            .iter()
            .map(|(call, _)| call.clone())
            .collect()
    }

    /// Answers the one it is asked for `call`.
    fn answers(&self, call: &PanelCall, answer: Result<Value, String>, cx: &TestAppContext) {
        let asked = self.asked();
        let at = asked.iter().position(|asked| asked == call);
        let (_, to) = self.0.borrow_mut().remove(at.expect("it is asked"));
        to.send(answer).expect("someone waits");
        cx.run_until_parked();
    }
}

/// Has the folder of the one panel name `program`.
fn edit(program: &str, cx: &TestAppContext) {
    let config = PanelConfig {
        title: "T".to_owned(),
        command: vec![program.to_owned()],
        windows: None,
        icon: None,
        show_in_opened_session: true,
        components: 1,
    };
    let folder = PanelFolder {
        name: "t".to_owned(),
        config: Ok(config),
        view_written: String::new(),
        origin: None,
    };
    cx.update(|cx| Panels::take(vec![folder], cx));
    cx.run_until_parked();
}

fn see(panel: &Entity<Panel>, visibility: Visibility, cx: &TestAppContext) {
    cx.update(|cx| panel.update(cx, |panel, cx| panel.set_visibility(visibility, cx)));
    cx.run_until_parked();
}

fn data(panel: &Entity<Panel>, cx: &TestAppContext) -> Option<Value> {
    cx.read(|cx| panel.read(cx).data().cloned())
}

/// The program is asked as the panel comes on screen and [`POLL`] after each
/// answer, once at a time, and not while the panel is hidden. A `show` that
/// fails leaves the data, and another program starts afresh.
#[test]
fn a_program_is_asked_only_while_its_panel_is_on_screen() {
    let (cx, made) = (TestAppContext::single(), Made::default());
    let panel = made.panel(&cx);
    cx.executor().advance_clock(POLL * 3);
    // The folder was read again, but says the same.
    edit("one", &cx);
    assert_eq!(made.0.borrow().len(), 1, "one at a time");
    made.answers(&PanelCall::Show, Ok(json!(1)), &cx);
    edit("one", &cx);
    assert_eq!(made.asked(), [], "it waits");
    cx.executor().advance_clock(POLL);
    made.answers(&PanelCall::Show, Err("no".to_owned()), &cx);
    assert_eq!(data(&panel, &cx), Some(json!(1)));
    assert!(cx.read(|cx| panel.read(cx).trouble().is_some()));
    cx.executor().advance_clock(POLL);
    assert_eq!(made.asked(), [PanelCall::Show]);
    see(&panel, Visibility::Hidden, &cx);
    cx.executor().advance_clock(POLL * 3);
    assert_eq!(made.asked(), [], "nobody looks");
    see(&panel, Visibility::Shown, &cx);
    made.answers(&PanelCall::Show, Ok(json!(2)), &cx);
    assert_eq!(data(&panel, &cx), Some(json!(2)));
    edit("two", &cx);
    assert_eq!(data(&panel, &cx), None);
}

/// A page that lost its server asks for the code again. A view that can't be
/// used is asked for once, and its program not at all, until its folder
/// changes.
#[test]
fn only_a_lost_view_is_asked_for_again() {
    let (cx, made) = (TestAppContext::single(), Made::default());
    let panel = made.panel(&cx);
    let view = || cx.read(|cx| panel.read(cx).view().clone());
    edit("two", &cx);
    made.answers(&PanelCall::View, Err("lost".to_owned()), &cx);
    assert_eq!(made.asked(), [], "it waits");
    assert_eq!(view(), View::Loads);
    assert!(cx.read(|cx| panel.read(cx).trouble().is_some()));
    cx.executor().advance_clock(POLL);
    made.answers(&PanelCall::View, Ok(json!({ "Err": "line 1" })), &cx);
    assert_eq!(view(), View::Failed("line 1".into()));
    cx.executor().advance_clock(POLL * 3);
    see(&panel, Visibility::Hidden, &cx);
    see(&panel, Visibility::Shown, &cx);
    assert_eq!(made.asked(), []);
    edit("three", &cx);
    assert_eq!(made.asked(), [PanelCall::View]);
}

/// Has `file` be there but not be read until the answer is called.
#[cfg(windows)]
fn hold(file: PathBuf) -> impl FnOnce() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(file)
        .expect("nobody else has it");
    move || drop(held)
}

/// Here nobody can keep others from a file, but a folder can't be read as one.
#[cfg(not(windows))]
fn hold(file: PathBuf) -> impl FnOnce() {
    let aside = file.with_extension("aside");
    std::fs::rename(&file, &aside).expect("renamed");
    std::fs::create_dir(&file).expect("a folder");
    move || {
        std::fs::remove_dir(&file).expect("deleted");
        std::fs::rename(aside, file).expect("renamed");
    }
}

/// A `view.tsx` that another program has open for a moment, as on Windows, is
/// read again though its folder doesn't change.
#[test]
fn a_view_that_is_held_is_read_once_it_is_let_go() {
    let (dir, cx) = (tempfile::tempdir().unwrap(), TestAppContext::single());
    let panels = dir.path().to_owned();
    write_panel(&panels, "it", &["no-such-program"]);
    let let_go = hold(panels.join("it/view.tsx"));
    let panel = cx.update(|cx| {
        super::keep_in(panels.clone(), cx);
        Panels::take(folder::read(&panels).unwrap(), cx);
        Panels::all(cx).remove(0)
    });
    see(&panel, Visibility::Shown, &cx);
    let wait = |what, done: fn(&Panel) -> bool| {
        until(what, || {
            cx.run_until_parked();
            cx.executor().advance_clock(POLL);
            cx.read(|cx| done(panel.read(cx)))
        });
    };
    wait("it says why", |panel| {
        panel.trouble().is_some() || matches!(panel.view(), View::Failed(_))
    });
    let_go();
    wait("it is there", |panel| matches!(panel.view(), View::Code(_)));
}

/// So is a `panel.json`, whose panel is failed until then.
#[test]
fn a_config_that_is_held_is_read_once_it_is_let_go() {
    let (dir, cx) = (tempfile::tempdir().unwrap(), TestAppContext::single());
    let panels = dir.path().to_owned();
    write_panel(&panels, "it", &["no-such-program"]);
    let let_go = hold(panels.join("it/panel.json"));
    cx.update(|cx| {
        folder::show(&panels, cx);
        super::look_again(panels, cx);
    });
    let failed = || {
        cx.executor().advance_clock(POLL);
        cx.run_until_parked();
        cx.read(|cx| Panels::all(cx)[0].read(cx).problem().is_some())
    };
    assert!(failed());
    let_go();
    assert!(!failed());
}

/// The end of an act, also one that failed or that nobody waits for, ends the
/// `show` from before and starts another. It isn't sent again.
#[test]
fn an_act_has_the_data_shown_anew() {
    let (cx, made) = (TestAppContext::single(), Made::default());
    let panel = made.panel(&cx);
    let it = act("it", Value::Null);
    let starts = || {
        cx.update(|cx| panel.update(cx, |panel, cx| panel.act("it".to_owned(), Value::Null, cx)))
    };
    for answer in [Ok(json!("done")), Err("no".to_owned())] {
        let answered = starts();
        assert_eq!(made.asked(), [PanelCall::Show, it.clone()]);
        let before = made.0.borrow_mut().remove(0).1;
        made.answers(&it, answer.clone(), &cx);
        assert_eq!(block_on(answered), answer);
        assert!(before.is_canceled(), "the show from before is ended");
        assert_eq!(made.asked(), [PanelCall::Show]);
    }
    drop(starts());
    made.answers(&it, Ok(Value::Null), &cx);
    made.answers(&PanelCall::Show, Ok(json!(3)), &cx);
    assert_eq!(data(&panel, &cx), Some(json!(3)));
    drop(cx.read(|cx| panel.read(cx).read("one".to_owned(), Value::Null, cx)));
    assert_eq!(made.asked(), [], "a read ends with the wish for it");
}
