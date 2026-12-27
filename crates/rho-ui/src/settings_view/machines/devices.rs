//! The devices paired with each machine, on the Machines page: phones and
//! other apps that reach the machine's daemon over its bridge with a token
//! of their own. The list nests each machine's devices under its row
//! ([`nested`]); the inspector shows them with Revoke ▾ below the pairing the
//! toolbar's Pair device… opened ([`pairing`]),
//! [`SettingsView::device_sections`].
//!
//! While Settings is open, each connected machine's devices are read at
//! once, then every [`IDLE`]; the machine being paired is read each second
//! besides, as [`pairing`] says. A daemon says nothing when a device pairs,
//! so the page polls. A slow machine holds up no other: each machine's
//! reads run on their own, one at a time.

mod everywhere;
pub(super) mod pairing;
mod qr;
mod vouched;

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, tag::Tag, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{
    div, rems, AnyElement, App, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, WeakEntity, Window,
};
use rho_ui_core::{
    Daemon, Device, DeviceError, DeviceKind, PairedDevice, PendingRevoke, ServiceState,
};

use self::pairing::Pairing;
use super::rows::section;
use super::{is_bridge, list, SettingsView};
use crate::code_spans;
use crate::confirm::{Confirmation, Stakes};
use crate::{
    design::space,
    machines::{MachineId, Machines},
    rho_settings::RhoSettings,
    time,
    updates::UpdateRho,
};

/// How often each connected machine's devices are read while Settings is
/// open: a device's "last seen" moves about once a minute while it is
/// connected (rho-protocol's `Device::last_seen`), so a read every half
/// minute keeps it, and "Connected", at most that stale.
const IDLE: Duration = Duration::from_secs(30);

/// The page's devices: what is known of each connected machine's, and the
/// pairing open.
pub(super) struct DeviceFields {
    machines: HashMap<MachineId, MachineDevices>,
    /// The one pairing open, if any.
    pairing: Option<Pairing>,
    /// What the next machine to connect is known by, in [`MachineDevices::connection`].
    next_connection: u64,
    rho_settings: Entity<RhoSettings>,
    _poll: Task<()>,
    _connected: Subscription,
}

/// What is known of one connected machine's devices. One read runs at a
/// time, so the reads land in the order asked: one asked while another
/// runs follows it, as after an unpair.
struct MachineDevices {
    /// Which connection to the machine this is about: a read from an
    /// earlier one is dropped.
    connection: u64,
    /// What the last read found; `None` until one lands.
    read: Option<Read>,
    /// Whether a read runs.
    reading: bool,
    /// Whether another read was asked for while one ran.
    again: bool,
    /// What last failed of what a person asked of its devices, and why,
    /// until they ask again.
    failed: Option<(Doing, Problem)>,
    /// What its daemon said a person should know of the bridge it turned
    /// on, such as a firewall that blocks it.
    bridge_notes: Vec<SharedString>,
    /// The revokes it sent everywhere that linked machines have yet to
    /// make, as last read (rho 3.19 on).
    revokes: Vec<PendingRevoke>,
}

impl MachineDevices {
    /// Forgets why its bridge couldn't be turned on, if that failed last.
    fn forget_turn_on_failure(&mut self) {
        self.failed
            .take_if(|(doing, _)| *doing == Doing::TurnOnBridge);
    }
}

/// What a read of a machine's devices found.
enum Read {
    Listed(Vec<PairedDevice>),
    Failed(Problem),
}

impl From<Result<Vec<PairedDevice>, DeviceError>> for Read {
    fn from(read: Result<Vec<PairedDevice>, DeviceError>) -> Self {
        match read {
            // A linked machine's token is a device too; the graph draws it
            // as the link instead.
            Ok(devices) => Self::Listed(
                devices
                    .into_iter()
                    .filter(|paired| paired.device.kind != Some(DeviceKind::Peer))
                    .collect(),
            ),
            Err(error) => Self::Failed(error.into()),
        }
    }
}

/// Why a machine listed, paired or unpaired no device.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Problem {
    /// Its Rho is from before paired devices; that stays so until it
    /// connects again, to an updated daemon.
    Unserved,
    /// It has no bridge running that a device could reach, in the daemon's
    /// words, which say what to do there.
    NoBridge(SharedString),
    /// Anything else, in the daemon's words.
    Failed(SharedString),
}

