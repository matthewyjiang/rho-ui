//! The held row may move or be recycled while its sheet is open.
use super::{Live, project_mark};
use crate::design::{BODY, GROUP, PART, SIBLING, SMALL, ink, quiet};
use nsh_base::{SheetEvent, button, sheet, theme, toast};
use nsh_core::{AccessibilityActionDef, prelude::*};
use rho_mobile_core::{
    ClientError, ListRow,
    SessionMove::{self, *},
    Snooze as Period,
};
use std::time::Duration;

type Key = (String, String);

#[derive(Clone, Copy)]
pub(super) struct Actions {
    live: Live,
    owner: Owner,
    held: Signal<Option<Key>>,
    saving: Signal<bool>,
    notice: Signal<Option<Notice>>,
    pub(super) height: Signal<Points>,
}

#[derive(Clone, PartialEq)]
struct Notice {
    message: &'static str,
    undo: Option<Undo>,
}

#[derive(Clone, PartialEq)]
struct Undo {
    key: Key,
    step: SessionMove,
    wakes: Option<i64>,
    pairing: u64,
}

fn words(step: SessionMove) -> (&'static str, &'static str, &'static str) {
    match step {
        Pin => ("Pin", "Pin", "Pinned"),
        Unpin => ("Unpin", "Unpin", "Unpinned"),
        Restore => ("Restore", "Restore", "Restored"),
        Settle => ("Settle", "Settle", "Settled"),
        Snooze {
            snooze: Period::Hour,
        } => ("1h", "Snooze for 1 hour", "Snoozed for 1 hour"),
        Snooze {
            snooze: Period::FourHours,
        } => ("4h", "Snooze for 4 hours", "Snoozed for 4 hours"),
        Snooze {
            snooze: Period::Day,
        } => ("1d", "Snooze for 1 day", "Snoozed for 1 day"),
    }
}

impl Actions {
    pub(super) fn new(live: Live) -> Self {
        Self {
            live,
            owner: Owner::current(),
            held: signal(None),
            saving: signal(false),
            notice: signal(None),
            height: signal(Points::ZERO),
        }
    }

    pub(super) fn row(self, record: &ListRow) -> View {
        let row = view().role(AccessibilityRole::Button).focusable(true);
        if record.moves.is_empty() || record.heard_only {
            return row;
        }
        let key = (record.machine.clone(), record.id.clone());
        let held = key.clone();
        let steps = record.moves.clone();
        row.on_long_press(move || {
            if !self.saving.get_untracked() {
                dismiss_keyboard();
                self.notice.set(None);
                self.held.set(Some(held.clone()));
            }
        })
        .accessibility_actions(
            steps
                .iter()
                .map(|&step| {
                    let name = words(step).1;
                    AccessibilityActionDef {
                        name: name.into(),
                        label: Some(name.into()),
                    }
                })
                .collect::<Vec<_>>(),
        )
        .on_accessibility_action(move |name: &str| {
            if let Some(&step) = steps.iter().find(|&&s| words(s).1 == name) {
                self.apply(key.clone(), step, None);
            }
        })
    }

