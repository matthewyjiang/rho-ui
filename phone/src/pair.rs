mod machine;
use crate::{
    design::{self, BODY, Icon, SMALL, icon, ink, quiet},
    live::{Live, LiveMachine},
    machines,
};
use nsh_base::{button, nav_page, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{BridgeRefusal, ConnectionFailure, ConnectionState, PairFailure};

pub(crate) fn unreadable(retry: impl Fn() + 'static) -> impl IntoElement {
    view()
        .flex_1()
        .bg(design::chrome)
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            text("Can't read saved machines.")
                .text_color(ink)
                .text_size(BODY),
        )
        .child(
            button()
                .accessibility_label("Try again")
                .min_h(px(48.))
                .justify_center()
                .on_press(retry)
                .child(
                    text("Try again")
                        .text_size(BODY)
                        .text_color(|| theme().primary),
                ),
        )
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Ready,
    Pairing,
    Failed(&'static str),
}

#[derive(Clone, Copy)]
pub(crate) struct Pair {
    showing: Signal<bool>,
    pub machine: machine::Page,
    expected: Signal<Option<String>>,
    step: Signal<Step>,
    owner: Owner,
}

impl Pair {
    pub fn new() -> Self {
        Self {
            showing: signal(false),
            machine: machine::Page::new(),
            expected: signal(None),
            step: signal(Step::Ready),
            owner: Owner::current(),
        }
    }

    #[cfg(any(test, target_os = "ios"))]
    pub(crate) fn dismiss(self) {
        self.machine.close();
        self.showing.set(false);
    }

    fn show(self, address: Option<String>) {
        if self.step.get() != Step::Pairing {
            self.step.set(Step::Ready);
        }
        self.expected.set(address);
        self.showing.set(true);
    }

    pub fn empty(self) -> impl IntoElement {
        view()
            .flex_1()
            .pb(move || safe_area().bottom)
            .child(panel(Step::Ready, true, move || self.show(None)))
    }

    pub fn settings(self, live: Live) -> impl IntoElement {
        scroll().flex_1().child(dynamic(move || {
            let machines = live.machines().get();
            view()
                .p_4()
                .gap_2()
                .child(
                    text(format!("Machines · {}", machines.len()))
                        .text_color(quiet)
                        .text_size(SMALL),
                )
                .children(machines.into_iter().map(move |m| self.row(m)))
                .child(
                    button()
                        .accessibility_label("Pair a machine")
                        .flex_row()
                        .items_center()
                        .min_h(px(52.))
                        .gap_3()
                        .on_press(move || self.show(None))
                        .child(
                            image(asset!("icons/plus.svg"))
                                .size(px(22.))
                                .tint_color(|| theme().primary),
                        )
                        .child(
                            text("Pair a machine")
                                .flex_1()
                                .text_size(BODY)
                                .text_color(|| theme().primary),
                        ),
                )
        }))
    }

    fn row(self, machine: LiveMachine) -> impl IntoElement {
        let (label, glyph, color) = connection(&machine.state);
        let saved = machine.saved;
        let row = view()
            .flex_row()
            .items_center()
            .min_h(px(60.))
            .gap_3()
            .child(
                image(asset!("rows/laptop.svg"))
                    .size(px(22.))
                    .tint_color(quiet),
            )
            .child(
                view()
                    .flex_1()
                    .gap_1()
                    .child(text(saved.label.clone()).text_color(ink).text_size(BODY))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(image(glyph).size(SMALL).tint_color(color))
                            .child(text(label).text_size(SMALL).text_color(color)),
                    ),
            )
            .child(icon(Icon::Folded, 18., quiet));
        button()
            .accessibility_label(format!("{}, {label}", saved.label))
            .on_press(move || self.machine.show(saved.id.clone()))
            .child(row)
    }

    pub fn page(self, live: Live, done: impl Fn() + Copy + 'static) -> impl IntoElement {
        let back = move || self.showing.set(false);
        when(
            move || self.showing.get(),
            move || {
                nav_page().header_visible(false).on_dismiss(back).child(
                    view()
                        .flex_1()
                        .bg(design::chrome)
                        .pt_safe_area()
                        .pb(move || safe_area().bottom)
                        .child(crate::header("Pair a machine".into(), back, None))
                        .child(dynamic(move || {
                            panel(self.step.get(), false, move || self.paste(live, done))
                        })),
                )
            },
        )
    }
    fn paste(self, live: Live, done: impl Fn() + 'static) {
        if !self.showing.get() || self.step.get() == Step::Pairing {
            return;
        }
        let target = self.expected.get();
        let before = live.machines().get();
        self.step.set(Step::Pairing);
        // Keep the redemption alive if the user swipes back before it finishes.
        self.owner.run(move || {
            spawn(async move {
                let result = redeem(live, &before, target.as_deref(), clipboard_text().await).await;
                let current = self.expected.get() == target;
                match result {
                    Ok((machine, token)) => {
                        live.add(machine, token);
                        if current && self.showing.get() {
                            self.showing.set(false);
                            self.machine.close();
                            done();
                        }
                        self.step.set(Step::Ready);
                    }
                    Err(line) if current => self.step.set(Step::Failed(line)),
                    Err(_) => self.step.set(Step::Ready),
                }
            })
        });
    }
}

