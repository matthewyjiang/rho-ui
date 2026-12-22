//! A click on a row or header that moves while the button is down. GPUI
//! drops the click then, as what was pressed is no longer under the pointer,
//! and the list moves by itself: a lead's line of what its sessions do comes
//! and goes.

use gpui_kit::{
    px, Context, InteractiveElement, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    StatefulInteractiveElement,
};

use super::{keys::RowId, SidebarView};

/// How far the pointer may be from where it was pressed for the release to
/// click what has moved from under it: a hand's shake. GPUI takes more than
/// 2 px as a drag.
#[expect(
    clippy::disallowed_methods,
    reason = "how far a hand shakes doesn't follow the UI scale"
)]
const STILL: Pixels = px(4.);

/// A press whose release hasn't come.
pub(super) struct Pressed {
    row: RowId,
    at: Point<Pixels>,
}

impl SidebarView {
    /// Has a click on `element` act on `row`, which it draws, though the
    /// list moves it before the release ([`Self::follow_presses`]). A
    /// button in it must stop its own press from reaching it.
    pub(super) fn pressable<E: StatefulInteractiveElement>(
        element: E,
        row: RowId,
        cx: &Context<'_, Self>,
    ) -> E {
        let pressed = row.clone();
        element
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    this.press(pressed.clone(), event.position);
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.click(&row, cx)))
    }

    /// Takes a left press on `row`: for [`Self::pressable`], and for a Kit
    /// button, which that can't take.
    pub(super) fn press(&mut self, row: RowId, at: Point<Pixels>) {
        self.pressed = Some(Pressed { row, at });
    }

    /// Takes the click that GPUI makes of a press on `row`.
    pub(super) fn click(&mut self, row: &RowId, cx: &mut Context<'_, Self>) {
        self.pressed = None;
        self.act_on(row, cx);
    }

    /// Has a release on `element`, which holds the list, click the row
    /// pressed if that row took no click itself.
    pub(super) fn follow_presses<E: InteractiveElement>(element: E, cx: &Context<'_, Self>) -> E {
        element
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.pressed = None))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.pressed = None),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    let Some(Pressed { row, at }) = this.pressed.take() else {
                        return;
                    };
                    let still = (event.position - at).magnitude() <= f64::from(STILL);
                    if still && this.row_ids().contains(&row) {
                        this.act_on(&row, cx);
                    }
                }),
            )
    }
}
