//! The model of a setting, as a button that opens the composer's model list
//! ([`ModelList`]), as wide as the button: Settings' model settings, its
//! agents' overrides, and the model a prompt is for.

use std::rc::Rc;

use gpui_kit::component::{
    button::Button,
    list::{ListEvent, ListState},
    popover::Popover,
    ActiveTheme as _, Disableable as _, ElementExt as _, Sizable as _, Size, StyledExt as _,
    ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, Anchor, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString, StyleRefinement,
    Styled as _, Subscription, WeakEntity, Window,
};
use rho_ui_core::{agent_settings::ModelSelection, ProviderEntry, Runtime};

use super::model_list::selection::{select_checked, set_catalog};
use super::model_list::setting::{model_ref, SettingModels, Takes};
use super::model_list::{Catalog, Listing, ModelList, Pick, Target};
use super::panel::{content_width, render_list, Room, Side, PANEL_INSET};
use super::providers::ProviderNames;
use super::{button_mark, Availability, ModelGroups};
use crate::auths::{Auths, Read};
use crate::design::space;
use crate::machines::MachineId;
use crate::title_bar::whole_on_hover;
use crate::view_focus::leave_field_on_press;
use crate::{logos, motion};

/// Takes what the user picks; `None` clears what is set.
pub(crate) type PickModel = Rc<dyn Fn(Option<ModelSelection>, &mut App)>;

/// A setting that holds a model, as its page draws it.
pub(crate) struct Setting {
    pub(crate) id: SharedString,
    /// What it is the model of.
    pub(crate) label: SharedString,
    /// What it shows with no model picked.
    pub(crate) unset: &'static str,
    pub(crate) size: Size,
    /// Disabled while a pick is on its way, which it shows until then.
    pub(crate) availability: Availability,
    pub(crate) models: SettingModels,
    pub(crate) pick: PickModel,
    /// The button's, for what gives it the keyboard.
    pub(crate) focus: Option<FocusHandle>,
}

/// The list a field opens, kept for as long as the field is drawn.
struct Field {
    models: SettingModels,
    providers: ProviderNames,
    pick: PickModel,
    list: Entity<ListState<ModelList>>,
    open: bool,
    room: Rc<Room>,
    _subscriptions: [Subscription; 2],
}

impl Field {
    fn new(
        setting: &Setting,
        providers: ProviderNames,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let models = setting.models.clone();
        let catalog = catalog(&models, &providers);
        let delegate = ModelList::new(catalog, WeakEntity::new_invalid(), window, cx);
        let list = cx.new(|cx| ListState::new(delegate, window, cx).searchable(true));
        let subscriptions = [
            cx.subscribe_in(&list, window, Self::on_list),
            cx.observe_global_in::<ModelGroups>(window, |this, window, cx| {
                this.list.update(cx, |list, cx| {
                    list.delegate_mut().show(window, cx);
                    cx.notify();
                });
            }),
        ];
        Self {
            models,
            providers,
            pick: Rc::clone(&setting.pick),
            list,
            open: false,
            room: Rc::default(),
            _subscriptions: subscriptions,
        }
    }

    /// Takes what the page draws now. A pick on its way stays shown.
    fn sync(
        &mut self,
        setting: &Setting,
        providers: &[ProviderEntry],
        window: &mut Window,
        cx: &mut App,
    ) {
        self.pick = Rc::clone(&setting.pick);
        let held = setting.availability == Availability::Disabled;
        if held || (self.models == setting.models && self.providers.0 == providers) {
            return;
        }
        self.models = setting.models.clone();
        self.providers = ProviderNames(providers.to_vec());
        self.relist(window, cx);
    }

    /// Has the list show [`Self::models`] as they are now.
    fn relist(&self, window: &mut Window, cx: &mut App) {
        let catalog = catalog(&self.models, &self.providers);
        set_catalog(&self.list, catalog, window, cx);
    }

    fn on_list(
        &mut self,
        list: &Entity<ListState<ModelList>>,
        event: &ListEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            ListEvent::Confirm(ix) => {
                if list.update(cx, |list, cx| list.delegate().toggle_at(*ix, cx)) {
                    return;
                }
                let Some(Pick::Setting(model)) = list.read(cx).delegate().pick_at(*ix) else {
                    return;
                };
                self.models.current.clone_from(&model);
                self.relist(window, cx);
                self.close(cx);
                (self.pick)(model, cx);
            }
            ListEvent::Cancel => self.close(cx),
            ListEvent::Select(_) => {}
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.open = true;
        self.list.update(cx, |list, cx| {
            // A drag the list closed during never dropped.
            list.delegate_mut().end_drag(window, cx);
            list.set_query("", window, cx);
            list.focus(window, cx);
        });
        select_checked(&self.list, window, cx);
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<'_, Self>) {
        self.open = false;
        cx.notify();
    }

