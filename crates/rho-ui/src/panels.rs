//! Custom panels: folders of the user's beside the settings file, each with
//! a program that gives a panel's data and the code that draws it. The
//! program runs on the machine Rho UI does, or its server, and only while the
//! person looks at the panel.

#[cfg(not(target_family = "wasm"))]
pub(crate) mod compile;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod editor;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod folder;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod program;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod repo;
#[cfg(not(target_family = "wasm"))]
mod tree;

#[cfg(not(target_family = "wasm"))]
use std::{cell::RefCell, path::PathBuf, time::SystemTime};
use std::{rc::Rc, time::Duration};

use futures::{
    future::{LocalBoxFuture, OptionFuture},
    FutureExt as _,
};
use gpui_kit::{App, AppContext as _, Context, Entity, Global, SharedString, Task};
#[cfg(not(target_family = "wasm"))]
use notify::RecursiveMode;
use rho_ui_core::panel::{PanelCall, PanelChange, PanelCode, PanelFolder, PanelsChanged};
use serde_json::Value;

use crate::right_panel::Visibility;
use crate::store::StateDb;
#[cfg(not(target_family = "wasm"))]
use crate::themes::folder::Watch;

/// How long after an answer a panel on screen is asked again.
const POLL: Duration = Duration::from_secs(5);

/// What a panel answers, or why it doesn't, for people.
pub(crate) type Answer = LocalBoxFuture<'static, Result<Value, String>>;

/// Asks the panel of a name, here or on a page's server. Dropping the answer
/// ends its program.
pub(crate) struct Host(pub(crate) Rc<dyn Fn(String, PanelCall) -> Answer>);

impl Global for Host {}

/// What the user chose in each panel, by the name its view gives the value.
pub(crate) struct Kept(pub(crate) StateDb);

impl Global for Kept {}

impl Kept {
    pub(crate) fn of(&self, panel: &str) -> Value {
        let sql = "SELECT name, value FROM panels WHERE panel = ?";
        let rows: Vec<(String, String)> =
            (self.0).query(sql, [panel], |row| Ok((row.get(0)?, row.get(1)?)));
        let read = |(name, value): (String, String)| Some((name, value.parse::<Value>().ok()?));
        rows.into_iter().filter_map(read).collect()
    }

    pub(crate) fn keep(&self, panel: &str, name: &str, value: &Value) {
        self.0.execute(
            "INSERT INTO panels (panel, name, value) VALUES (?, ?, ?) \
             ON CONFLICT (panel, name) DO UPDATE SET value = excluded.value",
            (panel, name, value.to_string()),
        );
    }

    fn forget(&self, panel: &str) {
        self.0
            .execute("DELETE FROM panels WHERE panel = ?", [panel]);
    }
}

/// Changes the panels, here or on a page's server.
struct Changer(Rc<dyn Fn(PanelChange) -> Changed>);

type Changed = LocalBoxFuture<'static, Result<PanelsChanged, String>>;

impl Global for Changer {}

/// Where this machine's Rho has sessions find programs, once it said so: an
/// app opened from the Finder has a short PATH of its own.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Default)]
struct SessionPath(Rc<RefCell<Option<String>>>);

#[cfg(not(target_family = "wasm"))]
impl Global for SessionPath {}

/// Has the panels' programs, and git, found on `path`.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn set_path(path: Option<&str>, cx: &mut App) {
    let known = cx.default_global::<SessionPath>();
    *known.0.borrow_mut() = path.map(str::to_owned);
}

/// Follows this machine's panels.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn start(cx: &mut App) {
    let Some(folder) = folder::path() else {
        return;
    };
    if let Ok(listed) = folder::read(&folder) {
        editor::write(&folder, &listed);
    }
    look_again(folder.clone(), cx);
    if let Some(watch) = Watch::start(&folder, RecursiveMode::Recursive, folder::reload, cx) {
        watch.detach();
    }
    folder::reload(cx);
    let panels = folder.clone();
    cx.background_executor()
        .spawn(async move { repo::clear_unfinished(&panels, SystemTime::now()) })
        .detach();
    keep_in(folder, cx);
}

/// Runs and changes the panels in `panels` on this machine.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn keep_in(panels: PathBuf, cx: &mut App) {
    let path = cx.default_global::<SessionPath>().clone();
    let here = move || folder::Here {
        panels: panels.clone(),
        path: path.0.borrow().clone(),
    };
    let runs_here = here.clone();
    let executor = cx.background_executor().clone();
    let background = executor.clone();
    cx.set_global(Host(Rc::new(move |name, call| {
        let run = program::run(runs_here(), name, call);
        executor.spawn(run).boxed_local()
    })));
    cx.set_global(Changer(Rc::new(move |change| {
        let done = repo::change(here(), change);
        background.spawn(done).boxed_local()
    })));
}

