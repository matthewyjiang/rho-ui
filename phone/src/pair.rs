mod machine;
mod scan;

#[cfg(target_os = "android")]
const DEVICE: &str = "Android phone";
#[cfg(not(target_os = "android"))]
const DEVICE: &str = "iPhone";

use crate::{
    design::{self, BODY, Icon, SMALL, icon, ink, quiet},
    live::{Live, LiveMachine},
    machines,
};
use nsh_base::{button, nav_page, theme};
use nsh_core::{
    platform::{Lifecycle, Os},
    prelude::*,
};
use rho_mobile_core::{BridgeRefusal, ConnectionFailure, ConnectionState, PairFailure};
use scan::Scan;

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
    Scanning,
    Denied,
    Manual,
    Pairing,
    Failed(&'static str),
}

#[derive(Clone, Copy)]
pub(crate) struct Pair {
    showing: Signal<bool>,
    pub machine: machine::Page,
    expected: Signal<Option<String>>,
    step: Signal<Step>,
    scan: Stored<Option<Spawned<()>>>,
    owner: Owner,
}

impl Pair {
    pub fn new() -> Self {
        Self {
            showing: signal(false),
            machine: machine::Page::new(),
            expected: signal(None),
            step: signal(Step::Ready),
            scan: stored(None),
            owner: Owner::current(),
        }
    }

    #[cfg(any(test, target_os = "ios"))]
    pub(crate) fn dismiss(self) {
        self.machine.close();
        self.close();
    }

    fn close(self) {
        self.showing.set(false);
        self.cancel_scan();
    }

    fn cancel_scan(self) {
        if let Some(task) = self.scan.replace(None) {
            task.cancel();
            self.step.set(Step::Ready);
        }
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
            .pl(|| safe_area().left)
            .pr(|| safe_area().right)
            .pb(move || safe_area().bottom)
            .child(panel(Step::Ready, true, move || self.show(None)))
    }

