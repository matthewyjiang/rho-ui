//! Pairing a new device with a machine: the toolbar's Pair device… has the
//! machine's daemon mint a one-time pairing string, which the inspector
//! shows as a QR code and as text, counting down until it expires. Each
//! second it reads the machine's devices too, and closes once one it
//! didn't have shows: the device that redeemed the code.
//!
//! On a machine whose bridge is off, Turn on… asks first, as it opens a
//! network listener ([`turn_on_question`]), then has the daemon turn it on
//! and pairs.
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
use crate::confirm::{Confirmation, Stakes};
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
    BridgeOff(BridgeOff),
    Failed(Problem),
}

/// The machine has no bridge running that a device could reach, and its
/// daemon can try to turn one on.
struct BridgeOff {
    /// The daemon's refusal, whose words say more, as of a bridge it can't
    /// manage.
    problem: Problem,
    /// Where one is set up there that doesn't run.
    url: Option<String>,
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

    /// Whether it is minting, or its code still works.
    fn working(&self, now: (Instant, SystemTime)) -> bool {
        match &self.minted {
            Minted::Waiting => true,
            Minted::Code(code) => code.left(now).is_some(),
            Minted::BridgeOff(_) | Minted::Failed(_) => false,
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

    /// Its QR code and string, counting down; once expired, New code; with
    /// the bridge off, Turn on…; or why it failed, with Try again.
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
                .icon(Lucide::RotateCw)
                .label(text)
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.pair(&machine, cx));
                })
        };
        let code = match &self.minted {
            Minted::Waiting => return Spinner::new().small().into_any_element(),
            Minted::BridgeOff(off) => return bridge_off(machine, label, off, close(), view, cx),
            Minted::Failed(problem) => {
                let words = problem.words(label, &Doing::Pair);
                let id = SharedString::from(format!("pairing-problem-{machine}"));
                return v_flex()
                    .gap_2()
                    .child(problem_line(id, machine, problem, words, cx))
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

/// Says that the bridge of `machine`, called `label`, is off, with Turn on…,
/// which asks first, and `close`.
fn bridge_off(
    machine: &MachineId,
    label: &str,
    off: &BridgeOff,
    close: Button,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> AnyElement {
    let name = list::spoken_label(machine, cx);
    let (id, view, url) = (machine.clone(), view.clone(), off.url.clone());
    let turn_on = Button::new(SharedString::from(format!("pairing-turn-on-{machine}")))
        .outline()
        .small()
        .label("Turn on…")
        .accessibility_label(format!("Turn on {name}'s bridge"))
        .on_click(move |_, window, cx| {
            let (id, view) = (id.clone(), view.clone());
            turn_on_question(&name, url.as_deref()).ask(window, cx, move |_, cx| {
                let _ = view.update(cx, |this, cx| this.turn_on_bridge(&id, cx));
            });
        });
    let words = off.problem.words(label, &Doing::Pair);
    let id = SharedString::from(format!("pairing-problem-{machine}"));
    v_flex()
        .gap_2()
        .child(problem_line(id, machine, &off.problem, words, cx))
        .child(h_flex().gap_2().child(turn_on).child(close))
        .into_any_element()
}

/// Asks before turning on the bridge of the machine called `label`, saying
/// where it will listen, who reaches it there and what lets them in. `url`
/// is where one is set up there already; else Rho picks the address
/// ([`Daemon::listen`]).
fn turn_on_question(label: &str, url: Option<&str>) -> Confirmation {
    let (at, who) = match url {
        Some(url) => (format!("at {url}"), "Anything that can reach that address"),
        None => (
            "on its Tailscale or NetBird address, port 8766".to_owned(),
            "Anything on that network",
        ),
    };
    Confirmation {
        icon: Lucide::Globe,
        stakes: Stakes::Change,
        title: format!("Turn on {label}'s bridge?").into(),
        consequence: format!(
            "{label} will listen {at}, now and after each restart. {who} can connect, but only \
             devices paired with {label} and machines linked with it get in. Pairing takes a \
             one-time code, and gives the device full control of {label}."
        )
        .into(),
        confirm: "Turn on".into(),
    }
}

/// Why `daemon` minted nothing: its bridge is off and it can turn it on,
/// or else `problem`.
async fn refused(daemon: &Daemon, problem: Problem) -> Minted {
    if matches!(problem, Problem::NoBridge(_)) && daemon.info().links_machines() {
        // Asked now, so the question names the address the bridge will have.
        if let Ok(mesh) = daemon.mesh().await {
            let url = mesh.url;
            return Minted::BridgeOff(BridgeOff { problem, url });
        }
    }
    Minted::Failed(problem)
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
    /// The toolbar's Pair device…, unlabelled, which pairs a device with
    /// the machine the inspector shows.
    pub(in super::super) fn pair_device_tool(cx: &mut Context<'_, Self>) -> Button {
        let view = cx.entity().downgrade();
        Button::new("machines-pair")
            .ghost()
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, Self::pair_shown_machine);
            })
    }

    /// Pair device…: shows the machine the inspector shows, or this
    /// machine, with a pairing for it, unless one still works there.
    fn pair_shown_machine(&mut self, cx: &mut Context<'_, Self>) {
        let machine = self
            .machines
            .inspected
            .as_ref()
            .and_then(Inspected::machine)
            .cloned()
            .unwrap_or_else(MachineId::local);
        self.inspect(Some(Inspected::Machine(machine.clone())), cx);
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
        if let Some(known) = self.machines.devices.machines.get_mut(machine) {
            // Pairing asks again whether its bridge is on.
            known.forget_turn_on_failure();
        }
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
                Err(problem) => refused(&daemon, problem).await,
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

    /// Has `machine`'s daemon turn its bridge on, then pairs, whether or not
    /// it did, if its pairing has no code yet: a refusal says how it is now.
    /// It runs on after Settings closes, as the user confirmed it; what the
    /// daemon said of it shows with the machine while Settings stays open.
    fn turn_on_bridge(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let devices = &mut self.machines.devices;
        let daemon = devices.daemon(machine, cx);
        let (Some(known), Some(daemon)) = (devices.machines.get_mut(machine), daemon) else {
            // Says it isn't connected.
            self.pair(machine, cx);
            return;
        };
        known.failed = None;
        self.minted(machine, Minted::Waiting, cx);
        let (id, machine_list) = (machine.clone(), self.machine_list.clone());
        cx.spawn(async move |this, cx| {
            let on = daemon.listen().await;
            // Its links say where it listens.
            machine_list.update(cx, |machines, cx| {
                drop(machines.read_links(&id, &daemon, cx));
            });
            let _ = this.update(cx, |this, cx| {
                let waits = this
                    .machines
                    .devices
                    .pairing
                    .as_ref()
                    .is_some_and(|pairing| {
                        pairing.machine == id
                            && matches!(pairing.minted, Minted::Waiting | Minted::BridgeOff(_))
                    });
                if waits {
                    this.pair(&id, cx);
                }
                this.read_devices(&id, cx);
                // After pairing, which clears an earlier failure.
                if let Some(known) = this.machines.devices.machines.get_mut(&id) {
                    match on {
                        Ok(on) => {
                            known.bridge_notes = on.notes.into_iter().map(Into::into).collect();
                        }
                        Err(error) => {
                            let problem = Problem::Failed(error.to_string().into());
                            known.failed = Some((Doing::TurnOnBridge, problem));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The question names the address that will listen: the one a bridge is
    /// set up at already, or the one Rho gives a new one.
    #[test]
    fn turning_on_a_bridge_says_where_it_listens() {
        for (url, address) in [
            (None, "on its Tailscale or NetBird address, port 8766"),
            (
                Some("wss://box.example.com/rho/ws"),
                "at wss://box.example.com/rho/ws",
            ),
        ] {
            let consequence = turn_on_question("box", url).consequence;
            assert!(consequence.contains(address), "{consequence}");
        }
    }
}
