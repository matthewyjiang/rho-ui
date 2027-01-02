//! The notice above the message box, of a session or of a draft, that a
//! hook doesn't run because something in its file is wrong
//! ([`MissingHook`]): which one, what is wrong, and the way to its file in
//! Settings. Of several it names the first, blocking ones before others.
//!
//! One that may block tools can't be closed: a tool may run that the
//! person thinks is held.

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::Button, h_flex, tooltip::Tooltip, ActiveTheme as _, Sizable as _,
};
use gpui_kit::{
    div, App, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled,
};
use rho_ui_core::{HooksFileStatus, HooksListResponse, MissingHook};

use crate::design::{notice_row, TOOL};
use crate::machines::MachineId;
use crate::workspaces::tilde;

/// How much sooner than the hook's name its problem gives way: whole, for
/// any width a line has.
const WRONG_SHRINKS: f32 = 10_000.;

/// Opens Settings at the wrong entries of the hooks file at `path` on
/// `machine`.
#[derive(Clone, Debug, PartialEq, Eq, gpui_kit::Action)]
#[action(namespace = rho_ui, no_json)]
pub(crate) struct OpenHooksFile {
    pub(crate) machine: MachineId,
    pub(crate) path: PathBuf,
}

/// What a session that loads `list`'s files runs without.
pub(crate) fn listed(list: HooksListResponse) -> Vec<MissingHook> {
    list.files
        .into_iter()
        .filter(|file| file.scope.loads())
        .flat_map(|file| match file.status {
            HooksFileStatus::Invalid { error } => {
                vec![MissingHook::new(
                    file.path, None, error, /*may_block*/ true,
                )]
            }
            _ => file.missing,
        })
        .collect()
}

/// Whether `wrong` says that `hook` doesn't run: it is of that hook, or of
/// its whole file, or of an entry that may be any of the file's.
fn covers(wrong: &MissingHook, hook: &MissingHook) -> bool {
    let unnamed = wrong.hook.is_none() && wrong.may_block;
    wrong.path == hook.path && (wrong.hook == hook.hook || unnamed)
}

/// Whether `hook`, which a session runs without, is right in its file by
/// now, given what is wrong `now`.
pub(crate) fn is_fixed(hook: &MissingHook, now: &[MissingHook]) -> bool {
    !now.iter().any(|wrong| covers(wrong, hook))
}

/// Whether a session opened now, which would run without `now`, runs more
/// than one that runs without `missing`: a hook that is fixed, at the cost
/// of none that may block.
pub(crate) fn runs_more(missing: &[MissingHook], now: &[MissingHook]) -> bool {
    let mut blocking = now.iter().filter(|wrong| wrong.may_block);
    missing.iter().any(|hook| is_fixed(hook, now))
        && blocking.all(|wrong| missing.iter().any(|known| covers(known, wrong)))
}

/// `missing`, which a session runs without, given what is wrong `now`: those
/// still wrong first, with their files' error by now, then those fixed since.
/// Whether one may block stays the session's word, until it loads them again.
///
/// With all that matter of them fixed, what is wrong `now` and blocks comes
/// before them, though the session didn't say it: rho loads nothing again
/// until that is fixed too.
pub(crate) fn still_wrong_first(missing: &[MissingHook], now: &[MissingHook]) -> Vec<MissingHook> {
    let (fixed, wrong): (Vec<MissingHook>, Vec<MissingHook>) =
        (missing.iter().cloned()).partition(|hook| is_fixed(hook, now));
    let as_now = wrong.into_iter().map(|mut hook| {
        let own = |it: &&MissingHook| it.path == hook.path && it.hook == hook.hook;
        let whole_file = |it: &&MissingHook| covers(it, &hook);
        let says = (now.iter().find(own)).or_else(|| now.iter().find(whole_file));
        if let Some(says) = says {
            hook.error.clone_from(&says.error);
        }
        hook
    });
    let as_now: Vec<MissingHook> = as_now.collect();
    let blocks = missing.iter().any(|hook| hook.may_block);
    if as_now.iter().any(|hook| hook.may_block == blocks) {
        return as_now.into_iter().chain(fixed).collect();
    }
    let unsaid: Vec<MissingHook> = (now.iter().filter(|wrong| wrong.may_block))
        .map(|wrong| {
            let mut wrong = wrong.clone();
            wrong.may_block = blocks;
            wrong
        })
        .collect();
    // One entry, or a file nothing can be read from, is said once.
    let same = |it: &MissingHook, hook: &MissingHook| it.path == hook.path && it.hook == hook.hook;
    let has_own = |hook: &MissingHook| now.iter().any(|it| same(it, hook));
    let said = |hook: &MissingHook| {
        (unsaid.iter()).any(|it| same(it, hook) || covers(it, hook) && !has_own(hook))
    };
    let as_now: Vec<MissingHook> = as_now.into_iter().filter(|hook| !said(hook)).collect();
    // A file that can be read by now is off no more: its entries are.
    let fixed = fixed
        .into_iter()
        .filter(|hook| hook.hook.is_some() || !unsaid.iter().any(|wrong| wrong.path == hook.path));
    let fixed: Vec<MissingHook> = fixed.collect();
    unsaid.into_iter().chain(as_now).chain(fixed).collect()
}

