use super::*;
use nsh_base::alert_dialog;
use rho_mobile_core::{PairedDevice, PairedDevices};

#[derive(Clone, Copy)]
pub(crate) struct Page {
    selected: Signal<Option<String>>,
    listing: Signal<bool>,
    revoking: Signal<std::collections::HashSet<String>>,
    problem: Signal<Option<&'static str>>,
    owner: Owner,
}

impl Page {
    pub(super) fn new() -> Self {
        Self {
            selected: signal(None),
            listing: signal(false),
            revoking: signal(Default::default()),
            problem: signal(None),
            owner: Owner::current(),
        }
    }
    pub(super) fn show(self, id: String) {
        self.problem.set(None);
        self.selected.set(Some(id));
    }
    pub(super) fn close(self) {
        self.listing.set(false);
        self.selected.set(None);
    }
    fn current(self, live: Live) -> Option<LiveMachine> {
        let id = self.selected.get()?;
        live.machines()
            .with(|rows| rows.iter().find(|m| m.saved.id == id).cloned())
    }
    pub(crate) fn detail(
        self,
        live: Live,
        pair: Pair,
        removed: impl Fn(&str) + Copy + 'static,
    ) -> impl IntoElement {
        when(
            move || self.selected.get().is_some(),
            move || {
                let machine = self.current(live).unwrap();
                let title = machine.saved.label;
                let back = move || self.close();
                page(
                    title,
                    back,
                    dynamic(move || {
                        let Some(m) = self.current(live) else {
                            return view();
                        };
                        if self.revoking.with(|ids| ids.contains(&m.saved.id)) {
                            return pending();
                        }
                        let mut rows = view();
                        #[cfg(target_os = "ios")]
                        if let Some(row) = crate::registration::row(live, &m, self.problem) {
                            rows = rows.child(row);
                        }
                        let problem = self.problem.get();
                        #[cfg(target_os = "ios")]
                        let problem = problem.or_else(|| live.registration.problem(live, &m));
                        match m.state {
                            ConnectionState::Connected => {
                                rows = rows.child(
                                    button()
                                        .accessibility_label("Paired devices")
                                        .min_h(px(60.))
                                        .flex_row()
                                        .items_center()
                                        .on_press(move || {
                                            self.problem.set(None);
                                            self.listing.set(true)
                                        })
                                        .child(
                                            text("Paired devices")
                                                .flex_1()
                                                .text_size(BODY)
                                                .text_color(ink),
                                        )
                                        .child(view().mr(px(-5.)).child(icon(
                                            Icon::Folded,
                                            16.,
                                            quiet,
                                        ))),
                                );
                                rows = rows.child(crate::bot_editor::section(
                                    live,
                                    m.saved.id.clone(),
                                    m.saved.label.clone(),
                                ))
                            }
                            ConnectionState::Failed {
                                failure:
                                    ConnectionFailure::Refused(
                                        BridgeRefusal::NoToken | BridgeRefusal::Token,
                                    ),
                            } => {
                                let address = m.saved.address.clone();
                                rows = rows.child(action("Pair again", ink, move || {
                                    pair.show(Some(address.clone()))
                                }))
                            }
                            state => {
                                let (label, _, _) = connection(&state);
                                rows = rows.child(
                                    view()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .py_4()
                                        .child(
                                            text("Paired devices")
                                                .text_size(BODY)
                                                .text_color(quiet),
                                        )
                                        .child(text(label).text_size(SMALL).text_color(quiet)),
                                );
                            }
                        }
                        let saved = m.saved;
                        rows.child(view().pt_4().child(action(
                            "Remove machine…",
                            design::removed,
                            move || self.confirm(live, saved.clone(), None, removed),
                        )))
                        .children(problem.map(message))
                    }),
                )
            },
        )
    }
    pub(crate) fn devices(
        self,
        live: Live,
        removed: impl Fn(&str) + Copy + 'static,
    ) -> impl IntoElement {
        when(
            move || self.listing.get(),
            move || {
                let back = move || {
                    self.problem.set(None);
                    self.listing.set(false)
                };
                let now = crate::rows::minute_clock();
                let refresh = signal(false);
                let list = signal(None::<Result<PairedDevices, ()>>);
                effect(move || {
                    refresh.get();
                    let Some(machine) = self.current(live) else {
                        return;
                    };
                    if self.revoking.with(|ids| ids.contains(&machine.saved.id)) {
                        return;
                    }
                    list.set(None);
                    if machine.state != ConnectionState::Connected {
                        return;
                    }
                    let task = spawn(async move {
                        list.set(Some(
                            live.client
                                .get()
                                .devices(&machine.saved.id)
                                .await
                                .map_err(|_| ()),
                        ));
                    });
                    cleanup(move || {
                        task.cancel();
                    });
                });
                page(
                    "Paired devices".into(),
                    back,
                    dynamic(move || {
                        let Some(m) = self.current(live) else {
                            return view();
                        };
                        if self.revoking.with(|ids| ids.contains(&m.saved.id)) {
                            return pending();
                        }
                        let mut rows = view().children(self.problem.get().map(message));
                        if m.state != ConnectionState::Connected {
                            return rows.child(message("Not connected."));
                        }
                        match list.get() {
                            None => rows.child(text("Loading…").text_size(SMALL).text_color(quiet)),
                            Some(Err(())) => rows
                                .child(message("Can’t read paired devices."))
                                .child(action("Retry", ink, move || refresh.update(|v| *v = !*v))),
                            Some(Ok(list)) => {
                                if !list.revokes_on_the_bridge {
                                    rows = rows.child(message(&format!(
                                        "Update Rho on {}. A revoked device may still get in.",
                                        m.saved.label
                                    )));
                                }
                                if list.devices.is_empty() {
                                    return rows.child(
                                        text("No paired devices").text_size(BODY).text_color(quiet),
                                    );
                                }
                                rows.children(list.devices.into_iter().map(move |device| {
                                    let saved = m.saved.clone();
                                    device_row(device, now, move |d| {
                                        self.confirm(
                                            live,
                                            saved.clone(),
                                            Some((d, list.revokes_on_the_bridge)),
                                            removed,
                                        )
                                    })
                                }))
                            }
                        }
                    }),
                )
            },
        )
    }
    fn confirm(
        self,
        live: Live,
        machine: machines::SavedMachine,
        device: Option<(PairedDevice, bool)>,
        removed: impl Fn(&str) + Copy + 'static,
    ) {
        if self.revoking.with(|ids| ids.contains(&machine.id)) {
            return;
        }
        let client = live.client.get();
        let id = machine.id;
        let pairing = client.machine_pairing(&id);
        let name = machine.label;
        let (title, description, verb) = match &device {
            None => (
                format!("Remove {name} from this {DEVICE}?"),
                format!("Sessions stay on {name}."),
                "Remove",
            ),
            Some((d, _)) if d.this_device => (
                format!("Revoke this {DEVICE}?"),
                format!("{name} will also be removed here."),
                "Revoke",
            ),
            Some((d, enforced)) => (
                format!("Revoke {}?", d.name),
                if *enforced {
                    format!("{} will lose access to {name}.", d.name)
                } else {
                    format!("Update Rho on {name}. This device may still get in.")
                },
                "Revoke",
            ),
        };
        self.owner.run(|| {
            spawn(async move {
                if !alert_dialog()
                    .title(title)
                    .description(description)
                    .cancel("cancel", "Cancel")
                    .destructive("confirm", verb)
                    .show()
                    .await
                    .is_ok_and(|a| a.action.as_deref() == Some("confirm"))
                    || client.machine_pairing(&id) != pairing
                {
                    return;
                }
                self.problem.set(None);
                let mut forget = true;
                if let Some((d, _)) = device {
                    self.revoking.update(|ids| {
                        ids.insert(id.clone());
                    });
                    forget = d.this_device;
                    if client.revoke_device(&id, &d.name).await.is_err() {
                        forget = false;
                        if self.selected.get().as_ref() == Some(&id) {
                            self.problem.set(Some("Couldn’t revoke device."));
                        }
                    }
                    self.revoking.update(|ids| {
                        ids.remove(&id);
                    });
                }
                if forget {
                    if live.forget(&id, pairing).is_ok() {
                        removed(&id);
                        if self.selected.get().as_ref() == Some(&id) {
                            self.close();
                        }
                    } else if self.selected.get().as_ref() == Some(&id) {
                        self.problem.set(Some("Couldn’t remove machine."));
                    }
                }
            })
        });
    }
}

