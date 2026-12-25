//! The Diff surface: the uncommitted changes in the repository of the
//! session its tab belongs to, staged or not, with its untracked files, as
//! `git` on the session's machine reports them through its daemon
//! (`rho/git/diff`), listed by a [`ChangesView`].
//! It reads them when it opens, when its session comes back on screen or
//! its turn ends ([`super::RightPanel`] says when), and on Refresh, and
//! parses them off the UI thread. A read that fails leaves the last ones
//! up, under why.
//! A patch over [`PATCH_LIMIT`] shows the whole files that fit, and says
//! where it stopped.

mod view;

use std::path::PathBuf;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{button::Button, h_flex, spinner::Spinner, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, AppContext as _, BackgroundExecutor, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window,
};

use rho_ui_core::{Host, Patch};

use self::view::{line_counts, ChangesView, Group};
use super::{failed_read, links::TabLinks, message, message_with_action, RefreshAt};
use crate::{
    design::{space, IconLine, OnIconLine as _},
    folders::NoHost,
    machines::Place,
    workspaces::Workspaces,
};

/// The most of the patch the surface parses and shows, in bytes; past it,
/// the whole files that fit, and the summary says where it stopped.
/// In a debug build, an 8 MiB patch of 363 new Rust files parsed in 79 ms
/// off the UI thread, and giving it to Kit's diff view took 26 ms on it,
/// with 7 ms frames after; 2 MiB took 27 ms and 5 ms.
const PATCH_LIMIT: u64 = 8 << 20;

/// What a read of the changes found.
enum Changes {
    /// The session's folder isn't in a git repository.
    NotGit,
    /// The patch, and the files parsed from it.
    Patch(Patch, Group),
}

/// What the surface shows.
enum Status {
    /// Nothing read yet.
    Loading,
    /// The session's folder isn't in a git repository.
    NotGit,
    /// The last read failed with no changes to show, and why.
    Failed(SharedString),
    /// The changes in [`DiffSurface::view`], which may be none; and if the
    /// last read failed since, why, which shows over them.
    Ready { failed: Option<SharedString> },
}