/// The one of `missing` the notice names: the first that may block, if any.
pub(crate) fn first(missing: &[MissingHook]) -> Option<&MissingHook> {
    let blocking = missing.iter().find(|hook| hook.may_block);
    blocking.or_else(|| missing.first())
}

/// The project whose hooks file is at `path`; `None` for the user's, in the
/// machine's `home`.
pub(crate) fn project_of<'a>(path: &'a Path, home: Option<&Path>) -> Option<&'a Path> {
    let root = path.ancestors().nth(2)?;
    (path.ends_with(".rho/hooks.toml") && Some(root) != home).then_some(root)
}

/// `hook`'s error without the entry it names, which is said beside it.
pub(crate) fn problem(hook: &MissingHook) -> &str {
    hook.hook
        .as_ref()
        .and_then(|id| hook.error.strip_prefix(&format!("hook '{id}': ")))
        .unwrap_or(&hook.error)
}

/// What the notice says of some missing hooks.
pub(crate) struct Says {
    /// On its line: what is off, how many more are, then, muted, what is
    /// wrong.
    off: String,
    more: String,
    wrong: String,
    /// All of them, one to a line, on hover and for a screen reader.
    pub(crate) whole: SharedString,
    may_block: bool,
    /// The first one's file, and as it shows.
    path: PathBuf,
    shown_path: String,
}

impl Says {
    /// `None` when nothing is missing.
    pub(crate) fn of(missing: &[MissingHook], home: Option<&Path>) -> Option<Self> {
        let first = first(missing)?;
        let (blocking, other): (Vec<_>, Vec<_>) = missing.iter().partition(|hook| hook.may_block);
        let hooks: Vec<&MissingHook> = blocking.into_iter().chain(other).collect();
        let more = match hooks.len() - 1 {
            0 => String::new(),
            more => format!(" +{more}"),
        };
        let path = tilde(&first.path, home);
        let wrong = problem(first).lines().collect::<Vec<_>>().join(" ");
        let whole: Vec<String> = hooks
            .iter()
            .map(|hook| {
                let path = tilde(&hook.path, home);
                format!("{} in {path}: {}", what(hook), problem(hook))
            })
            .collect();
        Some(Self {
            off: what(first),
            more,
            wrong: format!("{wrong} · {path}"),
            whole: whole.join("\n").into(),
            may_block: first.may_block,
            path: first.path.clone(),
            shown_path: path,
        })
    }

    /// These, once their files are right and the session has yet to load
    /// them.
    pub(crate) fn fixed(self) -> Self {
        let wrong = format!("fixed in {}", self.shown_path);
        self.but(wrong)
    }

    /// These, with `why` in place of what is wrong with each.
    pub(crate) fn but(self, why: String) -> Self {
        Self {
            whole: format!("{}{}: {why}", self.off, self.more).into(),
            wrong: why,
            ..self
        }
    }

    /// Whether one of them may block tools, so the notice can't be closed.
    pub(crate) fn may_block(&self) -> bool {
        self.may_block
    }

    /// The button to the first one's file in Settings.
    pub(crate) fn fix(&self, machine: &MachineId) -> Button {
        let to = self.file(machine);
        Button::new("missing-hooks-fix")
            .outline()
            .with_size(TOOL)
            .label("Fix in Settings")
            .on_click(move |_, window, cx| window.dispatch_action(Box::new(to.clone()), cx))
    }

    fn file(&self, machine: &MachineId) -> OpenHooksFile {
        OpenHooksFile {
            machine: machine.clone(),
            path: self.path.clone(),
        }
    }

    pub(crate) fn color(&self, cx: &App) -> Hsla {
        if self.may_block {
            cx.theme().danger
        } else {
            cx.theme().muted_foreground
        }
    }

