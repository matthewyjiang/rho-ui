//! The devices paired with each machine, on the Machines page: phones and
//! other apps that reach the machine's daemon over its bridge with a token
//! of their own. The list nests each machine's devices under its row
//! ([`nested`]); the inspector lists them with Unpair, and holds the
//! pairing the toolbar's Pair device… opened: a one-time pairing string, as
//! a QR code and as text, until it expires ([`SettingsView::device_sections`]).
//!
//! The page reads each connected machine's devices while it is drawn
//! ([`SettingsView::watch_devices`]), every [`IDLE`], and the machine being
//! paired every [`PAIRING_TICK`], so the device that redeems the code shows
//! within a second, and the pairing closes as it does. A daemon says
//! nothing when a device pairs, so the page polls.

mod qr;

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariant, ButtonVariants as _},
    clipboard::Clipboard,
    dialog::DialogEntrance,
    h_flex,
    spinner::Spinner,
    tag::Tag,
    v_flex, ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, WeakEntity, Window,
};
use rho_ui_core::{Daemon, Device, DeviceError, PairedDevice};
use web_time::Instant;

use super::rows::section;
use super::{list, Inspected, SettingsView};
use crate::{design::space, machines::MachineId, rho_settings::RhoSettings, time};

/// How often the page reads each connected machine's devices while it is
/// drawn: a device's "last seen" moves about once a minute while it is
/// connected (rho-protocol's `Device::last_seen`), so a read every half
/// minute keeps it, and "Connected", at most that stale.
const IDLE: Duration = Duration::from_secs(30);

/// How often the page reads the devices of the machine being paired, and
/// counts the code's time down: the countdown shows seconds.
const PAIRING_TICK: Duration = Duration::from_secs(1);

/// A pairing's QR code, a side: 192 px at the default text size holds a
/// pairing string's ~57 modules, quiet zone included, at 3 screen pixels
/// each at 1x and 6 at 2x, which a phone's camera reads from across a desk.
const QR_SIDE: Rems = Rems(12.);

/// What sets a bridge up, for a machine that has none.
const BRIDGE_SETUP: &str = "rho daemon bridge setup";

/// The page's devices: each machine's as last read, the pairing open, and
/// the reads under way.
pub(super) struct DeviceFields {
    /// Each connected machine's devices, once read.
    read: HashMap<MachineId, Read>,
    /// The read under way of each machine's devices.
    reading: HashMap<MachineId, Task<()>>,
    /// The one pairing open, if any.
    pairing: Option<Pairing>,
    /// Why the last unpair on a machine failed, until the next.
    unpair_failed: Option<(MachineId, SharedString)>,
    /// Whether the page was drawn since the poll last looked.
    drawn: bool,
    /// Reads the devices while the page is drawn.
    poll: Option<Task<()>>,
    rho_settings: Entity<RhoSettings>,
    _connected: Subscription,
}

/// What a read of a machine's devices found.
enum Read {
    Listed(Vec<PairedDevice>),
    Failed(Problem),
}

/// Why a machine listed, paired or unpaired no device.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Problem {
    /// Its Rho is from before paired devices.
    Unserved,
    /// It has no bridge set up for a device to reach.
    NoBridge,
    /// Anything else, in the daemon's words.
    Failed(SharedString),
}

impl From<DeviceError> for Problem {
    fn from(error: DeviceError) -> Self {
        match error {
            DeviceError::Unserved => Self::Unserved,
            DeviceError::NoBridge(_) => Self::NoBridge,
            DeviceError::Daemon(error) => Self::Failed(error.to_string().into()),
        }
    }
}

/// A pairing opened for one machine.
struct Pairing {
    machine: MachineId,
    minted: Minted,
    _minting: Task<()>,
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
    /// When it stops working, on the app's clock, which UI tests drive.
    expires: Instant,
    /// The devices paired as it was minted: one not among them redeemed it.
    before: Vec<(String, Option<u64>)>,
}

impl Code {
    /// How long it still works, as of `now`; `None` once it doesn't.
    fn left(&self, now: Instant) -> Option<Duration> {
        let left = self.expires.saturating_duration_since(now);
        (!left.is_zero()).then_some(left)
    }

    /// Whether a device in `listed` redeemed it.
    fn redeemed(&self, listed: &[PairedDevice]) -> bool {
        listed
            .iter()
            .any(|device| !self.before.contains(&paired_as(device)))
    }
}

