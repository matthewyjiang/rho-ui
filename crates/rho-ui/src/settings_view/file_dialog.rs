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
//!
//! A save whose answer was lost with its connection may have landed: once
//! the machine is back, the file says so ([`super::settle`]).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::alert::AlertVariant;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    h_flex,
    input::{InputEvent, InputState, TextareaState},
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window,
};
use rho_ui_core::{agent_settings::ConfigRevision, Became};

use super::{
    configured::form::alerted,
    exit::{self, Exit, Leaves, Loss},
    settle::{self, Reading, Saves, Settles, Trouble},
};
use crate::configured::{Configured, Unsaved};
use crate::design::space;
use crate::line_ends::LineEnds;
use crate::typed::{textarea, waits_while, OnRestart, Waits};

/// The dialog's width, in rems: a hook's `command` line, or an agent's
/// frontmatter line, without wrapping.
const WIDTH_REMS: f32 = 40.;

/// How many lines the text shows, at least and at most.
const ROWS: (usize, usize) = (8, 20);

/// A file as read: its text, `None` when there is no file, and the
/// revision `R` a write over it sends back.
#[derive(Clone)]
pub(super) struct FileText<R = ConfigRevision> {
    pub(super) text: Option<String>,
    pub(super) revision: R,
}

/// Reads the file; `None` while its machine isn't connected.
pub(super) type Read<R = ConfigRevision> = Rc<dyn Fn(&mut App) -> Option<Reading<FileText<R>>>>;

/// Writes the text over the file as read; `Err` says why nothing was sent.
pub(super) type Save<R = ConfigRevision> =
    Rc<dyn Fn(&FileText<R>, String, &mut App) -> Result<Task<Result<(), Unsaved>>, SharedString>>;

/// Where a save puts the file, when not just where the dialog read it.
pub(super) struct Target<R> {
    /// Reads it there if the save landed, else as it is where the dialog had
    /// it.
    pub(super) read: Read<R>,
    /// Whether the file read, whose text is the one sent, also says the rest
    /// of what was sent.
    pub(super) holds: Rc<dyn Fn(&R) -> bool>,
}

/// Another file that a save would add beside the one the dialog has.
pub(super) struct Another<R> {
    /// What the one it has is saved as.
    pub(super) saved: String,
    /// What a save adds.
    pub(super) adds: String,
    /// The revision of a file that isn't there yet.
    pub(super) absent: R,
}

/// What a dialog asks for beside the text, which its [`Save`] sends too.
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
    /// Where a save of `text` over `over` puts the file; `None` for where
    /// the dialog read it, with nothing sent but the text.
    fn target(&self, over: &FileText<R>, text: &str, cx: &App) -> Option<Target<R>>;
    /// `file` holds what the user saved, though they may have changed more
    /// since: they edit that file from now on.
    fn saved(&self, file: &FileText<R>, window: &mut Window, cx: &mut App);
    /// The file a save of `text` would add beside `over`, for one that can't
    /// be renamed.
    fn another(&self, _over: &FileText<R>, _text: &str, _: &App) -> Option<Another<R>> {
        None
    }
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
    /// Writes it, where the user may, through the machines' daemons that
    /// `Configured` has; `None` shows it read-only.
    pub(super) save: Option<(Entity<Configured>, Save<R>)>,
    pub(super) beside: Option<Rc<dyn Beside<R>>>,
}

/// What happened to the file edited.
enum Conflict {
    /// It holds another text than the one edited.
    Changed,
    /// It isn't there any more.
    Gone,
}

/// A save as it was sent.
struct Sent<R> {
    /// The file it was to replace.
    over: FileText<R>,
    /// The file's text.
    text: String,
    /// The text box's.
    shown: SharedString,
    target: Target<R>,
}

impl<R: PartialEq> Sent<R> {
    fn became(&self, now: FileText<R>) -> Became<FileText<R>, Conflict> {
        if now.text.as_ref() == Some(&self.text) && (self.target.holds)(&now.revision) {
            Became::Landed(now)
        } else if now.revision == self.over.revision {
            Became::Untouched
        } else if now.text.is_none() {
            Became::Conflict(Conflict::Gone)
        } else {
            Became::Conflict(Conflict::Changed)
        }
    }
}

