//! Settings → Machines: the devices paired with a machine, under its row
//! and in the inspector, pairing a new one by its QR code or string, and
//! unpairing one (`settings_view/machines/devices.rs`). A fake bridge set
//! up for the fake daemon pairs, lists and revokes its devices.

use rho_ui_core::{
    fake_bridge::{FakeBridge, DEVICE},
    fake_daemon::{DeviceMethods, MeshMethods},
    redeem, BridgePaste, BridgeRoute, ListenRefusal, ServiceState,
};

use super::*;

pub(super) const TOKEN: &str =
    "rho_daemon_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// Redeems `pairing`, a one-time pairing string, as a new device `name`
/// does on the bridge it names.
pub(super) fn redeem_as(pairing: &str, name: &str) {
    let Ok(BridgePaste::Code { address, code, .. }) = BridgePaste::read(pairing) else {
        panic!("a one-time pairing string: {pairing}");
    };
    let client = rho_ui_core::DeviceClientId::new(name.replace(' ', "-"))
        .expect("a device's name makes a client id");
    futures::executor::block_on(redeem(
        BridgeRoute::new(address),
        code,
        name.to_owned(),
        client,
    ))
    .expect("the bridge takes the code");
}

/// The Machines page of an app whose daemon is `local`, as `name`'s UI
/// test.
fn open_machines(name: &'static str, local: FakeDaemon) -> Harness {
    let mut ui = open_page(name, local);
    super::machines::inspect_machine(&mut ui, "local");
    ui
}

/// The Machines page of [`open_machines`], with no machine selected.
fn open_page(name: &'static str, local: FakeDaemon) -> Harness {
    let mut ui = Harness::open_with(
        name,
        local.target(),
        Some(local),
        Machines {
            window: Some(size(px(1200.), px(900.))),
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    ui
}

/// What a QR decoder reads off element `id` in a screenshot of `ui`.
fn decode_qr(ui: &mut Harness, id: &str, shot: &Path) -> Vec<String> {
    let bounds = ui.bounds_of(SharedString::from(id.to_owned()));
    let scale = ui
        .cx
        .update_window(ui.window, |_, window, _| window.scale_factor())
        .expect("window is open");
    let image = image::open(shot).expect("the screenshot").into_luma8();
    let pixel = |at: Pixels| {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a screenshot's pixels, a few thousand across"
        )]
        let at = (f32::from(at) * scale).round() as u32;
        at
    };
    let (left, top) = (pixel(bounds.left()), pixel(bounds.top()));
    let (width, height) = (pixel(bounds.size.width), pixel(bounds.size.height));
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(
        usize::try_from(width).expect("fits"),
        usize::try_from(height).expect("fits"),
        |x, y| {
            let (x, y) = (
                u32::try_from(x).expect("fits"),
                u32::try_from(y).expect("fits"),
            );
            image.get_pixel(left + x, top + y).0[0]
        },
    );
    prepared
        .detect_grids()
        .iter()
        .map(|grid| grid.decode().expect("a QR code that decodes").1)
        .collect()
}