/// A device as [`Code::before`] tells it apart: by name and when it got
/// its token, as a device paired again under its old name gets a new one.
fn paired_as(device: &PairedDevice) -> (String, Option<u64>) {
    (device.device.name.clone(), device.device.paired_at)
}

impl DeviceFields {
    pub(super) fn new(
        rho_settings: &Entity<RhoSettings>,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        // A machine that connects is read at once; one gone is forgotten.
        let connected = cx.observe(rho_settings, |this, _, cx| this.follow_connections(cx));
        Self {
            read: HashMap::new(),
            reading: HashMap::new(),
            pairing: None,
            unpair_failed: None,
            drawn: false,
            poll: None,
            rho_settings: rho_settings.clone(),
            _connected: connected,
        }
    }

    /// The pairing open for `machine`, if one is.
    fn pairing_of(&self, machine: &MachineId) -> Option<&Pairing> {
        self.pairing
            .as_ref()
            .filter(|pairing| pairing.machine == *machine)
    }

    fn daemon(&self, machine: &MachineId, cx: &App) -> Option<Daemon> {
        self.rho_settings.read(cx).daemon(machine)
    }

    fn connected(&self, cx: &App) -> Vec<MachineId> {
        self.rho_settings.read(cx).machines().cloned().collect()
    }
}

impl SettingsView {
    /// Notes the page is drawn, and starts reading the devices if nothing
    /// does: the Machines page calls it as it draws.
    pub(super) fn watch_devices(&mut self, cx: &mut Context<'_, Self>) {
        let devices = &mut self.machines.devices;
        devices.drawn = true;
        if devices.poll.is_some() {
            return;
        }
        devices.poll = Some(cx.spawn(async move |this, cx| loop {
            let Ok(Some(wait)) = this.update(cx, Self::poll_devices) else {
                break;
            };
            cx.background_executor().timer(wait).await;
        }));
    }

    /// Starts the poll over, at once, as a pairing starts counting down.
    fn restart_device_poll(&mut self, cx: &mut Context<'_, Self>) {
        self.machines.devices.poll = None;
        self.watch_devices(cx);
    }

    /// One turn of the poll: reads the devices, and says how long until
    /// the next, or `None` to stop, as the page wasn't drawn since the last.
    /// Each turn draws the page again, which notes it is still shown.
    fn poll_devices(&mut self, cx: &mut Context<'_, Self>) -> Option<Duration> {
        let devices = &mut self.machines.devices;
        if !std::mem::take(&mut devices.drawn) {
            devices.poll = None;
            return None;
        }
        cx.notify();
        let now = cx.background_executor().now();
        let counting = devices
            .pairing
            .as_ref()
            .and_then(|pairing| match &pairing.minted {
                Minted::Code(code) => code.left(now).map(|_| pairing.machine.clone()),
                Minted::Waiting | Minted::Failed(_) => None,
            });
        if let Some(machine) = counting {
            self.read_devices(&machine, cx);
            return Some(PAIRING_TICK);
        }
        for machine in devices.connected(cx) {
            self.read_devices(&machine, cx);
        }
        Some(IDLE)
    }

    /// Reads each machine that connected since, and forgets what was read
    /// of each that no longer is.
    fn follow_connections(&mut self, cx: &mut Context<'_, Self>) {
        let devices = &mut self.machines.devices;
        let connected = devices.connected(cx);
        let had = devices.read.len();
        devices
            .read
            .retain(|machine, _| connected.contains(machine));
        devices
            .reading
            .retain(|machine, _| connected.contains(machine));
        if devices.read.len() != had {
            cx.notify();
        }
        let unread: Vec<MachineId> = connected
            .into_iter()
            .filter(|machine| {
                !devices.read.contains_key(machine) && !devices.reading.contains_key(machine)
            })
            .collect();
        for machine in &unread {
            self.read_devices(machine, cx);
        }
    }

    /// Reads `machine`'s devices, in place of any read under way. A pairing
    /// open for it closes once a device it didn't have shows.
    fn read_devices(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let Some(daemon) = self.machines.devices.daemon(machine, cx) else {
            return;
        };
        let id = machine.clone();
        let task = cx.spawn(async move |this, cx| {
            let read = match daemon.devices().await {
                Ok(devices) => Read::Listed(devices),
                Err(error) => Read::Failed(error.into()),
            };
            let _ = this.update(cx, |this, cx| {
                let devices = &mut this.machines.devices;
                devices.reading.remove(&id);
                let redeemed = match (&read, devices.pairing_of(&id)) {
                    (
                        Read::Listed(listed),
                        Some(Pairing {
                            minted: Minted::Code(code),
                            ..
                        }),
                    ) => code.redeemed(listed),
                    _ => false,
                };
                if redeemed {
                    devices.pairing = None;
                }
                devices.read.insert(id, read);
                cx.notify();
            });
        });
        self.machines.devices.reading.insert(machine.clone(), task);
    }

