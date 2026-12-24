//! Editing the open file: what may be typed in, Save and Discard changes,
//! and what the panel says over the text when something stands between the
//! two ([`crate::unsaved_files`] keeps the text itself).

use std::{path::Path, sync::Arc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    diff::{Diff, DiffFile, DiffState},
    h_flex,
    input::{EditorState, Escape, Paste, TabSize},
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Context, Entity, EntityInputHandler as _,
    Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::text_patch;

use super::{markdown::Markdown, FilesSurface, MarkdownPreview, OpenFile, Part, Read, Shown};
use crate::{
    confirm::{Confirmation, Stakes},
    design::{space, TOOL},
    folders::NoHost,
    keys,
    live_diff::LiveDiff,
    machines::MachineId,
    path_links,
    unsaved_files::{same_text, FileKey, Loaded, Now, Over, Saved, Trouble, Typed, Unsaved},
    updates::UpdateRho,
};

/// A dot that says something holds unsaved text, as wide as a status dot.
const DOT: Rems = rems(0.375);

/// Why the open file takes no typing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ReadOnly {
    /// A page read only the first part of it.
    Part,
    NotUtf8,
    /// Its machine's rho has no way to write a file.
    Older(NoHost),
}

/// The difference between the file as it is now and the user's text.
pub(super) struct Difference {
    revision: u64,
    /// The file's.
    sha256: String,
    state: Entity<DiffState>,
}

impl Difference {
    /// Whether it is still what `edit` and the file differ in.
    fn is_of(&self, edit: &Unsaved) -> bool {
        edit.revision == self.revision
            && matches!(&edit.trouble, Some(Trouble::Changed(Now::Text(now)))
                if now.version.sha256 == self.sha256)
    }
}

pub(super) fn dot(id: &'static str, cx: &App) -> impl IntoElement {
    div()
        .id(id)
        .aria_label("Unsaved changes")
        .test_support()
        .flex_shrink_0()
        .size(DOT)
        .rounded_full()
        .bg(cx.theme().primary)
}

/// What Tab and Enter indent `text` by: what its own lines are, tabs or
/// however many spaces they most often step in by.
pub(super) fn indent_of(text: &str) -> TabSize {
    // Enough to tell, in the longest file.
    let lines = text.lines().take(2_000);
    let (mut tabs, mut steps, mut last) = (0_usize, [0_usize; 9], 0);
    for line in lines {
        let rest = line.trim_start_matches(' ');
        if rest.starts_with('\t') {
            tabs += 1;
            continue;
        }
        if rest.is_empty() {
            continue;
        }
        let now = line.len() - rest.len();
        if let Some(step) = now.checked_sub(last).and_then(|by| steps.get_mut(by)) {
            *step += 1;
        }
        last = now;
    }
    // One space is a comment's star, and no step is no news.
    let (by, often) = (2..steps.len())
        .map(|by| (by, steps[by]))
        .max_by_key(|&(by, often)| (often, std::cmp::Reverse(by)))
        .unwrap_or((4, 0));
    TabSize {
        tab_size: if often == 0 || tabs > often { 4 } else { by },
        hard_tabs: tabs > often,
    }
}

impl FilesSurface {
    pub(super) fn key(&self, path: &str) -> FileKey {
        FileKey {
            machine: self.place.machine.clone(),
            path: path_links::absolute(&self.place.path, path),
        }
    }