    /// The notice, on one line, with `action` and, for hooks that only
    /// observe, `close`. Short of room, it loses what is wrong first, then
    /// the hook's name, and never how many there are. A press on it opens
    /// the file too, as a touch screen has no hover to read the rest by.
    pub(crate) fn row(
        &self,
        machine: &MachineId,
        action: Button,
        close: Button,
        cx: &App,
    ) -> impl Styled + IntoElement {
        let theme = cx.theme();
        let color = self.color(cx);
        let wrong = div()
            .flex_shrink(WRONG_SHRINKS)
            .min_w_0()
            .truncate()
            .text_color(theme.muted_foreground)
            .child(format!(" · {}", self.wrong));
        let to = self.file(machine);
        let whole = self.whole.clone();
        let text = h_flex()
            .id("missing-hooks-line")
            .whitespace_nowrap()
            .child(div().min_w_0().truncate().child(self.off.clone()))
            .child(div().flex_none().child(self.more.clone()))
            .child(wrong)
            .on_click(move |_, window, cx| window.dispatch_action(Box::new(to.clone()), cx))
            .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx));
        let mark = (Lucide::TriangleAlert, color);
        let close = (!self.may_block).then_some(close);
        let says = self.whole.clone();
        notice_row("missing-hooks", mark, says, text, Some(action), close, cx)
    }
}

/// What is off as `hook` is missing. One that may block and has no name is a
/// file nothing could be read from, or an entry whose name is what is wrong.
fn what(hook: &MissingHook) -> String {
    match (&hook.hook, hook.may_block) {
        (Some(id), true) => format!("Blocking hook off: {id}"),
        (Some(id), false) => format!("Hook off: {id}"),
        (None, true) => "Hooks off".to_owned(),
        (None, false) => "Hook off".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocking(hook: Option<&str>) -> MissingHook {
        let path = PathBuf::from("/home/ada/.rho/hooks.toml");
        MissingHook::new(
            path,
            hook.map(str::to_owned),
            "wrong".to_owned(),
            /*may_block*/ true,
        )
    }

    /// A draft's session gives way to a new one only for a hook that was
    /// fixed, never to lose one that blocks tools.
    #[test]
    fn a_new_session_runs_more_only_if_it_loses_no_blocking_hook() {
        let (guard, other) = (blocking(Some("guard")), blocking(Some("other")));
        let file = blocking(None);
        let mut notify = blocking(Some("notify"));
        notify.may_block = false;
        let both = [guard.clone(), notify.clone()];
        for (now, more, case) in [
            (vec![], true, "all fixed"),
            (vec![notify.clone()], true, "the blocking one fixed"),
            (both.to_vec(), false, "nothing fixed"),
            (vec![file.clone()], false, "the file can't be read by now"),
            (vec![notify, other], false, "one fixed, another broken"),
        ] {
            assert_eq!(runs_more(&both, &now), more, "{case}");
        }
        assert!(runs_more(&[file], &[guard]), "the file can be read again");
    }

    /// The notice names a hook still wrong before a fixed one, with its error
    /// of now, and stays one that can't be closed though the file has the
    /// hook off by now: the session doesn't know that yet.
    #[test]
    fn what_is_still_wrong_comes_first_and_still_blocks() {
        let (guard, audit) = (blocking(Some("guard")), blocking(Some("audit")));
        let mut off = audit.clone();
        off.error = "another".to_owned();
        off.may_block = false;
        let mut still = audit.clone();
        still.error = "another".to_owned();
        let shown = still_wrong_first(&[guard.clone(), audit.clone()], &[off]);
        assert_eq!(shown, [still, guard]);

        let mut file = blocking(None);
        file.error = "not TOML".to_owned();
        let shown = still_wrong_first(&[audit], &[file]);
        assert_eq!(shown[0].error, "not TOML");
    }

    /// With all the session knew of fixed, the notice names what keeps it
    /// from loading its hooks again: an entry its file's syntax hid, or one
    /// of the other file, broken since.
    #[test]
    fn what_blocks_the_reload_now_comes_before_what_is_fixed() {
        let guard = blocking(Some("guard"));
        let shown = still_wrong_first(&[blocking(None)], std::slice::from_ref(&guard));
        assert_eq!(
            shown,
            std::slice::from_ref(&guard),
            "the whole file isn't off any more"
        );

        let mut project = blocking(Some("audit"));
        project.path = PathBuf::from("/w/.rho/hooks.toml");
        let shown = still_wrong_first(std::slice::from_ref(&guard), std::slice::from_ref(&project));
        assert_eq!(shown, [project.clone(), guard.clone()]);

        let mut notify = blocking(Some("notify"));
        notify.may_block = false;
        let missing = [project.clone(), notify.clone()];
        let shown = still_wrong_first(&missing, &[notify, guard.clone()]);
        assert_eq!(first(&shown), Some(&guard), "before one that observes");

        let file = blocking(None);
        let shown = still_wrong_first(&missing, std::slice::from_ref(&file));
        assert_eq!(shown, [file.clone(), project.clone()], "the file once");
        // An entry whose name is wrong looks like the whole file.
        let notify = &missing[1];
        let shown = still_wrong_first(&missing, &[file.clone(), notify.clone()]);
        assert_eq!(shown, [file, notify.clone(), project]);
    }
}
