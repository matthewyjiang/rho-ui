//! The Changes tab of a pull request: its files and their diff
//! ([`ChangedFiles`]), read when the tab first shows
//! ([`PullRequests::read_changes`]) and kept with the PR's tab. New commits
//! change nothing on screen: a line says they came, over Refresh. What it
//! doesn't show, it says.

mod found;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    diff::{DiffLinePosition, DiffSide},
    h_flex,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Rems, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window,
};
use rho_ui_core::PullRequestId;

pub(super) use self::found::grouped;
use self::found::{Found, Parsed};
use crate::{
    design::{space, TOOL},
    machines::MachineId,
    pull_requests::{site_name, PullRequests},
    right_panel::{
        changed_files::{ChangedFiles, Picked},
        diff::{line_counts, LineGone, PATCH_LIMIT},
        failed_read,
        links::TabLinks,
        message, message_with_action,
    },
    row_keys,
};

/// What is said of a thread whose line the changes don't have.
const LINE_GONE: &str = "That line isn't in these changes any more.";

/// What of the pull request the tab goes by, as its page last had it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct About {
    /// The machine that has it, which reads the changes: another once the
    /// first is gone, if another session has it too.
    pub(super) machine: MachineId,
    /// Whether its last read failed, so the rest may be out of date.
    pub(super) is_stale: bool,
    /// The newest head commit known.
    pub(super) head_oid: String,
    /// Its page, for what can't show here.
    pub(super) page: Option<SharedString>,
    /// The other repositories it changes.
    pub(super) others: Vec<String>,
    pub(super) inset: Rems,
    pub(super) links: TabLinks,
}

/// What the tab shows.
enum Status {
    /// Nothing read yet.
    Loading,
    /// The forge's adapter can't read them.
    Unsupported,
    /// The last read failed with nothing to show, and why.
    Failed(SharedString),
    Ready {
        found: Found,
        /// Why the last read failed, if it did since.
        failed: Option<SharedString>,
    },
}

/// Whether the pull request has commits newer than what shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Newer {
    #[default]
    No,
    /// Its head differs, but may be the older, until it is read again.
    Checking,
    Yes,
}

/// A place in the changes that a thread on the code is at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CodePlace {
    pub(super) path: SharedString,
    /// The line and the side it counts in, if both are known.
    pub(super) line: Option<(DiffSide, u32)>,
    /// The head commit the line is of.
    pub(super) head_oid: String,
    /// Whether the code changed under the thread since.
    pub(super) is_outdated: bool,
}

/// What the tab shows, for UI tests.
#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SeenChanges {
    /// The files listed, and whether the diff has each.
    pub(crate) listed: Vec<(String, bool)>,
    /// The text at the top of the diff.
    pub(crate) top: Option<String>,
    /// The files folded.
    pub(crate) folded: Vec<String>,
    /// The file the list marks.
    pub(crate) marked: Option<String>,
}

/// The tab.
pub(super) struct Changes {
    prs: Entity<PullRequests>,
    id: PullRequestId,
    about: About,
    files: Entity<ChangedFiles>,
    status: Status,
    newer: Newer,
    /// The place to go to once the changes are read.
    sought: Option<CodePlace>,
    /// Why it isn't at the place last sought.
    astray: Option<SharedString>,
    /// The read under way; a newer one replaces it.
    load: Option<Task<()>>,
    /// The machine and the connection the last read was asked on.
    asked_on: Option<(MachineId, u64)>,
    _subscriptions: [Subscription; 4],
}