fn page(
    title: String,
    back: impl Fn() + Copy + 'static,
    body: impl IntoElement,
) -> impl IntoElement {
    nav_page().header_visible(false).on_dismiss(back).child(
        view()
            .flex_1()
            .bg(design::chrome)
            .pb(move || safe_area().bottom)
            .child(crate::header(title, back, None))
            .child(scroll().flex_1().child(view().p_4().child(body))),
    )
}
fn action(
    label: &'static str,
    color: fn() -> AdaptiveColor,
    press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .min_h(px(48.))
        .justify_center()
        .accessibility_label(label)
        .on_press(press)
        .child(text(label).text_color(color).text_size(BODY))
}
fn pending() -> View {
    view().child(text("Revoking…").text_size(BODY).text_color(quiet))
}
fn message(s: &str) -> impl IntoElement + use<> {
    text(s.to_owned())
        .text_size(SMALL)
        .text_color(design::removed)
}
fn device_row(
    d: PairedDevice,
    now: Signal<std::time::SystemTime>,
    revoke: impl Fn(PairedDevice) + 'static,
) -> impl IntoElement {
    let name = if d.this_device {
        format!("This {DEVICE}")
    } else {
        d.name.clone()
    };
    let status = move || {
        if d.connected {
            "Connected".to_owned()
        } else if let Some(last) = d.last_seen {
            format!("Last seen · {}", crate::rows::age(last, now.get()))
        } else {
            "Offline".to_owned()
        }
    };
    let mut row = view().min_h(px(76.)).py_2().gap_2();
    let mut info = view().gap_1();
    if font_scale() <= 1.3 {
        row = row.flex_row().items_center();
        info = info.flex_1();
    }
    row.child(
        info.child(text(name.clone()).text_size(BODY).text_color(ink))
            .child(text(status).text_size(SMALL).text_color(if d.connected {
                design::added
            } else {
                quiet
            })),
    )
    .child(
        button()
            .min_h(px(48.))
            .justify_center()
            .accessibility_label(format!("Revoke {name}"))
            .on_press(move || revoke(d.clone()))
            .child(text("Revoke…").text_size(BODY).text_color(quiet)),
    )
}