fn connection(state: &ConnectionState) -> (&'static str, ImageAsset, AdaptiveColor) {
    use ConnectionState::*;
    match state {
        Connected => (
            "Connected",
            asset!("rows/circle-check.svg"),
            design::added(),
        ),
        Connecting => ("Connecting", asset!("rows/circle-dashed.svg"), quiet()),
        Stalled | Reconnecting => ("Reconnecting", asset!("rows/circle-dashed.svg"), quiet()),
        Suspended => ("Offline", asset!("rows/circle-dashed.svg"), quiet()),
        Failed {
            failure: ConnectionFailure::Refused(BridgeRefusal::NoToken | BridgeRefusal::Token),
        } => (
            "Pair again",
            asset!("rows/info.svg"),
            AdaptiveColor::rgb(0xa35a00, 0xffbd68),
        ),
        Failed { .. } => ("Failed", asset!("icons/circle-x.svg"), design::removed()),
    }
}

fn panel(step: Step, empty: bool, press: impl Fn() + 'static) -> impl IntoElement {
    let center = view().flex_1().items_center().justify_center().gap_4();
    let (center, line) = match step {
        Step::Pairing => (
            center.child(
                image(asset!("rows/circle-dashed.svg"))
                    .size(px(34.))
                    .tint_color(quiet),
            ),
            "Pairing…",
        ),
        Step::Failed(line) => (center.child(icon(Icon::Failed, 38., design::removed)), line),
        Step::Ready => (
            center.child(
                image(asset!("rows/laptop.svg"))
                    .size(px(44.))
                    .tint_color(|| theme().primary),
            ),
            if empty {
                "No machines yet"
            } else {
                "On desktop: Machines → Pair device"
            },
        ),
    };
    let body = view()
        .flex_1()
        .p_4()
        .child(center.child(text(line).text_size(BODY).text_color(ink)));
    if step == Step::Pairing {
        return body;
    }
    let (title, glyph) = if empty {
        ("Pair a machine", asset!("icons/plus.svg"))
    } else {
        ("Paste code", asset!("icons/clip.svg"))
    };
    body.child(
        button()
            .accessibility_label(title)
            .min_h(px(54.))
            .rounded(px(18.))
            .bg(|| theme().primary)
            .flex_row()
            .gap_2()
            .items_center()
            .justify_center()
            .active(|s| s.opacity(0.65))
            .on_press(press)
            .child(
                image(glyph)
                    .size(px(20.))
                    .tint_color(|| theme().primary_foreground),
            )
            .child(
                text(title)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(BODY)
                    .text_color(|| theme().primary_foreground),
            ),
    )
}

async fn redeem(
    live: Live,
    before: &[LiveMachine],
    expected: Option<&str>,
    code: String,
) -> Result<(machines::SavedMachine, String), &'static str> {
    let address = rho_mobile_core::pairing_address(&code).map_err(problem)?;
    if expected.is_some_and(|address_expected| address_expected != address) {
        return Err("Use a pairing code for this machine.");
    }
    let client = machines::prepare(rho_mobile_core::pairing_needs_client_id(&code))
        .map_err(|_| "Can't read saved machines.")?;
    let paired = rho_mobile_core::pair(code, "iPhone".into(), client)
        .await
        .map_err(problem)?;
    // Redemption outlives the sheet, not a removal during the network call.
    if let Some(previous) = before.iter().find(|m| m.saved.address == paired.address)
        && !live
            .machines()
            .with(|rows| rows.iter().any(|m| m.saved.id == previous.saved.id))
    {
        return Err("Machine removed.");
    }
    let saved = machines::keep(&paired).map_err(|_| "Couldn't save the machine.")?;
    Ok((saved, paired.token))
}

