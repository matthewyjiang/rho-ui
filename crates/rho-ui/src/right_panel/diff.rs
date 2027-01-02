//! The Diff surface: the uncommitted changes in the repository of the
//! session its tab belongs to, or in each repository in its folder, staged
//! or not, with untracked files, as `git` on the session's machine reports
//! them through its daemon ([`read`]), shown by [`ChangedFiles`].
//! It reads them when it opens, when its session comes back on screen or
//! its turn ends ([`super::RightPanel`] says when), and on Refresh, and
//! parses them off the UI thread. A read that fails leaves the last ones
//! up, under why.
//! Of patches over [`PATCH_LIMIT`] it shows the whole files that fit, and says
//! where it stopped.

mod group;
mod read;
mod view;

use gpui_kit::component::{button::Button, h_flex, spinner::Spinner, tooltip::Tooltip, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window,
};

use self::read::{read, Found};
pub(super) use self::{
    group::{split, Group},
    read::PATCH_LIMIT,
    view::{line_counts, lines_changed, status_word, AtFile, ChangesView, LineGone},
};
use super::{
    changed_files::ChangedFiles, failed_read, links::TabLinks, message, message_with_action,
    RefreshAt,
};
use crate::{design::Touch as _, machines::Place, row_keys, workspaces::Workspaces};

/// What the surface shows.
enum Status {
    /// Nothing read yet.
    Loading,
    /// The last read failed with no changes to show, and why.
    Failed(SharedString),
    /// What [`DiffSurface::found`] has, which may be nothing; and if the
    /// last read failed since, why, which shows over them.
    Ready { failed: Option<SharedString> },
}

/// The Diff surface of [`super::RightPanel`], for one session.
pub(super) struct DiffSurface {
    workspaces: Entity<Workspaces>,
    /// The session's folder.
    place: Place,
    /// The changed files; none unless [`Status::Ready`].
    files: Entity<ChangedFiles>,
    status: Status,
    /// What was last read.
    found: Found,
    /// The read under way; a newer one replaces it.
    load: Task<()>,
    /// Whether that read hasn't landed yet.
    reading: bool,
}

impl DiffSurface {
    pub(super) fn new(
        workspaces: Entity<Workspaces>,
        place: Place,
        links: TabLinks,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let files = cx.new(|cx| ChangedFiles::on_disk(links, window, cx));
        // The line over them opens their list.
        cx.observe(&files, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            workspaces,
            place,
            files,
            status: Status::Loading,
            found: Found::default(),
            load: Task::ready(()),
            reading: false,
        };
        this.reload(cx);
        this
    }

    /// Reads the session's changes again, keeping what shows until they
    /// come. With none to keep, each repository's show as they are read.
    pub(super) fn reload(&mut self, cx: &mut Context<'_, Self>) {
        let place = &self.place;
        let host = self.workspaces.read(cx).host(&place.machine);
        let folder = place.path.clone();
        let executor = cx.background_executor().clone();
        let empty = self.files.read(cx).is_empty(cx);
        self.load = cx.spawn(async move |this, cx| {
            let landed = |found: &Found| {
                if empty {
                    let _ = this.update(cx, |this, cx| this.show(found.clone(), cx));
                }
            };
            let read = read(host, folder, executor, landed).await;
            let _ = this.update(cx, |this, cx| this.loaded(read, cx));
        });
        self.reading = true;
        cx.notify();
    }

    fn loaded(&mut self, read: Result<Found, String>, cx: &mut Context<'_, Self>) {
        self.reading = false;
        match read {
            Ok(found) => self.show(found.keeping(&self.found), cx),
            Err(why) if self.found.repositories.is_empty() => {
                self.status = Status::Failed(why.into());
            }
            Err(why) => {
                self.status = Status::Ready {
                    failed: Some(why.into()),
                };
            }
        }
        cx.notify();
    }

    /// Shows `found`. The same changes leave the view, and its scroll
    /// position, alone.
    fn show(&mut self, found: Found, cx: &mut Context<'_, Self>) {
        if !found.lists_as(&self.found) {
            let groups = found.groups();
            self.files
                .update(cx, |files, cx| files.set(groups, &[], cx));
        }
        self.found = found;
        self.status = Status::Ready { failed: None };
        cx.notify();
    }

    /// The files changed, for UI tests.
    #[cfg(test)]
    pub(super) fn paths(&self, cx: &gpui_kit::App) -> Vec<String> {
        let groups = self.files.read(cx).groups(cx).iter();
        let files = groups.flat_map(|group| &group.files);
        files.map(|file| file.path().to_string()).collect()
    }

    /// The text at the top of the view, and the files folded, for UI tests.
    #[cfg(test)]
    pub(super) fn place(&self, cx: &gpui_kit::App) -> (Option<String>, Vec<String>) {
        self.files.read(cx).diff_place(cx)
    }

