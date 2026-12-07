//! Pairing a new device with a machine: the toolbar's Pair device… has the
//! machine's daemon mint a one-time pairing string, which the inspector
//! shows as a QR code and as text, counting down until it expires. Each
//! second it reads the machine's devices too, and closes once one it
//! didn't have shows: the device that redeemed the code.
//!
//! Closing the pairing doesn't end its code, which works until it expires:
//! rho-protocol has no call to withdraw one.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Rems,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, WeakEntity,
};
use rho_ui_core::{Daemon, PairedDevice, PAIRING_CODE_TTL_SECS};
use web_time::{Instant, SystemTime};

use super::super::rows::section;
use super::super::{list, Inspected, SettingsView};
use super::{problem_line, qr, Doing, Problem};
use crate::machines::MachineId;

/// How often the machine being paired is read, and the code's time counted
/// down: the countdown shows seconds.
const TICK: Duration = Duration::from_secs(1);

/// The QR code, a side: 192 px at the default text size. A pairing string
/// of a bridge on 127.0.0.1 is 145 bytes, a QR code of 45 modules, 53 with
/// its quiet zone, so 3 screen pixels a module at 1x and 7 at 2x; a longer
/// address, as a tailnet name, takes a version or two more, 4 modules each.
const QR_SIDE: Rems = Rems(12.);

/// A pairing opened for one machine. Dropping it stops its reads.
pub(super) struct Pairing {
    pub(super) machine: MachineId,
    minted: Minted,
    _task: Task<()>,
}

/// How a pairing is doing.
enum Minted {
    /// The daemon is minting its code.
    Waiting,
    Code(Code),
    Failed(Problem),
}

/// A one-time pairing string, for a new device to redeem.
struct Code {
    pairing: SharedString,
    modules: Rc<qr::Modules>,
    /// When it stops working, on the app's clock, which UI tests drive…
    expires: Instant,
    /// …and in wall time, which runs on while the computer sleeps.
    expires_wall: SystemTime,
    /// The names of the devices paired as it was minted: a device named
    /// otherwise redeemed it, as a new device never takes a name in use.
    before: Vec<String>,
}

impl Code {
    /// How long it still works, as of `now` on the app's clock and in wall
    /// time; `None` once it doesn't.
    fn left(&self, (now, now_wall): (Instant, SystemTime)) -> Option<Duration> {
        let left = self.expires.saturating_duration_since(now).min(
            self.expires_wall
                .duration_since(now_wall)
                .unwrap_or_default(),
        );
        (!left.is_zero()).then_some(left)
    }
}

impl Pairing {
    /// Whether a device in `listed` redeemed its code.
    pub(super) fn redeemed(&self, listed: &[PairedDevice]) -> bool {
        let Minted::Code(code) = &self.minted else {
            return false;
        };
        listed
            .iter()
            .any(|device| !code.before.contains(&device.device.name))
    }

    /// Why it failed, if it did.
    pub(super) fn failure(&self) -> Option<&Problem> {
        match &self.minted {
            Minted::Failed(problem) => Some(problem),
            Minted::Waiting | Minted::Code(_) => None,
        }
    }

    /// Whether it is minting, or its code still works.
    fn working(&self, now: (Instant, SystemTime)) -> bool {
        match &self.minted {
            Minted::Waiting => true,
            Minted::Code(code) => code.left(now).is_some(),
            Minted::Failed(_) => false,
        }
    }

    /// Its section in the inspector of its machine, called `label`.
    pub(super) fn section(
        &self,
        label: &str,
        view: &WeakEntity<SettingsView>,
        cx: &App,
    ) -> AnyElement {
        let machine = &self.machine;
        section(
            SharedString::from(format!("machine-pairing-{machine}")),
            Some("Pair a phone".into()),
            [self.body(label, view, cx)],
        )
        .into_any_element()
    }

