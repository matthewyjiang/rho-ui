//! The dialog that asks before a rewind: what its preview says each file
//! gets, what the turns ran that a rewind can't undo, and where the
//! conversation goes. Rewound files can't be brought back, so its button is
//! red. A file that changed since the turns stays as it is, and then the
//! conversation stays too: the dialog says so before the user confirms,
//! and its button counts the files that go back.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    dialog::{DialogDescription, DialogEntrance, DialogFooter},
    h_flex,
    scroll::{Scrollbar, ScrollbarMode},
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, AnyElement, App, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window,
};
use rho_ui_core::{
    Prompt, RewindAction, RewindConversation, RewindPreview, TreeNodeId, UntrackedEffectKind,
};

use super::SessionView;
use crate::confirm::opened_on;
use crate::design::space;
use crate::words::counted;

/// The dialog's width: the file list's paths read best on a wide line,
/// as wide as the Add plugin dialog's.
const WIDTH_REMS: f32 = 34.;

/// What the user asked to rewind to before.
#[derive(Clone)]
pub(super) struct Asked {
    /// The prompt whose turn the rewind undoes first, which goes back in
    /// the composer once the conversation is back before it.
    pub(super) prompt: Prompt,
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
    /// Files that change on confirmation, and files that cannot go back.
    written: usize,
    kept: usize,
    asked: Asked,
    groups: Vec<Group>,
    scroll: ScrollHandle,
    view: WeakEntity<SessionView>,
    /// Cancel's keyboard focus: a rewind can't be undone, so the dialog
    /// opens on it.
    cancel: FocusHandle,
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

/// Opens the dialog over the window: confirmed, `view` rewinds as
/// `preview` shows. `cwd` is the session's directory, which paths in it
/// are shown from.
pub(super) fn open(
    preview: RewindPreview,
    asked: Asked,
    cwd: &Path,
    view: WeakEntity<SessionView>,
    window: &mut Window,
    cx: &mut App,
) {
    let groups = groups(&preview, cwd);
    let (mut written, mut kept) = (0, 0);
    for group in &groups {
        match group.action {
            RewindAction::Restore | RewindAction::Recreate | RewindAction::Delete => {
                written += group.files.len();
            }
            _ => kept += group.files.len(),
        }
    }
    let shown = Rc::new(Shown {
        preview,
        written,
        kept,
        asked,
        groups,
        scroll: ScrollHandle::default(),
        view,
        cancel: cx.focus_handle(),
    });
    let cancel = shown.cancel.clone();
    crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
        let page = Rc::clone(&shown);
        crate::confirm::holding(dialog, move || Preview(Rc::clone(&page)))
            .entrance(DialogEntrance::Fade)
            .title(title(&shown))
            .w(window.rem_size() * WIDTH_REMS)
            // In the middle of the window, as Settings is.
            .centered()
            .gap_4()
            .footer(footer(&shown, window, cx))
    });
    cancel.focus(window, cx);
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
            shown.written,
            counted(shown.written + shown.kept, "file")
        ),
    }
}

/// The preview scrolls between the title and the buttons.
#[derive(IntoElement)]
struct Preview(Rc<Shown>);

impl RenderOnce for Preview {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let shown = &self.0;
        let plan = shown.preview.plan();
        let goes_back = goes_back(shown);
        let warning = (shown.written > 0 || goes_back.is_some())
            .then(|| DialogDescription::new().child("This can't be undone."));
        let moved = shown.asked.moved.then(|| {
            div().id("rewind-moved").test_support().child(
                Alert::info(
                    "rewind-moved-alert",
                    "The conversation moved on since you asked, so this is the rewind as it stands now.",
                )
                .small(),
            )
        });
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
                match plan.uncaptured_turns {
                    1 => "1 later turn took no checkpoint, so what it wrote stays.".to_owned(),
                    n => format!("{n} later turns took no checkpoint, so what they wrote stays."),
                },
                cx,
            )
        });
        let page = v_flex()
            .id("rewind-dialog")
            .test_support()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&shown.scroll)
            .pr(Scrollbar::width())
            .gap_4()
            .children(moved)
            .child(
                v_flex()
                    .child(DialogDescription::new().child(what(shown, goes_back)))
                    .children(warning),
            )
            .children(shown.groups.iter().map(|group| group.render(cx)))
            .children(untracked)
            .children(uncaptured);
        let bar = Scrollbar::vertical(&shown.scroll)
            .viewport_from_layout()
            .mode(ScrollbarMode::Always);
        v_flex()
            .relative()
            .min_h_0()
            .child(page)
            .child(div().absolute().inset_0().child(bar))
    }
}

fn footer(shown: &Rc<Shown>, window: &Window, cx: &App) -> DialogFooter {
    let cancel = Button::new("rewind-cancel")
        .outline()
        .label("Cancel")
        .on_click(|_, window, cx| window.close_dialog(cx));
    DialogFooter::new()
        .child(opened_on(cancel, &shown.cancel, window, cx))
        .child(confirm(shown, goes_back(shown)))
}

