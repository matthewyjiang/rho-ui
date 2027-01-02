//! Add or edit a bot. Older machines offer six faces on Add and only Rename.

use gpui_kit::base::{Radio, RadioGroup, TestSupportExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    dialog::{DialogEntrance, DialogFooter, DialogId},
    form::{field, v_form},
    h_flex,
    input::{Input, InputEvent, InputState},
    notification::Notification,
    setting::RenderOptions,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Axis, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use rho_ui_core::{BotClient, BotFace, BotPicture, Daemon, DiscordPicture};

use super::look::Editor;
use crate::{
    bot::{BotKey, Bots},
    bot_face::{self, face, FACES},
    confirm::{open_dialog, titled, titled_holding},
    design::{scrolls, space},
    machines::{MachineId, Machines},
    pull_requests::not_connected,
    settings_view::{configured::form::lined, prompts::form, MachineDropdown},
    window_fit::Room,
};

/// The dialog's width, in rems.
const WIDTH_REMS: f32 = 49.;

/// What the dialog asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    /// A new bot.
    Add,
    /// Another name for the one there is.
    Rename,
    Edit,
}

impl Asks {
    fn verb(self) -> &'static str {
        match self {
            Self::Add => "Add",
            Self::Rename => "Rename",
            Self::Edit => "Save",
        }
    }
}

/// The machines to choose from.
struct Among {
    machines: Entity<Machines>,
    can: Vec<MachineId>,
}

struct Save {
    name: String,
    look: Option<rho_ui_core::BotLook>,
    on_discord: bool,
}

/// The dialog's content.
struct AddForm {
    asks: Asks,
    bots: Entity<Bots>,
    key: BotKey,
    original_look: Option<rho_ui_core::BotLook>,
    initial: rho_ui_mascot::Look,
    /// The Discord account shown when the person gave consent.
    application: Option<String>,
    /// None until a first look edit or an explicit choice.
    update_picture: Option<bool>,
    revision: std::rc::Weak<()>,
    /// Where a new one can be kept, with several machines.
    among: Option<Among>,
    name: Entity<InputState>,
    original_name: String,
    face: BotFace,
    editor: Entity<Editor>,
    looks: bool,
    scroll: ScrollHandle,
    _look: Subscription,
    /// Why it wasn't done.
    problem: Option<String>,
    /// Whether Rho was asked, with no answer yet.
    asking: bool,
    dialog: Option<DialogId>,
    _enter: Subscription,
}