    /// Pair device…: shows the machine the inspector shows, or this
    /// machine, with a pairing for it, unless one still works there.
    fn pair_shown_machine(&mut self, cx: &mut Context<'_, Self>) {
        let machine = match &self.machines.inspected {
            Inspected::Machine(id) => id.clone(),
            Inspected::AddMachine | Inspected::Sync => MachineId::local(),
        };
        self.inspect(Inspected::Machine(machine.clone()), cx);
        let now = cx.background_executor().now();
        let working = self
            .machines
            .devices
            .pairing_of(&machine)
            .is_some_and(|pairing| match &pairing.minted {
                Minted::Waiting => true,
                Minted::Code(code) => code.left(now).is_some(),
                Minted::Failed(_) => false,
            });
        if !working {
            self.pair(&machine, cx);
        }
    }

    /// Opens a pairing for `machine`, in place of any open: has its daemon
    /// mint a code, and reads its devices to tell the one that redeems it.
    fn pair(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let daemon = self.machines.devices.daemon(machine, cx);
        let id = machine.clone();
        let minting = cx.spawn(async move |this, cx| {
            let minted = match daemon {
                Some(daemon) => Self::mint(&daemon).await,
                None => Err(Problem::Failed("it isn't connected".into())),
            };
            let _ = this.update(cx, |this, cx| {
                let now = cx.background_executor().now();
                let code = minted.map(|(pairing, left, modules, before)| Code {
                    pairing,
                    modules: Rc::new(modules),
                    expires: now + left,
                    before,
                });
                this.minted(&id, code, cx);
            });
        });
        self.machines.devices.pairing = Some(Pairing {
            machine: machine.clone(),
            minted: Minted::Waiting,
            _minting: minting,
        });
        cx.notify();
    }

    /// Has `daemon` mint a pairing: its string, how long it works, its QR
    /// code, and the devices paired before it.
    async fn mint(
        daemon: &Daemon,
    ) -> Result<
        (
            SharedString,
            Duration,
            qr::Modules,
            Vec<(String, Option<u64>)>,
        ),
        Problem,
    > {
        let minted = daemon.pair_device().await?;
        let modules = qr::Modules::of(&minted.pairing)
            .ok_or_else(|| Problem::Failed("its pairing string is too long".into()))?;
        let before = daemon.devices().await?.iter().map(paired_as).collect();
        // The daemon's clock says when it expires: on another machine's,
        // seconds off at most.
        let now = u64::try_from(time::now_unix()).unwrap_or_default();
        let left = Duration::from_secs(minted.expires_at.saturating_sub(now));
        Ok((minted.pairing.into(), left, modules, before))
    }

    /// The pairing for `machine` minted `code`, or why it didn't.
    fn minted(
        &mut self,
        machine: &MachineId,
        code: Result<Code, Problem>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(pairing) = self.machines.devices.pairing.as_mut() else {
            return;
        };
        if pairing.machine != *machine {
            return;
        }
        pairing.minted = match code {
            Ok(code) => Minted::Code(code),
            Err(problem) => Minted::Failed(problem),
        };
        self.restart_device_poll(cx);
        cx.notify();
    }

    /// Closes the pairing open. Its code still works until it expires.
    fn close_pairing(&mut self, cx: &mut Context<'_, Self>) {
        if self.machines.devices.pairing.take().is_some() {
            cx.notify();
        }
    }