    /// The open file's unsaved text.
    pub(super) fn edit<'a>(&self, cx: &'a App) -> Option<&'a Unsaved> {
        let open = self.open.as_ref()?;
        self.unsaved.read(cx).get(&open.key)
    }

    /// Whether a file here holds unsaved text: one in the folder, or the
    /// one open.
    pub(in crate::right_panel) fn holds_unsaved(&self, cx: &App) -> bool {
        self.edit(cx).is_some() || !self.unsaved_here(cx).is_empty()
    }

    /// The files in this session's folder, or typed in from it, that hold
    /// unsaved text, by their paths as the tree has them.
    pub(super) fn unsaved_here(&self, cx: &App) -> Vec<String> {
        self.unsaved.read(cx).listed_in(&self.place)
    }

    /// Why the open file can't be typed in, if it can't. One with unsaved
    /// text holds that, whatever the file is by now. A machine that isn't
    /// connected may well save by the time the user does.
    pub(super) fn read_only(&self, cx: &App) -> Option<ReadOnly> {
        let saves = self.workspaces.read(cx).saves_files(&self.place.machine);
        if let Err(older @ NoHost::Older { .. }) = saves {
            return Some(ReadOnly::Older(older));
        }
        let open = self.open.as_ref()?;
        if self.edit(cx).is_some() {
            return None;
        }
        match &open.now {
            _ if open.cut.is_some() => Some(ReadOnly::Part),
            Some(Now::Other(_)) => Some(ReadOnly::NotUtf8),
            Some(Now::Text(_) | Now::Gone) | None => None,
        }
    }

    /// The editor changed, maybe its text. A word still being composed is the
    /// user's too, though Kit says that a text changed only once it ends.
    pub(super) fn edited(&mut self, editor: &Entity<EditorState>, cx: &mut Context<'_, Self>) {
        let latest = self.latest(cx);
        let Some(open) = self.open.as_mut().filter(|open| open.shown.is_some()) else {
            return;
        };
        let text = editor.read(cx).text();
        let composing = editor.read(cx).is_composing();
        // It may only have scrolled, or its caret moved.
        if open.holds.as_ref() == Some(text) {
            if !composing {
                // A word that ended as it was is text like any other.
                open.typed = Typed::Text;
            }
            if open.shown != latest && !composing {
                // It takes what came while a word was composed.
                cx.notify();
            }
            return;
        }
        let text = text.clone();
        open.holds = Some(text.clone());
        // Before this change, which may cancel the word.
        let typed = open.typed;
        let edit = self.unsaved.read(cx).get(&open.key);
        let asked = edit
            .and_then(|edit| edit.trouble.as_ref())
            .is_some_and(Trouble::asks);
        open.typed = if composing && (edit.is_none() || typed == Typed::Word) {
            Typed::Word
        } else {
            Typed::Text
        };
        let now = open.now.as_ref().and_then(Now::text);
        let held = open.held.as_ref();
        // A read may have landed that isn't drawn yet. An edit made before it
        // knows of it, and maybe of a newer one.
        let behind = matches!((held, now), (Some(held), Some(now)) if held.version.sha256 != now.version.sha256);
        let revision = self.unsaved.update(cx, |files, cx| {
            let behind = behind && files.get(&open.key).is_none();
            let from = (held, &open.forms);
            let revision = files.typed(&open.key, &self.place.path, from, &text, typed, cx);
            if let Some(now) = open.now.as_ref().filter(|_| behind) {
                files.found(&open.key, now, cx);
            }
            revision
        });
        open.shown = Some(match revision {
            Some(revision) => Shown::Unsaved(revision),
            None if now.is_some_and(|now| same_text(&text, &now.text)) => Shown::Read(open.read_no),
            None => {
                cx.notify();
                Shown::Older
            }
        });
        if asked && revision.is_none() {
            // A save may have found the change, and no read has.
            let path = open.path.clone();
            self.read_file(path, cx);
        }
    }

    /// A save landed, here or in another tab.
    pub(super) fn saved(&mut self, saved: &Saved, cx: &mut Context<'_, Self>) {
        if let Some(open) = self.open.as_mut().filter(|open| open.key == saved.key) {
            open.take_loaded(&saved.now);
            // What the editor holds is that, and what was typed since.
            open.hold(Some(&saved.now));
            cx.notify();
        }
    }

    /// Whether a file is open.
    pub(in crate::right_panel) fn has_file(&self) -> bool {
        self.open.is_some()
    }

    /// Saves the open file, if it has unsaved text.
    pub(in crate::right_panel) fn save_edits(&mut self, cx: &mut Context<'_, Self>) {
        self.save(Over::Edited, cx);
    }

    fn save(&mut self, over: Over, cx: &mut Context<'_, Self>) {
        if let Some(open) = &self.open {
            let key = open.key.clone();
            self.unsaved.update(cx, |files, cx| {
                files.save(&key, &self.place.path, over, cx);
            });
        }
    }

    /// Loads the new version, asking first where no undo would bring the
    /// user's text back: the editor doesn't hold it, as while only a preview
    /// has shown it, or can't take the new version.
    fn load_or_ask(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let undoes = self.edit(cx).is_some_and(|edit| {
            let held = self.open.as_ref().and_then(|open| open.shown);
            held == Some(Shown::Unsaved(edit.revision))
                && matches!(&edit.trouble, Some(Trouble::Changed(Now::Text(_))))
        });
        if undoes {
            self.load_new(window, cx);
        } else {
            Self::ask_to_discard(window, cx);
        }
    }

    /// Shows the file as it is now in place of the user's text, which one
    /// undo brings back if the editor held it.
    fn load_new(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        // The user is done with a word still being composed.
        if let Some((editor, _)) = &self.editor {
            editor.update(cx, |editor, cx| editor.unmark_text(window, cx));
        }
        let edit = self.edit(cx);
        let trouble = edit.and_then(|edit| edit.trouble.clone());
        let mine = edit.map(|edit| (edit.text.clone(), edit.base.form));
        let Some(open) = &mut self.open else { return };
        open.difference = None;
        let key = open.key.clone();
        match trouble {
            Some(Trouble::Changed(Now::Text(now))) => {
                if let Some((text, form)) = mine {
                    let (text, now) = (text.to_string().into(), &now);
                    (open.forms).passed((&text, form), (&now.text, now.version.form));
                }
                open.take_loaded(&now);
            }
            // The save found it, and no read has.
            Some(Trouble::Changed(_)) => {
                open.read = None;
                let path = open.path.clone();
                self.read_file(path, cx);
            }
            _ => {}
        }
        self.unsaved.update(cx, |files, cx| files.forget(&key, cx));
        cx.notify();
    }

    fn ask_to_discard(window: &mut Window, cx: &mut Context<'_, Self>) {
        let view = cx.entity().downgrade();
        Confirmation {
            icon: Lucide::Trash,
            stakes: Stakes::Loss,
            title: "Discard changes?".into(),
            consequence: "Your edits to this file haven't been saved.".into(),
            confirm: "Discard".into(),
        }
        .ask(window, cx, move |window, cx| {
            let _ = view.update(cx, |this, cx| this.load_new(window, cx));
        });
    }

    /// Has the Markdown preview take the latest text, while it is what shows.
    pub(super) fn settle_preview(&mut self, cx: &mut Context<'_, Self>) {
        let (latest, edit) = (self.latest(cx), self.edit(cx));
        let Some(open) = &self.open else { return };
        if open.source || open.previewed == latest || !open.previews(edit) {
            return;
        }
        let text = match (edit, &open.read) {
            (Some(edit), _) => edit.text.to_string(),
            (None, Some(Ok(read))) => read.text().map_or_default(ToString::to_string),
            (None, _) => return,
        };
        let folder = open.path.rsplit_once('/').map_or("", |(folder, _)| folder);
        let (folder, links) = (folder.to_owned(), self.links.clone());
        let parsed = cx
            .background_executor()
            .spawn(async move { Arc::new(Markdown::new(text)) });
        // Opening another file drops it.
        let parsing = cx.spawn(async move |this, cx| {
            let text = parsed.await;
            let _ = this.update(cx, |this, cx| {
                let Some(open) = &mut this.open else { return };
                if let Some(preview) = &open.markdown {
                    preview.update(cx, |preview, cx| preview.set_text(text, cx));
                } else {
                    let preview = cx.new(|cx| MarkdownPreview::new(text, folder, links, cx));
                    open.markdown = Some(preview);
                }
                cx.notify();
            });
        });
        if let Some(open) = &mut self.open {
            open.previewed = latest;
            open.parsing = parsing;
        }
    }

    /// The header's Save and Discard changes, while there is something to
    /// save.
    pub(super) fn edit_buttons(edit: &Unsaved, cx: &Context<'_, Self>) -> Vec<AnyElement> {
        let mut buttons = vec![Button::new("files-discard")
            .ghost()
            .with_size(TOOL)
            .icon(Icon::new(Lucide::Undo2))
            .accessibility_label("Discard changes…")
            .tooltip("Discard changes…")
            // The save under way would land all the same.
            .disabled(edit.is_saving())
            .on_click(cx.listener(|_, _, window, cx| Self::ask_to_discard(window, cx)))
            .into_any_element()];
        // While the file is another than the one edited, the notice has the
        // ways to save.
        if !edit.trouble.as_ref().is_some_and(Trouble::asks) {
            let save = Button::new("files-save")
                .primary()
                .with_size(TOOL.smaller())
                .label("Save")
                .loading(edit.is_saving())
                .on_click(cx.listener(|this, _, _, cx| this.save_edits(cx)));
            buttons.push(save.into_any_element());
        }
        buttons
    }

    /// `text`, the open file's in its editor, taking the keys it takes.
    pub(super) fn editable(
        text: impl IntoElement,
        read_only: Option<&ReadOnly>,
        cx: &Context<'_, Self>,
    ) -> gpui_kit::Div {
        let area = div()
            .size_full()
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                window.focus(this.cursor.focus_handle(), cx);
            }))
            .child(text);
        if read_only.is_none() {
            return area;
        }
        area.capture_key_down(cx.listener(|this, press: &KeyDownEvent, window, cx| {
            let key = press.keystroke.key.as_str();
            let types = matches!(key, "enter" | "backspace" | "delete")
                || keys::written(&press.keystroke, cx).is_some();
            if types {
                this.refuse(window, cx);
            }
        }))
        .capture_action(cx.listener(|this, _: &Paste, window, cx| this.refuse(window, cx)))
    }

    /// Says why the file takes no typing, as the user tried, unless it was in
    /// the editor's search.
    fn refuse(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        let in_text = (self.editor.as_ref())
            .is_some_and(|(editor, _)| editor.focus_handle(cx).is_focused(window));
        if let Some(open) = self.open.as_mut().filter(|_| in_text) {
            open.tried = true;
            cx.notify();
        }
    }

    fn toggle_difference(&mut self, cx: &mut Context<'_, Self>) {
        let made = self.edit(cx).and_then(|edit| {
            let Some(Trouble::Changed(Now::Text(now))) = &edit.trouble else {
                return None;
            };
            let name = self.open.as_ref()?.path.to_string();
            let patch = text_patch(&name, &now.text, &edit.text.to_string());
            let files = DiffFile::parse(&patch).ok()?;
            Some((edit.revision, now.version.sha256.clone(), files))
        });
        let edit = self.edit(cx);
        let shows = (self.open.as_ref().and_then(|open| open.difference.as_ref()))
            .is_some_and(|shown| edit.is_some_and(|edit| shown.is_of(edit)));
        let made = made
            .filter(|_| !shows)
            .map(|(revision, sha256, files)| Difference {
                revision,
                sha256,
                state: cx.new(|cx| DiffState::new(files, cx)),
            });
        let Some(open) = &mut self.open else { return };
        open.difference = made;
        cx.notify();
    }

    /// The difference, in place of the text, while it is asked for and is
    /// still the one.
    pub(super) fn render_difference(open: &OpenFile, edit: Option<&Unsaved>) -> Option<AnyElement> {
        let shown = open.difference.as_ref()?;
        if !shown.is_of(edit?) {
            return None;
        }
        let diff = Diff::new(&shown.state)
            .soft_wrap(true)
            .header_visible(false)
            .size_full();
        let difference = div()
            .id("files-difference")
            .test_support()
            .size_full()
            .child(LiveDiff::new(&shown.state, diff));
        Some(difference.into_any_element())
    }

    /// What the panel says over the text: what stands between the user's
    /// edits and the file, or why the file takes none.
    pub(super) fn notice(
        open: &OpenFile,
        edit: Option<&Unsaved>,
        read_only: Option<ReadOnly>,
        (machine, kept): (&MachineId, bool),
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let button = |id: &'static str, label: &'static str| {
            Button::new(id).outline().with_size(TOOL).label(label)
        };
        let saving = edit.is_some_and(Unsaved::is_saving);
        let overwrite = |label| {
            button("files-overwrite", label)
                .loading(saving)
                .on_click(cx.listener(|this, _, _, cx| this.save(Over::Changed, cx)))
                .into_any_element()
        };
        if let Some(edit) = edit {
            let said = match &edit.trouble {
                Some(Trouble::Changed(Now::Gone)) => {
                    let text = "The file was deleted or renamed after you opened it.";
                    let ways = vec![overwrite("Save as new file")];
                    Some(notice(Tone::Warning, None, text, ways, cx))
                }
                Some(Trouble::Changed(now)) => {
                    let mut ways = vec![button("files-load", "Load new version")
                        .disabled(saving)
                        .on_click(cx.listener(|this, _, window, cx| this.load_or_ask(window, cx)))
                        .into_any_element()];
                    // Rho says no version of a file too large to read.
                    if !matches!(now, Now::Other(None)) {
                        ways.push(overwrite("Overwrite"));
                    }
                    if now.text().is_some() {
                        let shows = (open.difference.as_ref()).is_some_and(|it| it.is_of(edit));
                        let compare = button("files-compare", "Compare")
                            .selected(shows)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_difference(cx)));
                        ways.push(compare.into_any_element());
                    }
                    let text = "The file changed after you opened it.";
                    Some(notice(Tone::Warning, None, text, ways, cx))
                }
                Some(Trouble::Refused(why)) => Some(notice(
                    Tone::Error,
                    Some("Not saved"),
                    why.clone(),
                    vec![],
                    cx,
                )),
                Some(Trouble::Unconnected) => {
                    let why = NoHost::Unconnected.to_string();
                    Some(notice(Tone::Error, Some("Not saved"), why, vec![], cx))
                }
                Some(Trouble::Lost) => {
                    let text = "The connection dropped first.";
                    let title = Some("This may not have saved");
                    Some(notice(Tone::Warning, title, text, vec![], cx))
                }
                None => None,
            };
            if said.is_some() {
                return said;
            }
            if !kept {
                let text = "This tab has no room to keep your unsaved changes. \
                            Save before you reload or close it.";
                return Some(notice(Tone::Warning, None, text, vec![], cx));
            }
        }
        let why = read_only.filter(|_| open.tried)?;
        Some(match why {
            ReadOnly::Part => {
                let all = button("files-edit-show-all", "Show all")
                    .loading(open.is_reading() && open.part == Part::All)
                    .on_click(cx.listener(|this, _, _, cx| this.show_all(cx)));
                let text = "Only the first part of the file shows. Show all of it to edit it.";
                notice(Tone::Info, None, text, vec![all.into_any_element()], cx)
            }
            ReadOnly::NotUtf8 => {
                let text = "This file isn't UTF-8 text, so it can't be edited here.";
                notice(Tone::Info, None, text, vec![], cx)
            }
            ReadOnly::Older(why) => {
                let update = UpdateRho::new("files-edit", machine).into_any_element();
                notice(Tone::Info, None, why.to_string(), vec![update], cx)
            }
        })
    }
}