/// Pair device… pairs a device with this machine: its one-time string
/// shows, as a QR code a camera reads back to the same string, counting
/// down. The phone that redeems it joins this machine's devices, under
/// its row and in the inspector, beside the device already paired, and
/// the pairing closes. A code left to expire offers a new one.
#[test]
fn a_phone_pairs_by_the_code_shown() {
    let local = FakeDaemon::start(Script::default());
    let _bridge = FakeBridge::set_up(&local, TOKEN);
    let mut ui = open_machines("pair-device", local);
    let paired = SharedString::from(format!("device-local={DEVICE}"));
    ui.wait_until("this machine's device", |window, _, _| {
        is_visible(window, paired.clone())
            && is_visible(
                window,
                SharedString::from(format!("machine-device-local={DEVICE}")),
            )
    });

    ui.click("machines-pair");
    ui.wait_until("the pairing string", |window, _, _| {
        window
            .try_find("pairing-string-local")
            .and_then(|string| string.label().map(|label| label.starts_with("rho_pair_2_")))
            .unwrap_or(false)
    });
    let (pairing, expiry) = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            let label = |id: &'static str| window.find(id).label().map(str::to_owned);
            (label("pairing-string-local"), label("pairing-expiry-local"))
        })
        .expect("window is open");
    let pairing = pairing.expect("the string is named");
    assert!(
        expiry.is_some_and(|expiry| expiry.starts_with("Works once · expires in ")),
        "it counts down"
    );
    let shot = ui.save_shot("code");
    assert_eq!(
        decode_qr(&mut ui, "pairing-qr-local", &shot),
        [pairing.as_str()],
        "the QR code is the string"
    );

    redeem_as(&pairing, "Pixel-7");
    // The page reads the devices of the machine being paired each second.
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the new device, and the pairing closed", |window, _, _| {
        is_visible(window, "device-local=Pixel-7")
            && is_visible(window, "machine-device-local=Pixel-7")
            && !is_visible(window, "pairing-close-local")
    });
    ui.act(|window, _| {
        assert!(is_visible(window, paired.clone()), "the first device stays");
    });
    ui.shot("paired");

    ui.click("machines-pair");
    ui.wait_until("another code", |window, _, _| {
        is_visible(window, "pairing-string-local")
    });
    ui.cx.advance_clock(Duration::from_mins(11));
    ui.wait_until("the code expired", |window, _, _| {
        is_visible(window, "pairing-expired-local") && !is_visible(window, "pairing-qr-local")
    });
    ui.shot("expired");
    ui.click("pairing-new-local");
    ui.wait_until("a new code", |window, _, _| {
        is_visible(window, "pairing-qr-local")
    });
}

/// Unpair asks first, then the daemon revokes the device, which leaves
/// the list; the other device stays.
#[test]
fn unpair_asks_then_removes_the_device() {
    let local = FakeDaemon::start(Script::default());
    let bridge = FakeBridge::set_up(&local, TOKEN);
    redeem_as(
        &bridge.pairing_code(bridge.address().as_str(), "devbox"),
        "Pixel-7",
    );
    let mut ui = open_machines("unpair-device", local);
    ui.wait_until("the device to unpair", |window, _, _| {
        is_visible(window, "revoke-local=Pixel-7")
    });

    ui.click("revoke-local=Pixel-7");
    shot_dialog(&mut ui, "Revoke", "confirm");
    ui.act(|window, _| {
        assert!(
            is_visible(window, "device-local=Pixel-7"),
            "nothing is unpaired before the user confirms"
        );
    });
    click_label(&mut ui, "Revoke");
    ui.wait_until("the device gone", |window, _, _| {
        !is_visible(window, "device-local=Pixel-7")
            && !is_visible(window, "machine-device-local=Pixel-7")
    });
    ui.act(|window, _| {
        assert!(
            is_visible(window, SharedString::from(format!("device-local={DEVICE}"))),
            "the other device stays"
        );
    });
}

