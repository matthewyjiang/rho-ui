//! A file of a machine's Rho as text, in a dialog over Settings, read and,
//! where the user may change it, written whole through that machine's
//! daemon, which checks the text before it writes it. MCP & hooks' Edit
//! file… opens the user's hooks file in one, Agents an agent's definition
//! file ([`super::agents`]), and Prompts the global instructions, each prompt
//! template, which asks for a name beside the text ([`Beside`]), and each
//! per-model prompt, which asks for its model.
//!
//! What the user typed stays until it is saved or they discard it: a save
//! that fails, for whatever reason, leaves it in the box and says why, and
//! closing the dialog over it asks first. A file that changed meanwhile is
//! read again to say what happened to it, and the dialog offers its new
//! text or to write over it.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::alert::AlertVariant;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::{DialogEntrance, DialogFooter, DialogId},
    h_flex,
    input::{InputEvent, InputState, Textarea, TextareaState},
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, AnyElement, App, AppContext as _, AsyncApp, Context, Entity, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, WeakEntity, Window,
};
use rho_ui_core::agent_settings::ConfigRevision;

use super::configured::form::alerted;
use crate::configured::Unsaved;
use crate::confirm::{open_dialog, Confirmation, Stakes};
use crate::design::space;

/// The dialog's width, in rems: a hook's `command` line, or an agent's
/// frontmatter line, without wrapping.
const WIDTH_REMS: f32 = 40.;

/// How many lines the text shows, at least and at most.
const ROWS: (usize, usize) = (8, 20);

/// Why nothing was read or sent.
const DISCONNECTED: &str = "The machine isn't connected.";

/// A file as read: its text, `None` when there is no file, and the
/// revision `R` a write over it sends back.
#[derive(Clone)]
pub(super) struct FileText<R = ConfigRevision> {
    pub(super) text: Option<String>,
    pub(super) revision: R,
}

/// Reads the file, or says why it can't be; `None` while its machine isn't
/// connected.
pub(super) type Read<R = ConfigRevision> =
    Rc<dyn Fn(&mut App) -> Option<Task<Result<FileText<R>, SharedString>>>>;

/// Why a [`Save`] sent nothing.
pub(super) enum Unsent {
    /// The machine isn't connected, so what became of an earlier save whose
    /// answer was lost is still unknown.
    Disconnected,
    Because(SharedString),
}

/// Writes the text over the file as read; `Err` says why nothing was sent.
pub(super) type Save<R = ConfigRevision> =
    Rc<dyn Fn(&FileText<R>, String, &mut App) -> Result<Task<Result<(), Unsaved>>, Unsent>>;

/// What a dialog asks for beside the text, which its [`Save`] sends too. That
/// [`Save`] also says whether a write it was refused had landed before.
pub(super) trait Beside<R> {
    /// Its text field, if it has one; Enter in it saves.
    fn field(&self) -> Option<&Entity<InputState>>;
    /// Where the dialog opens; `None` for the text box.
    fn focus(&self, cx: &App) -> Option<FocusHandle>;
    /// The box holds `file`'s text now, as the dialog opened or the user took
    /// the file's new version: whatever else of the file it shows is now
    /// `file`'s too.
    fn loaded(&self, file: &FileText<R>, window: &mut Window, cx: &mut App);
    /// Whether the dialog makes a new file, rather than edits one.
    fn adds(&self) -> bool;
    /// Whether the user changed it.
    fn edited(&self, cx: &App) -> bool;
    /// Whether [`Self::loaded`] would replace a change the user made.
    fn load_loses(&self, cx: &App) -> bool;
    /// Whether it and `text` can be sent; once asked, [`Self::draw`] says
    /// what is missing.
    fn ready(&self, text: &str, cx: &mut App) -> bool;
    /// The form, around the text box.
    fn draw(&self, text: TextBox<'_>, window: &mut Window, cx: &mut App) -> AnyElement;
}

/// The dialog's text box, as [`Beside::draw`] places it.
pub(super) struct TextBox<'a> {
    pub(super) area: AnyElement,
    /// What it holds.
    pub(super) text: &'a str,
    /// Whether the dialog takes no edits now, as while it saves.
    pub(super) busy: bool,
}