/// The file the dialog is about.
enum Opened<R> {
    Reading,
    /// It couldn't be read, and why.
    Unread(SharedString),
    /// As the text was read from it, or as the user agreed to replace it
    /// since: what the next save goes over.
    Read(FileText<R>),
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
    file: Opened<R>,
    saves: Saves<Sent<R>, Conflict>,
    /// Whether there was no file yet when the dialog opened, nor since.
    is_new: bool,
    exit: Exit,
    waits: Waits,
    _follows: Vec<Subscription>,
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
        let (configured, save) = save.unzip();
        let view = cx.new(|cx| {
            let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(ROWS.0, ROWS.1));
            let field = beside.as_ref().and_then(|beside| beside.field());
            let back = configured.map(|configured| settle::follow(&configured, window, cx));
            let enter = field.map(|field| {
                cx.subscribe_in(
                    field,
                    window,
                    |this: &mut FileEditor<R>, _, event, window, cx| {
                        if let InputEvent::PressEnter { .. } = event {
                            settle::save(this, window, cx);
                        }
                    },
                )
            });
            FileEditor {
                is_new: beside.as_ref().is_some_and(|beside| beside.adds()),
                ids,
                read,
                save,
                beside,
                text,
                opened: SharedString::default(),
                file: Opened::Reading,
                saves: Saves::default(),
                exit: Exit::default(),
                waits: waits_while(cx, FileEditor::holds_restart),
                _follows: back.into_iter().chain(enter).collect(),
            }
        });
        view.update(cx, |this, cx| this.start(window, cx));
        exit::open(view, window, cx, move |dialog, window, _| {
            dialog
                .title(title.clone())
                .w(window.rem_size() * WIDTH_REMS)
        });
    }
}

impl<R: Clone + PartialEq + 'static> Leaves for FileEditor<R> {
    fn exit(&mut self) -> &mut Exit {
        &mut self.exit
    }

    fn is_saving(&self) -> bool {
        self.saves.is_saving()
    }

    fn unsaved(&self, cx: &App) -> Option<Loss> {
        // Even as it was before a save that may have landed, the text isn't
        // known to be the file's.
        let unsaved = self.is_edited(cx) || self.saves.is_unanswered();
        (self.base().is_some() && unsaved).then(|| self.edits())
    }

    fn stop(&mut self) {
        self.saves.stop();
    }
}

impl<R: Clone + PartialEq + 'static> Settles for FileEditor<R> {
    type Sent = Sent<R>;
    type Now = FileText<R>;
    type Base = FileText<R>;
    type Conflict = Conflict;

    const NOUN: &'static str = "file";

    /// The question before it closed said that it may still be saved.
    const TELLS_LOST: bool = false;

    fn saves(&mut self) -> &mut Saves<Sent<R>, Conflict> {
        &mut self.saves
    }

    fn look(&self, sent: &Sent<R>, cx: &mut App) -> Option<Reading<FileText<R>>> {
        (sent.target.read)(cx)
    }

    fn became(&self, sent: &Sent<R>, now: FileText<R>) -> Became<FileText<R>, Conflict> {
        sent.became(now)
    }

    fn go_on_from(
        &mut self,
        now: FileText<R>,
        sent: Sent<R>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        self.read = sent.target.read;
        self.opened = sent.shown;
        self.is_new = false;
        if let Some(beside) = &self.beside {
            beside.saved(&now, window, cx);
        }
        self.file = Opened::Read(now);
        self.is_edited(cx)
    }

    fn asks_first(&self, cx: &App) -> bool {
        self.base()
            .is_some_and(|base| self.another(base, cx).is_some())
    }

    /// The ways on from there are about the file `sent` was for, which may
    /// not be where the dialog read its own.
    fn conflicts(&mut self, sent: &Sent<R>) {
        self.read = Rc::clone(&sent.target.read);
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(base) = self.base().cloned() {
            self.write(base, window, cx);
        }
    }
}