    /// Unpairs device `name` from `machine`, then reads its devices again.
    /// It runs on after the page closes: the user confirmed it.
    fn unpair(&mut self, machine: &MachineId, name: String, cx: &mut Context<'_, Self>) {
        let Some(daemon) = self.machines.devices.daemon(machine, cx) else {
            return;
        };
        self.machines.devices.unpair_failed = None;
        let id = machine.clone();
        cx.spawn(async move |this, cx| {
            let unpaired = daemon.revoke_device(&name).await;
            let _ = this.update(cx, |this, cx| {
                match unpaired {
                    Ok(_) => this.read_devices(&id, cx),
                    Err(error) => {
                        let label = list::label(&id, cx);
                        let failed = format!("Couldn't unpair {name}");
                        let why = Problem::from(error).words(&label, &failed);
                        this.machines.devices.unpair_failed = Some((id, why.into()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What the inspector shows of `machine`'s devices, under its head:
    /// its devices, or why there are none to show, then the pairing open
    /// for it.
    pub(super) fn device_sections(
        &self,
        machine: &MachineId,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let devices = &self.machines.devices;
        let view = cx.entity().downgrade();
        let label = list::label(machine, cx);
        let pairing = devices.pairing_of(machine);
        let mut rows: Vec<AnyElement> = Vec::new();
        match devices.read.get(machine) {
            Some(Read::Listed(listed)) => {
                let revokes = devices
                    .daemon(machine, cx)
                    .is_none_or(|daemon| daemon.info().revokes_on_the_bridge());
                rows.extend(listed.iter().map(|device| {
                    let unpair = Unpair {
                        machine: machine.clone(),
                        machine_label: label.clone(),
                        device: device.clone(),
                        revokes,
                    };
                    device_row(machine, device, unpair, &view, cx)
                }));
            }
            Some(Read::Failed(problem)) => {
                // Said once, by the pairing, when it failed the same way.
                let said = pairing.is_some_and(
                    |pairing| matches!(&pairing.minted, Minted::Failed(failed) if failed == problem),
                );
                if !said {
                    let failed = "Couldn't read its devices";
                    rows.push(problem_line(machine, problem, &label, failed, cx));
                }
            }
            None => {}
        }
        if let Some((_, why)) = devices
            .unpair_failed
            .as_ref()
            .filter(|(failed, _)| failed == machine)
        {
            let id = SharedString::from(format!("unpair-failed-{machine}"));
            rows.push(failure(id, why.clone(), cx));
        }
        let listed = (!rows.is_empty()).then(|| {
            section(
                SharedString::from(format!("machine-devices-{machine}")),
                Some("Devices".into()),
                rows,
            )
            .into_any_element()
        });
        let pairing = pairing.map(|pairing| {
            section(
                SharedString::from(format!("machine-pairing-{machine}")),
                Some("Pair a phone".into()),
                [pairing_body(machine, pairing, &label, &view, cx)],
            )
            .into_any_element()
        });
        listed.into_iter().chain(pairing).collect()
    }

    /// The toolbar's Pair device…, which pairs a device with the machine
    /// the inspector shows.
    pub(super) fn pair_device_tool(cx: &mut Context<'_, Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        Button::new("machines-pair")
            .outline()
            .icon(Lucide::Smartphone)
            .label("Pair device…")
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, Self::pair_shown_machine);
            })
    }
}

/// `machine`'s devices, under its row in the list: each one's name, and
/// whether it is connected or when it was last seen. Nothing while they
/// aren't read, or couldn't be: the inspector says why.
pub(super) fn nested(
    machine: &MachineId,
    devices: &DeviceFields,
    cx: &App,
) -> Option<impl IntoElement> {
    let Some(Read::Listed(listed)) = devices.read.get(machine) else {
        return None;
    };
    if listed.is_empty() {
        return None;
    }
    let now = time::now_unix();
    let muted = cx.theme().muted_foreground;
    Some(
        v_flex()
            // Under the machine's name, past its icon.
            .pl(rems(2.75))
            .pr_2()
            .pb_1()
            .gap_1()
            .children(listed.iter().map(|paired| {
                let device = &paired.device;
                let seen = seen(device, now);
                h_flex()
                    .id(SharedString::from(format!(
                        "machine-device-{machine}={}",
                        device.name
                    )))
                    .test_support()
                    .aria_label(SharedString::from(format!("{}, {seen}", device.name)))
                    .min_w_0()
                    .gap_2()
                    .text_sm()
                    .child(Icon::new(icon(device)).xsmall().text_color(muted))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().min_w_0().truncate().child(device.name.clone()))
                            .child(status(device, seen, cx).text_xs()),
                    )
            })),
    )
}

/// Whether `device` is connected, or when it was last seen, as of `now`.
fn seen(device: &Device, now: i64) -> String {
    if device.connected {
        return "Connected".to_owned();
    }
    let Some(at) = device.last_seen else {
        return "Never connected".to_owned();
    };
    match time::relative_age(now - i64::try_from(at).unwrap_or(i64::MAX)).as_str() {
        "now" => "Last seen just now".to_owned(),
        age => format!("Last seen {age} ago"),
    }
}

/// `seen`, in green while connected, with a bell where `device` takes
/// notifications.
fn status(device: &Device, seen: String, cx: &App) -> Div {
    let theme = cx.theme();
    let color = if device.connected {
        theme.success
    } else {
        theme.muted_foreground
    };
    h_flex()
        .min_w_0()
        .gap_1()
        .text_color(color)
        .child(div().min_w_0().truncate().child(seen))
        .children(device.push.is_some().then(|| {
            Icon::new(Lucide::Bell)
                .xsmall()
                .text_color(theme.muted_foreground)
        }))
}

/// A phone's icon for a device that said it runs a phone's OS, and a
/// computer's for any other.
fn icon(device: &Device) -> Lucide {
    match device.platform.as_deref() {
        Some("ios" | "ipados" | "android") => Lucide::Smartphone,
        _ => Lucide::Laptop,
    }
}

/// What Unpair needs to ask before it unpairs a device.
#[derive(Clone)]
struct Unpair {
    machine: MachineId,
    machine_label: SharedString,
    device: PairedDevice,
    /// Whether the machine's daemon deletes the device's token where its
    /// bridge reads it, so the device loses access at once.
    revokes: bool,
}

/// `paired`'s row in the inspector: its icon and name, "This device" on
/// the one this app reaches the machine through, how it is doing, and
/// Unpair.
fn device_row(
    machine: &MachineId,
    paired: &PairedDevice,
    unpair: Unpair,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> AnyElement {
    let device = &paired.device;
    let muted = cx.theme().muted_foreground;
    let name = h_flex()
        .min_w_0()
        .gap_2()
        .child(div().min_w_0().truncate().child(device.name.clone()))
        .children(paired.this_device.then(|| {
            Tag::secondary()
                .small()
                .flex_shrink_0()
                .child("This device")
        }));
    let seen = seen(device, time::now_unix());
    let view = view.clone();
    h_flex()
        .id(SharedString::from(format!(
            "device-{machine}={}",
            device.name
        )))
        .test_support()
        .aria_label(SharedString::from(format!("{}, {seen}", device.name)))
        .w_full()
        .gap_3()
        .child(Icon::new(icon(device)).text_color(muted))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::PART)
                .child(name)
                .child(status(device, seen, cx).text_sm()),
        )
        .child(
            Button::new(SharedString::from(format!(
                "unpair-{machine}={}",
                device.name
            )))
            .outline()
            .small()
            .label("Unpair")
            .accessibility_label(format!(
                "Unpair {} from {}",
                device.name,
                list::spoken_label(machine, cx)
            ))
            .on_click(move |_, window, cx| confirm_unpair(&unpair, &view, window, cx)),
        )
        .into_any_element()
}

/// Asks before unpairing `unpair`'s device, saying it loses access, or may
/// keep it where the machine's Rho is older; Unpair unpairs it.
fn confirm_unpair(
    unpair: &Unpair,
    view: &WeakEntity<SettingsView>,
    window: &mut Window,
    cx: &mut App,
) {
    let (unpair, view) = (unpair.clone(), view.clone());
    window.open_alert_dialog(cx, move |alert, _, cx| {
        let Unpair {
            machine,
            machine_label,
            device,
            revokes,
        } = unpair.clone();
        let name = device.device.name;
        let who = if device.this_device {
            "This device".to_owned()
        } else {
            name.clone()
        };
        let mut effect = if revokes {
            format!("{who} loses access to {machine_label} within seconds.")
        } else {
            format!(
                "Rho on {machine_label} is older: {who} may keep access until Rho there is updated."
            )
        };
        if device.this_device {
            effect.push_str(" Rho UI needs a new pairing string to reach it again.");
        }
        let view = view.clone();
        alert
            .entrance(DialogEntrance::Fade)
            .icon(Icon::new(Lucide::Unlink).text_color(cx.theme().danger))
            .title(format!("Unpair {name}?"))
            .description(effect)
            .confirm()
            .ok_text("Unpair")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, _, cx| {
                let (machine, name) = (machine.clone(), name.clone());
                let _ = view.update(cx, |this, cx| this.unpair(&machine, name, cx));
                true
            })
    });
}

impl Problem {
    /// What the page says of it on the machine called `label`; `failed`
    /// begins the words of any other failure.
    fn words(&self, label: &str, failed: &str) -> String {
        match self {
            Self::Unserved => format!("Update Rho on {label} to pair devices."),
            Self::NoBridge => {
                format!("{label} isn't listening for devices yet. Set it up in a terminal there:")
            }
            Self::Failed(why) => format!("{failed}: {why}"),
        }
    }
}

/// `problem` on `machine`, called `label`, in a line; with the command to
/// run where it has no bridge.
fn problem_line(
    machine: &MachineId,
    problem: &Problem,
    label: &str,
    failed: &str,
    cx: &App,
) -> AnyElement {
    let words = problem.words(label, failed);
    let id = SharedString::from(format!("devices-problem-{machine}"));
    if let Problem::Failed(_) = problem {
        return failure(id, words.into(), cx);
    }
    let line = div()
        .id(id)
        .test_support()
        .aria_label(SharedString::from(words.clone()))
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(words);
    v_flex()
        .gap_1()
        .child(line)
        .children((*problem == Problem::NoBridge).then(|| setup_command(machine, cx)))
        .into_any_element()
}

/// `why` something failed, in the danger colour.
fn failure(id: SharedString, why: SharedString, cx: &App) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .aria_label(why.clone())
        .text_sm()
        .text_color(cx.theme().danger)
        .child(why)
        .into_any_element()
}

/// [`BRIDGE_SETUP`], with a button to copy it.
fn setup_command(machine: &MachineId, cx: &App) -> AnyElement {
    h_flex()
        .gap_1()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .font_family(cx.theme().mono_font_family.clone())
                .child(BRIDGE_SETUP),
        )
        .child(
            Clipboard::new(SharedString::from(format!("copy-bridge-setup-{machine}")))
                .value(BRIDGE_SETUP)
                .tooltip("Copy")
                .accessibility_label(list::control_name("Copy", machine, cx)),
        )
        .into_any_element()
}