/// The Diff surface of [`super::RightPanel`], for one session.
pub(super) struct DiffSurface {
    workspaces: Entity<Workspaces>,
    /// The session's folder.
    place: Place,
    /// The changed files; none unless [`Status::Ready`].
    view: Entity<ChangesView>,
    status: Status,
    /// The last patch read, so a read that finds the same changes leaves
    /// the view, and its scroll position, alone.
    patch: Patch,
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
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let mut this = Self {
            workspaces,
            place,
            view: cx.new(|cx| ChangesView::new(links, cx)),
            status: Status::Loading,
            patch: Patch::default(),
            load: Task::ready(()),
            reading: false,
        };
        this.reload(cx);
        this
    }

    /// Reads the session's changes again, keeping what shows until they
    /// come.
    pub(super) fn reload(&mut self, cx: &mut Context<'_, Self>) {
        let place = &self.place;
        let host = self.workspaces.read(cx).host(&place.machine);
        let cwd = place.path.clone();
        let executor = cx.background_executor().clone();
        self.load = cx.spawn(async move |this, cx| {
            let read = read(host, cwd, executor).await;
            let _ = this.update(cx, |this, cx| this.loaded(read, cx));
        });
        self.reading = true;
        cx.notify();
    }

    fn loaded(&mut self, read: Result<Changes, String>, cx: &mut Context<'_, Self>) {
        self.reading = false;
        self.status = match read {
            Ok(Changes::NotGit) => {
                self.patch = Patch::default();
                self.view
                    .update(cx, |view, cx| view.set_group(Group::default(), cx));
                Status::NotGit
            }
            Ok(Changes::Patch(patch, group)) => {
                if patch != self.patch {
                    self.view.update(cx, |view, cx| view.set_group(group, cx));
                    self.patch = patch;
                }
                Status::Ready { failed: None }
            }
            Err(why) => match self.status {
                Status::Ready { .. } => Status::Ready {
                    failed: Some(why.into()),
                },
                Status::Loading | Status::NotGit | Status::Failed(_) => Status::Failed(why.into()),
            },
        };
        cx.notify();
    }

    /// The files changed, for UI tests.
    #[cfg(test)]
    pub(super) fn paths(&self, cx: &gpui_kit::App) -> Vec<String> {
        let files = self.view.read(cx).files(cx);
        files.iter().map(|file| file.path().to_string()).collect()
    }

    /// The text at the top of the view, and the files folded, for UI tests.
    #[cfg(test)]
    pub(super) fn place(&self, cx: &gpui_kit::App) -> (Option<String>, Vec<String>) {
        self.view.read(cx).place(cx)
    }

    /// "3 files changed, +12 −4", and Refresh.
    fn render_summary(&self, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let files = self.view.read(cx).files(cx);
        let (added, deleted) = files.iter().fold((0, 0), |(added, deleted), file| {
            (added + file.additions(), deleted + file.deletions())
        });
        let mut count = match files.len() {
            1 => "1 file changed".to_owned(),
            count => format!("{count} files changed"),
        };
        if self.patch.truncated {
            count = format!(
                "The first {count}: the diff stops at {} MiB",
                PATCH_LIMIT >> 20
            );
        }
        let line = IconLine::of(gpui_kit::rems(0.75), window, cx);
        let theme = cx.theme();
        h_flex()
            .id("diff-summary")
            .test_support()
            .aria_label(count.clone())
            .flex_shrink_0()
            .gap(space::SIBLING)
            .pl_4()
            .pr_3()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .text_color(theme.muted_foreground)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .on_icon_line(line)
                    .child(count),
            )
            .child(line_counts(added, deleted, cx).on_icon_line(line))
            .child(self.refresh_button(RefreshAt::Toolbar, cx))
    }

    fn refresh_button(&self, at: RefreshAt, cx: &Context<'_, Self>) -> Button {
        super::refresh_button("diff-refresh", at)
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
            Status::NotGit => message("This session's folder isn't in a git repository.", None),
            Status::Failed(why) => message_with_action(why.clone(), None, refresh()),
            Status::Ready { .. } if !self.view.read(cx).files(cx).is_empty() => return None,
            Status::Ready { .. } => {
                let text = if self.patch.truncated {
                    format!(
                        "The changes are over {} MiB, too large to show here.",
                        PATCH_LIMIT >> 20
                    )
                } else {
                    "No uncommitted changes.".to_owned()
                };
                message_with_action(text, None, refresh())
            }
        };
        Some(message)
    }
}

impl Render for DiffSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let failed = match &self.status {
            Status::Ready { failed } => failed.clone(),
            Status::Loading | Status::NotGit | Status::Failed(_) => None,
        };
        let failed = failed.map(|why| {
            let retry = cx.listener(|this, _, _, cx| this.reload(cx));
            failed_read("diff", why, |button| {
                button.loading(self.reading).on_click(retry)
            })
        });
        let message = self.render_message(cx);
        let listed = message.is_none();
        v_flex()
            .size_full()
            .children(failed)
            .when(listed, |this| this.child(self.render_summary(window, cx)))
            // With no files too: a menu open on one stays in sight.
            .child(
                div()
                    .when(listed, |this| this.flex_1().min_h_0())
                    .child(self.view.clone()),
            )
            .children(message.map(|message| div().flex_1().min_h_0().child(message)))
    }
}

/// Reads the changes at `cwd` through `host`, and parses them on
/// `executor`.
async fn read(
    host: Result<Host, NoHost>,
    cwd: PathBuf,
    executor: BackgroundExecutor,
) -> Result<Changes, String> {
    let host = host.map_err(|why| why.to_string())?;
    let patch = host
        .diff(&cwd, PATCH_LIMIT)
        .await
        .map_err(|why| why.to_string())?;
    let Some(patch) = patch else {
        return Ok(Changes::NotGit);
    };
    executor
        .spawn(async move {
            let group = Group::parse(patch.top.clone(), &patch.bytes)?;
            Ok(Changes::Patch(patch, group))
        })
        .await
}
