//! One folder's row, where Rho deletes worktrees one by one: a checkbox,
//! what it is and holds, its status, and Delete…. One that can't be deleted
//! has neither control, and its status says why.

use std::path::Path;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    setting::{RenderOptions, SettingItem},
    v_flex, ActiveTheme as _, AxisExt as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity,
};
use rho_ui_core::{
    WorktreeContents, WorktreeDeletion, WorktreeFolder, WorktreeHead, WorktreeRefusal,
    WorktreeVerdict,
};

use super::{describe, words};
use crate::{
    design::space,
    machines::{MachineId, SessionKey},
    settings_view::{status_mark, Mark, SettingsView},
    sidebar::SidebarView,
    words::size,
    worktrees::{Deletable, Loss},
};

/// What the page calls `folder`: its session's title, else its branch, else
/// its own name, which is all a leftover goes by.
pub(super) fn folder_title(
    folder: &WorktreeFolder,
    machine: &MachineId,
    sidebar: &SidebarView,
) -> SharedString {
    let WorktreeContents::Worktree { head, .. } = &folder.contents else {
        return folder.name.clone().into();
    };
    let session = folder.session.clone().and_then(|session| {
        sidebar.session_title(&SessionKey::new(machine.clone(), session.into()))
    });
    session.unwrap_or_else(|| match head {
        WorktreeHead::Branch { name } => name.clone().into(),
        _ => folder.name.clone().into(),
    })
}

/// A row's status: how it reads, and the error if there is one.
struct Status {
    mark: Mark,
    text: String,
    detail: Option<String>,
}

impl Status {
    fn off(text: &str) -> Self {
        Self {
            mark: Mark::Off,
            text: text.to_owned(),
            detail: None,
        }
    }

    /// Why `folder` can't be deleted, else what a prune finds it to be.
    fn of(folder: &WorktreeFolder, deletable: Option<&Deletable>) -> Self {
        match (&folder.deletion, deletable, &folder.contents) {
            (WorktreeDeletion::Refused { why }, ..) => Self::refused(why),
            (_, None, _) => Self::off("Kept"),
            // Only a prune keeps it, and the user can still delete it: not
            // a failure, as it would be of a daemon that only prunes.
            (
                _,
                Some(_),
                WorktreeContents::Worktree {
                    verdict: WorktreeVerdict::Failed { error },
                    ..
                },
            ) => Self {
                detail: Some(error.clone()),
                ..Self::off("Kept")
            },
            (_, Some(_), WorktreeContents::Worktree { verdict, .. }) => {
                let (concern, text, detail) = describe(verdict);
                Self {
                    mark: concern.mark(),
                    text,
                    detail,
                }
            }
            (_, Some(folder), _) if folder.loss == Loss::Leftover { files: 0 } => {
                Self::off("Empty")
            }
            (_, Some(_), _) => Self::off("Leftover"),
        }
    }

    fn refused(why: &WorktreeRefusal) -> Self {
        match why {
            WorktreeRefusal::InUse => Self::off("In use"),
            WorktreeRefusal::Occupied => Self::off("In use by a process"),
            WorktreeRefusal::Locked => Self::off("Locked"),
            WorktreeRefusal::HoldsRepository { path } if path == Path::new(".") => {
                Self::off("A repository of its own")
            }
            WorktreeRefusal::HoldsRepository { path } => Self {
                detail: Some(path.display().to_string()),
                ..Self::off("Holds another repository")
            },
            WorktreeRefusal::NotOurs => Self::off("Not made by Rho"),
            // Not always a failure: a merge under way in it is one reason.
            WorktreeRefusal::Unreadable { error } => Self {
                mark: Mark::Warn,
                text: "Can't be deleted".to_owned(),
                detail: Some(error.clone()),
            },
            _ => Self::off("Kept"),
        }
    }
}

/// One folder's row.
pub(super) struct FolderRow {
    name: String,
    path: SharedString,
    title: SharedString,
    lines: Vec<SharedString>,
    status: Status,
    /// What ticks and deletes it, if it can be deleted.
    controls: Option<Controls>,
}

/// How a row's checkbox and Delete… read.
#[derive(Clone, Copy)]
pub(super) struct Controls {
    pub(super) ticked: bool,
    /// Whether a pass is under way, so nothing more can be deleted yet.
    pub(super) busy: bool,
}

