//! The dialog that adds a machine's bot, which then lives in Rho alone: its
//! name and its face.

use gpui_kit::base::{Radio, RadioGroup};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::{DialogEntrance, DialogFooter, DialogId},
    form::field,
    input::{Input, InputEvent, InputState},
    v_flex, ActiveTheme as _, Disableable as _, WindowExt as _,
};
use gpui_kit::{
    rems, App, AppContext as _, Axis, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};
use rho_ui_core::BotFace;

use crate::{
    bot::Bots,
    bot_face::{self, face, FACES},
    confirm::open_dialog,
    design::space,
    machines::MachineId,
    pull_requests::not_connected,
    settings_view::{configured::form::lined, prompts::form},
};

/// The dialog's width, in rems.
const WIDTH_REMS: f32 = 28.;

/// The dialog's content.
struct AddForm {
    bots: Entity<Bots>,
    machine: MachineId,
    name: Entity<InputState>,
    face: BotFace,
    /// Why it wasn't added.
    problem: Option<String>,
    /// Whether Rho was asked, with no answer yet.
    adding: bool,
    dialog: Option<DialogId>,
    _enter: Subscription,
}

/// Asks for the name and the face of a new bot of `machine`.
pub(super) fn open(bots: &Entity<Bots>, machine: &MachineId, window: &mut Window, cx: &mut App) {
    let name = cx.new(|cx| InputState::new(window, cx));
    let view = cx.new(|cx| AddForm {
        bots: bots.clone(),
        machine: machine.clone(),
        name: name.clone(),
        face: BotFace::default(),
        problem: None,
        adding: false,
        dialog: None,
        _enter: cx.subscribe_in(&name, window, |this: &mut AddForm, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.add(window, cx);
            }
        }),
    });
    let content = view.clone();
    let id = open_dialog(window, cx, move |dialog, window, _| {
        dialog
            .entrance(DialogEntrance::Fade)
            .title("Add bot")
            .w(window.rem_size() * WIDTH_REMS)
            .child(content.clone())
    });
    view.update(cx, |this, _| this.dialog = Some(id));
    name.focus_handle(cx).focus(window, cx);
}

impl AddForm {
    /// Adds the bot, and closes once Rho has it.
    fn add(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.adding {
            return;
        }
        cx.notify();
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.problem = Some("Name it.".to_owned());
            return;
        }
        let Some(daemon) = self.bots.read(cx).daemon(&self.machine) else {
            self.problem = Some(not_connected(&self.machine).to_string());
            return;
        };
        self.problem = None;
        self.adding = true;
        let face = self.face;
        cx.spawn_in(window, async move |this, cx| {
            let answer = daemon.add_bot(name, face).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.adding = false;
                match answer {
                    Ok(()) => this.close(window, cx),
                    Err(error) => this.problem = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn close(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(dialog) = self.dialog {
            window.close_dialog_by_id(dialog, cx);
        }
    }

    /// The faces, one of which is picked: one Tab stop, as any radio group.
    fn faces(&self, cx: &Context<'_, Self>) -> impl IntoElement {
        let theme = cx.theme();
        let faces = FACES.into_iter().enumerate().map(|(ix, (of, name))| {
            let picked = of == self.face;
            let this = cx.entity();
            Radio::new(SharedString::from(format!("bot-face-{name}")))
                .checked(picked)
                .set_position(ix + 1, FACES.len())
                .accessibility_label(name)
                .disabled(self.adding)
                .flex()
                .items_center()
                .justify_center()
                .size(rems(2.5))
                .rounded(theme.radius)
                .border_2()
                .border_color(if picked { theme.ring } else { theme.border })
                .hover(|radio| radio.bg(theme.sidebar_accent))
                .focus_visible(|radio| radio.bg(theme.sidebar_accent))
                .child(face(of, bot_face::BESIDE))
                .on_change(move |_, _, _, cx| {
                    this.update(cx, |this, cx| {
                        this.face = of;
                        cx.notify();
                    });
                })
        });
        RadioGroup::new("bot-faces")
            .axis(Axis::Horizontal)
            .aria_label("Face")
            .flex()
            .flex_wrap()
            .gap(space::SIBLING)
            .children(faces)
    }
}

impl Render for AddForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let name = field().label("Name").child(
            Input::new(&self.name)
                .id("bot-name")
                .aria_label("Name")
                .disabled(self.adding),
        );
        let name = lined(name, self.problem.clone(), "bot-name-line");
        let face = field().label("Face").child(self.faces(cx));
        v_flex()
            .gap_3()
            .child(form(window).child(name).child(face))
            .child(
                DialogFooter::new()
                    .child(
                        Button::new("bot-add-cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        Button::new("bot-add-ok")
                            .primary()
                            .label("Add")
                            .loading(self.adding)
                            .disabled(self.adding)
                            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                    ),
            )
    }
}