/// What a dialog opens on.
pub(super) struct FileDialog<R = ConfigRevision> {
    /// Its element IDs: `{ids}`, and `{ids}-text`, `-said`, `-cancel`,
    /// `-save`, `-load` and `-overwrite` for its parts.
    pub(super) ids: &'static str,
    /// The file's path, `~` for its home, or what the dialog does.
    pub(super) title: String,
    pub(super) read: Read<R>,
    /// Writes it, where the user may; `None` shows it read-only.
    pub(super) save: Option<Save<R>>,
    pub(super) beside: Option<Rc<dyn Beside<R>>>,
}

/// Why the last save failed.
enum Trouble {
    /// The daemon's reason, or why it wasn't asked.
    Said(SharedString),
    /// The file holds another text than the one edited.
    Changed,
    /// The file edited isn't there any more.
    Gone,
    /// The connection went before the daemon said whether it saved it.
    Unanswered,
}

/// Where the dialog stands.
enum Phase<R> {
    Reading,
    /// It couldn't be read, and why.
    Unread(SharedString),
    /// Read; why the last save failed, if it did.
    Editing(FileText<R>, Option<Trouble>),
    /// Saving, or reading it again.
    Busy(FileText<R>),
}

/// How a file ends its lines. The text box types `\n`, so it shows a file
/// whose lines all end in `\r\n` with `\n`, and a save puts the file's own
/// back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LineEnds {
    Lf,
    CrLf,
    /// Some of each, or a lone `\r`: shown and saved as they are.
    Mixed,
}

impl LineEnds {
    fn of(text: &str) -> Self {
        let returns = text.matches('\r').count();
        let pairs = text.matches("\r\n").count();
        if returns == 0 {
            Self::Lf
        } else if returns == pairs && pairs == text.matches('\n').count() {
            Self::CrLf
        } else {
            Self::Mixed
        }
    }

    /// `text`, a file's, as the box shows it.
    fn shown(self, text: &str) -> String {
        match self {
            Self::CrLf => text.replace("\r\n", "\n"),
            Self::Lf | Self::Mixed => text.to_owned(),
        }
    }

    /// `shown`, the box's text, as the file holds it.
    fn saved(self, shown: &str) -> String {
        match self {
            Self::Lf => shown.replace("\r\n", "\n"),
            Self::CrLf => shown.replace("\r\n", "\n").replace('\n', "\r\n"),
            Self::Mixed => shown.to_owned(),
        }
    }
}

/// The dialog's content.
struct FileEditor<R> {
    ids: &'static str,
    read: Read<R>,
    save: Option<Save<R>>,
    beside: Option<Rc<dyn Beside<R>>>,
    text: Entity<TextareaState>,
    /// The text box's text as the file was read into it.
    opened: SharedString,
    phase: Phase<R>,
    /// The dialog it is in, once open; closing it by this, a late answer
    /// closes no other.
    dialog: Option<DialogId>,
    /// Whether the dialog closed, so a late read doesn't take the keyboard.
    closed: bool,
    _enter: Option<Subscription>,
}