/// Reads the panels in `panels` again as long as a `panel.json` can't be used:
/// another program may only have it open, and nothing says when it no longer
/// does.
#[cfg(not(target_family = "wasm"))]
fn look_again(panels: PathBuf, cx: &App) {
    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(POLL).await;
        cx.update(|cx| {
            let mut all = Panels::all(cx).into_iter();
            if all.any(|panel| panel.read(cx).problem().is_some()) {
                folder::show(&panels, cx);
            }
        });
    })
    .detach();
}

/// Has `server` run the panels, which it lists ([`Panels::take`]).
#[cfg(target_family = "wasm")]
pub(crate) fn start(server: rho_ui_core::ServerTarget, cx: &mut App) {
    let changes = server.clone();
    cx.set_global(Changer(Rc::new(move |change| {
        let server = changes.clone();
        async move { server.change_panels(change).await }.boxed_local()
    })));
    cx.set_global(Host(Rc::new(move |name, call| {
        let server = server.clone();
        async move { server.panel(name, call).await }.boxed_local()
    })));
}

/// The user's panels, in the order of their tabs. Set anew as one comes or
/// goes.
pub(crate) struct Panels(Vec<Entity<Panel>>);

impl Global for Panels {}

impl Panels {
    pub(crate) fn all(cx: &App) -> Vec<Entity<Panel>> {
        cx.try_global::<Self>()
            .map_or_default(|panels| panels.0.clone())
    }

    /// Whether [`Self::all`] knows them yet.
    pub(crate) fn are_listed(cx: &App) -> bool {
        cx.has_global::<Self>()
    }

    /// Follows a change of the folders, which are now `folders`.
    pub(crate) fn take(folders: Vec<PanelFolder>, cx: &mut App) {
        let had = Self::all(cx);
        let mut now = Vec::new();
        for folder in folders {
            let known = had
                .iter()
                .find(|panel| panel.read(cx).name() == folder.name);
            now.push(if let Some(panel) = known {
                panel.update(cx, |panel, cx| panel.set_folder(folder, cx));
                panel.clone()
            } else {
                cx.new(|_| Panel::new(folder))
            });
        }
        if now != had || !Self::are_listed(cx) {
            cx.set_global(Self(now));
        }
    }

    /// Makes `change`, and answers what there is to say of it, or why it
    /// wasn't made, for people.
    pub(crate) fn change(
        change: PanelChange,
        cx: &mut App,
    ) -> Task<Result<Option<String>, String>> {
        let Some(Changer(make)) = cx.try_global() else {
            return Task::ready(Err("Found no config folder (set HOME).".to_owned()));
        };
        let make = Rc::clone(make);
        // Its program has the folder in use, which Windows then won't rename.
        let removed = match &change {
            PanelChange::Remove { name } => Self::all(cx)
                .into_iter()
                .find(|panel| panel.read(cx).name() == name),
            PanelChange::Add { .. } | PanelChange::Update { .. } => None,
        };
        if let Some(panel) = &removed {
            panel.update(cx, |panel, _| panel.follow = Task::ready(()));
        }
        let answer = make(change);
        cx.spawn(async move |cx| {
            let answer = answer.await;
            cx.update(|cx| match answer {
                Ok(left) => {
                    Self::take(left.panels, cx);
                    if let Some(panel) = removed {
                        // Another of its name may mean something else by it.
                        cx.global::<Kept>().forget(panel.read(cx).name());
                    }
                    Ok(left.said)
                }
                Err(why) => {
                    if let Some(panel) = removed {
                        panel.update(cx, Panel::follow_anew);
                    }
                    Err(why)
                }
            })
        })
    }
}

/// The code that draws a panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum View {
    /// It comes once the panel is on screen.
    Loads,
    Code(Rc<PanelCode>),
    /// `panel.json` or `view.tsx` can't be used: why, for people.
    Failed(SharedString),
}

/// One of the user's panels, the same for every session.
pub(crate) struct Panel {
    folder: PanelFolder,
    view: View,
    data: Option<Value>,
    trouble: Option<SharedString>,
    visible: bool,
    /// Keeps the code and the data current. Dropping it ends a `show`.
    follow: Task<()>,
}

impl Panel {
    fn new(folder: PanelFolder) -> Self {
        let view = match &folder.config {
            Ok(_) => View::Loads,
            Err(why) => View::Failed(why.clone().into()),
        };
        Self {
            folder,
            view,
            data: None,
            trouble: None,
            visible: false,
            follow: Task::ready(()),
        }
    }

    /// The folder's name.
    pub(crate) fn name(&self) -> &str {
        &self.folder.name
    }

    pub(crate) fn title(&self) -> SharedString {
        let title = self.folder.config.as_ref().map(|config| &config.title);
        title.unwrap_or(&self.folder.name).clone().into()
    }

