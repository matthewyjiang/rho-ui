//! A file of a machine's Rho as text, in a dialog over Settings, read and,
//! where the user may change it, written whole through that machine's
//! daemon, which checks the text before it writes it; the dialog shows why
//! it refused. Closing it over unsaved edits asks first. MCP & hooks' Edit
//! file… opens the user's hooks file in one, and Agents opens an agent's
//! definition file in one ([`super::agents`]).

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::alert::AlertVariant;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::{DialogEntrance, DialogFooter},
    input::{Textarea, TextareaState},
    v_flex, Disableable as _, WindowExt as _,
};
use gpui_kit::{
    div, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Task, Window,
};
use rho_ui_core::agent_settings::ConfigRevision;

use super::configured::form::alerted;
use crate::configured::Outcome;
use crate::confirm::{Confirmation, Stakes};

/// The dialog's width, in rems: a hook's `command` line, or an agent's
/// frontmatter line, without wrapping.
const WIDTH_REMS: f32 = 40.;

/// How many lines the text shows, at least and at most.
const ROWS: (usize, usize) = (8, 20);

/// A file as read: its text, and the revision a write sends back.
#[derive(Clone)]
pub(super) struct FileText {
    pub(super) text: String,
    pub(super) revision: ConfigRevision,
}

/// Writes `text` over the file as read; `Err` says why nothing was sent.
pub(super) type Save =
    Rc<dyn Fn(&FileText, String, &mut App) -> Result<Task<Outcome>, SharedString>>;

/// What a dialog opens on.
pub(super) struct FileDialog {
    /// Its element IDs: `{ids}`, and `{ids}-text`, `-said`, `-cancel` and
    /// `-save` for its parts.
    pub(super) ids: &'static str,
    /// The file's path, `~` for its home.
    pub(super) title: String,
    /// The file's read, under way; `None` while its machine isn't
    /// connected. An error is why it can't be read, for the dialog.
    pub(super) read: Option<Task<Result<FileText, SharedString>>>,
    /// Writes it, where the user may; `None` shows it read-only.
    pub(super) save: Option<Save>,
}

/// Where the dialog stands.
enum Phase {
    Reading,
    /// It couldn't be read, and why.
    Unread(SharedString),
    /// Read; why the last save failed, if it did.
    Editing(FileText, Option<SharedString>),
    Saving(FileText),
}

/// The dialog's content.
struct FileEditor {
    ids: &'static str,
    save: Option<Save>,
    text: Entity<TextareaState>,
    /// The text box's text as the file was read into it.
    opened: SharedString,
    phase: Phase,
    /// Whether the dialog closed, so a late answer doesn't close another.
    closed: bool,
}

impl FileDialog {
    /// Opens the dialog, and reads the file into it.
    pub(super) fn open(self, window: &mut Window, cx: &mut App) {
        let Self {
            ids,
            title,
            read,
            save,
        } = self;
        let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(ROWS.0, ROWS.1));
        let view = cx.new(|_| FileEditor {
            ids,
            save,
            text: text.clone(),
            opened: SharedString::default(),
            phase: Phase::Reading,
            closed: false,
        });
        let reading = view.downgrade();
        window
            .spawn(cx, async move |cx| {
                let phase = match read {
                    None => Phase::Unread("The machine isn't connected.".into()),
                    Some(read) => match read.await {
                        Ok(read) => Phase::Editing(read, None),
                        Err(why) => Phase::Unread(why),
                    },
                };
                let _ = reading.update_in(cx, |this, window, cx| {
                    if let Phase::Editing(read, _) = &phase {
                        let content = read.text.clone();
                        this.text
                            .update(cx, |text, cx| text.set_value(content, window, cx));
                        this.opened = this.text.read(cx).value();
                    }
                    this.phase = phase;
                    cx.notify();
                });
            })
            .detach();
        crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
            let (content, closing, leaving) = (view.clone(), view.downgrade(), view.downgrade());
            // A save under way can't be cancelled: it closes the dialog
            // itself, or says why it failed there.
            let saving = matches!(view.read(cx).phase, Phase::Saving(_));
            dialog
                .keyboard(!saving)
                .overlay_closable(!saving)
                .close_button(!saving)
                .entrance(DialogEntrance::Fade)
                .title(if view.read(cx).save.is_some() {
                    title.clone()
                } else {
                    format!("{title} · Read only")
                })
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
    }
}