fn problem(reason: PairFailure) -> &'static str {
    match reason {
        PairFailure::NotPairing => "Not a pairing code.",
        PairFailure::Newer => "This code needs a newer app.",
        PairFailure::Damaged => "This code is damaged. Copy all of it.",
        PairFailure::TokenAlone => "This is a token. Paste the whole pairing code.",
        PairFailure::Expired => "This code expired. Make a new one.",
        PairFailure::Used => "This code was already used. Make a new one.",
        PairFailure::TooOld => "Rho there is too old to pair by code. Update it.",
        PairFailure::Refused { .. } => "Connection refused.",
        PairFailure::Failed { .. } => "Couldn't reach the machine.",
    }
}

#[cfg(test)]
mod tests {
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::FakeMachine;

    use nsh_core::prelude::*;

    #[component]
    fn Locked() -> impl IntoElement {
        let locked = stored(true);
        crate::startup(move || {
            if locked.with(std::mem::take) {
                Err(())
            } else {
                Ok(Vec::new())
            }
        })
    }

    #[test]
    fn no_pairing_until_a_retry_can_read_the_book() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Locked>())).unwrap();
        app.wait_for("text:Can't read saved machines.")?;
        assert!(!app.screen().matches("label:Pair a machine")?);
        assert!(!app.screen().matches("label:Settings")?);
        app.press("label:Try again")?;
        app.wait_for("label:Pair a machine")
    }

    #[component]
    fn Retry() -> impl IntoElement {
        let live = crate::live::Live::start(Vec::new());
        let pair = super::Pair::new();
        crate::app_window().id("main").content(move || {
            nsh_base::nav_stack()
                .flex_1()
                .child(
                    nsh_base::nav_page().child(
                        nsh_base::button()
                            .accessibility_label("Switch machine")
                            .on_press(move || {
                                // Switch pages before the first clipboard read returns.
                                pair.show(None);
                                pair.paste(live, || {});
                                pair.showing.set(false);
                                pair.show(Some("another machine".into()));
                            })
                            .child(text("Switch machine")),
                    ),
                )
                .child(pair.page(live, || {}))
        })
    }

    #[test]
    fn retry_uses_the_machine_selected_while_the_first_paste_was_pending() -> Result<(), String> {
        let other = FakeMachine::start();
        let mut app = Headless::start(EngineConfig::new(Root::of::<Retry>())).unwrap();
        app.wait_for("label:Switch machine")?;
        app.press("label:Switch machine")?;
        app.wait_for("label:Paste code")?;
        app.set_clipboard(Some(other.pairing_code("desk")));
        app.press("label:Paste code")?;
        app.wait_for("text:Use a pairing code for this machine.")?;
        assert!(other.paired().is_empty());
        Ok(())
    }

    #[test]
    fn paste_into_home_then_pair_again_from_settings() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_session("atlas", "Survey the ridge");
        let mut app = Headless::start(EngineConfig::new(Root::of::<crate::App>())).unwrap();
        app.wait_for("label:Pair a machine")?;
        app.press("label:Pair a machine")?;
        app.wait_for("label:Paste code")?;
        app.set_clipboard(Some("Not a code".into()));
        app.press("label:Paste code")?;
        app.wait_for("text:Not a pairing code.")?;
        app.set_clipboard(Some(desk.pairing_code("desk")));
        desk.expire_codes();
        app.press("label:Paste code")?;
        app.wait_for("text:This code expired. Make a new one.")?;
        let code = desk.pairing_code("desk");
        app.set_clipboard(Some(code));
        app.press("label:Paste code")?;
        app.wait_for("label:Survey the ridge")?;
        assert_eq!(desk.paired().len(), 1);
        app.press("label:Settings")?;
        app.wait_for("text:Connected")?;
        app.press("label:Pair a machine")?;
        app.press("label:Paste code")?;
        app.wait_for("text:This code was already used. Make a new one.")?;
        app.set_clipboard(Some(desk.pairing("studio")));
        app.press("label:Paste code")?;
        app.wait_for("label:Survey the ridge")?;
        app.press("label:Settings")?;
        app.wait_for("text:Machines · 1")?;
        app.wait_for("text:studio")?;
        app.wait_for("text:Connected")?;
        Ok(())
    }
}
