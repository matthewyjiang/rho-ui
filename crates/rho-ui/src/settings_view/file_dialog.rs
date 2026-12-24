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
//! A save whose answer was lost with its connection may have landed. The
//! dialog remembers what it sent, and once the machine is back it reads the
//! file to find out ([`FileEditor::settled`]).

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
    div, AnyElement, App, AppContext as _, AsyncWindowContext, Context, Entity, FocusHandle,
    Focusable as _, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window,
};
use rho_ui_core::agent_settings::ConfigRevision;

use super::{
    configured::form::alerted,
    exit::{self, Exit, Leaves, Loss},
};
use crate::configured::{Configured, Unsaved};
use crate::design::space;
use crate::failure;
use crate::typed::{textarea, waits_while, OnRestart, Waits};

/// The dialog's width, in rems: a hook's `command` line, or an agent's
/// frontmatter line, without wrapping.
const WIDTH_REMS: f32 = 40.;

/// How many lines the text shows, at least and at most.
const ROWS: (usize, usize) = (8, 20);

/// Why nothing was read or sent.
pub(super) const DISCONNECTED: &str = "The machine isn't connected.";

/// A file as read: its text, `None` when there is no file, and the
/// revision `R` a write over it sends back.
#[derive(Clone)]
pub(super) struct FileText<R = ConfigRevision> {
    pub(super) text: Option<String>,
    pub(super) revision: R,
}

/// A read of the file on its way: what it holds, or why it can't be read.
type Reading<R> = Task<Result<FileText<R>, SharedString>>;

/// Reads the file; `None` while its machine isn't connected.
pub(super) type Read<R = ConfigRevision> = Rc<dyn Fn(&mut App) -> Option<Reading<R>>>;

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

/// Why the last save failed.
enum Trouble {
    /// The daemon's reason, or why it wasn't asked.
    Said(SharedString),
    /// The file holds another text than the one edited.
    Changed,
    /// The file edited isn't there any more.
    Gone,
    /// The connection went before the daemon said whether it saved it:
    /// [`FileEditor::lost`], until the file says. With why it can't, once
    /// the user asked to save again.
    Unanswered(Option<SharedString>),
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

/// What a file says of a save sent to it.
enum Became {
    Landed,
    /// The file is as it was before.
    Untouched,
    Changed,
    Gone,
}

impl<R: PartialEq> Sent<R> {
    fn became(&self, now: &FileText<R>) -> Became {
        if now.text.as_ref() == Some(&self.text) && (self.target.holds)(&now.revision) {
            Became::Landed
        } else if now.revision == self.over.revision {
            Became::Untouched
        } else if now.text.is_none() {
            Became::Gone
        } else {
            Became::Changed
        }
    }
}

/// What follows once a save whose answer was lost is settled.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    /// The user goes on editing.
    Wait,
    /// The user asked to save what they have now.
    Save,
}