/// What the rewind does, above the file list.
fn what(shown: &Shown, goes_back: Option<bool>) -> String {
    match goes_back {
        Some(true) => "The conversation continues from before this message.".to_owned(),
        Some(false) => format!(
            "No checkpoint on that turn. Reverts {} from later turns.",
            counted(shown.written, "file")
        ),
        None if shown.kept == 0 => {
            "Some files can't go back, so the conversation stays here.".to_owned()
        }
        None => format!(
            "The conversation stays where it is, because {} can't go back.",
            counted(shown.kept, "file")
        ),
    }
}

/// The red button that rewinds: it says how many files go back when not
/// all do.
fn confirm(shown: &Rc<Shown>, goes_back: Option<bool>) -> Button {
    let shown = Rc::clone(shown);
    let label = match goes_back {
        Some(_) => "Rewind".to_owned(),
        None => format!("Put back {}", counted(shown.written, "file")),
    };
    Button::new("rewind-confirm")
        .danger()
        .icon(Lucide::Undo2)
        .label(label)
        // Nothing to do: no file goes back, and the conversation stays.
        .disabled(goes_back.is_none() && shown.written == 0)
        .on_click(move |_, window, cx| {
            window.close_dialog(cx);
            let (preview, asked) = (shown.preview.clone(), shown.asked.clone());
            let _ = shown
                .view
                .update(cx, |this, cx| this.rewind(preview, asked, window, cx));
        })
}

struct Group {
    action: RewindAction,
    files: Vec<(usize, SharedString)>,
    expanded: Rc<Cell<bool>>,
}

/// Put deletions and files that cannot go back above the routine changes.
fn groups(preview: &RewindPreview, cwd: &Path) -> Vec<Group> {
    use RewindAction::{Conflict, Delete, Recreate, Restore, Unchanged, Unknown, Unsupported};
    let mut files = HashMap::<_, Vec<_>>::new();
    for (n, file) in preview.plan().files.iter().enumerate() {
        let action = match file.action {
            Unchanged => continue,
            action @ (Restore | Recreate | Delete | Conflict | Unsupported) => action,
            _ => Unknown,
        };
        let path = file.path.strip_prefix(cwd).unwrap_or(&file.path);
        files
            .entry(action)
            .or_default()
            .push((n, path.display().to_string().into()));
    }
    [Delete, Conflict, Unsupported, Unknown, Restore, Recreate]
        .into_iter()
        .filter_map(|action| {
            Some(Group {
                action,
                files: files.remove(&action)?,
                expanded: Rc::default(),
            })
        })
        .collect()
}

impl Group {
    fn heading(&self) -> String {
        let n = self.files.len();
        let stay = || {
            if n == 1 {
                "1 file stays".to_owned()
            } else {
                format!("{n} files stay")
            }
        };
        match self.action {
            RewindAction::Delete => format!("{} will be deleted", counted(n, "new file")),
            RewindAction::Restore => format!("{} will be reverted", counted(n, "file")),
            RewindAction::Recreate => format!("{} will be restored", counted(n, "deleted file")),
            RewindAction::Conflict => format!("{}: changed since", stay()),
            RewindAction::Unsupported => format!("{}: no earlier copy", stay()),
            _ => stay(),
        }
    }

    fn render(&self, cx: &App) -> impl IntoElement {
        // Three paths leave room for the next group even with a long list.
        const PREVIEW: usize = 3;
        let theme = cx.theme();
        let (icon, color) = match self.action {
            RewindAction::Delete => (Lucide::Trash, theme.danger),
            RewindAction::Restore | RewindAction::Recreate => (Lucide::Undo2, theme.foreground),
            _ => (Lucide::TriangleAlert, theme.warning),
        };
        let n = self.files.len();
        let shown = if self.expanded.get() {
            n
        } else {
            n.min(PREVIEW)
        };
        let rows = self.files[..shown].iter().map(|(index, path)| {
            div()
                .id(SharedString::from(format!("rewind-file-{index}")))
                .test_support()
                .min_w_0()
                .truncate()
                .text_ellipsis_start()
                .text_xs()
                .text_color(theme.muted_foreground)
                .font_family(theme.mono_font_family.clone())
                .child(path.clone())
        });
        let more = (shown < n).then(|| {
            let expanded = Rc::clone(&self.expanded);
            Button::new(SharedString::from(format!("rewind-all-{:?}", self.action)))
                .link()
                .with_size(crate::design::INLINE)
                .label(format!("Show all {n}"))
                .on_click(move |_, window, _| {
                    expanded.set(true);
                    window.refresh();
                })
        });
        h_flex()
            .items_start()
            .flex_none()
            .gap(space::SIBLING)
            .child(Icon::new(icon).mt_1().text_color(color).flex_none())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(space::PART)
                    .text_sm()
                    .child(self.heading())
                    .children(rows)
                    .children(more.map(|button| h_flex().child(button))),
            )
    }
}

fn note(text: String, cx: &App) -> AnyElement {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}