/// Pair device… on a machine whose Rho is from before paired devices says
/// to update it, and on one with no bridge that it isn't listening, with
/// the daemon's words; each says so once, in the pairing.
#[test]
fn a_machine_that_cant_pair_says_why() {
    let local = FakeDaemon::start(Script {
        devices: DeviceMethods::Missing,
        ..Script::default()
    });
    let remote = FakeDaemon::start(Script::default());
    let DaemonTarget::Socket(remote_socket) = remote.target() else {
        panic!("a fake daemon listens on a socket");
    };
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let mut ui = Harness::open_with(
        "devices-unserved",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_sockets: vec![("box".to_owned(), remote_socket)],
            ..Machines::default()
        },
    );
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Machines");
    let says = |window: &Window, id: &'static str| {
        window
            .try_find(id)
            .and_then(|state| state.label().map(str::to_owned))
    };
    // Nothing said until the user pairs a device there.
    ui.wait_until("this machine read", |window, _, _| {
        says(window, "machine-state-local").as_deref() == Some("Online")
    });
    ui.click("machines-pair");
    ui.wait_until("this machine's Rho too old", |window, _, _| {
        says(window, "pairing-problem-local").as_deref()
            == Some("Update Rho on local to pair devices.")
    });
    ui.shot("too-old");

    super::machines::inspect_machine(&mut ui, "box");
    ui.click("machines-pair");
    ui.wait_until("box without a bridge", |window, _, _| {
        says(window, "pairing-problem-box").as_deref() == Some("box isn't listening for devices.")
    });
    ui.shot("no-bridge");
    ui.act(|window, _| {
        assert!(!is_visible(window, "devices-problem-box"), "said once");
    });
}

/// This machine in the Machines page of an app whose Rho links machines,
/// as [`open_machines`] shows it: the page opens on its graph there.
fn open_linking(name: &'static str, local: FakeDaemon) -> Harness {
    let mut ui = open_page(name, local);
    ui.wait_until("the graph", |window, _, _| {
        is_visible(window, "machines-view-list")
    });
    ui.click("machines-view-list");
    super::machines::inspect_machine(&mut ui, "local");
    ui
}

/// Turn on… opens a network listener, so nothing listens until the user
/// says yes; then the pairing carries on to its code, and the machine shows
/// where it listens.
#[test]
fn turning_on_the_bridge_asks_then_pairs() {
    let local = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    let bridge = FakeBridge::set_up_by_listen(&local, TOKEN);
    let mut ui = open_linking("pair-turn-on", local);
    ui.click("machines-pair");
    ui.wait_until("the bridge off", |window, _, _| {
        is_visible(window, "pairing-turn-on-local")
    });
    ui.shot("off");

    ui.click("pairing-turn-on-local");
    shot_dialog(&mut ui, "Turn on", "question");
    ui.click("confirm-cancel");
    super::configured::wait_gone(&mut ui, "confirm-cancel");
    // Pairing again finds the bridge as it was: the question changed nothing.
    ui.click("machines-pair");
    ui.wait_until("the bridge still off", |window, _, _| {
        is_visible(window, "pairing-turn-on-local")
    });

    ui.click("pairing-turn-on-local");
    ui.wait_until("the question", |window, _, _| {
        is_visible(window, "confirm-ok")
    });
    ui.click("confirm-ok");
    ui.wait_until("a code", |window, _, _| {
        is_visible(window, "pairing-string-local")
    });
    let listening = format!("Listening at {}", bridge.address());
    ui.wait_until("where it listens", |window, _, _| {
        window
            .try_find("bridge-listening-local")
            .is_some_and(|row| row.label() == Some(listening.as_str()))
    });
    ui.shot("on");

    let pairing = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            window
                .find("pairing-string-local")
                .label()
                .map(str::to_owned)
        })
        .expect("window is open");
    redeem_as(&pairing.expect("the string is named"), "Pixel-7");
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the phone, and the daemon's note kept", |window, _, _| {
        is_visible(window, "device-local=Pixel-7") && is_visible(window, "bridge-note-local=0")
    });
}

