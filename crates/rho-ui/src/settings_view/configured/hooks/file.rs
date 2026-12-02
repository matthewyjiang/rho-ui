//! Edit file…: the user's hooks file as text, in a dialog over Settings,
//! written whole through its machine's rho (`rho/hooks/file/*`). It's the
//! way to fix a file that doesn't parse, which the per-hook dialogs can't
//! read. rho checks the text as a session would load it before it writes
//! it, and the dialog shows why it refused.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    dialog::{DialogEntrance, DialogFooter},
    input::{Textarea, TextareaState},
    v_flex, ActiveTheme as _, Disableable as _, WindowExt as _,
};
use gpui_kit::{
    div, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window,
};
use rho_ui_core::HooksFileRead;

use crate::{
    configured::{Configured, HookResult},
    machines::MachineId,
};

/// The dialog's width, in rems: a hook's `command` line without wrapping.
const WIDTH_REMS: f32 = 40.;

/// How many lines the text shows, at least and at most.
const ROWS: (usize, usize) = (8, 20);

/// What Edit file… opens on: the user's hooks file of `machine`.
#[derive(Clone)]
pub(super) struct Opens {
    pub(super) machine: MachineId,
    /// The machine, as a sentence names it.
    pub(super) place: String,
    /// The file's path, `~` for its home.
    pub(super) title: String,
    pub(super) configured: Entity<Configured>,
}

/// Where the dialog stands.
enum Phase {
    Reading,
    /// It couldn't be read, and why.
    Unread(SharedString),
    /// Read; why rho refused the last save, if it did.
    Editing(HooksFileRead, Option<SharedString>),
    Saving(HooksFileRead),
}

/// The dialog's content.
struct FileEditor {
    opens: Opens,
    text: Entity<TextareaState>,
    phase: Phase,
}

impl Opens {
    /// Opens the dialog, and reads the file into it.
    pub(super) fn open(&self, window: &mut Window, cx: &mut App) {
        let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(ROWS.0, ROWS.1));
        let view = cx.new(|_| FileEditor {
            opens: self.clone(),
            text: text.clone(),
            phase: Phase::Reading,
        });
        let read = self.configured.update(cx, |configured, cx| {
            configured.read_hooks_file(&self.machine, cx)
        });
        let reading = view.downgrade();
        window
            .spawn(cx, async move |cx| {
                let phase = match read {
                    None => Phase::Unread("The machine isn't connected.".into()),
                    Some(read) => match read.await {
                        Ok(Some(read)) => Phase::Editing(read, None),
                        Ok(None) => Phase::Unread("Rho there is too old to edit it.".into()),
                        Err(error) => Phase::Unread(error.to_string().into()),
                    },
                };
                let _ = reading.update_in(cx, |this, window, cx| {
                    if let Phase::Editing(read, _) = &phase {
                        let content = read.text.clone().unwrap_or_default();
                        this.text
                            .update(cx, |text, cx| text.set_value(content, window, cx));
                    }
                    this.phase = phase;
                    cx.notify();
                });
            })
            .detach();
        let title = self.title.clone();
        window.open_dialog(cx, move |dialog, window, _| {
            let content = view.clone();
            dialog
                .entrance(DialogEntrance::Fade)
                .title(title.clone())
                .w(window.rem_size() * WIDTH_REMS)
                .content(move |body, _, _| body.child(content.clone()))
        });
    }
}

impl FileEditor {
    fn save(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Phase::Editing(read, _) = &self.phase else {
            return;
        };
        let read = read.clone();
        let text = self.text.read(cx).value().to_string();
        let machine = self.opens.machine.clone();
        let task = self.opens.configured.update(cx, |configured, cx| {
            configured.save_hooks_file(&machine, &read, text, cx)
        });
        let Some(task) = task else {
            let said = "A change to a hook is on its way; save once it lands.";
            self.phase = Phase::Editing(read, Some(said.into()));
            cx.notify();
            return;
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
                    HookResult::Done => window.close_dialog(cx),
                    HookResult::Failed(why) => this.phase = Phase::Editing(read, Some(why)),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for FileEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let saving = matches!(self.phase, Phase::Saving(_));
        let editing = matches!(self.phase, Phase::Editing(..));
        let said = match &self.phase {
            Phase::Reading => Some(("Reading…".into(), false)),
            Phase::Unread(why) | Phase::Editing(_, Some(why)) => Some((why.clone(), true)),
            Phase::Editing(_, None) | Phase::Saving(_) => None,
        };
        let note = format!(
            "Rho on {} checks it as a session would load it before saving.",
            self.opens.place
        );
        let (cancel, save) = (cx.entity().downgrade(), cx.entity().downgrade());
        let footer = DialogFooter::new()
            .child(
                Button::new("hooks-file-cancel")
                    .outline()
                    .label("Cancel")
                    .disabled(saving)
                    .on_click(move |_, window, cx| {
                        let _ = cancel.update(cx, |_, cx| window.close_dialog(cx));
                    }),
            )
            .child(
                Button::new("hooks-file-save")
                    .primary()
                    .label("Save")
                    .loading(saving)
                    .disabled(!editing)
                    .on_click(move |_, window, cx| {
                        let _ = save.update(cx, |this, cx| this.save(window, cx));
                    }),
            );
        let said = said.map(|(text, bad)| {
            let alert = if bad {
                Alert::error("hooks-file-said-alert", text).title("Not saved")
            } else {
                Alert::info("hooks-file-said-alert", text)
            };
            // Kit's Alert doesn't register for tests; its wrapper does.
            div().id("hooks-file-said").test_support().child(alert)
        });
        v_flex()
            .id("hooks-file")
            .test_support()
            .gap_3()
            .child(
                div()
                    .id("hooks-file-text")
                    .test_support()
                    .child(Textarea::new(&self.text).disabled(!editing)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(note),
            )
            .children(said)
            .child(footer)
    }
}