    /// Why its `panel.json` can't be used, for people.
    pub(crate) fn problem(&self) -> Option<&str> {
        self.folder.config.as_ref().err().map(String::as_str)
    }

    /// The URL of the git repository it is a clone of, if it is one.
    pub(crate) fn origin(&self) -> Option<&str> {
        self.folder.origin.as_deref()
    }

    pub(crate) fn icon(&self) -> Option<&str> {
        self.folder.config.as_ref().ok()?.icon.as_deref()
    }

    /// Whether it also shows in a session that its view opens.
    pub(crate) fn goes_along(&self) -> bool {
        let config = self.folder.config.as_ref();
        config.is_ok_and(|config| config.show_in_opened_session)
    }

    pub(crate) fn view(&self) -> &View {
        &self.view
    }

    /// What the program last gave. It stays when a `show` fails.
    pub(crate) fn data(&self) -> Option<&Value> {
        self.data.as_ref()
    }

    /// Why the code couldn't be read, or else the last `show` failed, for
    /// people.
    pub(crate) fn trouble(&self) -> Option<&SharedString> {
        self.trouble.as_ref()
    }

    /// Whether the person sees it. The program gives no data while not.
    pub(crate) fn set_visibility(&mut self, visibility: Visibility, cx: &mut Context<'_, Self>) {
        let visible = visibility == Visibility::Shown;
        if self.visible != visible {
            self.visible = visible;
            self.follow_anew(cx);
        }
    }

    /// Has the program do `name`, once: an act whose answer got lost isn't
    /// sent again. Answers what the program did, or why it didn't or may not
    /// have. It goes on when the answer is dropped, and `show` runs anew after
    /// it, as it may have changed the data.
    pub(crate) fn act(&self, name: String, args: Value, cx: &mut Context<'_, Self>) -> Answer {
        let answer = self.ask(PanelCall::Act { name, args }, cx).shared();
        let done = answer.clone();
        cx.spawn(async move |this, cx| {
            let _ = done.await;
            let _ = this.update(cx, Self::follow_anew);
        })
        .detach();
        answer.boxed_local()
    }

    /// Asks the program for the details `name` names. Dropping the answer
    /// ends it.
    pub(crate) fn read(&self, name: String, args: Value, cx: &App) -> Answer {
        self.ask(PanelCall::Read { name, args }, cx)
    }

    fn ask(&self, call: PanelCall, cx: &App) -> Answer {
        cx.global::<Host>().0(self.folder.name.clone(), call)
    }

    /// Starts afresh if its folder changed.
    fn set_folder(&mut self, folder: PanelFolder, cx: &mut Context<'_, Self>) {
        if self.folder != folder {
            let visible = self.visible;
            *self = Self {
                visible,
                ..Self::new(folder)
            };
            self.follow_anew(cx);
            cx.notify();
        }
    }

    /// Asks the program for its data now and then every [`POLL`], while the
    /// panel is on screen. A `show` under way is ended.
    fn follow_anew(&mut self, cx: &mut Context<'_, Self>) {
        if !self.visible || matches!(self.view, View::Failed(_)) {
            self.follow = Task::ready(());
            return;
        }
        self.follow = cx.spawn(async move |this, cx| loop {
            // Asked for until it is there, or can't be used: the folder
            // changes before it can.
            let lacks_code = |this: &Self, cx: &App| {
                matches!(this.view, View::Loads).then(|| this.ask(PanelCall::View, cx))
            };
            let code = this.read_with(cx, lacks_code).ok().flatten();
            let shown = match OptionFuture::from(code).await {
                // No code draws the data yet. What an earlier view shows stays.
                Some(Err(why)) => Err(why),
                code => {
                    if let Some(Ok(code)) = code {
                        let code = serde_json::from_value(code).unwrap_or_else(|why| {
                            Err(format!("The panel's code doesn't read: {why}."))
                        });
                        let is_usable = code.is_ok();
                        let _ = this.update(cx, |this, cx| {
                            this.trouble = None;
                            this.view = match code {
                                Ok(code) => View::Code(Rc::new(code)),
                                Err(why) => View::Failed(String::into(why)),
                            };
                            cx.notify();
                        });
                        if !is_usable {
                            return;
                        }
                    }
                    let show = this.read_with(cx, |this, cx| this.ask(PanelCall::Show, cx));
                    let Ok(show) = show else {
                        return;
                    };
                    show.await
                }
            };
            let _ = this.update(cx, |this, cx| {
                match shown {
                    Ok(data) => (this.data, this.trouble) = (Some(data), None),
                    Err(why) => this.trouble = Some(why.into()),
                }
                cx.notify();
            });
            cx.background_executor().timer(POLL).await;
        });
    }
}

#[cfg(test)]
#[path = "panels/repo_tests.rs"]
pub(crate) mod repo_tests;
#[cfg(test)]
#[path = "panels/tests.rs"]
mod tests;
