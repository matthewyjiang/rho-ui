//! The dialog that asks before a rewind: what its preview says each file
//! gets, what the turns ran that a rewind can't undo, and where the
//! conversation goes. Rewound files can't be brought back, so its button is
//! red. A file that changed since the turns stays as it is, and then the
//! conversation stays too: the dialog says so before the user confirms,
//! and its button counts the files that go back.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    dialog::{DialogDescription, DialogEntrance, DialogFooter},
    h_flex,
    scroll::ScrollableElement as _,
    tag::Tag,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, WeakEntity, Window,
};
use rho_ui_core::{
    RewindAction, RewindConversation, RewindFile, RewindPreview, TreeNodeId, UntrackedEffectKind,
};

use super::SessionView;
use crate::design::{space, Pill as _};

/// The dialog's width: the file list's paths read best on a wide line,
/// as wide as the Add plugin dialog's.
const WIDTH_REMS: f32 = 34.;

/// What the user asked to rewind to before.
#[derive(Clone)]
pub(super) struct Asked {
    /// The prompt whose turn the rewind undoes first, which goes back in
    /// the composer once the conversation is back before it.
    pub(super) prompt: String,
    /// The row before the prompt's: where the conversation goes back to
    /// when every file does.
    pub(super) before: TreeNodeId,
    /// The conversation moved on since the user last asked, so this is
    /// the rewind as it stands now.
    pub(super) moved: bool,
}

/// What the dialog shows, shared by each time it draws.
struct Shown {
    preview: RewindPreview,
    asked: Asked,
    cwd: PathBuf,
    view: WeakEntity<SessionView>,
}

/// The start of `text`, to name a message by in a sentence.
pub(super) fn snippet(text: &str) -> String {
    const CHARS: usize = 40;
    let line = text.lines().next().unwrap_or_default().trim();
    match line.char_indices().nth(CHARS) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None if text.trim() != line => format!("{line}…"),
        None => line.to_owned(),
    }
}

/// "1 file" or "{n} files".
pub(super) fn files(n: usize) -> String {
    if n == 1 {
        "1 file".to_owned()
    } else {
        format!("{n} files")
    }
}

/// Opens the dialog over the window: confirmed, `view` rewinds as
/// `preview` shows. `cwd` is the session's directory, which paths in it
/// are shown from.
pub(super) fn open(
    preview: RewindPreview,
    asked: Asked,
    cwd: PathBuf,
    view: WeakEntity<SessionView>,
    window: &mut Window,
    cx: &mut App,
) {
    let shown = Rc::new(Shown {
        preview,
        asked,
        cwd,
        view,
    });
    window.open_dialog(cx, move |dialog, window, _| {
        let content = Rc::clone(&shown);
        dialog
            .entrance(DialogEntrance::Fade)
            .title(title(&shown))
            .w(window.rem_size() * WIDTH_REMS)
            // In the middle of the window, as Settings is.
            .centered()
            .content(move |body, _, cx| body.child(self::body(&content, cx)))
    });
}

/// Whether a file's action puts something back.
fn writes(action: RewindAction) -> bool {
    matches!(
        action,
        RewindAction::Restore | RewindAction::Recreate | RewindAction::Delete
    )
}

/// How many of the preview's files go back.
fn written(preview: &RewindPreview) -> usize {
    preview
        .plan()
        .files
        .iter()
        .filter(|file| writes(file.action))
        .count()
}

/// Where the conversation goes: `Some(true)` back to before the message,
/// `Some(false)` to a later checkpoint of its row, as when the message's
/// turn took none, and `None` nowhere.
fn goes_back(shown: &Shown) -> Option<bool> {
    match &shown.preview.plan().conversation {
        RewindConversation::Moves { to } => Some(*to == shown.asked.before),
        _ => None,
    }
}

fn title(shown: &Shown) -> String {
    match goes_back(shown) {
        Some(true) => "Rewind to before this message?".to_owned(),
        Some(false) => "Rewind files and conversation?".to_owned(),
        None => format!(
            "Put back {} of {}?",
            written(&shown.preview),
            files(shown.preview.plan().files.len())
        ),
    }
}