impl Changes {
    pub(super) fn new(
        prs: Entity<PullRequests>,
        id: PullRequestId,
        about: About,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let files = cx.new(|cx| {
            ChangedFiles::of_pull_request(&id, about.inset, about.links.clone(), window, cx)
        });
        let subscriptions = [
            cx.subscribe(&files, |this, _, Picked, cx| {
                this.astray = None;
                cx.notify();
            }),
            cx.subscribe(&files, |this, _, LineGone, cx| {
                this.astray = Some(LINE_GONE.into());
                cx.notify();
            }),
            // The line over them opens their list.
            cx.observe(&files, |_, _, cx| cx.notify()),
            cx.observe(&prs, |_, _, cx| cx.notify()),
        ];
        let mut this = Self {
            prs,
            id,
            about,
            files,
            status: Status::Loading,
            newer: Newer::No,
            sought: None,
            astray: None,
            load: None,
            asked_on: None,
            _subscriptions: subscriptions,
        };
        this.read(cx);
        this
    }

    /// Takes what its page knows of the pull request now.
    pub(super) fn set_about(&mut self, about: About, cx: &mut Context<'_, Self>) {
        if self.about == about {
            return;
        }
        let inset = about.inset;
        self.files
            .update(cx, |files, cx| files.set_inset(inset, cx));
        self.about = about;
        cx.notify();
    }

    /// Reads the changes, keeping what shows until they come.
    pub(super) fn read(&mut self, cx: &mut Context<'_, Self>) {
        let read = self.prs.update(cx, |prs, cx| {
            prs.read_changes(&self.about.machine, &self.id, PATCH_LIMIT, cx)
        });
        self.asked_on = self.connection(cx);
        self.astray = None;
        let read = match read {
            Ok(read) => read,
            Err(why) => return self.failed(why, cx),
        };
        if matches!(self.status, Status::Unsupported) {
            // It may be able to by now.
            self.status = Status::Loading;
        }
        let executor = cx.background_executor().clone();
        self.load = Some(cx.spawn(async move |this, cx| {
            let parsed = match read.await {
                Ok(Some(changes)) => {
                    let parse = async move { Parsed::of(&changes) };
                    let parsed = executor.spawn(parse).await;
                    parsed.map(Some).map_err(SharedString::from)
                }
                Ok(None) => Ok(None),
                Err(why) => Err(why),
            };
            let _ = this.update(cx, |this, cx| match parsed {
                Ok(Some(parsed)) => this.show(parsed, cx),
                Ok(None) => {
                    this.load = None;
                    this.status = Status::Unsupported;
                    cx.notify();
                }
                Err(why) => this.failed(why, cx),
            });
        }));
        cx.notify();
    }

    fn is_reading(&self) -> bool {
        self.load.is_some()
    }

    fn failed(&mut self, why: SharedString, cx: &mut Context<'_, Self>) {
        self.load = None;
        match &mut self.status {
            Status::Ready { failed, .. } => *failed = Some(why),
            Status::Loading | Status::Unsupported | Status::Failed(_) => {
                self.status = Status::Failed(why);
            }
        }
        cx.notify();
    }

    /// Shows what was read. The same patch leaves the diff alone.
    fn show(&mut self, parsed: Parsed, cx: &mut Context<'_, Self>) {
        let Parsed { found, group } = parsed;
        let same = matches!(&self.status, Status::Ready { found: old, .. }
            if old.digest == found.digest && old.left_out == found.left_out);
        if !same {
            let groups = if group.files.is_empty() {
                Vec::new()
            } else {
                vec![group]
            };
            self.files
                .update(cx, |files, cx| files.set(groups, &found.left_out, cx));
        }
        self.load = None;
        self.newer = Newer::No;
        self.status = Status::Ready {
            found,
            failed: None,
        };
        if let Some(place) = self.sought.take() {
            self.lead_to(place, cx);
        }
        cx.notify();
    }

    /// The connection to read on now.
    fn connection(&self, cx: &App) -> Option<(MachineId, u64)> {
        let machine = &self.about.machine;
        let connection = self.prs.read(cx).connection(machine)?;
        Some((machine.clone(), connection))
    }

