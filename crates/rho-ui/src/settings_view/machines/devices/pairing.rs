//! Pairing a new device with a machine: the toolbar's Pair device… has the
//! machine's daemon mint a one-time pairing string, which the inspector
//! shows as a QR code and as text, counting down until it expires. Each
//! second it reads the machine's devices too, and closes once one it
//! didn't have shows: the device that redeemed the code.
//!
//! On a machine whose bridge is off and would listen on a private network
//! ([`WouldListen`]), Turn on… asks first, as it opens a network listener
//! ([`turn_on_question`]), then has the daemon turn it on and pairs.
//!
//! Closing the pairing doesn't end its code, which works until it expires:
//! rho-protocol has no call to withdraw one.

use std::net::IpAddr;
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
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, WeakEntity, Window,
};
use rho_ui_core::{Daemon, Network, PairedDevice, PAIRING_CODE_TTL_SECS};
use web_time::{Instant, SystemTime};

use super::super::rows::section;
use super::super::{is_bridge, list, Inspected, SettingsView};
use super::{problem_line, qr, Doing, Problem};
use crate::confirm::{Confirmation, Stakes};
use crate::machines::MachineId;
use crate::web_gaps::Gap;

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

/// The machine has no bridge running that a device could reach, and one its
/// daemon turns on would listen on a private network.
struct BridgeOff {
    /// The daemon's refusal, whose words say more, as of a bridge it can't
    /// manage.
    problem: Problem,
    would: WouldListen,
}

/// Where a bridge turned on would listen, for the places Turn on… is
/// offered for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum WouldListen {
    /// None is set up: Rho picks the machine's Tailscale or `NetBird`
    /// address ([`Daemon::listen`]).
    New,
    /// One is set up at this URL, whose host is in Tailscale's and
    /// `NetBird`'s 100.64.0.0/10.
    Overlay(String),
    /// One is set up at this URL, on the machine's loopback.
    Loopback(String),
}

impl WouldListen {
    /// Where the bridge set up at `url`, if one is, would listen; `None`
    /// for anywhere else, as on a LAN, by a name or behind a TLS proxy. A
    /// `ws://` URL's host is the address its bridge listens on.
    fn of(url: Option<String>) -> Option<Self> {
        let Some(url) = url else {
            return Some(Self::New);
        };
        let parsed = url::Url::parse(&url).ok()?;
        if parsed.scheme() != "ws" {
            return None;
        }
        let ip: IpAddr = match parsed.host()? {
            url::Host::Ipv4(ip) => ip.into(),
            url::Host::Ipv6(ip) => ip.into(),
            url::Host::Domain(_) => return None,
        };
        match Network::of(ip) {
            Network::Loopback => Some(Self::Loopback(url)),
            Network::Tailscale if ip.is_ipv4() => Some(Self::Overlay(url)),
            _ => None,
        }
    }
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
    /// the bridge off, Turn on…; or why it failed, with Retry.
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
                    .child(problem_line(id, machine, problem, &words, cx))
                    .child(h_flex().gap_2().child(again("Retry")).child(close()))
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
                            .items_start()
                            .gap_1()
                            .text_sm()
                            .text_color(muted)
                            .child(Icon::new(Lucide::Timer).small().mt_0p5().text_color(muted))
                            // Wraps beside the QR code in the narrow inspector.
                            .child(div().flex_1().min_w_0().child(expiry)),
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
    let (id, view, would) = (machine.clone(), view.clone(), off.would.clone());
    let turn_on = Button::new(SharedString::from(format!("pairing-turn-on-{machine}")))
        .outline()
        .small()
        .label("Turn on…")
        .accessibility_label(format!("Let {name} accept connections"))
        .on_click(move |_, window, cx| {
            let (id, view, asked) = (id.clone(), view.clone(), would.clone());
            turn_on_question(&name, &would).ask(window, cx, move |_, cx| {
                let _ = view.update(cx, |this, cx| this.turn_on_bridge(&id, asked, cx));
            });
        });
    let words = off.problem.words(label, &Doing::Pair);
    let id = SharedString::from(format!("pairing-problem-{machine}"));
    v_flex()
        .gap_2()
        .child(problem_line(id, machine, &off.problem, &words, cx))
        .child(h_flex().gap_2().child(turn_on).child(close))
        .into_any_element()
}

/// Asks before turning on the bridge of the machine called `label`, saying
/// where it `would` listen, who reaches it there and what lets them in.
fn turn_on_question(label: &str, would: &WouldListen) -> Confirmation {
    let at = match would {
        WouldListen::New => "on its Tailscale or NetBird address, port 8766".to_owned(),
        WouldListen::Overlay(url) | WouldListen::Loopback(url) => format!("at {url}"),
    };
    Confirmation {
        icon: Lucide::Globe,
        stakes: Stakes::Change,
        title: format!("Let {label} accept connections?").into(),
        consequence: format!("{label} will listen {at}, now and after each restart. Only paired devices and linked machines get in.").into(),
        confirm: "Turn on".into(),
    }
}