    pub fn settings(self, live: Live, themes: impl Fn() + Copy + 'static) -> impl IntoElement {
        scroll()
            .flex_1()
            .child(view().px_4().pt_4().child(crate::palette::row(themes)))
            .child(dynamic(move || {
                let machines = live.machines().get();
                view()
                    .px_4()
                    .pb_4()
                    .pt_2()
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
        effect(move || {
            if lifecycle() == Lifecycle::Background {
                self.cancel_scan();
                if self.step.get_untracked() == Step::Denied {
                    self.step.set(Step::Ready);
                }
            }
        });
        let back = move || self.close();
        when(
            move || self.showing.get(),
            move || {
                nav_page().header_visible(false).on_dismiss(back).child(
                    view()
                        .flex_1()
                        .bg(|| theme().background)
                        .pb(|| keyboard_height().max(safe_area().bottom))
                        .child(crate::header("Pair a machine".into(), back, None))
                        .child(dynamic(move || {
                            let step = self.step.get();
                            if step == Step::Manual {
                                return manual(move |code| self.submit(live, done, code))
                                    .into_element();
                            }
                            panel(step, false, move || self.start(live, done))
                                .child(when(
                                    move || !matches!(step, Step::Pairing | Step::Scanning),
                                    move || enter(move || self.step.set(Step::Manual)),
                                ))
                                .into_element()
                        })),
                )
            },
        )
    }
    fn start(self, live: Live, done: impl Fn() + Copy + 'static) {
        if !self.showing.get() || matches!(self.step.get(), Step::Scanning | Step::Pairing) {
            return;
        }
        self.step.set(Step::Scanning);
        let task = self.owner.run(move || {
            spawn(async move {
                let result = scan::read().await;
                self.scan.replace(None);
                if !self.showing.get() {
                    return;
                }
                if lifecycle() == Lifecycle::Background {
                    self.step.set(Step::Ready);
                    return;
                }
                match result {
                    Scan::Code(code) => self.submit(live, done, code),
                    Scan::Manual => self.step.set(Step::Manual),
                    Scan::Cancel => self.step.set(Step::Ready),
                    Scan::Denied => self.step.set(Step::Denied),
                    Scan::Unavailable => self.step.set(Step::Failed("Camera unavailable.")),
                }
            })
        });
        self.scan.replace(Some(task));
    }

    fn submit(self, live: Live, done: impl Fn() + 'static, code: String) {
        if !self.showing.get() || self.step.get() == Step::Pairing {
            return;
        }
        let target = self.expected.get();
        let before = live.machines().get();
        self.step.set(Step::Pairing);
        // Keep the redemption alive if the user swipes back before it finishes.
        self.owner.run(move || {
            spawn(async move {
                let result = redeem(live, &before, target.as_deref(), code).await;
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

fn panel(step: Step, empty: bool, press: impl Fn() + 'static) -> nsh_core::element::View {
    let body = view().flex_1().p_4();
    let center = view().flex_1().items_center().justify_center().gap_4();
    let (center, line) = match step {
        Step::Denied => {
            return body.child(
                center
                    .child(text("Camera access is off").text_size(BODY).text_color(ink))
                    .child(
                        button()
                            .accessibility_label("Open Settings")
                            .min_h(px(48.))
                            .justify_center()
                            .on_press(|| {
                                drop(open_app_settings());
                            })
                            .child(
                                text("Open Settings")
                                    .text_size(BODY)
                                    .text_color(|| theme().primary),
                            ),
                    ),
            );
        }
        Step::Manual | Step::Scanning => return center,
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
    let body = body.child(center.child(text(line).text_size(BODY).text_color(ink)));
    if step == Step::Pairing {
        return body;
    }
    use nsh_core::element::ImageSrc;
    if empty {
        return body.child(
            design::main_button(
                "Pair a machine".into(),
                Some(ImageSrc::from(asset!("icons/plus.svg"))),
            )
            .on_press(press),
        );
    }
    let (title, glyph) = if os() != Os::Ios {
        ("Paste code", ImageSrc::from(asset!("icons/clip.svg")))
    } else {
        (
            "Scan code",
            ImageSrc::svg_markup(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linejoin="round"><path d="M3 8V3h5m8 0h5v5M3 16v5h5m8 0h5v-5M7 7h3v3H7zm7 0h3v3h-3zM7 14h3v3H7zm7 0h3v3"/></svg>"#,
            ),
        )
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

fn enter(press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .accessibility_label("Enter code")
        .mt_2()
        .min_h(px(54.))
        .rounded(px(18.))
        .bg(design::chrome)
        .flex_row()
        .gap_2()
        .items_center()
        .justify_center()
        .active(|s| s.opacity(0.65))
        .on_press(press)
        .child(
            image(asset!("icons/clip.svg"))
                .size(px(20.))
                .tint_color(ink),
        )
        .child(
            text("Enter code")
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(BODY)
                .text_color(ink),
        )
}

fn manual(submit: impl Fn(String) + Copy + 'static) -> impl IntoElement {
    let code = signal(String::new());
    let editor = element_ref();
    request_animation_frame(move |_| editor.focus());
    let send = move |value: &str| {
        if !value.trim().is_empty() {
            submit(value.to_owned());
        }
    };
    view()
        .p_4()
        .gap_4()
        .child(
            view()
                .flex_row()
                .items_center()
                .bg(design::chrome)
                .rounded(design::GROUP)
                .px(design::GROUP)
                .child(
                    nsh_base::input()
                        .element_ref(&editor)
                        .test_id("pair-code")
                        // Android already reads the placeholder as the field name.
                        .when(os() != Os::Android, |field| field.label("Pairing code"))
                        .placeholder("Pairing code")
                        .placeholder_color(|| color(quiet()))
                        .masked(true)
                        .auto_capitalize(AutoCapitalize::None)
                        .text_size(BODY)
                        .text_color(ink)
                        .h(px(54.))
                        .flex_1()
                        .value(move || code.get())
                        .on_change(move |v: &str| code.set(v.into()))
                        .on_submit(send),
                )
                .child(
                    button()
                        .accessibility_label("Paste")
                        .min_h(px(48.))
                        .min_w(px(48.))
                        .justify_center()
                        .items_center()
                        .on_press(move || {
                            let before = code.get();
                            spawn(async move {
                                let pasted = clipboard_text().await;
                                if !pasted.trim().is_empty() && code.get() == before {
                                    code.set(pasted);
                                }
                            });
                        })
                        .child(
                            text("Paste")
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(BODY)
                                .text_color(|| theme().primary),
                        ),
                ),
        )
        .child(
            button()
                .accessibility_label("Pair")
                .min_h(px(54.))
                .rounded(px(18.))
                .bg(design::chrome)
                .items_center()
                .justify_center()
                .active(|s| s.opacity(0.65))
                .disabled(move || code.get().trim().is_empty())
                .on_press(move || send(&code.get()))
                .child(
                    text("Pair")
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(BODY)
                        .text_color(move || {
                            if code.with(|s| s.trim().is_empty()) {
                                quiet()
                            } else {
                                ink()
                            }
                        }),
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
    #[cfg(target_os = "android")]
    let client = machines::prepare(&address).await?;
    #[cfg(not(target_os = "android"))]
    let client = machines::prepare(rho_mobile_core::pairing_needs_client_id(&code))
        .map_err(|_| "Can't read saved machines.")?;
    let paired = rho_mobile_core::pair(code, DEVICE.into(), client)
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

    use super::{Lifecycle, Os, scan::Scan};

    fn phone(root: Root) -> Headless {
        let mut config =
            EngineConfig::new(root.capabilities_json(r#"{"host":["scan"],"clipboard":true}"#));
        config.environment.os = Os::Ios;
        Headless::start(config).unwrap()
    }

    fn scan(app: &mut Headless, result: Scan) -> Result<(), String> {
        app.host().handle("scan", move |call| {
            call.reply(Ok(match &result {
                Scan::Code(code) => code.clone().into(),
                Scan::Denied => nsh_core::JsonValue::Null,
                _ => unreachable!(),
            }))
        });
        app.press("label:Scan code")
    }

    #[test]
    fn cancel_a_scan_before_its_code_arrives_then_type_instead() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_session("atlas", "Survey the ridge");
        let mut app = phone(Root::of::<crate::App>());
        app.wait_for("label:Pair a machine")?;
        app.press("label:Pair a machine")?;
        let late = desk.pairing_code("desk");
        let (send, receive) = std::sync::mpsc::channel();
        app.host()
            .handle("scan", move |call| send.send(call).unwrap());
        app.press("label:Scan code")?;
        app.press("label:Back")?;
        app.wait_for("label:Pair a machine")?;

        app.press("label:Pair a machine")?;
        receive.try_recv().unwrap().reply(Ok(late.into()));
        app.press("label:Scan code")?;
        app.set_environment("background", |e| e.lifecycle = Lifecycle::Background)?;
        app.set_environment("active", |e| e.lifecycle = Lifecycle::Active)?;
        receive
            .try_recv()
            .unwrap()
            .reply(Ok(desk.pairing_code("desk").into()));
        scan(&mut app, Scan::Denied)?;
        app.wait_for("label:Open Settings")?;
        app.set_environment("background", |e| e.lifecycle = Lifecycle::Background)?;
        app.set_environment("active", |e| e.lifecycle = Lifecycle::Active)?;
        app.wait_for("label:Scan code")?;
        scan(&mut app, Scan::Denied)?;
        app.wait_for("label:Open Settings")?;
        app.press("label:Enter code")?;
        app.type_text("id:pair-code", &desk.pairing_code("desk"))?;
        app.press("label:Pair")?;
        app.wait_for("label:Survey the ridge")?;
        assert_eq!(desk.paired().len(), 1);
        Ok(())
    }

    #[component]
    fn Retry() -> impl IntoElement {
        let live = crate::live::Live::start(Vec::new());
        let pair = super::Pair::new();
        on_host_event("notification", move |_| pair.dismiss());
        crate::app_window().id("main").content(move || {
            nsh_base::nav_stack()
                .flex_1()
                .child(
                    nsh_base::nav_page().child(
                        nsh_base::button()
                            .accessibility_label("Switch machine")
                            .on_press(move || {
                                pair.show(Some("another machine".into()));
                            })
                            .child(text("Switch machine")),
                    ),
                )
                .child(pair.page(live, || {}))
        })
    }

    #[test]
    fn notification_dismissal_cancels_the_scan_before_reopening() -> Result<(), String> {
        let desk = FakeMachine::start();
        let mut app = phone(Root::of::<Retry>());
        let (send, receive) = std::sync::mpsc::channel();
        app.host()
            .handle("scan", move |call| send.send(call).unwrap());
        app.wait_for("label:Switch machine")?;
        app.press("label:Switch machine")?;
        app.press("label:Scan code")?;
        let held = receive.try_recv().unwrap();
        app.send_host_event("notification", nsh_core::JsonValue::Null)?;
        app.wait_for("label:Switch machine")?;
        app.press("label:Switch machine")?;
        app.press("label:Enter code")?;
        held.reply(Ok(desk.pairing_code("desk").into()));
        app.type_text("id:pair-code", "still typing")?;
        app.wait_for("label:Paste")?;
        assert!(desk.paired().is_empty());
        Ok(())
    }

    #[test]
    fn retry_checks_the_scanned_address_against_the_selected_machine() -> Result<(), String> {
        let other = FakeMachine::start();
        let mut app = phone(Root::of::<Retry>());
        app.wait_for("label:Switch machine")?;
        app.press("label:Switch machine")?;
        scan(&mut app, Scan::Code(other.pairing_code("desk")))?;
        app.wait_for("text:Use a pairing code for this machine.")?;
        assert!(other.paired().is_empty());
        Ok(())
    }

    #[test]
    fn paste_into_home_then_pair_again_from_settings() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_session("atlas", "Survey the ridge");
        let mut app = phone(Root::of::<crate::App>());
        app.wait_for("label:Pair a machine")?;
        app.press("label:Pair a machine")?;
        scan(&mut app, Scan::Code("https://example.invalid/".into()))?;
        app.wait_for("text:Not a pairing code.")?;
        app.set_clipboard(Some(desk.pairing_code("desk")));
        desk.expire_codes();
        app.press("label:Enter code")?;
        app.press("label:Paste")?;
        app.press("label:Pair")?;
        app.wait_for("text:This code expired. Make a new one.")?;
        let code = desk.pairing_code("desk");
        app.set_clipboard(Some(code.clone()));
        scan(&mut app, Scan::Code(code))?;
        app.wait_for("label:Survey the ridge")?;
        assert_eq!(desk.paired().len(), 1);
        app.press("label:Settings")?;
        app.wait_for("text:Connected")?;
        app.press("label:Pair a machine")?;
        app.press("label:Enter code")?;
        app.press("label:Paste")?;
        app.press("label:Pair")?;
        app.wait_for("text:This code was already used. Make a new one.")?;
        app.set_clipboard(Some(desk.pairing("studio")));
        app.press("label:Enter code")?;
        app.press("label:Paste")?;
        app.press("label:Pair")?;
        app.wait_for("label:Survey the ridge")?;
        app.press("label:Settings")?;
        app.wait_for("text:Machines · 1")?;
        app.wait_for("text:studio")?;
        app.wait_for("text:Connected")?;
        Ok(())
    }
}
