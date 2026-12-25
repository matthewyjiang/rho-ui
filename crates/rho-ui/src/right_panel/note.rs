//! The Brief and Memory surfaces: a file an agent keeps for itself, drawn as
//! Markdown, read-only. Brief is a lead's `BRIEF.md`, which it keeps current
//! in its folder and rereads after compaction. Memory is the `MEMORY.md` the
//! machine's bot keeps for all its chats, under how much of its room it
//! takes: to correct a line, the person tells the bot. A surface reads its
//! file when its tab opens, and again when the session's turn ends or it
//! comes back on screen ([`super::RightPanel`] says when), showing what it
//! read until the next read lands, and through one that fails, under why.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    text::{MarkdownExtensions, TextViewState},
    v_flex, ActiveTheme as _, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window,
};

use rho_ui_core::HostFile;

use super::{links::TabLinks, message, Visibility};
use crate::{
    design::space,
    folders::{self, ReadError},
    machines::Place,
    workspaces::Workspaces,
};

/// Which file a surface shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Note {
    Brief,
    Memory,
}

impl Note {
    fn file(self) -> &'static str {
        match self {
            Note::Brief => "BRIEF.md",
            Note::Memory => "MEMORY.md",
        }
    }

    /// Its name in a sentence, and in its elements' IDs.
    fn name(self) -> &'static str {
        match self {
            Note::Brief => "brief",
            Note::Memory => "memory",
        }
    }

    fn gone(self) -> &'static str {
        match self {
            Note::Brief => "The lead hasn't written its brief yet.",
            Note::Memory => "The bot hasn't noted anything yet.",
        }
    }
}

/// The most Rho has the bot keep in its memory, in bytes.
const ROOM: usize = 4 << 10;

/// The brief's name before it was `BRIEF.md`, read where that file doesn't
/// exist: a lead already running keeps the old name until its next
/// compaction.
// TODO: remove once no running lead still has a `brief.md`.
const OLD_BRIEF: &str = "brief.md";

/// The largest file a surface shows, in bytes. Kit's text view lays the
/// whole text out each frame: in a debug build a frame with the user
/// guide's Markdown cut to 64 KiB (840 lines) took 21 ms, 128 KiB 48 ms and
/// 242 KiB 405 ms, against 3 ms for 1 KiB. A brief or a memory is a few KiB.
const LIMIT: usize = 64 << 10;

/// What the surface shows.
enum Shown {
    /// Nothing read yet.
    Reading,
    /// The file: its text, and that text parsed as Markdown; and if the
    /// last read failed since, why, which shows over the text it read
    /// before.
    Text {
        source: String,
        view: Entity<TextViewState>,
        failed: Option<SharedString>,
    },
    /// There is none.
    Gone,
    /// Over [`LIMIT`].
    TooLarge,
    /// The last read failed with no text to show, and why.
    Failed(SharedString),
}

/// A Brief or Memory surface of [`super::RightPanel`].
pub(super) struct NoteSurface {
    note: Note,
    workspaces: Entity<Workspaces>,
    /// The folder that holds the file.
    place: Place,
    links: TabLinks,
    shown: Shown,
    visibility: Visibility,
    /// The read under way; a newer one replaces it.
    load: Task<()>,
}

impl NoteSurface {
    pub(super) fn new(
        note: Note,
        workspaces: Entity<Workspaces>,
        place: Place,
        links: TabLinks,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let mut this = Self {
            note,
            workspaces,
            place,
            links,
            shown: Shown::Reading,
            visibility: Visibility::Shown,
            load: Task::ready(()),
        };
        this.reload(cx);
        this
    }

    /// Its tab came on screen, or left it. It reads again as it comes back:
    /// others write there too, as each of the bot's chats does to its memory.
    pub(super) fn set_visibility(&mut self, visibility: Visibility, cx: &mut Context<'_, Self>) {
        if self.visibility == Visibility::Hidden && visibility == Visibility::Shown {
            self.reload(cx);
        }
        self.visibility = visibility;
    }

    /// Reads the file again, keeping what shows until the read lands.
    pub(super) fn reload(&mut self, cx: &mut Context<'_, Self>) {
        let host = self.workspaces.read(cx).host(&self.place.machine);
        let folder = self.place.path.clone();
        let note = self.note;
        self.load = cx.spawn(async move |this, cx| {
            let mut read = folders::read_file(host.clone(), &folder, note.file(), LIMIT).await;
            if note == Note::Brief && read == Ok(HostFile::Gone) {
                read = folders::read_file(host, &folder, OLD_BRIEF, LIMIT).await;
            }
            let _ = this.update(cx, |this, cx| this.read(read, cx));
        });
    }