impl OpenFile {
    /// Whether the read under way hasn't landed yet.
    pub(super) fn is_reading(&self) -> bool {
        self.load.is_some()
    }

    /// The editor holds `now`. One it holds already stays as it was: what a
    /// save wrote knows how the text before it ended its lines.
    pub(super) fn hold(&mut self, now: Option<&Arc<Loaded>>) {
        if let (Some(held), Some(now)) = (&self.held, now) {
            if held.version.sha256 == now.version.sha256 {
                return;
            }
            let [before, after] = [held, now].map(|it| (&it.text, it.version.form));
            self.forms.passed(before, after);
        }
        self.held = now.cloned();
    }

    /// Takes `now` as what the file holds.
    pub(super) fn take_loaded(&mut self, now: &Arc<Loaded>) {
        self.read = Some(Ok(Read::Text(Arc::clone(&now.text))));
        self.now = Some(Now::Text(Arc::clone(now)));
        self.cut = None;
        self.read_no += 1;
    }
}

#[derive(Clone, Copy)]
enum Tone {
    Info,
    Warning,
    Error,
}

impl Tone {
    fn look(self, cx: &App) -> (Hsla, IconName) {
        match self {
            Self::Info => (cx.theme().info, IconName::Info),
            Self::Warning => (cx.theme().warning, IconName::TriangleAlert),
            Self::Error => (cx.theme().danger, IconName::CircleX),
        }
    }
}

