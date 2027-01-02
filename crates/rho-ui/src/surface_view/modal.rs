//! A surface's modals: a button that opens the modal's content in a
//! dialog, drawn by the panel as it stands each time the panel changes.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    button::Button, dialog::DialogEntrance, v_flex, Disableable as _, Icon, Sizable as _,
    WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window,
};
use gpui_kit::{ScrollHandle, StatefulInteractiveElement as _};
use rho_ui_core::surface::{Modal, Node, Target};

use super::{
    icons::lucide,
    pointer::DialogScroll,
    render::{button_label, share_room, Fit},
    Handle, Part, SurfacePanel,
};

impl SurfacePanel {
    pub(super) fn sync_dialogs(&mut self, call: Option<&str>, window: &mut Window, cx: &mut App) {
        let tree = &self.tree;
        self.dialogs.retain(|target, (dialog, title)| {
            let same_slot = target.item().is_none() || self.call.as_deref() == call;
            let present = same_slot
                && tree
                    .iter()
                    .flat_map(|tree| tree.root.descendants())
                    .any(|node| {
                        matches!(node, Node::Modal(modal) if modal.target == *target
                    && modal.trigger.text == title.as_str() && modal.content.is_some())
                    });
            if !present {
                window.close_dialog_by_id(*dialog, cx);
            }
            present
        });
    }

    /// The button that opens `modal`'s dialog.
    pub(super) fn render_modal(
        &self,
        modal: &Modal,
        panel: &Handle,
        fit: Fit,
        cx: &App,
    ) -> AnyElement {
        let title = SharedString::from(modal.trigger.text.clone());
        let (opens, target) = (panel.clone(), modal.target.clone());
        let id = self.id(Part::Modal(&modal.target));
        Button::new(self.id(Part::Control(&modal.target)))
            .outline()
            .with_size(crate::design::FIELD)
            .map(|button| match fit {
                Fit::Label => button.label(title.clone()),
                Fit::Share => share_room(button).child(button_label(&modal.trigger, fit, None, cx)),
            })
            .accessibility_label(modal.accessible_name.clone())
            .when_some(modal.trigger.icon.as_deref(), |button, icon| {
                button.icon(Icon::new(lucide(icon)))
            })
            .disabled(modal.content.is_none())
            .on_click(move |_, window, cx| {
                open_modal(
                    opens.clone(),
                    target.clone(),
                    id.clone(),
                    title.clone(),
                    None,
                    window,
                    cx,
                );
            })
            .into_any_element()
    }

    /// The content of the modal `target`, for its dialog.
    fn modal_content(&self, target: &Target) -> Option<&Node> {
        self.tree
            .as_ref()?
            .root
            .descendants()
            .find_map(|node| match node {
                Node::Modal(modal) if modal.target == *target => modal.content.as_deref(),
                _ => None,
            })
    }
}

/// What a modal's dialog holds: the modal's content, drawn by its panel,
/// as it stands each time the panel changes.
struct ModalBody {
    panel: Handle,
    target: Target,
    id: SharedString,
    scroll: Rc<DialogScroll>,
    jump: Option<(Target, ScrollHandle)>,
    _panel_changed: Subscription,
}

impl Render for ModalBody {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let jump = self.jump.take();
        let content = self.panel.upgrade().and_then(|panel| {
            let panel = panel.read(cx);
            let content = panel.modal_content(&self.target)?;
            // The lightbox can't open over a dialog. Keep Mermaid as readable
            // code here, with the usual formula rendering.
            let canvas = super::render::Canvas {
                window,
                panel: &self.panel,
                in_dialog: true,
                jump: jump.as_ref(),
                markdown: crate::figures::drawn_extensions(std::sync::Arc::default(), 1),
            };
            let watch = panel.pointer.watch_dialog(&self.scroll);
            Some((watch, panel.render_node(content, &canvas, cx)))
        });
        let (watch, content) = content.unzip();
        v_flex()
            .id(self.id.clone())
            .test_support()
            .relative()
            .flex_shrink_0()
            .w_full()
            .children(watch)
            .children(content)
    }
}

/// Opens the dialog of modal `target` of `panel`, titled as its trigger.
pub(super) fn open_modal(
    panel: Handle,
    target: Target,
    id: SharedString,
    title: SharedString,
    section: Option<&Target>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(surface) = panel.upgrade() else {
        return;
    };
    let scroll = ScrollHandle::new();
    let jump = section.map(|target| (target.clone(), scroll.clone()));
    let anchored = jump.is_some();
    let body = cx.new(|cx| ModalBody {
        jump,
        _panel_changed: cx.observe(&surface, |_, _, cx| cx.notify()),
        panel,
        target: target.clone(),
        id,
        scroll: Rc::default(),
    });
    let caption = title.clone();
    let dialog = crate::confirm::open_dialog(window, cx, move |dialog, _, _| {
        let dialog = dialog.entrance(DialogEntrance::Fade);
        if !anchored {
            return crate::confirm::titled(dialog, caption.clone(), body.clone());
        }
        // Kit scrolls children itself, but doesn't expose the handle a
        // section needs to scroll into view on opening.
        let (body, scroll) = (body.clone(), scroll.clone());
        crate::confirm::titled_holding(dialog, caption.clone(), move || {
            v_flex()
                .id("waiting-dialog")
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&scroll)
                .child(body.clone())
                .vertical_scrollbar(&scroll)
        })
    });
    surface.update(cx, |panel, _| {
        panel.dialogs.insert(target, (dialog, title));
    });
}