    /// Its QR code and string, counting down; once expired, New code; or
    /// why it failed, with Try again.
    fn body(&self, label: &str, view: &WeakEntity<SettingsView>, cx: &App) -> AnyElement {
        let machine = &self.machine;
        let close = || {
            let view = view.clone();
            Button::new(SharedString::from(format!("pairing-close-{machine}")))
                .ghost()
                .small()
                .label("Close")
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, SettingsView::close_pairing);
                })
        };
        let again = |text: &'static str| {
            let (view, machine) = (view.clone(), machine.clone());
            Button::new(SharedString::from(format!("pairing-new-{machine}")))
                .outline()
                .small()
                .icon(Lucide::RefreshCw)
                .label(text)
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.pair(&machine, cx));
                })
        };
        let code = match &self.minted {
            Minted::Waiting => return Spinner::new().small().into_any_element(),
            Minted::Failed(problem) => {
                let words = problem.words(label, Doing::Pair);
                let id = SharedString::from(format!("pairing-problem-{machine}"));
                return v_flex()
                    .gap_2()
                    .child(problem_line(id, problem, words, cx))
                    .child(h_flex().gap_2().child(again("Try again")).child(close()))
                    .into_any_element();
            }
            Minted::Code(code) => code,
        };
        let Some(left) = code.left((cx.background_executor().now(), SystemTime::now())) else {
            return v_flex()
                .gap_2()
                .child(
                    div()
                        .id(SharedString::from(format!("pairing-expired-{machine}")))
                        .test_support()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("This code expired."),
                )
                .child(h_flex().gap_2().child(again("New code")).child(close()))
                .into_any_element();
        };
        code.render(machine, left, close(), cx)
    }
}

impl Code {
    /// The code, which works for `left` yet: as a QR code and as text,
    /// with Copy, counting down, and `close`.
    fn render(&self, machine: &MachineId, left: Duration, close: Button, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let expiry = format!("Works once · expires in {}", countdown(left));
        let string = h_flex()
            .w_full()
            .gap_1()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .id(SharedString::from(format!("pairing-string-{machine}")))
                    .test_support()
                    .aria_label(self.pairing.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .child(self.pairing.clone()),
            )
            .child(
                Clipboard::new(SharedString::from(format!("pairing-copy-{machine}")))
                    .value(self.pairing.clone())
                    .tooltip("Copy")
                    .accessibility_label(list::control_name("Copy pairing string", machine, cx)),
            );
        h_flex()
            .w_full()
            .items_start()
            .gap_4()
            .child(
                div()
                    .id(SharedString::from(format!("pairing-qr-{machine}")))
                    .test_support()
                    .flex_shrink_0()
                    .rounded(theme.radius)
                    .overflow_hidden()
                    .child(qr::code(Rc::clone(&self.modules), QR_SIDE)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child("Scan it with Rho on the phone, or paste the string there."),
                    )
                    .child(string)
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("pairing-expiry-{machine}")))
                            .test_support()
                            .aria_label(SharedString::from(expiry.clone()))
                            .gap_1()
                            .text_sm()
                            .text_color(muted)
                            .child(Icon::new(Lucide::Timer).small().text_color(muted))
                            .child(expiry),
                    )
                    .child(h_flex().child(close)),
            )
            .into_any_element()
    }
}