    /// The file the list marks, for UI tests.
    #[cfg(test)]
    pub(super) fn marked(&self, cx: &gpui_kit::App) -> Option<String> {
        self.files.read(cx).marked(cx)
    }

    /// "3 files changed in 2 repositories, +12 −4", and Refresh.
    fn render_summary(&self, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let groups = self.files.read(cx).groups(cx);
        let files = groups.iter().flat_map(|group| &group.files);
        let (added, deleted) = lines_changed(files);
        let mut count = match groups.iter().map(Group::count).sum::<usize>() {
            1 => "1 file changed".to_owned(),
            count => format!("{count} files changed"),
        };
        let unread = &self.found.unread;
        if self.found.truncated() {
            count = format!(
                "The first {count}: the diff stops at {} MiB",
                PATCH_LIMIT >> 20
            );
            if !unread.is_empty() {
                count = format!("{count}, with {} not read", repositories(unread.len()));
            }
        } else if groups.iter().any(|group| group.name.is_some()) {
            let changed = groups.iter().filter(|group| !group.files.is_empty());
            count = format!("{count} in {}", repositories(changed.count()));
        }
        let label = count.clone();
        let count = div()
            .id("diff-count")
            .min_w_0()
            .when(!unread.is_empty(), |this| {
                let unread = format!("Not read: {}", unread.join(", "));
                this.tooltip(move |window, cx| Tooltip::new(unread.clone()).build(window, cx))
            })
            .child(count);
        let line = h_flex().child(count).child(line_counts(added, deleted, cx));
        let summary = ChangedFiles::summary(&self.files, "diff-summary", label, line, window, cx);
        h_flex()
            .flex_shrink_0()
            .pr_2()
            .child(div().flex_1().min_w_0().child(summary))
            .child(
                self.refresh_button(RefreshAt::Toolbar, cx)
                    .touch_area(window),
            )
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.files.update(cx, |files, cx| files.find(window, cx));
    }

    fn refresh_button(&self, at: RefreshAt, cx: &Context<'_, Self>) -> Button {
        self.rereads(super::refresh_button("diff-refresh", at), cx)
    }

    /// `button`, which reads the changes again.
    fn rereads(&self, button: Button, cx: &Context<'_, Self>) -> Button {
        button
            .loading(self.reading)
            .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
    }

    /// What shows in place of the changes, if not them.
    fn render_message(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let refresh = || {
            let refresh = self.refresh_button(RefreshAt::Message, cx);
            Some(refresh.into_any_element())
        };
        let message = match &self.status {
            Status::Loading => message(
                "Reading the changes…",
                Some(Spinner::new().into_any_element()),
            ),
            Status::Failed(why) => message_with_action(why.clone(), None, refresh()),
            Status::Ready { .. } if !self.files.read(cx).is_empty(cx) => return None,
            Status::Ready { .. } => match self.found.repositories.as_slice() {
                [] if self.found.cut_short => {
                    let retry = Button::new("diff-retry").outline().label("Retry");
                    message_with_action(
                        "No git repository found: the search ran out of time.",
                        None,
                        Some(self.rereads(retry, cx).into_any_element()),
                    )
                }
                [] => message("This session's folder isn't in a git repository.", None),
                [..] if self.found.truncated() => {
                    let limit = PATCH_LIMIT >> 20;
                    let text = format!("The changes are over {limit} MiB, too large to show here.");
                    message_with_action(text, None, refresh())
                }
                [one] if one.group.name.is_none() => {
                    message_with_action("No uncommitted changes", None, refresh())
                }
                several => {
                    let several = repositories(several.len());
                    let text = format!("No uncommitted changes in {several}");
                    message_with_action(text, None, refresh())
                }
            },
        };
        Some(message)
    }
}

impl Render for DiffSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let failed = match &self.status {
            Status::Ready { failed: Some(why) } => Some(why.clone()),
            Status::Ready { .. } if self.found.cut_short && !self.found.repositories.is_empty() => {
                Some("There may be more repositories: the search ran out of time.".into())
            }
            Status::Ready { .. } | Status::Loading | Status::Failed(_) => None,
        };
        let failed = failed.map(|why| failed_read("diff", why, |button| self.rereads(button, cx)));
        let message = self.render_message(cx);
        let listed = message.is_none();
        row_keys::finds(v_flex(), Self::find, cx)
            .size_full()
            .children(failed)
            .when(listed, |this| this.child(self.render_summary(window, cx)))
            // With no files too: a menu open on one stays in sight.
            .child(
                div()
                    .when(listed, |this| this.flex_1().min_h_0())
                    .child(self.files.clone()),
            )
            .children(message.map(|message| div().flex_1().min_h_0().child(message)))
    }
}

/// `count` repositories, in words.
fn repositories(count: usize) -> String {
    match count {
        1 => "1 repository".to_owned(),
        count => format!("{count} repositories"),
    }
}