pub(in super::super) fn turn_on_for_join(
    via: &MachineId,
    peer: &rho_ui_core::DaemonId,
    machines: &crate::machines::Machines,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> Option<Button> {
    let would = WouldListen::of(machines.bridge_url(via).map(str::to_owned))?;
    let label = list::spoken_label(via, cx);
    let (via, view) = (via.clone(), view.clone());
    Some(
        Button::new(SharedString::from(format!("join-turn-on-{peer}")))
            .outline()
            .small()
            .label("Turn on…")
            .on_click(move |_, window, cx| {
                let (via, view, asked) = (via.clone(), view.clone(), would.clone());
                turn_on_question(&label, &would).ask(window, cx, move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        let Some(daemon) = this.machines.links.daemon(&via, cx) else {
                            return;
                        };
                        let machines = this.machine_list.clone();
                        cx.spawn(async move |_, cx| {
                            let failure = if would_listen(&daemon).await == Some(asked) {
                                daemon.listen().await.err().map(|why| why.to_string())
                            } else {
                                Some("Address changed".to_owned())
                            };
                            machines.update(cx, |machines, cx| {
                                drop(machines.read_links(&via, &daemon, cx));
                                machines.listener_result(&via, &daemon, failure.as_deref(), cx);
                            });
                        })
                        .detach();
                    });
                });
            }),
    )
}

/// Why `daemon` minted nothing: its bridge is off and it can turn it on
/// where [`WouldListen`] allows, or else `problem`.
async fn refused(daemon: &Daemon, problem: Problem) -> Minted {
    if matches!(problem, Problem::NoBridge(_)) && daemon.info().links_machines() {
        // Asked now, so the question names the address the bridge will have.
        if let Some(would) = would_listen(daemon).await {
            return Minted::BridgeOff(BridgeOff { problem, would });
        }
    }
    Minted::Failed(problem)
}

/// Where `daemon`'s bridge would listen if turned on now, if it says and
/// [`WouldListen`] allows it.
async fn would_listen(daemon: &Daemon) -> Option<WouldListen> {
    WouldListen::of(daemon.mesh().await.ok()?.url)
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
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| this.pair_shown_machine(window, cx));
            })
    }

    /// Pair device…: shows the machine the inspector shows, or this
    /// machine, with a pairing for it, unless one still works there.
    fn pair_shown_machine(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let machine = self
            .machines
            .inspected
            .as_ref()
            .and_then(Inspected::machine)
            .cloned()
            .unwrap_or_else(MachineId::local);
        if is_bridge(&machine, cx) && Gap::Bridge.stops(window, cx) {
            return;
        }
        self.open_panel(Inspected::Machine(machine.clone()), cx);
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

    /// Has `machine`'s daemon turn its bridge on, unless by now it would
    /// listen elsewhere than `asked`, which the user said yes to. Then pairs,
    /// whether or not it did, if its pairing has no code yet: a refusal says
    /// how it is now. It runs on after Settings closes, as the user confirmed
    /// it; what the daemon said of it shows with the machine while Settings
    /// stays open.
    fn turn_on_bridge(
        &mut self,
        machine: &MachineId,
        asked: WouldListen,
        cx: &mut Context<'_, Self>,
    ) {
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
            let on = if would_listen(&daemon).await == Some(asked) {
                Some(daemon.listen().await)
            } else {
                None
            };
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
                        Some(Ok(on)) => {
                            known.bridge_notes = on.notes.into_iter().map(Into::into).collect();
                        }
                        Some(Err(error)) => {
                            let problem = Problem::Failed(error.to_string().into());
                            known.failed = Some((Doing::TurnOnBridge, problem));
                        }
                        None => {}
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

    /// Turn on… is offered only for a bridge that would listen on a private
    /// network.
    #[test]
    fn a_bridge_turns_on_only_on_a_private_network() {
        assert_eq!(WouldListen::of(None), Some(WouldListen::New));
        for url in [
            // The ends of 100.64.0.0/10.
            "ws://100.64.0.0:8766/ws",
            "ws://100.127.255.255:8766/ws",
        ] {
            let would = WouldListen::of(Some(url.to_owned()));
            assert_eq!(would, Some(WouldListen::Overlay(url.to_owned())));
        }
        for url in ["ws://127.0.0.1:8766/ws", "ws://[::1]:8766/ws"] {
            let would = WouldListen::of(Some(url.to_owned()));
            assert_eq!(would, Some(WouldListen::Loopback(url.to_owned())));
        }
        for url in [
            "ws://100.63.255.255:8766/ws",
            "ws://100.128.0.0:8766/ws",
            "ws://192.168.1.20:8766/ws",
            "ws://0.0.0.0:8766/ws",
            "ws://[fd7a:115c:a1e0::1]:8766/ws",
            "ws://box.tail1234.ts.net:8766/ws",
            "ws://localhost:8766/ws",
            "wss://box.example.com/rho/ws",
            "wss://100.64.0.7/ws",
            "100.64.0.7:8766",
        ] {
            assert_eq!(WouldListen::of(Some(url.to_owned())), None, "{url}");
        }
    }

    /// The question names where a stopped bridge would listen again, and
    /// who reaches it there.
    #[test]
    fn turning_on_a_stopped_bridge_says_where_and_for_whom() {
        let url = "ws://100.64.0.7:8767/ws".to_owned();
        for (would, who) in [
            (
                WouldListen::Overlay(url.clone()),
                "Anything on that network",
            ),
            (WouldListen::Loopback(url.clone()), "Only programs on box"),
        ] {
            let consequence = turn_on_question("box", &would).consequence;
            assert!(consequence.contains(&url), "{consequence}");
            assert!(consequence.contains(who), "{consequence}");
        }
    }
}