#[cfg(test)]
mod tests {
    use crate::tests::phone;
    use nsh_testing::DialogAnswer;
    use rho_mobile_core::FakeMachine;

    #[test]
    fn revoke_this_phone_and_remove_the_other_machine() -> Result<(), String> {
        let desk = FakeMachine::start();
        let laptop = FakeMachine::start();
        let mut app = phone(&desk, Some(&laptop));
        app.answer_dialogs_myself();
        app.wait_for("label:Settings")?;
        app.press("label:Settings")?;
        app.wait_for("label:Desk, Connected")?;
        app.wait_for("label:Laptop, Connected")?;
        app.press("label:Desk, Connected")?;
        app.wait_for("label:Paired devices")?;
        app.press("label:Paired devices")?;
        app.wait_for("label:Revoke This iPhone")?;
        app.press("label:Revoke This iPhone")?;
        app.answer_dialog(DialogAnswer::Press("Revoke".into()))?;
        app.wait_for("text:Machines · 1")?;
        app.press("label:Laptop, Connected")?;
        app.wait_for("label:Remove machine…")?;
        app.press("label:Remove machine…")?;
        app.answer_dialog(DialogAnswer::Press("Cancel".into()))?;
        app.press("label:Remove machine…")?;
        app.answer_dialog(DialogAnswer::Press("Remove".into()))?;
        app.wait_for("text:Machines · 0")?;
        app.press("label:Back")?;
        app.wait_for("label:Pair a machine")
    }
}