impl From<DeviceError> for Problem {
    fn from(error: DeviceError) -> Self {
        match error {
            DeviceError::Unserved => Self::Unserved,
            DeviceError::NoBridge(why) => Self::NoBridge(why.into()),
            DeviceError::Daemon(error) => Self::Failed(error.to_string().into()),
        }
    }
}

/// What failed, for the words that say so.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Doing {
    Read,
    Pair,
    /// Turning on its bridge, to pair one.
    TurnOnBridge,
    /// Revoking the device named so, on the machine.
    Revoke(String),
    /// Revoking it on every linked machine.
    RevokeEverywhere(String),
    /// Changing whether the machine takes vouched devices.
    Vouches,
    /// Dismissing the revoke of the device named so that a machine
    /// unlinked first never made.
    Dismiss(String),
}

impl Problem {
    /// What the page says of it on the machine called `label`, as `doing`
    /// failed. [`Problem::NoBridge`]'s details go under it.
    fn words(&self, label: &str, doing: &Doing) -> String {
        match (self, doing) {
            (Self::Unserved, Doing::Read | Doing::Pair) => {
                format!("Update Rho on {label} to pair devices.")
            }
            (Self::Unserved, _) => format!("Update Rho on {label} to revoke devices."),
            (Self::NoBridge(_), _) => format!("{label} isn't listening for devices."),
            (Self::Failed(why), Doing::Read) => format!("Couldn't read its devices: {why}"),
            (Self::Failed(why), Doing::Pair) => format!("Couldn't pair: {why}"),
            (Self::Failed(why), Doing::TurnOnBridge) => {
                format!("Couldn't turn on {label}'s bridge: {why}")
            }
            (Self::Failed(why), Doing::Revoke(name)) => format!("Couldn't revoke {name}: {why}"),
            (Self::Failed(why), Doing::RevokeEverywhere(name)) => {
                format!("Couldn't revoke {name} everywhere: {why}")
            }
            (Self::Failed(why), Doing::Vouches) => {
                format!("Couldn't change whether it takes vouched devices: {why}")
            }
            (Self::Failed(why), Doing::Dismiss(name)) => {
                format!("Couldn't dismiss {name}'s revoke: {why}")
            }
        }
    }
}

impl DeviceFields {
    pub(super) fn new(
        rho_settings: &Entity<RhoSettings>,
        cx: &mut Context<'_, SettingsView>,
    ) -> Self {
        // A machine that connects is read at once; one gone is forgotten.
        let connected = cx.observe(rho_settings, |this, _, cx| this.follow_connections(cx));
        let poll = cx.spawn(async move |this, cx| loop {
            let polled = this.update(cx, |this, cx| {
                // The first turn fills the table with the machines already
                // connected as Settings opens, which the observer never saw.
                this.follow_connections(cx);
                for machine in this.machines.devices.due() {
                    this.read_devices(&machine, cx);
                }
            });
            if polled.is_err() {
                break;
            }
            cx.background_executor().timer(IDLE).await;
        });
        Self {
            machines: HashMap::new(),
            pairing: None,
            next_connection: 0,
            rho_settings: rho_settings.clone(),
            _poll: poll,
            _connected: connected,
        }
    }

    /// `machine`'s devices as last read: none while they aren't read, or
    /// couldn't be.
    pub(super) fn listed(&self, machine: &MachineId) -> &[PairedDevice] {
        match self
            .machines
            .get(machine)
            .and_then(|known| known.read.as_ref())
        {
            Some(Read::Listed(listed)) => listed,
            _ => &[],
        }
    }

    fn daemon(&self, machine: &MachineId, cx: &App) -> Option<Daemon> {
        self.rho_settings.read(cx).daemon(machine)
    }

    /// Each connected machine whose devices a read may change: all but
    /// those whose Rho serves none.
    fn due(&self) -> Vec<MachineId> {
        self.machines
            .iter()
            .filter(|(_, known)| !matches!(known.read, Some(Read::Failed(Problem::Unserved))))
            .map(|(machine, _)| machine.clone())
            .collect()
    }
}