impl FolderRow {
    /// `folder`'s row under `title`, as of `now` in Unix seconds, with
    /// `controls` if it can be deleted.
    pub(super) fn new(
        folder: &WorktreeFolder,
        title: SharedString,
        controls: Controls,
        now: i64,
    ) -> Self {
        let deletable = Deletable::of(folder);
        let status = Status::of(folder, deletable.as_ref());
        let (what, used) = match &folder.contents {
            WorktreeContents::Worktree { head, .. } => {
                let head = match head {
                    WorktreeHead::Branch { name } => Some(name.clone()),
                    WorktreeHead::Detached { commit } => {
                        Some(format!("detached at {}", words::short(commit)))
                    }
                    _ => None,
                };
                (head.filter(|head| **head != *title), "used")
            }
            WorktreeContents::Leftover => (Some(words::NO_WORKTREE.to_owned()), "changed"),
            _ => (None, "changed"),
        };
        let used = folder
            .used_at
            .map(|at| format!("{used} {}", words::used_ago(at, now)));
        let facts: Vec<String> = what
            .into_iter()
            .chain(used)
            .chain(folder.bytes.filter(|bytes| *bytes > 0).map(size))
            .collect();
        let holds = deletable
            .as_ref()
            .and_then(|folder| words::row_line(&folder.loss));
        let lines = (!facts.is_empty())
            .then(|| facts.join(" · "))
            .into_iter()
            .chain(holds)
            .chain(status.detail.clone())
            .map(SharedString::from)
            .collect();
        Self {
            name: folder.name.clone(),
            path: folder.path.display().to_string().into(),
            title,
            lines,
            status,
            controls: deletable.map(|_| controls),
        }
    }

    /// The row on `view`'s page, which its path and lines find in search.
    pub(super) fn item(self, view: WeakEntity<SettingsView>) -> SettingItem {
        let mut keywords = vec![
            self.title.clone(),
            self.path.clone(),
            self.status.text.clone().into(),
        ];
        keywords.extend(self.lines.iter().cloned());
        let id = SharedString::from(format!("worktree-item-{}", self.name));
        SettingItem::render(move |options, _, cx| self.render(options, &view, cx))
            .id(id)
            .keywords(keywords)
    }

    fn render(
        &self,
        options: &RenderOptions,
        view: &WeakEntity<SettingsView>,
        cx: &App,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let id = |part: &str| SharedString::from(format!("worktree-{part}-{}", self.name));
        let checkbox = self.controls.map(|controls| {
            let (view, name) = (view.clone(), self.name.clone());
            Checkbox::new(id("tick"))
                .accessibility_label(format!("Select {}", self.title))
                .checked(controls.ticked)
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.toggle(&name, cx));
                })
        });
        let delete = self.controls.map(|controls| {
            let (view, name) = (view.clone(), self.name.clone());
            Button::new(id("delete"))
                .ghost()
                .with_size(options.size())
                .flex_shrink_0()
                .label("Delete…")
                .accessibility_label(format!("Delete {}…", self.title))
                .disabled(controls.busy)
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.ask_to_delete(|folder| folder.name == name, window, cx);
                    });
                })
        });
        let mut spoken = vec![self.title.clone()];
        spoken.extend(self.lines.iter().cloned());
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.title.clone()),
            )
            .children(
                self.lines
                    .iter()
                    .map(|line| div().text_color(theme.muted_foreground).child(line.clone())),
            );
        let status = status_mark(
            id("status"),
            format!("{}: {}", self.title, self.status.text),
            self.status.mark,
            self.status.text.clone(),
            cx,
        );
        let end = h_flex().gap(space::GROUP).child(status).children(delete);
        let narrow = options.layout().is_vertical();
        // Spread over half the gap to its neighbours, so ticked rows meet.
        h_flex()
            .id(id("row"))
            .test_support()
            .aria_label(SharedString::from(spoken.join(
                "
",
            )))
            .mx_neg_2()
            .my_neg_2()
            .p_2()
            .gap(space::GROUP)
            .rounded(theme.radius)
            .text_sm()
            .when(
                self.controls.is_some_and(|controls| controls.ticked),
                |row| row.bg(theme.list_active.opacity(0.5)),
            )
            .child(div().w_4().flex_shrink_0().children(checkbox))
            .map(|row| {
                if narrow {
                    row.child(text.gap(space::PART).child(end.justify_between()))
                } else {
                    row.child(text).child(end.flex_shrink_0())
                }
            })
    }
}