/// A box saying `text` with the ways on. Kit's Alert takes no buttons, so
/// this draws one as it looks, as Settings' file dialog does.
fn notice(
    tone: Tone,
    title: Option<&'static str>,
    text: impl Into<SharedString>,
    ways: Vec<AnyElement>,
    cx: &App,
) -> AnyElement {
    let (color, icon) = tone.look(cx);
    let text = text.into();
    let label = title.map_or_else(|| text.to_string(), |title| format!("{title}: {text}"));
    let said = h_flex()
        .id("files-notice")
        .aria_label(label)
        .test_support()
        .w_full()
        .items_start()
        .gap(space::SIBLING)
        .px_2()
        .py_2()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(color.opacity(0.35))
        .bg(color.opacity(0.08))
        .text_sm()
        .text_color(color)
        .child(div().pt(space::PART).child(Icon::new(icon).small()))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::PART)
                .children(title.map(|title| div().font_weight(FontWeight::SEMIBOLD).child(title)))
                .child(text)
                .children((!ways.is_empty()).then(|| {
                    h_flex()
                        .flex_wrap()
                        .pt(space::PART)
                        .gap(space::SIBLING)
                        .children(ways)
                })),
        );
    div().flex_shrink_0().p_2().child(said).into_any_element()
}

/// The folders down to each of `files`, and the files themselves.
pub(super) fn with_folders(files: Vec<String>) -> std::collections::HashSet<String> {
    let mut all = std::collections::HashSet::new();
    for file in files {
        for folder in Path::new(&file).ancestors().skip(1) {
            all.insert(folder.to_string_lossy().into_owned());
        }
        all.insert(file);
    }
    all
}