/// What a pairing for `machine`, called `label`, shows: its QR code and
/// string, counting down; once expired, New code; or why it failed, with
/// Try again.
fn pairing_body(
    machine: &MachineId,
    pairing: &Pairing,
    label: &str,
    view: &WeakEntity<SettingsView>,
    cx: &App,
) -> AnyElement {
    let cancel = |text: &'static str| {
        let view = view.clone();
        Button::new(SharedString::from(format!("pairing-cancel-{machine}")))
            .ghost()
            .small()
            .label(text)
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
    let muted = cx.theme().muted_foreground;
    let code = match &pairing.minted {
        Minted::Waiting => return Spinner::new().small().into_any_element(),
        Minted::Failed(problem) => {
            return v_flex()
                .gap_2()
                .child(problem_line(machine, problem, label, "Couldn't pair", cx))
                .child(
                    h_flex()
                        .gap_2()
                        .child(again("Try again"))
                        .child(cancel("Close")),
                )
                .into_any_element();
        }
        Minted::Code(code) => code,
    };
    let Some(left) = code.left(cx.background_executor().now()) else {
        return v_flex()
            .gap_2()
            .child(
                div()
                    .id(SharedString::from(format!("pairing-expired-{machine}")))
                    .test_support()
                    .text_sm()
                    .text_color(muted)
                    .child("This code expired."),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(again("New code"))
                    .child(cancel("Cancel")),
            )
            .into_any_element();
    };
    open_code(machine, code, left, cancel("Cancel"), cx)
}

/// `code`, which works for `left` yet: as a QR code and as text, with
/// Copy, counting down, and `cancel`.
fn open_code(
    machine: &MachineId,
    code: &Code,
    left: Duration,
    cancel: Button,
    cx: &App,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let expiry = format!("Works once · expires in {}", countdown(left));
    let string = h_flex()
        .w_full()
        .gap_1()
        .px_2()
        .py_1()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .id(SharedString::from(format!("pairing-string-{machine}")))
                .test_support()
                .aria_label(code.pairing.clone())
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
                .font_family(cx.theme().mono_font_family.clone())
                .child(code.pairing.clone()),
        )
        .child(
            Clipboard::new(SharedString::from(format!("pairing-copy-{machine}")))
                .value(code.pairing.clone())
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
                .rounded(cx.theme().radius)
                .overflow_hidden()
                .child(qr::code(Rc::clone(&code.modules), QR_SIDE)),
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
                .child(h_flex().child(cancel)),
        )
        .into_any_element()
}

/// `left` as minutes and seconds, rounded up, as a countdown shows it:
/// "9:41".
fn countdown(left: Duration) -> String {
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