impl<R: Clone + PartialEq + 'static> FileDialog<R> {
    /// Opens the dialog, and reads the file into it.
    pub(super) fn open(self, window: &mut Window, cx: &mut App) {
        let Self {
            ids,
            title,
            read,
            save,
            beside,
        } = self;
        let title = if save.is_some() {
            title
        } else {
            format!("{title} · Read only")
        };
        let view = cx.new(|cx| {
            let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(ROWS.0, ROWS.1));
            let field = beside.as_ref().and_then(|beside| beside.field());
            let enter = field.map(|field| {
                cx.subscribe_in(
                    field,
                    window,
                    |this: &mut FileEditor<R>, _, event, window, cx| {
                        if let InputEvent::PressEnter { .. } = event {
                            this.save(window, cx);
                        }
                    },
                )
            });
            FileEditor {
                ids,
                read,
                save,
                beside,
                text,
                opened: SharedString::default(),
                phase: Phase::Reading,
                dialog: None,
                closed: false,
                _enter: enter,
            }
        });
        view.update(cx, |this, cx| this.start(window, cx));
        let opened = view.downgrade();
        let id = open_dialog(window, cx, move |dialog, window, cx| {
            let (content, closing, leaving) = (view.clone(), view.downgrade(), view.downgrade());
            // A save under way can't be cancelled: it closes the dialog
            // itself, or says why it failed there.
            let busy = matches!(view.read(cx).phase, Phase::Busy(_));
            dialog
                .keyboard(!busy)
                .overlay_closable(!busy)
                .close_button(!busy)
                .entrance(DialogEntrance::Fade)
                .title(title.clone())
                .w(window.rem_size() * WIDTH_REMS)
                // Escape, the × and a click outside; Cancel says it discards.
                .on_cancel(move |_, window, cx| {
                    leaving
                        .update(cx, |this, cx| this.may_close(window, cx))
                        .unwrap_or(true)
                })
                .on_close(move |_, _, cx| {
                    let _ = closing.update(cx, |this, _| this.closed = true);
                })
                .content(move |body, _, _| body.child(content.clone()))
        });
        let _ = opened.update(cx, |this, _| this.dialog = Some(id));
    }
}