    fn apply(self, key: Key, step: SessionMove, undo: Option<Undo>) {
        if self.saving.get_untracked() {
            return;
        }
        self.saving.set(true);
        self.held.set(None);
        self.notice.set(None);
        let client = self.live.client.get_untracked();
        // Own the write outside the sheet and the virtual list cell it removes.
        self.owner.run(move || {
            spawn(async move {
                let (machine, id) = &key;
                let current = || {
                    client
                        .sessions()
                        .rows
                        .into_iter()
                        .find(|r| &r.machine == machine && &r.id == id)
                };
                let pairing = client.machine_pairing(machine);
                let family = client.agents(machine, id).is_some();
                let valid = current().filter(|r| {
                    !r.heard_only
                        && r.moves.contains(&step)
                        && undo.as_ref().is_none_or(|back| {
                            !family && r.wakes == back.wakes && Some(back.pairing) == pairing
                        })
                });
                let mut back = None;
                let message = if let Some(row) = valid {
                    match client.move_session(machine, id, step).await {
                        Ok(()) => {
                            if undo.is_none() && !family && !row.moves.contains(&Restore) {
                                let inverse = match step {
                                    Pin => Some(Unpin),
                                    Settle | Snooze { .. } => Some(Restore),
                                    Unpin | Restore => None,
                                };
                                if let Some(pairing) = pairing
                                    && let Some(action) = inverse
                                    && let Some(after) = current()
                                    && after.moves.contains(&action)
                                {
                                    back = Some(Undo {
                                        key,
                                        step: action,
                                        wakes: after.wakes,
                                        pairing,
                                    });
                                }
                            }
                            words(step).2
                        }
                        Err(
                            ClientError::NotConnected { .. } | ClientError::UnknownMachine { .. },
                        ) => "Machine offline",
                        Err(_) if family => "Couldn’t update every session",
                        Err(ClientError::Daemon { .. }) => "Rho refused the change",
                        Err(_) => "Couldn’t confirm the change",
                    }
                } else {
                    "Session changed"
                };
                self.saving.set(false);
                self.notice.set(Some(Notice {
                    message,
                    undo: back,
                }));
            });
        });
    }

    pub(super) fn feedback(self, controls: Signal<Points>) -> impl IntoElement {
        dynamic(move || {
            let mut area = view()
                .absolute()
                .left(px(16.))
                .right(px(16.))
                .bottom(move || keyboard_height() + controls.get())
                .on_layout(move |bounds: &Bounds<Points>| self.height.set(bounds.size.height));
            if let Some(notice) = self.notice.get() {
                set_timeout(Duration::from_secs(6), move || self.notice.set(None));
                area = area.child(
                    toast()
                        .accessibility_label(notice.message)
                        .on_dismiss_request(move || self.notice.set(None))
                        .child(
                            view()
                                .bg(ink)
                                .rounded(GROUP)
                                .min_h(px(54.))
                                .flex_row()
                                .items_center()
                                .pl_4()
                                .child(
                                    text(notice.message)
                                        .flex_1()
                                        .text_size(BODY)
                                        .text_color(|| theme().background),
                                )
                                .children(notice.undo.map(|back| {
                                    button()
                                        .accessibility_label("Undo")
                                        .min_h(px(48.))
                                        .px_4()
                                        .justify_center()
                                        .on_press(move || {
                                            self.apply(
                                                back.key.clone(),
                                                back.step,
                                                Some(back.clone()),
                                            )
                                        })
                                        .child(
                                            text("Undo")
                                                .text_size(BODY)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(|| theme().background),
                                        )
                                })),
                        ),
                );
            }
            area
        })
    }

    pub(super) fn sheet(self) -> impl IntoElement {
        let selection = computed(move || {
            let (machine, id) = self.held.get()?;
            self.live.sessions.with(|listing| {
                listing
                    .rows
                    .iter()
                    .find(|row| {
                        row.machine == machine
                            && row.id == id
                            && !row.heard_only
                            && !row.moves.is_empty()
                    })
                    .cloned()
            })
        });
        effect(move || {
            if selection.with(Option::is_none) {
                self.held.set(None);
            }
        });
        sheet()
            .open(move || Some(selection.with(Option::is_some)))
            .close_on_swipe(true)
            .accessibility_label("Session actions")
            .backdrop_style(|s| s.bg(theme().foreground.opacity(0.32)))
            .on_open_change(move |event: &SheetEvent| {
                if let SheetEvent::OpenChange(false, _) = event {
                    self.held.set(None)
                }
            })
            .child(dynamic(move || {
                let Some(row) = selection.get() else {
                    return view();
                };
                self.panel(row)
            }))
    }