/// A machine with a bridge whose service doesn't keep its Rho running says
/// what to run there, and says nothing of one that does, that it doesn't
/// know, or whose Rho predates saying so.
#[test]
fn a_bridge_without_its_service_says_what_to_run() {
    let local = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    local.set_stopped_bridge("ws://100.64.0.7:8766/ws");
    local.set_service(Some(ServiceState::Off));
    let mut ui = open_linking("bridge-service", local);
    let line = |ui: &mut Harness| {
        let line = ui.cx.update_window(ui.window, |_, window, _| {
            window
                .try_find("bridge-service-local")
                .and_then(|line| line.label().map(str::to_owned))
        });
        line.expect("window is open")
    };
    for (service, says) in [
        (ServiceState::Off, "doesn't start by itself"),
        (ServiceState::ProgramGone, "is no longer there"),
        (ServiceState::EarlierBridge, "is from an older Rho"),
    ] {
        ui.fake().set_service(Some(service));
        advance_until(&mut ui, UPGRADE_STEP, says, |ui| {
            line(ui).is_some_and(|line| {
                line.contains(says) && line.ends_with("run `rho daemon service on` there.")
            })
        });
        if service == ServiceState::Off {
            shots(&mut ui, "off");
            scale_window(&mut ui, 100, (390., 844.));
            shots(&mut ui, "off-phone");
            scale_window(&mut ui, 100, (1200., 900.));
        }
    }
    for quiet in [Some(ServiceState::On), Some(ServiceState::Unknown), None] {
        ui.fake().set_service(Some(ServiceState::Off));
        advance_until(&mut ui, UPGRADE_STEP, "the line", |ui| line(ui).is_some());
        ui.fake().set_service(quiet);
        advance_until(&mut ui, UPGRADE_STEP, "no line", |ui| line(ui).is_none());
    }
}

/// A machine that can't turn its bridge on says what to enable there.
#[test]
fn a_bridge_that_cant_turn_on_says_why() {
    let local = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    let why = "no Tailscale or NetBird address found on devbox: connect it to one";
    local.refuse_listen(
        ListenRefusal::NoOverlayAddress {
            why: "Tailscale: not installed".to_owned(),
        },
        why,
    );
    let mut ui = open_linking("pair-turn-on-refused", local);
    ui.click("machines-pair");
    ui.wait_until("the bridge off", |window, _, _| {
        is_visible(window, "pairing-turn-on-local")
    });
    ui.click("pairing-turn-on-local");
    ui.wait_until("the question", |window, _, _| {
        is_visible(window, "confirm-ok")
    });
    ui.click("confirm-ok");
    ui.wait_until("why it stays off", |window, _, _| {
        window
            .try_find("devices-failed-local")
            .and_then(|problem| problem.label().map(|label| label.ends_with(why)))
            .unwrap_or(false)
            && is_visible(window, "pairing-turn-on-local")
    });
    ui.shot("refused");
}

/// A yes turns on only the bridge its question named: one set up on another
/// address meanwhile is asked about anew, and one on a LAN gets the
/// daemon's message and no button.
#[test]
fn a_yes_turns_on_only_the_bridge_asked_about() {
    let local = FakeDaemon::start(Script {
        mesh: MeshMethods::Served,
        ..Script::default()
    });
    // Shows on the page, should the daemon be asked to listen.
    local.refuse_listen(ListenRefusal::Unsupported, "asked to listen");
    let mut ui = open_linking("pair-turn-on-elsewhere", local);
    ui.click("machines-pair");
    for (url, offered) in [
        ("ws://100.64.0.7:8766/ws", true),
        ("ws://192.168.1.20:8766/ws", false),
    ] {
        ui.wait_until("the bridge off", |window, _, _| {
            is_visible(window, "pairing-turn-on-local")
        });
        ui.click("pairing-turn-on-local");
        ui.wait_until("the question", |window, _, _| {
            is_visible(window, "confirm-ok")
        });
        ui.fake().set_stopped_bridge(url);
        ui.click("confirm-ok");
        super::configured::wait_gone(&mut ui, "confirm-ok");
        ui.wait_until("how the bridge is now", |window, _, _| {
            is_visible(window, "pairing-problem-local")
                && is_visible(window, "pairing-turn-on-local") == offered
        });
        ui.act(|window, _| {
            assert!(
                !is_visible(window, "devices-failed-local"),
                "the daemon isn't asked to listen at {url}"
            );
        });
    }
    ui.shot("elsewhere");
}