impl<R: Clone + PartialEq + 'static> FileEditor<R> {
    /// Reads the file for the first time, then puts the keyboard where the
    /// user edits.
    fn start(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let read = (self.read)(cx);
        cx.spawn_in(window, async move |this, cx| {
            let read = answered(read).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let edits = this.beside.as_ref().is_some_and(|it| !it.adds());
                match read {
                    // Its row was drawn before the file went.
                    Ok(read) if edits && read.text.is_none() => {
                        let gone = "The file was deleted or renamed.";
                        this.phase = Phase::Unread(gone.into());
                    }
                    Ok(read) => {
                        this.show(read, window, cx);
                        if this.save.is_some() && !this.closed {
                            let beside = this.beside.as_ref().and_then(|it| it.focus(cx));
                            let focus = beside.unwrap_or_else(|| this.text.focus_handle(cx));
                            focus.focus(window, cx);
                        }
                    }
                    Err(why) => this.phase = Phase::Unread(why),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts `read` in the box, to edit from there.
    fn show(&mut self, read: FileText<R>, window: &mut Window, cx: &mut Context<'_, Self>) {
        let text = read.text.as_deref().unwrap_or_default();
        let shown = LineEnds::of(text).shown(text);
        self.text
            .update(cx, |text, cx| text.set_value(shown, window, cx));
        self.opened = self.text.read(cx).value();
        if let Some(beside) = &self.beside {
            beside.loaded(&read, window, cx);
        }
        self.phase = Phase::Editing(read, None);
    }

    /// The file as the text was read from it.
    fn base(&self) -> Option<&FileText<R>> {
        match &self.phase {
            Phase::Editing(base, _) | Phase::Busy(base) => Some(base),
            Phase::Reading | Phase::Unread(_) => None,
        }
    }

    fn text_edited(&self, cx: &App) -> bool {
        self.text.read(cx).value() != self.opened
    }

    fn beside_edited(&self, cx: &App) -> bool {
        self.beside.as_ref().is_some_and(|it| it.edited(cx))
    }

    /// Whether the dialog may close now: with edits not saved it asks
    /// first, and closes once the user discards them. While it saves it may
    /// not, as the save may fail.
    fn may_close(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        if matches!(self.phase, Phase::Busy(_)) {
            return false;
        }
        let edited = matches!(self.phase, Phase::Editing(..))
            && (self.text_edited(cx) || self.beside_edited(cx));
        if edited {
            self.ask_to_discard(window, cx, Self::close);
        }
        !edited
    }

    /// Whether the last save the daemon got may have landed.
    fn unanswered(&self) -> bool {
        matches!(self.phase, Phase::Editing(_, Some(Trouble::Unanswered)))
    }

    /// Asks before the user's edits are lost; `then` runs once they agree.
    fn ask_to_discard(
        &self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
        then: fn(&mut Self, &mut Window, &mut Context<'_, Self>),
    ) {
        let view = cx.entity().downgrade();
        Confirmation {
            icon: Lucide::Trash,
            stakes: Stakes::Loss,
            title: "Discard changes?".into(),
            consequence: if self.unanswered() {
                "Your edits to this file may not have been saved.".into()
            } else {
                "Your edits to this file haven't been saved.".into()
            },
            confirm: "Discard".into(),
        }
        .ask(window, cx, move |window, cx| {
            let _ = view.update(cx, |this, cx| then(this, window, cx));
        });
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.closed = true;
        if let Some(dialog) = self.dialog {
            window.close_dialog_by_id(dialog, cx);
        }
    }

    /// Whether there is nothing to write: no file, and no text for one.
    fn nothing_to_save(&self, cx: &App) -> bool {
        self.beside.is_none()
            && self.base().is_some_and(|base| base.text.is_none())
            && self.text.read(cx).value().is_empty()
    }

    /// Writes the text over the file it was read from.
    fn save(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Phase::Editing(base, _) = &self.phase else {
            return;
        };
        let base = base.clone();
        self.write(base, window, cx);
    }

    /// Writes the text over the file as `over` found it. Unless it lands,
    /// the text stays, with why.
    fn write(&mut self, over: FileText<R>, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (Some(save), Some(base)) = (self.save.clone(), self.base().cloned()) else {
            return;
        };
        let shown = self.text.read(cx).value();
        let ready = self
            .beside
            .as_ref()
            .is_none_or(|beside| beside.ready(&shown, cx));
        if !ready || self.nothing_to_save(cx) {
            self.phase = Phase::Editing(base, None);
            cx.notify();
            return;
        }
        let ends = over.text.as_deref().or(base.text.as_deref());
        let text = ends.map_or(LineEnds::Lf, LineEnds::of).saved(&shown);
        let task = match save(&over, text.clone(), cx) {
            Ok(task) => task,
            Err(unsent) => {
                let trouble = match unsent {
                    Unsent::Disconnected if self.unanswered() => Trouble::Unanswered,
                    Unsent::Disconnected => Trouble::Said(DISCONNECTED.into()),
                    Unsent::Because(why) => Trouble::Said(why),
                };
                self.phase = Phase::Editing(base, Some(trouble));
                cx.notify();
                return;
            }
        };
        self.phase = Phase::Busy(base);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let saved = match task.await {
                Ok(()) => Ok(()),
                Err(Unsaved::Refused(why)) => Err(Trouble::Said(why)),
                Err(Unsaved::Unanswered) => Err(Trouble::Unanswered),
                Err(Unsaved::Changed) => {
                    let now = read_again(&this, cx).await;
                    this.read_with(cx, |this, _| this.landed(now, &over, &text))
                        .unwrap_or(Err(Trouble::Changed))
                }
            };
            let _ = this.update_in(cx, |this, window, cx| match saved {
                Ok(()) => this.close(window, cx),
                Err(trouble) => this.edit_again(trouble, cx),
            });
        })
        .detach();
    }

    /// Whether the file, as `now` reads it, holds `text` after all, though
    /// the daemon refused to write it over `over`: as when the answer to an
    /// earlier save was lost with its connection. If not, what became of it.
    fn landed(
        &self,
        now: Result<FileText<R>, SharedString>,
        over: &FileText<R>,
        text: &str,
    ) -> Result<(), Trouble> {
        let now = now.map_err(Trouble::Said)?;
        // With more than text to save, only its `Save` can tell.
        if now.text.as_deref() == Some(text) && self.beside.is_none() {
            Ok(())
        } else if now.revision == over.revision {
            let busy = "Another Rho is changing the file. Save again in a moment.";
            Err(Trouble::Said(busy.into()))
        } else if now.text.is_none() {
            Err(Trouble::Gone)
        } else {
            Err(Trouble::Changed)
        }
    }

    /// Back to editing the text as it is, with why it wasn't saved.
    fn edit_again(&mut self, trouble: Trouble, cx: &mut Context<'_, Self>) {
        if let Some(base) = self.base().cloned() {
            self.phase = Phase::Editing(base, Some(trouble));
        }
        cx.notify();
    }

    /// Puts the file's new version in place of the user's, asking first when
    /// that loses their edits.
    fn load_new(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let beside_lost = self.beside.as_ref().is_some_and(|it| it.load_loses(cx));
        if self.text_edited(cx) || beside_lost {
            self.ask_to_discard(window, cx, Self::load);
        } else {
            self.load(window, cx);
        }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.reread(window, cx, |this, now, window, cx| {
            if now.text.is_some() {
                this.show(now, window, cx);
                cx.notify();
            } else {
                this.edit_again(Trouble::Gone, cx);
            }
        });
    }

    /// Writes the user's text over the file as it is now.
    fn overwrite(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let gone = matches!(self.phase, Phase::Editing(_, Some(Trouble::Gone)));
        self.reread(window, cx, move |this, now, window, cx| {
            // The user agreed to make the file anew, not to replace one.
            if gone && now.text.is_some() {
                this.edit_again(Trouble::Changed, cx);
            } else {
                this.write(now, window, cx);
            }
        });
    }

    /// Reads the file again, and hands it to `then`; when it can't be read,
    /// says why over the user's text.
    fn reread(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
        then: impl FnOnce(&mut Self, FileText<R>, &mut Window, &mut Context<'_, Self>) + 'static,
    ) {
        let Phase::Editing(base, _) = &self.phase else {
            return;
        };
        self.phase = Phase::Busy(base.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let now = read_again(&this, cx).await;
            let _ = this.update_in(cx, |this, window, cx| match now {
                Ok(now) => then(this, now, window, cx),
                Err(why) => this.edit_again(Trouble::Said(why), cx),
            });
        })
        .detach();
    }

    fn id(&self, part: &str) -> SharedString {
        SharedString::from(format!("{}{part}", self.ids))
    }

    /// What the dialog says under the text: that it reads it, why it
    /// couldn't, or why the last save failed and what to do about it.
    fn said(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let id = self.id("-said");
        let (title, why) = match &self.phase {
            Phase::Reading => {
                let reading = alerted(id, AlertVariant::Info, None, "Reading…");
                return Some(reading.into_any_element());
            }
            Phase::Unread(why) => ("Not read", why),
            Phase::Editing(_, Some(Trouble::Said(why))) => ("Not saved", why),
            Phase::Editing(_, Some(Trouble::Unanswered)) => {
                let title = Some("This may not have saved");
                let why = "The connection dropped first. Save again once it's back.";
                let unsure = alerted(id, AlertVariant::Warning, title, why);
                return Some(unsure.into_any_element());
            }
            Phase::Editing(_, Some(Trouble::Changed)) => return Some(self.changed(cx)),
            Phase::Editing(_, Some(Trouble::Gone)) => return Some(self.gone(cx)),
            Phase::Editing(_, None) | Phase::Busy(_) => return None,
        };
        Some(alerted(id, AlertVariant::Error, Some(title), why.clone()).into_any_element())
    }

    fn changed(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let load = Button::new(self.id("-load"))
            .outline()
            .small()
            .label("Load new version")
            .on_click(cx.listener(|this, _, window, cx| this.load_new(window, cx)));
        let overwrite = self.overwriter("Overwrite", cx);
        self.conflict(
            "The file changed after you opened it.",
            vec![load, overwrite],
            cx,
        )
    }

    fn gone(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let anew = self.overwriter("Save as new file", cx);
        self.conflict(
            "The file was deleted or renamed after you opened it.",
            vec![anew],
            cx,
        )
    }

    fn overwriter(&self, label: &'static str, cx: &mut Context<'_, Self>) -> Button {
        Button::new(self.id("-overwrite"))
            .outline()
            .small()
            .label(label)
            .on_click(cx.listener(|this, _, window, cx| this.overwrite(window, cx)))
    }

    /// A box saying `text` with the ways out. Kit's Alert takes no buttons,
    /// so this draws one as it looks.
    fn conflict(&self, text: &'static str, ways: Vec<Button>, cx: &App) -> AnyElement {
        let theme = cx.theme();
        h_flex()
            .id(self.id("-said"))
            .test_support()
            .aria_label(format!("Not saved: {text}"))
            .w_full()
            .items_start()
            .gap(space::SIBLING)
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.danger.opacity(0.35))
            .bg(theme.danger.opacity(0.08))
            .text_sm()
            .text_color(theme.danger)
            .child(
                div()
                    .pt(space::PART)
                    .child(Icon::new(IconName::CircleX).small()),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(space::PART)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Not saved"))
                    .child(text)
                    .child(
                        h_flex()
                            .flex_wrap()
                            .pt(space::PART)
                            .gap(space::SIBLING)
                            .children(ways),
                    ),
            )
            .into_any_element()
    }
}

/// What `read` found, or why it couldn't.
async fn answered<R: 'static>(
    read: Option<Task<Result<FileText<R>, SharedString>>>,
) -> Result<FileText<R>, SharedString> {
    match read {
        Some(read) => read.await,
        None => Err(DISCONNECTED.into()),
    }
}