/// Asks for the name and the face of a new bot, and which of the `machines`
/// that `can` keep one does. The preferred machine comes first.
pub(super) fn open(
    bots: &Entity<Bots>,
    machines: &Entity<Machines>,
    can: &[MachineId],
    window: &mut Window,
    cx: &mut App,
) {
    let Some(machine) = can.first() else {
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

/// Edit the named bot, falling back to Rename on older machines.
pub(crate) fn edit(bots: &Entity<Bots>, machine: &BotKey, window: &mut Window, cx: &mut App) {
    let asks = if bots.read(cx).can_edit_look(machine) {
        Asks::Edit
    } else {
        Asks::Rename
    };
    ask(asks, bots, machine, None, window, cx);
}

fn ask(
    asks: Asks,
    bots: &Entity<Bots>,
    machine: &BotKey,
    among: Option<Among>,
    window: &mut Window,
    cx: &mut App,
) {
    let bot = match asks {
        Asks::Add => None,
        Asks::Edit | Asks::Rename => {
            let Some(bot) = bots.read(cx).bot(machine) else {
                return;
            };
            Some(bot.clone())
        }
    };
    let looks = bots.read(cx).can_edit_look(machine);
    let editor = cx.new(|cx| Editor::new(bot.as_ref(), window, cx));
    let now = bot.as_ref().map_or_default(|bot| bot.name.clone());
    let name = cx.new(|cx| InputState::new(window, cx).default_value(now.clone()));
    let view = cx.new(|cx| AddForm {
        asks,
        bots: bots.clone(),
        key: machine.clone(),
        initial: editor.read(cx).value(),
        application: bot
            .as_ref()
            .and_then(|bot| bot.discord.as_ref())
            .filter(|_| {
                looks
                    && bots
                        .read(cx)
                        .daemon(&machine.machine)
                        .is_some_and(|daemon| daemon.info().bot_discord_picture())
            })
            .map(|discord| discord.application.clone()),
        update_picture: None,
        face: bot.as_ref().map_or_default(|bot| bot.face),
        original_look: bot.and_then(|bot| bot.look),
        revision: bots.read(cx).revision(machine),
        among,
        name: name.clone(),
        original_name: now,
        looks,
        scroll: ScrollHandle::new(),
        _look: cx.observe(&editor, |this: &mut AddForm, editor, cx| {
            if editor.read(cx).value() != this.initial {
                this.update_picture.get_or_insert(true);
            }
            cx.notify();
        }),
        editor,
        problem: None,
        asking: false,
        dialog: None,
        _enter: cx.subscribe_in(&name, window, |this: &mut AddForm, _, event, window, cx| {
            cx.notify();
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(window, cx);
            }
        }),
    });
    let content = view.clone();
    let id = open_dialog(window, cx, move |dialog, window, cx| {
        let looks = content.read(cx).looks;
        let title = match asks {
            Asks::Add => "Add bot",
            Asks::Rename => "Rename bot",
            Asks::Edit => "Edit bot",
        };
        let dialog = dialog
            .entrance(DialogEntrance::Fade)
            .w(window.rem_size() * if looks { WIDTH_REMS } else { 28. });
        if looks {
            let content = content.clone();
            titled_holding(dialog, title, move || content.clone())
        } else {
            titled(dialog, title, content.clone())
        }
    });
    view.update(cx, |this, _| this.dialog = Some(id));
    name.update(cx, |name, cx| {
        name.select_all(window, cx);
        name.focus(window, cx);
    });
}

impl AddForm {
    fn picture_checkbox(&self, cx: &Context<'_, Self>) -> Option<Checkbox> {
        self.application.as_ref().map(|_| {
            let chosen = self.editor.read(cx).value();
            let allowed = self.can_send(chosen);
            Checkbox::new("bot-discord-picture")
                .label("Update Discord picture")
                .checked(allowed && self.update_picture.unwrap_or(chosen != self.initial))
                .disabled(self.asking || !allowed)
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    this.update_picture = Some(*checked);
                    cx.notify();
                }))
        })
    }

    fn can_send(&self, chosen: rho_ui_mascot::Look) -> bool {
        self.application.is_some()
            && (chosen != self.initial
                || self
                    .original_look
                    .as_ref()
                    .is_none_or(|look| *look == bot_face::saved(chosen)))
    }

    // A roster update may arrive while the PNG is being drawn. Check the
    // intended fields and Discord account just before sending the request.
    fn target(
        &self,
        daemon: &Daemon,
        save: &Save,
        cx: &App,
    ) -> Result<Option<BotClient>, &'static str> {
        let bots = self.bots.read(cx);
        if bots
            .daemon(&self.key.machine)
            .is_none_or(|now| !daemon.connection().is_of(&now))
        {
            return Err("The connection changed. Open the dialog again.");
        }
        if self.asks == Asks::Add {
            return Ok(None);
        }
        let gone = "This bot is no longer available.";
        let bot = bots.bot(&self.key).ok_or(gone)?;
        if self.key.id.is_none() && self.revision.upgrade().is_none() {
            return Err(gone);
        }
        if self.asks == Asks::Edit
            && ((save.look.is_some() && (bot.look != self.original_look || bot.face != self.face))
                || (save.name != self.original_name.trim() && bot.name != self.original_name)
                || (save.on_discord
                    && (!daemon.info().bot_discord_picture()
                        || bot.discord.as_ref().map(|on| &on.application)
                            != self.application.as_ref())))
        {
            return Err("This bot changed elsewhere. Open it again to edit it.");
        }
        bots.client(&self.key).map(Some).ok_or(gone)
    }

    /// Asks Rho, and closes once it is done.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.asking {
            return;
        }
        self.scroll.set_offset(gpui_kit::Point::default());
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
        if self.looks && !daemon.info().bot_look() {
            self.problem = Some("This machine no longer supports changing a bot’s look.".into());
            return;
        }
        let chosen = self.editor.read(cx).value();
        let on_discord =
            self.can_send(chosen) && self.update_picture.unwrap_or(chosen != self.initial);
        let look = (self.looks && (self.asks == Asks::Add || self.initial != chosen || on_discord))
            .then(|| bot_face::saved(chosen));
        let save = Save {
            name,
            look,
            on_discord,
        };
        self.problem = None;
        self.asking = true;
        let face = self.face;
        let renamed = save.name != self.original_name.trim();
        let picture = (save.look.is_some() && daemon.info().bot_discord_picture()).then(|| {
            cx.background_executor()
                .spawn(async move { rho_ui_mascot::discord_png(&chosen).and_then(BotPicture::new) })
        });
        cx.spawn_in(window, async move |this, cx| {
            let (picture, missed) = match picture {
                Some(job) => match job.await {
                    Ok(picture) => (Some(picture), false),
                    Err(error) => {
                        log::warn!("Could not make the Discord picture: {error}");
                        (None, true)
                    }
                },
                None => (None, false),
            };
            let Ok(target) = this.update(cx, |this, cx| this.target(&daemon, &save, cx)) else {
                return;
            };
            let Save {
                name,
                look,
                on_discord,
            } = save;
            let answer = match target {
                Err(problem) => Err(rho_ui_core::DaemonError::Refused(problem.into())),
                Ok(None) => daemon.add_bot_with_look(name, face, look, picture).await,
                Ok(Some(_)) if !renamed && look.is_none() => Ok(()),
                Ok(Some(client)) => {
                    let picture = picture.map(if on_discord {
                        DiscordPicture::Replace
                    } else {
                        DiscordPicture::Save
                    });
                    client.edit(renamed.then_some(name), look, picture).await
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.asking = false;
                match answer {
                    Ok(()) => {
                        this.close(window, cx);
                        if missed {
                            window.push_notification(
                                Notification::warning(
                                    "Saved the look, but couldn’t make the Discord picture.",
                                ),
                                cx,
                            );
                        }
                    }
                    Err(error) => {
                        this.scroll.set_offset(gpui_kit::Point::default());
                        this.problem = Some(error.to_string());
                    }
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
        let mut dropdown = MachineDropdown::new("Machine", machines, &self.key.machine, {
            move |machine, _, cx| {
                this.update(cx, |this, cx| {
                    this.key.machine = machine;
                    this.looks = this.bots.read(cx).can_edit_look(&this.key);
                    this.scroll.set_offset(gpui_kit::Point::default());
                    this.problem = None;
                    cx.notify();
                });
            }
        });
        dropdown.id = "bot-machine".into();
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
        let footer = DialogFooter::new()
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
            );
        if !self.looks {
            let face =
                (self.asks == Asks::Add).then(|| field().label("Face").child(self.faces(cx)));
            return v_flex()
                .gap_3()
                .child(form(window).child(name).children(face).children(machine))
                .child(footer);
        }
        let who = v_form().child(name).children(machine);
        let named = self.name.read(cx).value();
        let named = SharedString::from(
            if named.trim().is_empty() {
                "Name"
            } else {
                named.trim()
            }
            .to_owned(),
        );
        let viewport = window.viewport_size();
        let narrow = Room::of(window) == Room::Page
            || viewport.width < window.rem_size() * (WIDTH_REMS + 2.);
        // Leave room for Kit's margins and padding, on both sides.
        let width = viewport.width / window.rem_size() - 4.;
        let layout = super::look::Layout {
            narrow,
            width,
            busy: self.asking,
        };
        let (preview, surprise, controls) = self.editor.update(cx, |editor, cx| {
            let mut pictures = bot_face::Previews::new(window, cx);
            let controls = editor.controls(layout, &mut pictures, cx);
            let preview = editor.preview(named, layout, &mut pictures, cx);
            pictures.render(editor.value(), cx);
            (preview, Editor::surprise_button(layout, cx), controls)
        });
        // Let the dialog constrain the scroll area. In a short viewport the
        // preview scrolls too rather than leaving no room for the controls.
        let pin = narrow && viewport.height >= window.rem_size() * 38.;
        let mut preview = Some(preview);
        let pinned = if pin { preview.take() } else { None };
        let page = if narrow {
            v_flex()
                .gap_4()
                .children(preview)
                .child(who)
                .child(controls)
                .child(h_flex().child(surprise))
                .into_any_element()
        } else {
            h_flex()
                .items_start()
                .gap_6()
                .child(
                    v_flex()
                        .w(rems(15.))
                        .flex_shrink_0()
                        .gap_4()
                        .children(preview)
                        .child(surprise)
                        .child(who),
                )
                .child(div().flex_1().min_w_0().child(controls))
                .into_any_element()
        };
        v_flex()
            .min_h_0()
            .gap_3()
            .children(pinned)
            .child(
                scrolls(
                    "bot-look-scroll",
                    &self.scroll,
                    div().px(space::SIBLING).py_1().child(page),
                )
                // The page's own room for focus rings isn't part of the gap.
                .mt(-space::PART)
                .mx(-space::SIBLING),
            )
            .children(self.picture_checkbox(cx))
            .child(div().flex_shrink_0().child(footer))
    }
}