    /// Follows what became of the pull request and its machine since: reads
    /// again what it couldn't once there is a new connection, and finds out
    /// whether there are newer commits.
    fn follow(&mut self, cx: &mut Context<'_, Self>) {
        let is_unread = matches!(
            self.status,
            Status::Failed(_)
                | Status::Unsupported
                | Status::Ready {
                    failed: Some(_),
                    ..
                }
        );
        let connection = self.connection(cx);
        if is_unread && !self.is_reading() && connection.is_some() && connection != self.asked_on {
            self.read(cx);
        }
        let Status::Ready { found, .. } = &self.status else {
            return;
        };
        let head = &self.about.head_oid;
        if self.is_reading() || head.is_empty() || found.head_oid.is_empty() {
            return;
        }
        if *head == found.head_oid {
            self.newer = Newer::No;
            return;
        }
        match self.newer {
            Newer::No => {
                self.prs.update(cx, PullRequests::show_fresh);
                // Not while the window is in the background.
                if self.prs.read(cx).is_showing() {
                    self.newer = Newer::Checking;
                }
            }
            Newer::Checking if !self.prs.read(cx).is_showing() && !self.about.is_stale => {
                self.newer = Newer::Yes;
            }
            Newer::Checking | Newer::Yes => {}
        }
    }

    /// Goes to `place`, at once or once the changes are read. Where that
    /// isn't in them, it says so.
    pub(super) fn lead_to(&mut self, place: CodePlace, cx: &mut Context<'_, Self>) {
        let Status::Ready { found, .. } = &self.status else {
            self.sought = Some(place);
            return;
        };
        let name = place.path.rsplit('/').next().unwrap_or(&place.path);
        let shown = self.files.read(cx);
        let files = || shown.groups(cx).iter().flat_map(|group| &group.files);
        // A renamed file's thread may be at either of its names.
        let file = files()
            .find(|file| *file.path() == place.path)
            .or_else(|| files().find(|file| file.original_path() == Some(&place.path)));
        let Some(path) = file.map(|file| file.path().clone()) else {
            let is_left_out = found.left_out.iter().any(|file| place.path == file.path);
            self.astray = Some(if is_left_out || found.unnamed > 0 {
                format!("The changes to {name} aren't shown.").into()
            } else {
                format!("{name} isn't in these changes any more.").into()
            });
            cx.notify();
            return;
        };
        // A line of another commit may be another line here.
        let line = place.line.filter(|_| place.head_oid == found.head_oid);
        let line = line.and_then(|(side, line)| {
            let line = usize::try_from(line).ok()?;
            Some(DiffLinePosition::new(path.clone(), side, line))
        });
        self.astray = place.is_outdated.then(|| LINE_GONE.into());
        self.files
            .update(cx, |files, cx| files.go_to(path, line, cx));
        cx.notify();
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.files.update(cx, |files, cx| files.find(window, cx));
    }

    /// Has `button` read the changes again.
    fn reads_again(&self, button: Button, cx: &Context<'_, Self>) -> Button {
        button
            .loading(self.is_reading())
            .on_click(cx.listener(|this, _, _, cx| this.read(cx)))
    }