/// The file `editor` edits, as it is now.
async fn read_again<R: Clone + PartialEq + 'static>(
    editor: &WeakEntity<FileEditor<R>>,
    cx: &mut AsyncApp,
) -> Result<FileText<R>, SharedString> {
    let read = editor
        .update(cx, |this, cx| (this.read)(cx))
        .unwrap_or(None);
    answered(read).await
}

impl<R: Clone + PartialEq + 'static> Render for FileEditor<R> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let editable = self.save.is_some();
        let busy = matches!(self.phase, Phase::Busy(_));
        let editing = matches!(self.phase, Phase::Editing(..));
        // A file shown read-only closes as any dialog does.
        let footer = editable.then(|| {
            DialogFooter::new()
                .child(
                    Button::new(self.id("-cancel"))
                        .outline()
                        .label("Cancel")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                )
                .child(
                    Button::new(self.id("-save"))
                        .primary()
                        .label("Save")
                        .loading(busy)
                        .disabled(!editing || self.nothing_to_save(cx))
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                )
        });
        let area = div()
            .id(self.id("-text"))
            .test_support()
            .child(
                Textarea::new(&self.text)
                    .disabled(!editing)
                    .readonly(!editable),
            )
            .into_any_element();
        let body = match &self.beside {
            Some(beside) => {
                let text = self.text.read(cx).value();
                let text = TextBox {
                    area,
                    text: &text,
                    busy: !editing,
                };
                beside.draw(text, window, cx)
            }
            None => area,
        };
        v_flex()
            .id(self.id(""))
            .test_support()
            .gap_3()
            .child(body)
            .children(self.said(cx))
            .children(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::LineEnds;

    /// A file saved without an edit keeps its bytes, whatever ends its
    /// lines, and a line added in the box ends as the file's others do.
    #[test]
    fn a_save_keeps_the_files_line_ends() {
        let cases = [
            ("one\n\ttwo", "one\n\ttwo\nmore"),
            ("one\r\n\ttwo\r\n", "one\r\n\ttwo\r\n\r\nmore"),
            ("one\r\ntwo\nthree\r", "one\r\ntwo\nthree\r\nmore"),
            ("\u{feff}one", "\u{feff}one\nmore"),
            ("", "\nmore"),
        ];
        for (file, added) in cases {
            let ends = LineEnds::of(file);
            let shown = ends.shown(file);
            assert_eq!(ends.saved(&shown), file, "unedited");
            assert_eq!(ends.saved(&format!("{shown}\nmore")), added, "{file:?}");
        }
        assert_eq!(LineEnds::Lf.saved("pasted\r\ntext"), "pasted\ntext");
    }
}