    fn read(&mut self, read: Result<HostFile, ReadError>, cx: &mut Context<'_, Self>) {
        self.shown = match (read, std::mem::replace(&mut self.shown, Shown::Reading)) {
            (Ok(HostFile::Bytes(bytes)), shown) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                match shown {
                    // The same text again leaves the view, and where it
                    // was scrolled, alone.
                    Shown::Text { source, view, .. } if source == text => Shown::Text {
                        source,
                        view,
                        failed: None,
                    },
                    Shown::Text { view, .. } => {
                        view.update(cx, |view, cx| view.set_text(&text, cx));
                        Shown::Text {
                            source: text,
                            view,
                            failed: None,
                        }
                    }
                    Shown::Reading | Shown::Gone | Shown::TooLarge | Shown::Failed(_) => {
                        let view = cx.new(|cx| TextViewState::markdown(&text, cx));
                        Shown::Text {
                            source: text,
                            view,
                            failed: None,
                        }
                    }
                }
            }
            (Ok(HostFile::TooLarge), _) => Shown::TooLarge,
            (Ok(HostFile::Gone), _) => Shown::Gone,
            // What it read before stays, under why it can't read it now.
            (Err(why), Shown::Text { source, view, .. }) => Shown::Text {
                source,
                view,
                failed: Some(why.to_string().into()),
            },
            (Err(why), Shown::Reading | Shown::Gone | Shown::TooLarge | Shown::Failed(_)) => {
                Shown::Failed(why.to_string().into())
            }
        };
        cx.notify();
    }

    /// The text of the file it shows, for UI tests.
    #[cfg(test)]
    pub(super) fn text(&self) -> Option<String> {
        match &self.shown {
            Shown::Text { source, .. } => Some(source.clone()),
            Shown::Reading | Shown::Gone | Shown::TooLarge | Shown::Failed(_) => None,
        }
    }
}

/// How much of [`ROOM`] a memory of `bytes` takes: "2.1 of 4 KB".
fn room(bytes: usize) -> String {
    // Rounded up, so that one over never reads as if it fit.
    let tenths = (bytes * 10).div_ceil(1 << 10);
    let whole = tenths / 10;
    let most = ROOM >> 10;
    match tenths % 10 {
        0 => format!("{whole} of {most} KB"),
        tenth => format!("{whole}.{tenth} of {most} KB"),
    }
}

/// The `note` in `view`, its links opening as `links` says, under the `room`
/// it takes, and if the last read `failed`, why.
fn render_text(
    note: Note,
    room: Option<String>,
    view: &Entity<TextViewState>,
    links: &TabLinks,
    failed: Option<&SharedString>,
    cx: &App,
) -> AnyElement {
    let links = links.clone();
    let id = |part: &str| SharedString::from(format!("{}-{part}", note.name()));
    v_flex()
        .size_full()
        .children(failed.map(|why| {
            div()
                .id(id("failed-notice"))
                .test_support()
                .flex_shrink_0()
                .px_4()
                .pt_2()
                .child(Alert::warning(id("failed"), why.clone()).small())
        }))
        .child(
            // Kit's scrollbar takes the scrolled element's ID: the text's,
            // which UI tests find, goes inside it.
            div().flex_1().overflow_y_scrollbar().child(
                v_flex()
                    .id(id("text"))
                    .test_support()
                    .px_4()
                    .py_3()
                    .gap(space::SIBLING)
                    .children(room.map(|room| {
                        div()
                            .id(id("room"))
                            .aria_label(room.clone())
                            .test_support()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(room)
                    }))
                    .child(
                        div().text_sm().child(
                            crate::decoded::text_view(view)
                                // The bot writes its memory after what people
                                // on Discord say: a comment there shows too,
                                // and a link opens no file.
                                .markdown_extensions(
                                    MarkdownExtensions::default().raw_html(note == Note::Brief),
                                )
                                .on_link_click(move |url, event, window, cx| match note {
                                    Note::Brief => links.open(url, event, window, cx),
                                    Note::Memory => {
                                        links.open_untrusted(url, event, window, cx);
                                    }
                                })
                                .selectable(true),
                        ),
                    ),
            ),
        )
        .into_any_element()
}

impl Render for NoteSurface {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let note = self.note;
        match &self.shown {
            Shown::Reading => message(
                format!("Reading the {}…", note.name()),
                Some(Spinner::new().into_any_element()),
            ),
            Shown::Text {
                source,
                view,
                failed,
            } => {
                let room = (note == Note::Memory).then(|| room(source.len()));
                render_text(note, room, view, &self.links, failed.as_ref(), cx)
            }
            Shown::Gone => message(note.gone(), None),
            Shown::TooLarge => message(
                format!(
                    "The {} is over {} KiB, too large to show.",
                    note.name(),
                    LIMIT >> 10
                ),
                None,
            ),
            Shown::Failed(why) => message(why.clone(), None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::room;

    #[test]
    fn a_memory_over_its_room_never_reads_as_if_it_fit() {
        let said = [0, 100, 2100, 4096, 4097].map(room);
        let expected = ["0", "0.1", "2.1", "4", "4.1"];
        assert_eq!(said, expected.map(|kb| format!("{kb} of 4 KB")));
    }
}