impl<R: Clone + PartialEq + 'static> FileEditor<R> {
    /// Reads the file for the first time, then puts the keyboard where the
    /// user edits.
    fn start(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let read = (self.read)(cx);
        cx.spawn_in(window, async move |this, cx| {
            let read = settle::answered(read).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let edits = this.beside.as_ref().is_some_and(|it| !it.adds());
                match read {
                    // Its row was drawn before the file went.
                    Ok(read) if edits && read.text.is_none() => {
                        let gone = "The file was deleted or renamed.";
                        this.file = Opened::Unread(gone.into());
                    }
                    Ok(read) => {
                        this.show(read, window, cx);
                        if this.save.is_some() && !this.exit.is_closed() {
                            let beside = this.beside.as_ref().and_then(|it| it.focus(cx));
                            let focus = beside.unwrap_or_else(|| this.text.focus_handle(cx));
                            focus.focus(window, cx);
                        }
                    }
                    Err(why) => this.file = Opened::Unread(why),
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
        self.file = Opened::Read(read);
        self.saves.forget();
    }

    /// What the next save goes over, once the file is read.
    fn base(&self) -> Option<&FileText<R>> {
        match &self.file {
            Opened::Read(base) => Some(base),
            Opened::Reading | Opened::Unread(_) => None,
        }
    }

    fn text_edited(&self, cx: &App) -> bool {
        self.text.read(cx).value() != self.opened
    }

    fn beside_edited(&self, cx: &App) -> bool {
        self.beside.as_ref().is_some_and(|it| it.edited(cx))
    }

    fn is_edited(&self, cx: &App) -> bool {
        self.text_edited(cx) || self.beside_edited(cx)
    }

    /// Whether a restart would lose what leaving asks about: a save on its
    /// way too, as its answer may bring the text back to the user. One who
    /// left already agreed to that.
    fn holds_restart(&self, cx: &App) -> bool {
        !self.exit.is_closed() && (self.is_saving() || self.unsaved(cx).is_some())
    }

    /// The user's edits, as a question before they are lost says it.
    fn edits(&self) -> Loss {
        Loss {
            title: "Discard changes?",
            consequence: if self.saves.is_unanswered() {
                "Your edits to this file may not have been saved."
            } else {
                "Your edits to this file haven't been saved."
            },
            confirm: "Discard",
        }
    }

    /// The file a save now would add beside the one the dialog has.
    fn another(&self, over: &FileText<R>, cx: &App) -> Option<Another<R>> {
        let text = self.text.read(cx).value();
        self.beside.as_ref()?.another(over, &text, cx)
    }

    /// Whether there is nothing to write: no file, and no text for one.
    fn nothing_to_save(&self, cx: &App) -> bool {
        self.beside.is_none()
            && self.base().is_some_and(|base| base.text.is_none())
            && self.text.read(cx).value().is_empty()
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
            exit::take_back(self, window, cx);
            self.saves.clear();
            cx.notify();
            return;
        }
        // Whether this lands or not, the user goes on from the version they
        // agreed to replace. A file made anew keeps the old one's text here,
        // to end its lines as that did.
        let base = FileText {
            text: over.text.clone().or(base.text),
            revision: over.revision.clone(),
        };
        let over = match self.another(&over, cx) {
            Some(another) => FileText {
                text: None,
                revision: another.absent,
            },
            None => over,
        };
        let ends = over.text.as_deref().or(base.text.as_deref());
        let text = ends.map_or(LineEnds::Lf, LineEnds::of).saved(&shown);
        let target = self
            .beside
            .as_ref()
            .and_then(|beside| beside.target(&over, &shown, cx))
            .unwrap_or_else(|| Target {
                read: Rc::clone(&self.read),
                holds: Rc::new(|_| true),
            });
        let task = match save(&over, text.clone(), cx) {
            Ok(task) => task,
            Err(why) => {
                self.file = Opened::Read(base);
                settle::say(self, Trouble::Refused(why), window, cx);
                return;
            }
        };
        let sent = Sent {
            over,
            text,
            shown,
            target,
        };
        self.file = Opened::Read(base);
        settle::sent(self, task, sent, window, cx, |this, (), _, window, cx| {
            exit::close(this, window, cx);
        });
    }

    /// Puts the file's new version in place of the user's, asking first when
    /// that loses their edits.
    fn load_new(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let beside_lost = self.beside.as_ref().is_some_and(|it| it.load_loses(cx));
        if self.text_edited(cx) || beside_lost {
            let edits = self.edits();
            exit::ask(self, edits, window, cx, Self::load);
        } else {
            self.load(window, cx);
        }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let read = (self.read)(cx);
        settle::reread(self, read, window, cx, |this, now, window, cx| match now {
            Ok(now) if now.text.is_some() => {
                this.is_new = false;
                this.show(now, window, cx);
                cx.notify();
            }
            Ok(_) => settle::say(this, Trouble::Conflict(Conflict::Gone), window, cx),
            Err(why) => settle::say(this, Trouble::Refused(why), window, cx),
        });
    }

    /// Writes the user's text over the file as it is now.
    fn overwrite(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let gone = matches!(
            self.saves.trouble(),
            Some(Trouble::Conflict(Conflict::Gone))
        );
        let read = (self.read)(cx);
        settle::reread(
            self,
            read,
            window,
            cx,
            move |this, now, window, cx| match now {
                // The user agreed to make the file anew, not to replace one.
                Ok(now) if gone && now.text.is_some() => {
                    settle::say(this, Trouble::Conflict(Conflict::Changed), window, cx);
                }
                Ok(now) => match this.another(&now, cx) {
                    // Someone's own by now, which a save can't rename.
                    Some(Another { saved, adds, .. }) => {
                        let kept = format!("The file is {saved} now, so {adds} can't replace it.");
                        settle::say(this, Trouble::Refused(kept.into()), window, cx);
                    }
                    None => this.write(now, window, cx),
                },
                Err(why) => settle::say(this, Trouble::Refused(why), window, cx),
            },
        );
    }

    fn id(&self, part: &str) -> SharedString {
        SharedString::from(format!("{}{part}", self.ids))
    }

    /// What the dialog says under the text: that it reads it, why it
    /// couldn't, or why the last save failed and what to do about it.
    fn said(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let id = self.id("-said");
        let failed = |title, why: &SharedString| {
            alerted(id.clone(), AlertVariant::Error, Some(title), why.clone()).into_any_element()
        };
        let base = match &self.file {
            Opened::Reading => {
                let reading = alerted(id, AlertVariant::Info, None, "Reading…");
                return Some(reading.into_any_element());
            }
            Opened::Unread(why) => return Some(failed("Not read", why)),
            Opened::Read(_) if self.saves.is_busy() => return None,
            Opened::Read(base) => base,
        };
        Some(match self.saves.trouble() {
            Some(Trouble::Refused(why)) => failed("Not saved", why),
            Some(Trouble::Keys(title, why)) => failed(title, why),
            Some(Trouble::Unanswered(why)) => settle::unanswered(id, why.as_ref()),
            Some(Trouble::Conflict(Conflict::Changed)) => self.changed(cx),
            Some(Trouble::Conflict(Conflict::Gone)) => self.gone(cx),
            None => {
                let another = self.another(base, cx)?;
                let title = format!("Already saved as {}", another.saved);
                let why = format!("Save adds {} beside it.", another.adds);
                alerted(id, AlertVariant::Warning, Some(&title), why).into_any_element()
            }
        })
    }

    fn changed(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let load = Button::new(self.id("-load"))
            .outline()
            .small()
            .label("Load new version")
            .on_click(cx.listener(|this, _, window, cx| this.load_new(window, cx)));
        let overwrite = self.overwriter("Overwrite", cx);
        let text = if self.is_new {
            "There is another file in its place now."
        } else {
            "The file changed after you opened it."
        };
        self.conflict(text, vec![load, overwrite], cx)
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

impl<R: Clone + PartialEq + 'static> Render for FileEditor<R> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let editable = self.save.is_some();
        let busy = self.saves.is_busy();
        let editing = self.base().is_some() && !busy;
        // A file shown read-only closes as any dialog does.
        let footer = editable.then(|| {
            DialogFooter::new()
                .child(
                    Button::new(self.id("-cancel"))
                        .outline()
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, window, cx| {
                            exit::cancel(this, window, cx);
                        })),
                )
                .child(
                    Button::new(self.id("-save"))
                        .primary()
                        .label("Save")
                        .loading(busy)
                        .disabled(!editing || self.nothing_to_save(cx))
                        .on_click(cx.listener(|this, _, window, cx| {
                            settle::save(this, window, cx);
                        })),
                )
        });
        let area = div()
            .id(self.id("-text"))
            .test_support()
            .child(
                textarea(&self.text, OnRestart::Waits(&self.waits))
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
