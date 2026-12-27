//! The dialog that adds a machine's bot, which then lives in Rho alone: its
//! name and its face. The same asks for another name.

use gpui_kit::base::{Radio, RadioGroup, TestSupportExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::{DialogEntrance, DialogFooter, DialogId},
    form::field,
    h_flex,
    input::{Input, InputEvent, InputState},
    setting::RenderOptions,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Axis, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};
use rho_ui_core::BotFace;

use crate::{
    bot::{BotKey, Bots},
    bot_face::{self, face, FACES},
    confirm::open_dialog,
    design::space,
    machines::{MachineId, Machines},
    pull_requests::not_connected,
    settings_view::{configured::form::lined, prompts::form, MachineDropdown},
};

/// The dialog's width, in rems.
const WIDTH_REMS: f32 = 28.;

/// What the dialog asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    /// A new bot.
    Add,
    /// Another name for the one there is.
    Rename,
}

impl Asks {
    fn verb(self) -> &'static str {
        match self {
            Self::Add => "Add",
            Self::Rename => "Rename",
        }
    }
}

/// The machines to choose from.
struct Among {
    machines: Entity<Machines>,
    can: Vec<MachineId>,
}

/// The dialog's content.
struct AddForm {
    asks: Asks,
    bots: Entity<Bots>,
    key: BotKey,
    revision: std::rc::Weak<()>,
    /// Where a new one can be kept, with several machines.
    among: Option<Among>,
    name: Entity<InputState>,
    face: BotFace,
    /// Why it wasn't done.
    problem: Option<String>,
    /// Whether Rho was asked, with no answer yet.
    asking: bool,
    dialog: Option<DialogId>,
    _enter: Subscription,
}

/// Asks for the name and the face of a new bot, and which of the `machines`
/// that `can` keep one does: at first this one, if it can.
pub(super) fn open(
    bots: &Entity<Bots>,
    machines: &Entity<Machines>,
    can: &[MachineId],
    window: &mut Window,
    cx: &mut App,
) {
    let here = can.iter().find(|machine| machine.is_local());
    let Some(machine) = here.or(can.first()) else {
        return;
    };
    let among = machines.read(cx).several().then(|| Among {
        machines: machines.clone(),
        can: can.to_vec(),
    });
    ask(
        Asks::Add,
        bots,
        &BotKey {
            machine: machine.clone(),
            id: None,
        },
        among,
        window,
        cx,
    );
}

/// Asks for another name for `machine`'s bot.
pub(crate) fn rename(bots: &Entity<Bots>, machine: &BotKey, window: &mut Window, cx: &mut App) {
    ask(Asks::Rename, bots, machine, None, window, cx);
}

fn ask(
    asks: Asks,
    bots: &Entity<Bots>,
    machine: &BotKey,
    among: Option<Among>,
    window: &mut Window,
    cx: &mut App,
) {
    let bot = bots.read(cx).bot(machine).filter(|_| asks == Asks::Rename);
    let now = bot.map_or_default(|bot| bot.name.clone());
    let name = cx.new(|cx| InputState::new(window, cx).default_value(now));
    let view = cx.new(|cx| AddForm {
        asks,
        bots: bots.clone(),
        key: machine.clone(),
        revision: bots.read(cx).revision(machine),
        among,
        name: name.clone(),
        face: BotFace::default(),
        problem: None,
        asking: false,
        dialog: None,
        _enter: cx.subscribe_in(&name, window, |this: &mut AddForm, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(window, cx);
            }
        }),
    });
    let content = view.clone();
    let id = open_dialog(window, cx, move |dialog, window, _| {
        dialog
            .entrance(DialogEntrance::Fade)
            .title(format!("{} bot", asks.verb()))
            .w(window.rem_size() * WIDTH_REMS)
            .child(content.clone())
    });
    view.update(cx, |this, _| this.dialog = Some(id));
    name.update(cx, |name, cx| {
        name.select_all(window, cx);
        name.focus(window, cx);
    });
}

impl AddForm {
    /// Asks Rho, and closes once it is done.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.asking {
            return;
        }
        cx.notify();
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.problem = Some("Name it.".to_owned());
            return;
        }
        let bots = self.bots.read(cx);
        let machine = &self.key.machine;
        let Some(daemon) = bots.daemon(machine) else {
            self.problem = Some(not_connected(machine).to_string());
            return;
        };
        let client = bots.client(&self.key);
        if self.asks == Asks::Rename && (client.is_none() || self.revision.upgrade().is_none()) {
            self.problem = Some("This bot is no longer available.".to_owned());
            return;
        }
        self.problem = None;
        self.asking = true;
        let face = self.face;
        let rename = client.filter(|_| self.asks == Asks::Rename);
        cx.spawn_in(window, async move |this, cx| {
            let answer = match rename {
                None => daemon.add_bot(name, face).await,
                Some(client) => client.rename_bot(name).await,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.asking = false;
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

    /// The machine that keeps it, to choose where several can.
    fn on_machine(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let among = self.among.as_ref()?;
        let machines = among.machines.read(cx);
        if among.can.len() == 1 {
            let tag = h_flex()
                .id("bot-machine")
                .test_support()
                .aria_label(machines.label(&self.key.machine))
                .gap(space::SIBLING)
                .child(Icon::new(machines.icon(&self.key.machine)).small())
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(machines.label(&self.key.machine)),
                );
            return Some(tag.into_any_element());
        }
        let this = cx.entity();
        let dropdown = MachineDropdown::new("Machine", machines, &self.key.machine, {
            move |machine, _, cx| {
                this.update(cx, |this, cx| {
                    this.key.machine = machine;
                    this.problem = None;
                    cx.notify();
                });
            }
        });
        let options = RenderOptions::new().with_disabled(self.asking);
        let button = dropdown.among(&among.can).button(&options);
        // The menu opens at the end of what holds it: the button alone.
        Some(h_flex().child(button).into_any_element())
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
                .disabled(self.asking)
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
                .disabled(self.asking),
        );
        let name = lined(name, self.problem.clone(), "bot-name-line");
        let machine = self.on_machine(cx);
        let machine = machine.map(|machine| field().label("Machine").child(machine));
        let face = (self.asks == Asks::Add).then(|| field().label("Face").child(self.faces(cx)));
        v_flex()
            .gap_3()
            .child(form(window).child(name).children(face).children(machine))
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
                            .label(self.asks.verb())
                            .loading(self.asking)
                            .disabled(self.asking)
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
    }
}