impl SettingsView {
    /// Reads each machine that connected since, and forgets each that no
    /// longer is, with any pairing open for it.
    fn follow_connections(&mut self, cx: &mut Context<'_, Self>) {
        let devices = &mut self.machines.devices;
        let connected: Vec<MachineId> = devices.rho_settings.read(cx).machines().cloned().collect();
        let gone: Vec<MachineId> = devices
            .machines
            .keys()
            .filter(|machine| !connected.contains(machine))
            .cloned()
            .collect();
        for machine in &gone {
            devices.machines.remove(machine);
        }
        // A pairing that failed on a machine never connected stays, to say
        // so.
        if devices
            .pairing
            .as_ref()
            .is_some_and(|pairing| gone.contains(&pairing.machine))
        {
            devices.pairing = None;
        }
        let new: Vec<MachineId> = connected
            .into_iter()
            .filter(|machine| !devices.machines.contains_key(machine))
            .collect();
        for machine in &new {
            devices.next_connection += 1;
            let known = MachineDevices {
                connection: devices.next_connection,
                read: None,
                reading: false,
                again: false,
                failed: None,
                bridge_notes: Vec::new(),
                revokes: Vec::new(),
            };
            devices.machines.insert(machine.clone(), known);
        }
        for machine in &new {
            self.read_devices(machine, cx);
        }
        if !gone.is_empty() {
            self.sync_graph(cx);
            cx.notify();
        }
    }

    /// Reads `machine`'s devices, once the read running, if any, lands.
    fn read_devices(&mut self, machine: &MachineId, cx: &mut Context<'_, Self>) {
        let daemon = self.machines.devices.daemon(machine, cx);
        let (Some(known), Some(daemon)) = (self.machines.devices.machines.get_mut(machine), daemon)
        else {
            return;
        };
        if known.reading {
            known.again = true;
            return;
        }
        known.reading = true;
        let (machine, connection) = (machine.clone(), known.connection);
        cx.spawn(async move |this, cx| {
            let read = daemon.devices().await;
            // A failed read keeps what the last one found.
            let revokes = if daemon.info().joins_once() {
                daemon.revokes().await.ok()
            } else {
                Some(Vec::new())
            };
            let _ = this.update(cx, |this, cx| {
                this.devices_read(&machine, connection, read.into(), revokes, cx);
            });
        })
        .detach();
    }

    /// A read of `machine`'s devices on `connection` found `read`, and
    /// the `revokes` it sent that others owe, unless that read failed. A
    /// pairing open for it closes once a device it didn't have shows.
    fn devices_read(
        &mut self,
        machine: &MachineId,
        connection: u64,
        read: Read,
        revokes: Option<Vec<PendingRevoke>>,
        cx: &mut Context<'_, Self>,
    ) {
        let devices = &mut self.machines.devices;
        let Some(known) = devices
            .machines
            .get_mut(machine)
            .filter(|known| known.connection == connection)
        else {
            return;
        };
        if let (Read::Listed(listed), Some(pairing)) = (&read, &devices.pairing) {
            if pairing.machine == *machine && pairing.redeemed(listed) {
                devices.pairing = None;
            }
        }
        // A bridge runs that didn't at the last read: one that failed to
        // start in time has since. One started by hand ran all along, and
        // says nothing of the one that was refused.
        if matches!(read, Read::Listed(_)) && !matches!(known.read, Some(Read::Listed(_))) {
            known.forget_turn_on_failure();
        }
        known.read = Some(read);
        if let Some(revokes) = revokes {
            known.revokes = revokes;
        }
        known.reading = false;
        if std::mem::take(&mut known.again) {
            self.read_devices(machine, cx);
        }
        self.sync_graph(cx);
        cx.notify();
    }