    fn panel(self, row: ListRow) -> View {
        let key = (row.machine, row.id);
        let choice = |step| {
            let key = key.clone();
            button()
                .accessibility_label(words(step).1)
                .active(|s| s.opacity(0.65))
                .on_press(move || self.apply(key.clone(), step, None))
        };
        let line = |glyph: ImageAsset, label: &'static str| {
            view()
                .flex_row()
                .min_h(px(56.))
                .items_center()
                .gap(GROUP)
                .child(image(glyph).size(px(21.)).tint_color(quiet))
                .child(text(label).text_size(BODY).text_color(ink))
        };
        let mut items = view();
        for group in row
            .moves
            .chunk_by(|a, b| matches!((a, b), (Snooze { .. }, Snooze { .. })))
        {
            let step = group[0];
            let glyph = match step {
                Pin | Unpin => asset!("rows/pin.svg"),
                Settle => asset!("rows/circle-check.svg"),
                Restore => asset!("rows/restore.svg"),
                Snooze { .. } => {
                    let mut times = view()
                        .flex_row()
                        .gap(SIBLING)
                        .min_w(px(148.))
                        .flex_grow(1.)
                        .max_w(px(200.));
                    for &duration in group {
                        times = times.child(
                            choice(duration)
                                .flex_1()
                                .min_w(px(44.))
                                .min_h(px(44.))
                                .justify_center()
                                .items_center()
                                .rounded(GROUP)
                                .bg(|| theme().secondary)
                                .child(
                                    text(words(duration).0)
                                        .text_size(SMALL)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(|| theme().primary),
                                ),
                        );
                    }
                    items = items.child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(SIBLING)
                            .child(line(asset!("rows/snooze.svg"), "Snooze"))
                            .flex_wrap()
                            .justify_between()
                            .child(times),
                    );
                    continue;
                }
            };
            items = items.child(choice(step).child(line(glyph, words(step).0)));
        }
        view()
            .rounded_t(px(20.))
            .bg(|| theme().background)
            .px_4()
            .pt(SIBLING)
            .pb(|| safe_area().bottom + GROUP)
            .max_h(|| window().height - safe_area().top - keyboard_height() - SIBLING)
            .child(
                view().items_center().child(
                    view()
                        .w(px(40.))
                        .h(PART)
                        .rounded(px(2.))
                        .bg(|| theme().input),
                ),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .min_h(px(64.))
                    .border_b_1()
                    .border_color(|| theme().border)
                    .gap(GROUP)
                    .children(row.projects.first().map(|p| project_mark(p)))
                    .child(
                        text(row.title)
                            .flex_1()
                            .text_size(BODY)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .truncate(),
                    ),
            )
            .child(scroll().min_h(px(0.)).flex_shrink_1().child(items))
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::phone;
    use rho_mobile_core::FakeMachine;

    // Rho can refuse a mark even though Home offered it. Do not offer Undo.
    #[test]
    fn refused_pin() -> Result<(), String> {
        let machine = FakeMachine::start_before_marks();
        machine.save_session("atlas", "Chart routes");
        let mut app = phone(&machine, None);
        app.wait_for("label:Chart routes")?;
        app.long_press("label:Chart routes")?;
        app.wait_for("label:Pin")?;
        app.press("label:Pin")?;
        app.wait_for("text:Rho refused the change")?;
        assert!(!app.screen().matches("label:Undo")?);
        app.long_press("label:Chart routes")?;
        app.wait_for("label:Pin")
    }

    // Undo survives the held row leaving the active list.
    #[test]
    fn snooze_and_undo() -> Result<(), String> {
        let machine = FakeMachine::start();
        machine.save_session("atlas", "Chart routes");
        let mut app = phone(&machine, None);
        app.wait_for("label:Chart routes")?;
        app.long_press("label:Chart routes")?;
        app.wait_for("label:Snooze for 1 hour")?;
        app.press("label:Snooze for 1 hour")?;
        app.wait_for("label:Undo")?;
        assert!(!app.screen().matches("label:Chart routes")?);
        app.press("label:Undo")?;
        app.wait_for("text:Restored")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:composer")
    }
}