    /// The current model's provider, or its runtime.
    fn mark(&self, id: &SharedString, cx: &App) -> Option<AnyElement> {
        let model = self.models.current.as_ref()?;
        Some(match model {
            ModelSelection::Rho { .. } => {
                button_mark(&model_ref(model), &self.providers.0, cx).into_any_element()
            }
            ModelSelection::ClaudeCli { .. } => {
                let mark = logos::runtime_mark(id, Some(Runtime::ClaudeCode), Size::XSmall, cx);
                div().mr(space::PART).children(mark).into_any_element()
            }
        })
    }
}

/// The field of `setting`, as wide as what holds it, and the list it opens.
/// `auths` names the providers of `machine`, whose models they are.
pub(crate) fn model_field(
    setting: &Setting,
    auths: &Entity<Auths>,
    machine: &MachineId,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let providers = match auths.read(cx).providers(machine) {
        Some(Read::Ready(entries)) => entries.clone(),
        _ => Vec::new(),
    };
    let part = |part: &str| SharedString::from(format!("{}-{part}", setting.id));
    let key = part(&machine.to_string());
    let field = window.use_keyed_state(key, cx, |window, cx| {
        Field::new(setting, ProviderNames(providers.clone()), window, cx)
    });
    field.update(cx, |field, cx| field.sync(setting, &providers, window, cx));

    let this = field.read(cx);
    let named = this.models.name();
    let is_unset = named.is_none();
    let shown = named.unwrap_or_else(|| setting.unset.into());
    let trigger = Button::new(setting.id.clone())
        .outline()
        .with_size(setting.size)
        .when_some(setting.focus.as_ref(), Button::track_focus)
        .w_full()
        .min_w_0()
        .justify_between()
        .accessibility_label(format!("{}: {shown}", setting.label))
        .child(
            div()
                .h_flex()
                .flex_1()
                .min_w_0()
                .children(this.mark(&setting.id, cx))
                .when(is_unset, |this| {
                    this.text_color(cx.theme().muted_foreground)
                })
                .child(whole_on_hover(div().id(part("name")), shown)),
        )
        .dropdown_caret(true)
        .disabled(setting.availability == Availability::Disabled);
    let (models, room, open) = (this.list.clone(), Rc::clone(&this.room), this.open);
    let search = match this.models.takes {
        Takes::Listed => "Search models",
        Takes::Typed => "Find a model, or type provider/model",
    };
    let side = room.list_side(window);
    // As wide as the button, or as the names take where that is too narrow
    // for them.
    let needed = models.read(cx).delegate().names_width(window);
    let widest = content_width(window) + (PANEL_INSET * 2.).to_pixels(window.rem_size());
    let width = room
        .width()
        .map_or(widest, |width| width.max(needed.min(widest)));
    let opened = field.downgrade();
    let popover = Popover::new(part("list"))
        .anchor(match (side, room.fits_rightwards(width, window)) {
            (Side::Below, true) => Anchor::TopLeft,
            (Side::Below, false) => Anchor::TopRight,
            (Side::Above, true) => Anchor::BottomLeft,
            (Side::Above, false) => Anchor::BottomRight,
        })
        .appearance(false)
        .open(open)
        .on_open_change(move |open, window, cx| {
            let _ = opened.update(cx, |this, cx| {
                if *open {
                    this.open(window, cx);
                } else {
                    this.close(cx);
                }
            });
        })
        .track_focus(&models.focus_handle(cx))
        .trigger_style(StyleRefinement::default().w_full().min_w_0())
        .trigger(trigger)
        .content({
            let room = Rc::clone(&room);
            move |_, window, cx| {
                let list = render_list(&models, search, (&room, side), window, cx);
                let surface = div().popover_style(cx).w(width).p(PANEL_INSET).child(list);
                motion::enter("model-field-enter", surface, cx)
            }
        });
    div()
        .w_full()
        .min_w_0()
        .child(popover)
        .when(!open, leave_field_on_press)
        .on_prepaint(move |bounds, window, _| room.button_drawn(bounds, window))
}

fn catalog(models: &SettingModels, providers: &ProviderNames) -> Catalog {
    Catalog {
        current: None,
        queued: None,
        own: Vec::new(),
        own_runtime: Runtime::Rho,
        runtimes: Listing::None,
        target: Target::Setting(models.clone()),
        providers: providers.clone(),
        availability: Availability::Enabled,
    }
}