    /// Unpairs device `name` from `machine`, then reads its devices again.
    /// It runs on after Settings closes: the user confirmed it. Nothing is
    /// done on a machine gone since, whose devices no longer show.
    fn unpair(&mut self, machine: &MachineId, name: String, cx: &mut Context<'_, Self>) {
        let daemon = self.machines.devices.daemon(machine, cx);
        let (Some(known), Some(daemon)) = (self.machines.devices.machines.get_mut(machine), daemon)
        else {
            return;
        };
        known.failed = None;
        let id = machine.clone();
        cx.spawn(async move |this, cx| {
            let unpaired = daemon.revoke_device(&name).await;
            let _ = this.update(cx, |this, cx| match unpaired {
                Ok(_) => this.read_devices(&id, cx),
                Err(error) => {
                    if let Some(known) = this.machines.devices.machines.get_mut(&id) {
                        known.failed = Some((Doing::Revoke(name), error.into()));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// What the inspector shows of `machine`'s devices, under its head:
    /// the pairing open for it, then its devices, or why there are none to show.
    pub(super) fn device_sections(
        &self,
        machine: &MachineId,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let devices = &self.machines.devices;
        let view = cx.entity().downgrade();
        let label = list::label(machine, cx);
        let pairing = devices
            .pairing
            .as_ref()
            .filter(|pairing| pairing.machine == *machine);
        let known = devices.machines.get(machine);
        let machines = self.machine_list.read(cx);
        // Each machine linked with this one, which a revoke everywhere
        // reaches too.
        let linked: Vec<(rho_ui_core::DaemonId, SharedString)> = machines
            .live_links(machine)
            .into_iter()
            .map(|link| (link.machine, link.name.into()))
            .collect();
        let mut rows: Vec<AnyElement> = Vec::new();
        match known.and_then(|known| known.read.as_ref()) {
            Some(Read::Listed(listed)) => {
                // Only a running bridge lists its devices. One Rho UI
                // reaches the machine over has its address below.
                let url = machines.bridge_url(machine);
                if let Some(url) = url.filter(|_| !is_bridge(machine, cx)) {
                    let notes = known.map_or(&[][..], |known| &known.bridge_notes);
                    rows.push(listening_row(machine, url, notes, &label, cx));
                }
                let daemon = devices.daemon(machine, cx);
                // Unknown without a daemon: warn, as an older one would.
                let revokes = daemon
                    .as_ref()
                    .is_some_and(|daemon| daemon.info().revokes_on_the_bridge());
                let names: Vec<SharedString> =
                    linked.iter().map(|(_, name)| name.clone()).collect();
                rows.extend(listed.iter().map(|device| {
                    let unpair = Unpair {
                        machine: machine.clone(),
                        machine_label: label.clone(),
                        device: device.clone(),
                        revokes,
                    };
                    let everywhere = everywhere::Everywhere::of(
                        machine,
                        device,
                        names.clone(),
                        daemon.as_ref(),
                        cx,
                    );
                    let origin = everywhere::origin(machine, device, devices, machines, cx);
                    let revoke = everywhere::revoke_button(unpair, everywhere, &view, cx);
                    device_row(machine, device, revoke, origin, cx)
                }));
            }
            // A machine whose Rho serves no devices, or that has no bridge,
            // says so once the user pairs a device there: most machines
            // have none, and their devices go without saying.
            Some(Read::Failed(problem @ Problem::Failed(_))) => {
                let words = problem.words(&label, &Doing::Read);
                let id = SharedString::from(format!("devices-problem-{machine}"));
                rows.push(problem_line(id, machine, problem, &words, cx));
            }
            Some(Read::Failed(_)) | None => {}
        }
        let service = machines.service(machine);
        if let Some(line) = service
            .filter(|_| machines.bridge_url(machine).is_some())
            .and_then(|service| turn_service_on(service, &label))
        {
            rows.push(
                div()
                    .id(SharedString::from(format!("bridge-service-{machine}")))
                    .test_support()
                    .aria_label(SharedString::from(line.clone()))
                    .text_sm()
                    .text_color(cx.theme().warning)
                    .child(code_spans::line(&line, cx))
                    .into_any_element(),
            );
        }
        if let Some(known) = known {
            rows.extend(everywhere::pending_rows(
                machine,
                &known.revokes,
                &linked,
                &view,
                cx,
            ));
        }
        if let Some((doing, problem)) = known.and_then(|known| known.failed.as_ref()) {
            let words = problem.words(&label, doing);
            let id = SharedString::from(format!("devices-failed-{machine}"));
            rows.push(problem_line(id, machine, problem, &words, cx));
            // A bridge that didn't start in time stays installed, so it may
            // listen yet.
            if *doing == Doing::TurnOnBridge && machines.bridge_url(machine).is_some() {
                rows.push(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(code_spans::line(
                            &format!("It may still start. {}", how_to_turn_off(&label)),
                            cx,
                        ))
                        .into_any_element(),
                );
            }
        }
        let listed = (!rows.is_empty()).then(|| {
            section(
                SharedString::from(format!("machine-devices-{machine}")),
                Some("Devices".into()),
                rows,
            )
            .into_any_element()
        });
        let pairing = pairing.map(|pairing| pairing.section(&label, &view, cx));
        pairing.into_iter().chain(listed).collect()
    }
}

/// What turns off the bridge of the machine called `label`.
fn how_to_turn_off(label: &str) -> String {
    format!("To turn it off, run `rho daemon bridge remove` on {label}.")
}

/// What to run on the machine called `label` so that its bridge is there
/// after a reboot; `None` where its `service` sees to that, or isn't known.
fn turn_service_on(service: ServiceState, label: &str) -> Option<String> {
    let wrong = match service {
        ServiceState::Off => format!("Rho on {label} doesn't start by itself after a reboot."),
        ServiceState::OtherRho => format!("Rho's service on {label} starts another Rho."),
        ServiceState::EarlierBridge => {
            format!("Rho's service on {label} is from an older Rho.")
        }
        _ => return None,
    };
    Some(format!(
        "{wrong} To fix that, run `rho daemon service on` there."
    ))
}

/// Where `machine`'s bridge listens, and what turns it off there, as no
/// call to its daemon does, then `notes` its daemon had about it.
fn listening_row(
    machine: &MachineId,
    url: &str,
    notes: &[SharedString],
    label: &str,
    cx: &App,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let listening = format!("Listening at {url}");
    v_flex()
        .w_full()
        .gap(space::PART)
        .text_sm()
        .child(
            div()
                .id(SharedString::from(format!("bridge-listening-{machine}")))
                .test_support()
                .aria_label(SharedString::from(listening.clone()))
                .child(listening),
        )
        .child(
            div()
                .text_color(muted)
                .child(code_spans::line(&how_to_turn_off(label), cx)),
        )
        .children(notes.iter().enumerate().map(|(i, note)| {
            div()
                .id(SharedString::from(format!("bridge-note-{machine}={i}")))
                .test_support()
                .text_color(muted)
                .child(code_spans::line(note, cx))
        }))
        .into_any_element()
}

/// `machine`'s devices, under its row in the list: each one's name, and
/// whether it is connected or when it was last seen. Nothing while they
/// aren't read, or couldn't be: the inspector says why.
pub(super) fn nested(
    machine: &MachineId,
    devices: &DeviceFields,
    cx: &App,
) -> Option<impl IntoElement> {
    let listed = devices.listed(machine);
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
                    .aria_label(SharedString::from(spoken(device, &seen)))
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

/// What assistive technology, and the graph, call `device`: its name, and
/// whether it is connected or when it was last seen, as [`seen`] says.
pub(super) fn spoken(device: &Device, seen: &str) -> String {
    format!("{}, {seen}", device.name)
}

/// Whether `device` is connected, or when it was last seen, as of `now`.
pub(super) fn seen(device: &Device, now: i64) -> String {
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

/// What this app calls the machine whose daemon is `daemon`: its label,
/// as one of the settings' machines or seen through a link.
fn daemon_label(daemon: &rho_ui_core::DaemonId, machines: &Machines, cx: &App) -> SharedString {
    let reached = crate::machines::KnownDaemons::all(cx)
        .into_iter()
        .find(|(_, known)| known == daemon)
        .map(|(machine, _)| machine);
    machines.label(&reached.unwrap_or_else(|| MachineId::linked(daemon)))
}

/// A phone's icon for a device that said it runs a phone's OS, and a
/// computer's for any other.
pub(super) fn icon(device: &Device) -> Lucide {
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

impl Unpair {
    /// What unpairing does: the device loses access, or may keep it where
    /// the machine's Rho is older; and this device needs pairing again.
    fn effect(&self) -> String {
        let (name, label) = (&self.device.device.name, &self.machine_label);
        let who = if self.device.this_device {
            "This device"
        } else {
            name.as_str()
        };
        let mut effect = if self.revokes {
            format!("{who} loses access to {label} within seconds.")
        } else {
            format!("Rho on {label} is older: {who} may keep access until Rho there is updated.")
        };
        if self.device.this_device {
            effect.push_str(" Rho UI needs a new pairing string to reach it again.");
        }
        effect
    }
}

/// `paired`'s row in the inspector: its icon and name, "This device" on
/// the one this app reaches the machine through, how it is doing, where
/// it came from and where else it is paired (`origin`), and `revoke`.
fn device_row(
    machine: &MachineId,
    paired: &PairedDevice,
    revoke: AnyElement,
    origin: Option<String>,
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
    let said = match &origin {
        Some(origin) => format!("{}, {origin}", spoken(device, &seen)),
        None => spoken(device, &seen),
    };
    h_flex()
        .id(SharedString::from(format!(
            "device-{machine}={}",
            device.name
        )))
        .test_support()
        .aria_label(SharedString::from(said))
        .w_full()
        .gap_3()
        .child(Icon::new(icon(device)).text_color(muted))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::PART)
                .child(name)
                .child(status(device, seen, cx).text_sm())
                .children(origin.map(|origin| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(origin)
                })),
        )
        .child(revoke)
        .into_any_element()
}

/// Asks before unpairing `unpair`'s device, saying what that does
/// ([`Unpair::effect`]); Unpair unpairs it.
fn confirm_unpair(
    unpair: &Unpair,
    view: &WeakEntity<SettingsView>,
    window: &mut Window,
    cx: &mut App,
) {
    let (machine, name) = (unpair.machine.clone(), unpair.device.device.name.clone());
    let view = view.clone();
    Confirmation {
        icon: Lucide::Unlink,
        stakes: Stakes::Loss,
        title: format!("Revoke {name}?").into(),
        consequence: unpair.effect().into(),
        confirm: "Revoke".into(),
    }
    .ask(window, cx, move |_, cx| {
        let _ = view.update(cx, |this, cx| this.unpair(&machine, name, cx));
    });
}

/// `machine`'s `problem`, said as `words`, in a line `id` names: muted for
/// what the user can fix there, with the daemon's own words under it where
/// the machine has no bridge, or what updates its Rho where that is older;
/// in the danger colour for a failure.
fn problem_line(
    id: SharedString,
    machine: &MachineId,
    problem: &Problem,
    words: &str,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let color = match problem {
        Problem::Unserved | Problem::NoBridge(_) => theme.muted_foreground,
        Problem::Failed(_) => theme.danger,
    };
    let details = match problem {
        Problem::NoBridge(why) => Some(why.clone()),
        Problem::Unserved | Problem::Failed(_) => None,
    };
    let (said, code) = code_spans::parse(words);
    let update = matches!(problem, Problem::Unserved).then(|| UpdateRho::new(&id, machine));
    v_flex()
        .gap_1()
        .text_sm()
        .child(
            div()
                .id(id)
                .test_support()
                .aria_label(said.clone())
                .text_color(color)
                .child(code_spans::styled(said, code, cx)),
        )
        .children(update)
        .children(details.map(|why| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(code_spans::line(&why, cx))
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unpair's question warns of what the brief asks: this device losing
    /// its own way in, and an older machine that may let the device keep
    /// access.
    #[test]
    fn unpairing_says_who_loses_access_and_when() {
        let unpair = |this_device, revokes| Unpair {
            machine: MachineId::local(),
            machine_label: "box".into(),
            device: PairedDevice {
                device: Device::new("Pixel-7"),
                this_device,
            },
            revokes,
        };
        for (this_device, revokes, effect) in [
            (false, true, "Pixel-7 loses access to box within seconds."),
            (
                true,
                true,
                "This device loses access to box within seconds. \
                 Rho UI needs a new pairing string to reach it again.",
            ),
            (
                false,
                false,
                "Rho on box is older: Pixel-7 may keep access until Rho there is updated.",
            ),
        ] {
            assert_eq!(unpair(this_device, revokes).effect(), effect);
        }
    }
}