impl FileEditor {
    /// Whether the dialog may close now: with edits not saved it asks
    /// first, and closes once the user discards them.
    fn may_close(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let edited =
            matches!(self.phase, Phase::Editing(..)) && self.text.read(cx).value() != self.opened;
        if edited {
            let view = cx.entity().downgrade();
            Confirmation {
                icon: Lucide::Trash,
                stakes: Stakes::Loss,
                title: "Discard changes?".into(),
                consequence: "Your edits to this file haven't been saved.".into(),
                confirm: "Discard".into(),
            }
            .ask(window, cx, move |window, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.close(window, cx);
                });
            });
        }
        !edited
    }

    /// Closes the dialog, which is the one on top.
    fn close(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.closed = true;
        window.close_dialog(cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (Some(save), Phase::Editing(read, _)) = (&self.save, &self.phase) else {
            return;
        };
        let read = read.clone();
        let text = self.text.read(cx).value().to_string();
        let task = match save(&read, text, cx) {
            Ok(task) => task,
            Err(why) => {
                self.phase = Phase::Editing(read, Some(why));
                cx.notify();
                return;
            }
        };
        self.phase = Phase::Saving(read);
        cx.notify();
        let view = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |this, window, cx| {
                let Phase::Saving(read) = std::mem::replace(&mut this.phase, Phase::Reading) else {
                    return;
                };
                match result {
                    Outcome::Done(_) if this.closed => {}
                    Outcome::Done(_) => {
                        this.close(window, cx);
                    }
                    Outcome::Failed(why) => this.phase = Phase::Editing(read, Some(why)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn id(&self, part: &str) -> SharedString {
        SharedString::from(format!("{}{part}", self.ids))
    }
}

impl Render for FileEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let editable = self.save.is_some();
        let saving = matches!(self.phase, Phase::Saving(_));
        let editing = matches!(self.phase, Phase::Editing(..));
        let said = match &self.phase {
            Phase::Reading => Some(("Reading…".into(), None)),
            Phase::Unread(why) => Some((why.clone(), Some("Not read"))),
            Phase::Editing(_, Some(why)) => Some((why.clone(), Some("Not saved"))),
            Phase::Editing(_, None) | Phase::Saving(_) => None,
        };
        // A file shown read-only closes as any dialog does.
        let footer = editable.then(|| {
            let (cancel, save) = (cx.entity().downgrade(), cx.entity().downgrade());
            DialogFooter::new()
                .child(
                    Button::new(self.id("-cancel"))
                        .outline()
                        .label("Cancel")
                        .disabled(saving)
                        .on_click(move |_, window, cx| {
                            let _ = cancel.update(cx, |this, cx| {
                                this.close(window, cx);
                            });
                        }),
                )
                .child(
                    Button::new(self.id("-save"))
                        .primary()
                        .label("Save")
                        .loading(saving)
                        .disabled(!editing)
                        .on_click(move |_, window, cx| {
                            let _ = save.update(cx, |this, cx| this.save(window, cx));
                        }),
                )
        });
        let said = said.map(|(text, failed)| match failed {
            Some(title) => alerted(self.id("-said"), AlertVariant::Error, Some(title), text),
            None => alerted(self.id("-said"), AlertVariant::Info, None, text),
        });
        v_flex()
            .id(self.id(""))
            .test_support()
            .gap_3()
            .child(
                div().id(self.id("-text")).test_support().child(
                    Textarea::new(&self.text)
                        .disabled(!editing)
                        .readonly(!editable),
                ),
            )
            .children(said)
            .children(footer)
    }
}