/// `left` as minutes and seconds, rounded up, as a countdown shows it:
/// "9:41".
fn countdown(left: Duration) -> String {
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Has `daemon` mint a pairing, then reads the devices paired before it.
async fn mint(daemon: &Daemon) -> Result<(SharedString, qr::Modules, Vec<String>), Problem> {
    let minted = daemon.pair_device().await?;
    let modules = qr::Modules::of(&minted.pairing)
        .ok_or_else(|| Problem::Failed("its pairing string is too long".into()))?;
    let before = daemon
        .devices()
        .await?
        .into_iter()
        .map(|device| device.device.name)
        .collect();
    Ok((minted.pairing.into(), modules, before))
}

impl SettingsView {
    /// The toolbar's Pair device…, which pairs a device with the machine
    /// the inspector shows.
    pub(in super::super) fn pair_device_tool(cx: &mut Context<'_, Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        Button::new("machines-pair")
            .outline()
            .icon(Lucide::Smartphone)
            .label("Pair device…")
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, Self::pair_shown_machine);
            })
    }

    /// Pair device…: shows the machine the inspector shows, or this
    /// machine, with a pairing for it, unless one still works there.
    fn pair_shown_machine(&mut self, cx: &mut Context<'_, Self>) {
        let machine = match &self.machines.inspected {
            Inspected::Machine(id) => id.clone(),
            Inspected::AddMachine | Inspected::Sync => MachineId::local(),
        };
        self.inspect(Inspected::Machine(machine.clone()), cx);
        let now = (cx.background_executor().now(), SystemTime::now());
        let working = self
            .machines
            .devices
            .pairing
            .as_ref()
            .is_some_and(|pairing| pairing.machine == machine && pairing.working(now));
        if !working {
            self.pair(&machine, cx);
        }
    }

    /// Opens a pairing for `machine`, in place of any open: has its daemon
    /// mint a code, then reads its devices each second while it works.
    fn pair(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let daemon = self.machines.devices.daemon(machine, cx);
        let id = machine.clone();
        let task = cx.spawn(async move |this, cx| {
            let Some(daemon) = daemon else {
                let failed = Minted::Failed(Problem::Failed("it isn't connected".into()));
                let _ = this.update(cx, |this, cx| this.minted(&id, failed, cx));
                return;
            };
            // Timed from the asking, on this computer's clocks: the
            // daemon's `expires_at` is on its own, which may be off.
            let ttl = Duration::from_secs(PAIRING_CODE_TTL_SECS);
            let (asked, asked_wall) = (cx.background_executor().now(), SystemTime::now());
            let minted = match mint(&daemon).await {
                Ok((pairing, modules, before)) => Minted::Code(Code {
                    pairing,
                    modules: Rc::new(modules),
                    expires: asked + ttl,
                    expires_wall: asked_wall + ttl,
                    before,
                }),
                Err(problem) => Minted::Failed(problem),
            };
            let minted_code = matches!(minted, Minted::Code(_));
            if this
                .update(cx, |this, cx| this.minted(&id, minted, cx))
                .is_err()
                || !minted_code
            {
                return;
            }
            // The countdown moves each tick, whether or not the read asked
            // at the last has landed.
            loop {
                cx.background_executor().timer(TICK).await;
                let working = this.update(cx, |this, cx| {
                    this.read_devices(&id, cx);
                    cx.notify();
                    let now = (cx.background_executor().now(), SystemTime::now());
                    this.machines
                        .devices
                        .pairing
                        .as_ref()
                        .is_some_and(|pairing| pairing.working(now))
                });
                if !matches!(working, Ok(true)) {
                    break;
                }
            }
        });
        self.machines.devices.pairing = Some(Pairing {
            machine: machine.clone(),
            minted: Minted::Waiting,
            _task: task,
        });
        cx.notify();
    }

    /// The pairing for `machine` minted `minted`, unless another replaced
    /// it meanwhile.
    fn minted(&mut self, machine: &MachineId, minted: Minted, cx: &mut Context<'_, Self>) {
        if let Some(pairing) = self
            .machines
            .devices
            .pairing
            .as_mut()
            .filter(|pairing| pairing.machine == *machine)
        {
            pairing.minted = minted;
            cx.notify();
        }
    }

    /// Closes the pairing open. Its code still works until it expires.
    fn close_pairing(&mut self, cx: &mut Context<'_, Self>) {
        if self.machines.devices.pairing.take().is_some() {
            cx.notify();
        }
    }
}