/// Where the dialog stands.
enum Phase<R> {
    Reading,
    /// It couldn't be read, and why.
    Unread(SharedString),
    /// Read; why the last save failed, if it did.
    Editing(FileText<R>, Option<Trouble>),
    /// Reading it again, to act on that. Nothing is sent before it's in, so
    /// a way out drops the read, back to why the last save failed.
    Rereading(
        FileText<R>,
        Trouble,
        #[expect(dead_code, reason = "held for its drop, which ends the read")] Task<()>,
    ),
    Saving(FileText<R>),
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
    /// The last save whose answer was lost, until the file shows that it
    /// landed: one read too early may still land.
    lost: Option<Sent<R>>,
    /// The read that finds out about it while the user goes on editing.
    checking: Option<Task<()>>,
    /// Whether the machine's connection changed during that read.
    check_again: bool,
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
            let back = configured.map(|configured| {
                cx.observe_in(
                    &configured,
                    window,
                    |this: &mut FileEditor<R>, _, window, cx| {
                        this.check(window, cx);
                    },
                )
            });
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
                is_new: beside.as_ref().is_some_and(|beside| beside.adds()),
                ids,
                read,
                save,
                beside,
                text,
                opened: SharedString::default(),
                phase: Phase::Reading,
                lost: None,
                checking: None,
                check_again: false,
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
        matches!(self.phase, Phase::Saving(_))
    }

    fn unsaved(&self, cx: &App) -> Option<Loss> {
        // Even as it was before a save that may have landed, the text isn't
        // known to be the file's.
        let unsaved = self.is_edited(cx) || self.unanswered();
        (self.base().is_some() && unsaved).then(|| self.edits())
    }

    fn stop(&mut self) {
        self.phase = match std::mem::replace(&mut self.phase, Phase::Reading) {
            Phase::Rereading(base, trouble, _) => Phase::Editing(base, Some(trouble)),
            phase => phase,
        };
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
                        if this.save.is_some() && !this.exit.is_closed() {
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

    /// The file as the text was read from it, or as the user agreed to
    /// replace it since: what the next save goes over.
    fn base(&self) -> Option<&FileText<R>> {
        match &self.phase {
            Phase::Editing(base, _) | Phase::Rereading(base, ..) | Phase::Saving(base) => {
                Some(base)
            }
            Phase::Reading | Phase::Unread(_) => None,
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

    /// Whether the last save the daemon got may have landed.
    fn unanswered(&self) -> bool {
        matches!(
            self.phase,
            Phase::Editing(_, Some(Trouble::Unanswered(_)))
                | Phase::Rereading(_, Trouble::Unanswered(_), _)
        )
    }

    /// The user's edits, as a question before they are lost says it.
    fn edits(&self) -> Loss {
        Loss {
            title: "Discard changes?",
            consequence: if self.unanswered() {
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

    /// Writes the text over the file it was read from, once it is known
    /// what became of a save whose answer was lost.
    fn save(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Phase::Editing(base, trouble) = &self.phase else {
            return;
        };
        let base = base.clone();
        if !matches!(trouble, Some(Trouble::Unanswered(_))) {
            self.write(base, window, cx);
            return;
        }
        let read = self.lost.as_ref().and_then(|lost| (lost.target.read)(cx));
        let Some(read) = read else {
            let away = Trouble::Unanswered(Some(DISCONNECTED.into()));
            self.edit_again(away, window, cx);
            return;
        };
        self.checking = None;
        self.reread(Some(read), window, cx, |this, now, window, cx| {
            this.settled(now, Then::Save, window, cx);
        });
    }

    /// Reads the file, if the machine is back, to find out what became of a
    /// save whose answer was lost, while the user goes on editing.
    fn check(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !matches!(self.phase, Phase::Editing(_, Some(Trouble::Unanswered(_)))) {
            return;
        }
        if self.checking.is_some() {
            self.check_again = true;
            return;
        }
        let read = self.lost.as_ref().and_then(|lost| (lost.target.read)(cx));
        let Some(read) = read else {
            return;
        };
        self.check_again = false;
        self.checking = Some(cx.spawn_in(window, async move |this, cx| {
            let now = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.checking = None;
                let why = match now {
                    Ok(now) => {
                        this.settled(Ok(now), Then::Wait, window, cx);
                        return;
                    }
                    Err(why) => why,
                };
                if this.check_again {
                    this.check(window, cx);
                } else if let Phase::Editing(_, Some(Trouble::Unanswered(Some(said)))) =
                    &mut this.phase
                {
                    // What a Save said of it may no longer be why.
                    *said = why;
                    cx.notify();
                }
            });
        }));
    }

    /// The file is as `now` reads it, which says what became of the save
    /// whose answer was lost; one that can't be read says nothing.
    fn settled(
        &mut self,
        now: Result<FileText<R>, SharedString>,
        then: Then,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let (Some(lost), Some(base)) = (self.lost.take(), self.base().cloned()) else {
            return;
        };
        let now = match now {
            Ok(now) => now,
            Err(why) => {
                self.lost = Some(lost);
                self.edit_again(Trouble::Unanswered(Some(why)), window, cx);
                return;
            }
        };
        match lost.became(&now) {
            Became::Landed => self.landed(now, lost, then, window, cx),
            Became::Untouched => {
                self.lost = Some(lost);
                let dropped = "The connection dropped before Rho wrote it. Save again.";
                self.edit_again(Trouble::Said(dropped.into()), window, cx);
                if then == Then::Save {
                    self.write(base, window, cx);
                }
            }
            Became::Changed => self.conflicts(&lost, Trouble::Changed, window, cx),
            Became::Gone => self.conflicts(&lost, Trouble::Gone, window, cx),
        }
    }

    /// The file `sent` was for isn't as it was: the ways on from there are
    /// about that one, which may not be where the dialog read its own.
    fn conflicts(
        &mut self,
        sent: &Sent<R>,
        trouble: Trouble,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.read = Rc::clone(&sent.target.read);
        self.edit_again(trouble, window, cx);
    }

    /// `sent` landed, as `now` shows. Without a change since, all is saved;
    /// else the user goes on from there.
    fn landed(
        &mut self,
        now: FileText<R>,
        sent: Sent<R>,
        then: Then,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.read = sent.target.read;
        self.opened = sent.shown;
        self.is_new = false;
        if let Some(beside) = &self.beside {
            beside.saved(&now, window, cx);
        }
        self.phase = Phase::Editing(now.clone(), None);
        if !self.is_edited(cx) {
            exit::close(self, window, cx);
        } else if then == Then::Save && self.another(&now, cx).is_none() {
            self.write(now, window, cx);
        } else {
            exit::take_back(self, window, cx);
        }
        cx.notify();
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
            self.phase = Phase::Editing(base, None);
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
                exit::take_back(self, window, cx);
                self.phase = Phase::Editing(base, Some(Trouble::Said(why)));
                cx.notify();
                return;
            }
        };
        let sent = Sent {
            over,
            text,
            shown,
            target,
        };
        self.phase = Phase::Saving(base);
        cx.notify();
        // Kit drops the dialog's content once it closes; the save still
        // answers to it.
        let view = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            let refused = match task.await {
                Ok(()) => {
                    let _ = view.update_in(cx, exit::close);
                    return;
                }
                Err(Unsaved::Unanswered) => {
                    let _ = view.update_in(cx, |this, window, cx| {
                        // The question before it closed said as much.
                        if this.exit.is_closed() {
                            return;
                        }
                        this.lost = Some(sent);
                        this.edit_again(Trouble::Unanswered(None), window, cx);
                        this.check(window, cx);
                    });
                    return;
                }
                Err(refused) => refused,
            };
            Self::refused(&view, &sent, refused, cx).await;
        })
        .detach();
    }

    /// Whether the dialog closed before its save was `refused`: then a
    /// notice says so, and nothing more is sent.
    fn left(&self, refused: &Unsaved, window: &mut Window, cx: &mut App) -> bool {
        if self.exit.is_closed() {
            let why = match refused {
                Unsaved::Refused(why) => why.clone(),
                Unsaved::Changed | Unsaved::Unanswered => {
                    "It changed after you opened it, or another Rho is changing it.".into()
                }
            };
            failure::tell("Couldn't save the file", why, window, cx);
        }
        self.exit.is_closed()
    }

    /// Finds out why `sent` was refused, and says so.
    async fn refused(
        view: &Entity<Self>,
        sent: &Sent<R>,
        refused: Unsaved,
        cx: &mut AsyncWindowContext,
    ) {
        // Perhaps since an earlier save, whose answer was lost, landed
        // only now.
        let read = view.update_in(cx, |this, window, cx| {
            if this.left(&refused, window, cx) {
                return Err(());
            }
            let lost = this.lost.as_ref();
            Ok(lost.and_then(|lost| (lost.target.read)(cx)))
        });
        let Ok(Ok(read)) = read else {
            return;
        };
        if let Some(read) = read {
            let now = read.await;
            let went_on = view.update_in(cx, |this, window, cx| {
                if this.left(&refused, window, cx) {
                    return true;
                }
                let Ok(now) = now else {
                    return false;
                };
                let Some(lost) = this.lost.take() else {
                    return false;
                };
                if !matches!(lost.became(&now), Became::Landed) {
                    this.lost = Some(lost);
                    return false;
                }
                this.landed(now, lost, Then::Save, window, cx);
                true
            });
            if went_on.unwrap_or(true) {
                return;
            }
        }
        let now = match &refused {
            Unsaved::Refused(why) => Err(why.clone()),
            Unsaved::Changed | Unsaved::Unanswered => {
                match view.update_in(cx, |_, _, cx| (sent.target.read)(cx)) {
                    Ok(read) => answered(read).await,
                    Err(_) => return,
                }
            }
        };
        let _ = view.update_in(cx, |this, window, cx| {
            if this.left(&refused, window, cx) {
                return;
            }
            let trouble = match now.map(|now| sent.became(&now)) {
                // It holds the text all the same, whoever wrote it.
                Ok(Became::Landed) => return exit::close(this, window, cx),
                Ok(Became::Untouched) => {
                    let busy = "Another Rho is changing the file. Save again in a moment.";
                    Trouble::Said(busy.into())
                }
                Ok(Became::Gone) => return this.conflicts(sent, Trouble::Gone, window, cx),
                Ok(Became::Changed) => return this.conflicts(sent, Trouble::Changed, window, cx),
                Err(why) => Trouble::Said(why),
            };
            this.edit_again(trouble, window, cx);
        });
    }

    /// Back to editing the text as it is, with why it wasn't saved.
    fn edit_again(&mut self, trouble: Trouble, window: &mut Window, cx: &mut Context<'_, Self>) {
        exit::take_back(self, window, cx);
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
            let edits = self.edits();
            exit::ask(self, edits, window, cx, Self::load);
        } else {
            self.load(window, cx);
        }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let read = (self.read)(cx);
        self.reread(read, window, cx, |this, now, window, cx| match now {
            Ok(now) if now.text.is_some() => {
                this.is_new = false;
                this.lost = None;
                this.show(now, window, cx);
                cx.notify();
            }
            Ok(_) => this.edit_again(Trouble::Gone, window, cx),
            Err(why) => this.edit_again(Trouble::Said(why), window, cx),
        });
    }

    /// Writes the user's text over the file as it is now.
    fn overwrite(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let gone = matches!(self.phase, Phase::Editing(_, Some(Trouble::Gone)));
        let read = (self.read)(cx);
        self.reread(read, window, cx, move |this, now, window, cx| match now {
            // The user agreed to make the file anew, not to replace one.
            Ok(now) if gone && now.text.is_some() => {
                this.edit_again(Trouble::Changed, window, cx);
            }
            Ok(now) => match this.another(&now, cx) {
                // Someone's own by now, which a save can't rename.
                Some(Another { saved, adds, .. }) => {
                    let kept = format!("The file is {saved} now, so {adds} can't replace it.");
                    this.edit_again(Trouble::Said(kept.into()), window, cx);
                }
                None => this.write(now, window, cx),
            },
            Err(why) => this.edit_again(Trouble::Said(why), window, cx),
        });
    }

    /// Hands what `read`, of the file again, finds to `then`.
    fn reread(
        &mut self,
        read: Option<Reading<R>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
        then: impl FnOnce(
                &mut Self,
                Result<FileText<R>, SharedString>,
                &mut Window,
                &mut Context<'_, Self>,
            ) + 'static,
    ) {
        self.phase = match std::mem::replace(&mut self.phase, Phase::Reading) {
            Phase::Editing(base, Some(trouble)) => {
                let task = cx.spawn_in(window, async move |this, cx| {
                    let now = answered(read).await;
                    let _ = this.update_in(cx, |this, window, cx| then(this, now, window, cx));
                });
                Phase::Rereading(base, trouble, task)
            }
            phase => phase,
        };
        cx.notify();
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
            Phase::Editing(_, Some(Trouble::Unanswered(why))) => {
                let title = Some("This may not have saved");
                let dropped = || "The connection dropped first.".into();
                let why = why.clone().unwrap_or_else(dropped);
                let unsure = alerted(id, AlertVariant::Warning, title, why);
                return Some(unsure.into_any_element());
            }
            Phase::Editing(_, Some(Trouble::Changed)) => return Some(self.changed(cx)),
            Phase::Editing(_, Some(Trouble::Gone)) => return Some(self.gone(cx)),
            Phase::Editing(base, None) => {
                let another = self.another(base, cx)?;
                let title = format!("Already saved as {}", another.saved);
                let why = format!("Save adds {} beside it.", another.adds);
                let beside = alerted(id, AlertVariant::Warning, Some(&title), why);
                return Some(beside.into_any_element());
            }
            Phase::Rereading(..) | Phase::Saving(_) => return None,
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

/// What `read` found, or why it couldn't.
async fn answered<R: 'static>(read: Option<Reading<R>>) -> Result<FileText<R>, SharedString> {
    match read {
        Some(read) => read.await,
        None => Err(DISCONNECTED.into()),
    }
}

impl<R: Clone + PartialEq + 'static> Render for FileEditor<R> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let editable = self.save.is_some();
        let busy = matches!(self.phase, Phase::Rereading(..) | Phase::Saving(_));
        let editing = matches!(self.phase, Phase::Editing(..));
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
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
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
