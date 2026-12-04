//! The Diff surface: the uncommitted changes in the repository of the
//! session its tab belongs to, staged or not, with its untracked files, as
//! `git` on the session's machine reports them through its daemon
//! (`rho/git/diff`), drawn with Kit's diff view.
//! It reads them when it opens, when its session comes back on screen or
//! its turn ends ([`super::RightPanel`] says when), and on Refresh, and
//! parses them off the UI thread.
//! A patch over [`PATCH_LIMIT`] shows the whole files that fit, and says
//! where it stopped.

use std::path::PathBuf;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button,
    diff::{Diff, DiffFile, DiffFileStatus, DiffState},
    h_flex,
    spinner::Spinner,
    v_flex, ActiveTheme as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, AppContext as _, BackgroundExecutor, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window,
};

use rho_ui_core::{Host, Patch};

use super::{message, message_with_action, RefreshAt};
use crate::design::{space, IconLine};
use crate::{design::OnIconLine as _, folders::NoHost, machines::Place, workspaces::Workspaces};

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
    Patch(Patch, Vec<DiffFile>),
}

/// What the surface shows.
enum Status {
    /// Nothing read yet.
    Loading,
    /// The session's folder isn't in a git repository.
    NotGit,
    /// The last read failed, and why.
    Failed(SharedString),
    /// The changes in [`DiffSurface::state`], which may be none.
    Ready,
}

/// The Diff surface of [`super::RightPanel`], for one session.
pub(super) struct DiffSurface {
    workspaces: Entity<Workspaces>,
    /// The session's folder.
    place: Place,
    state: Entity<DiffState>,
    status: Status,
    /// The patch on screen, so a read that finds the same changes leaves
    /// the view, and its scroll position, alone.
    patch: Patch,
    /// The read under way; a newer one replaces it.
    load: Task<()>,
}

impl DiffSurface {
    pub(super) fn new(
        workspaces: Entity<Workspaces>,
        place: Place,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let mut this = Self {
            workspaces,
            place,
            state: cx.new(|cx| DiffState::new([], cx)),
            status: Status::Loading,
            patch: Patch::default(),
            load: Task::ready(()),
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
    }

    fn loaded(&mut self, read: Result<Changes, String>, cx: &mut Context<'_, Self>) {
        self.status = match read {
            Ok(Changes::NotGit) => Status::NotGit,
            Ok(Changes::Patch(patch, _)) if patch == self.patch => Status::Ready,
            Ok(Changes::Patch(patch, files)) => {
                self.state
                    .update(cx, |state, cx| state.set_files(files, cx));
                self.patch = patch;
                Status::Ready
            }
            Err(why) => Status::Failed(why.into()),
        };
        cx.notify();
    }

    /// The files changed, for UI tests.
    #[cfg(test)]
    pub(super) fn paths(&self, cx: &gpui_kit::App) -> Vec<String> {
        let files = self.state.read(cx).files();
        files.iter().map(|file| file.path().to_string()).collect()
    }

    /// "3 files changed, +12 −4", and Refresh.
    fn render_summary(&self, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let files = self.state.read(cx).files();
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
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(space::SIBLING)
                    .child(div().min_w_0().truncate().on_icon_line(line).child(count))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(theme.green)
                            .on_icon_line(line)
                            .child(format!("+{added}")),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(theme.red)
                            .on_icon_line(line)
                            .child(format!("−{deleted}")),
                    ),
            )
            .child(refresh_button(RefreshAt::Toolbar, cx))
    }
}

fn refresh_button(at: RefreshAt, cx: &Context<'_, DiffSurface>) -> Button {
    super::refresh_button("diff-refresh", at)
        .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
}

/// A file's header: its path (old → new for a rename), lines added in
/// green and removed in red, as the summary above shows them, and how the
/// file changed when it was added, deleted or renamed.
fn file_header(file: &DiffFile, _: &mut Window, cx: &mut App) -> impl IntoElement {
    let theme = cx.theme();
    let name: SharedString = match (file.original_path(), file.modified_path()) {
        (Some(old), Some(new)) if old != new => format!("{old} → {new}").into(),
        _ => file.path().clone(),
    };
    let status = match file.status() {
        DiffFileStatus::Added => Some("Added"),
        DiffFileStatus::Deleted => Some("Deleted"),
        DiffFileStatus::Renamed => Some("Renamed"),
        DiffFileStatus::Copied => Some("Copied"),
        _ if file.is_binary() => Some("Binary"),
        _ => None,
    };
    let counted = file.additions() + file.deletions() > 0;
    h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_medium()
                .child(name),
        )
        .when(counted, |this| {
            this.child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .text_xs()
                    .child(
                        div()
                            .text_color(theme.green)
                            .child(format!("+{}", file.additions())),
                    )
                    .child(
                        div()
                            .text_color(theme.red)
                            .child(format!("−{}", file.deletions())),
                    ),
            )
        })
        .children(status.map(|status| {
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(status)
        }))
}

impl Render for DiffSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        match &self.status {
            Status::Loading => message(
                "Reading the changes…",
                Some(Spinner::new().into_any_element()),
            ),
            Status::NotGit => message("This session's folder isn't in a git repository.", None),
            Status::Failed(why) => message_with_action(
                why.clone(),
                None,
                Some(refresh_button(RefreshAt::Message, cx).into_any_element()),
            ),
            Status::Ready if self.state.read(cx).files().is_empty() => {
                let text = if self.patch.truncated {
                    format!(
                        "The changes are over {} MiB, too large to show here.",
                        PATCH_LIMIT >> 20
                    )
                } else {
                    "No uncommitted changes.".to_owned()
                };
                message_with_action(
                    text,
                    None,
                    Some(refresh_button(RefreshAt::Message, cx).into_any_element()),
                )
            }
            Status::Ready => v_flex()
                .size_full()
                .child(self.render_summary(window, cx))
                .child(
                    Diff::new(&self.state)
                        .soft_wrap(true)
                        .render_header(file_header)
                        .flex_1()
                        .min_h_0(),
                )
                .into_any_element(),
        }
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
            let files = DiffFile::parse(&String::from_utf8_lossy(&patch.bytes))
                .map_err(|error| format!("Couldn't read git's diff: {error}"))?;
            Ok(Changes::Patch(patch, files))
        })
        .await
}