/// Everything under the title, its buttons last.
fn body(shown: &Rc<Shown>, cx: &App) -> AnyElement {
    let plan = shown.preview.plan();
    let written = written(&shown.preview);
    let goes_back = goes_back(shown);
    let what = what(shown, written, goes_back);
    let moved = shown.asked.moved.then(|| {
        div().id("rewind-moved").test_support().child(
            Alert::info(
                "rewind-moved-alert",
                "The conversation moved on since you asked, so this is the rewind as it stands now.",
            )
            .small(),
        )
    });
    let rows = plan
        .files
        .iter()
        .enumerate()
        .map(|(n, file)| file_row(n, file, &shown.cwd, cx));
    let effects: Vec<String> = plan
        .untracked
        .iter()
        .map(|effect| match effect.kind {
            UntrackedEffectKind::Shell => format!("{} (shell commands)", effect.tool),
            _ => effect.tool.clone(),
        })
        .collect();
    let untracked = (!effects.is_empty()).then(|| {
        note(
            format!(
                "The turns also ran what a rewind can't undo: {}.",
                effects.join(", ")
            ),
            cx,
        )
    });
    let uncaptured = (plan.uncaptured_turns > 0).then(|| {
        note(
            format!(
                "{} later turns took no checkpoint, so what they wrote stays.",
                plan.uncaptured_turns
            ),
            cx,
        )
    });
    let cancel = Button::new("rewind-cancel")
        .outline()
        .label("Cancel")
        .on_click(|_, window, cx| window.close_dialog(cx));
    let confirm = confirm(shown, written, goes_back);
    v_flex()
        .id("rewind-dialog")
        .test_support()
        .gap_3()
        .children(moved)
        .child(DialogDescription::new().child(what))
        .child(
            v_flex()
                .gap(space::PART)
                .max_h_64()
                .overflow_y_scrollbar()
                .children(rows),
        )
        .children(untracked)
        .children(uncaptured)
        .child(DialogFooter::new().child(cancel).child(confirm))
        .into_any_element()
}

/// What the rewind does, over the file list.
fn what(shown: &Shown, written: usize, goes_back: Option<bool>) -> String {
    match goes_back {
        Some(true) => format!(
            "Puts back {} that this message's turn and the ones after it changed, and continues \
             the conversation from before “{}”. Rewound files can't be brought back.",
            files(written),
            snippet(&shown.asked.prompt)
        ),
        Some(false) => format!(
            "This message's turn took no checkpoint. Puts back {} the turns after it changed, \
             and continues the conversation from before the first that took one. Rewound files \
             can't be brought back.",
            files(written)
        ),
        None => "Some files changed since rho's turns, so rho leaves them as they are. Because \
                 not every file can go back, the conversation stays where it is."
            .to_owned(),
    }
}

/// The red button that rewinds: it says how many files go back when not
/// all do.
fn confirm(shown: &Rc<Shown>, written: usize, goes_back: Option<bool>) -> Button {
    let shown = Rc::clone(shown);
    let label = match goes_back {
        Some(_) => "Rewind".to_owned(),
        None => format!("Put back {}", files(written)),
    };
    Button::new("rewind-confirm")
        .danger()
        .icon(Lucide::Undo2)
        .label(label)
        // Nothing to do: no file goes back, and the conversation stays.
        .disabled(goes_back.is_none() && written == 0)
        .on_click(move |_, window, cx| {
            window.close_dialog(cx);
            let (preview, asked) = (shown.preview.clone(), shown.asked.clone());
            let _ = shown
                .view
                .update(cx, |this, cx| this.rewind(preview, asked, window, cx));
        })
}

/// File `n`'s row: what the rewind does to it, its path from `cwd`, and
/// why.
fn file_row(n: usize, file: &RewindFile, cwd: &Path, cx: &App) -> AnyElement {
    let (tag, why) = match file.action {
        RewindAction::Restore => (Tag::secondary(), "back to before the turns"),
        RewindAction::Recreate => (Tag::secondary(), "the turns deleted it"),
        RewindAction::Delete => (Tag::secondary(), "the turns created it"),
        RewindAction::Conflict => (Tag::warning(), "changed since: stays as it is"),
        RewindAction::Unsupported => (Tag::warning(), "rho couldn't capture it: stays as it is"),
        RewindAction::Unchanged => (Tag::secondary(), "already as it was"),
        _ => (Tag::secondary(), "stays as it is"),
    };
    let label = match file.action {
        RewindAction::Restore => "Restore",
        RewindAction::Recreate => "Recreate",
        RewindAction::Delete => "Delete",
        RewindAction::Unchanged => "Unchanged",
        _ => "Keep",
    };
    let path = file.path.strip_prefix(cwd).unwrap_or(&file.path);
    h_flex()
        .id(SharedString::from(format!("rewind-file-{n}")))
        .test_support()
        .gap(space::SIBLING)
        .text_sm()
        .child(tag.pill(cx.theme()).flex_none().child(label))
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(cx.theme().mono_font_family.clone())
                .child(path.display().to_string()),
        )
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(why),
        )
        .into_any_element()
}

fn note(text: String, cx: &App) -> AnyElement {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}