    /// What to know of what shows, over it.
    fn notices(
        &self,
        found: &Found,
        failed: Option<&SharedString>,
        cx: &Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme();
        let row = |id: &'static str, says: SharedString, action: Option<Button>| {
            h_flex()
                .id(id)
                .test_support()
                .role(Role::Status)
                .aria_label(says.clone())
                .flex_shrink_0()
                .gap(space::GROUP)
                .px(self.about.inset)
                .py_2()
                .border_b_1()
                .border_color(theme.border)
                .text_sm()
                .child(div().min_w_0().child(says))
                .children(action)
        };
        let muted = theme.muted_foreground;
        let failed = failed.map(|why| {
            failed_read("pull-request-changes", why.clone(), |retry| {
                self.reads_again(retry, cx)
            })
        });
        let newer = (self.newer == Newer::Yes && failed.is_none()).then(|| {
            let refresh = Button::new("pull-request-changes-refresh")
                .outline()
                .with_size(TOOL)
                .label("Refresh");
            let refresh = self.reads_again(refresh, cx);
            let says = "New commits have arrived.".into();
            row("pull-request-changes-newer", says, Some(refresh))
        });
        let astray = self
            .astray
            .clone()
            .map(|why| row("pull-request-changes-astray", why, None).text_color(muted));
        let unshown = found.unshown(site_name(&self.id.host), &self.about.others);
        let unshown = (!unshown.is_empty()).then(|| {
            let page = self.open_page();
            row("pull-request-changes-unshown", unshown.into(), page).text_color(muted)
        });
        let rows = [newer, astray, unshown].into_iter().flatten();
        failed
            .into_iter()
            .chain(rows.map(IntoElement::into_any_element))
            .collect()
    }

    /// "32 files changed +2905 −717".
    fn summary(&self, found: &Found, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let files = match found.files {
            1 => "1 file changed".to_owned(),
            count => format!("{} files changed", grouped(count)),
        };
        // Those of files nothing names aren't known.
        let is_whole = found.unnamed == 0;
        let (added, deleted) = (found.added, found.deleted);
        let label = if is_whole {
            format!("{files}, {added} lines added, {deleted} deleted")
        } else {
            files.clone()
        };
        let line = h_flex()
            .child(files)
            .when(is_whole, |this| this.child(line_counts(added, deleted, cx)));
        div().flex_shrink_0().child(ChangedFiles::summary(
            &self.files,
            "pull-request-files",
            label,
            line,
            window,
            cx,
        ))
    }

    /// Opens the pull request's page, for what doesn't show here.
    fn open_page(&self) -> Option<Button> {
        let page = self.about.page.clone()?;
        let site = site_name(&self.id.host);
        let open = Button::new("pull-request-changes-page")
            .outline()
            .with_size(TOOL)
            .icon(gpui_kit::component::IconName::ExternalLink)
            .label(format!("Open on {site}"))
            .on_click(move |event, window, cx| crate::web_link::open(&page, event, window, cx));
        Some(open)
    }

    /// The files and their diff, or what there is of them.
    fn body(&self, found: &Found, cx: &Context<'_, Self>) -> AnyElement {
        if !self.files.read(cx).is_empty(cx) {
            self.files.clone().into_any_element()
        } else if found.files == 0 {
            message("No changes", None)
        } else {
            // The line over it leads to the pull request's page.
            message("No files to show", None)
        }
    }

    /// What it shows, for UI tests.
    #[cfg(test)]
    pub(super) fn seen(&self, cx: &App) -> SeenChanges {
        let files = self.files.read(cx);
        let (top, folded) = files.diff_place(cx);
        SeenChanges {
            listed: files.listed(cx),
            top,
            folded,
            marked: files.marked(cx),
        }
    }
}

impl Render for Changes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.follow(cx);
        let tab = row_keys::finds(v_flex(), Self::find, cx)
            .id("pull-request-changes")
            .test_support()
            .size_full();
        let (found, failed) = match &self.status {
            Status::Loading => {
                let spinner = Spinner::new().into_any_element();
                return tab.child(message("Reading the changes…", Some(spinner)));
            }
            Status::Failed(why) => {
                let retry = Button::new("pull-request-changes-retry")
                    .outline()
                    .with_size(TOOL)
                    .label("Retry");
                let retry = self.reads_again(retry, cx).into_any_element();
                return tab.child(message_with_action(why.clone(), None, Some(retry)));
            }
            Status::Unsupported => {
                let site = site_name(&self.id.host);
                let why = format!("Rho can't read what pull requests on {site} change.");
                let page = self.open_page().map(IntoElement::into_any_element);
                return tab.child(message_with_action(why, None, page));
            }
            Status::Ready { found, failed } => (found, failed.as_ref()),
        };
        tab.children(self.notices(found, failed, cx))
            .child(self.summary(found, window, cx))
            .child(div().flex_1().min_h_0().child(self.body(found, cx)))
    }
}
