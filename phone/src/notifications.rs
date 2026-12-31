//! Only the sealed envelope crosses from Apple's delegate to navigation.
//! Resolve it after startup, against the pairings we still have at the tap.
use crate::live::Live;
use async_channel::Receiver;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use nsh_core::prelude::*;
use rho_protocol::{PushOpenError, SealedPush, open_push, open_surface_push};
use zeroize::Zeroizing;

pub(crate) struct Destination {
    pub machine: String,
    pub session: String,
    pub title: String,
}

fn envelope(payload: &nsh_core::JsonValue) -> Option<SealedPush> {
    let data = payload.get("rho")?;
    Some(SealedPush::new(
        data.get("enc")?.as_str()?,
        data.get("ct")?.as_str()?,
    ))
}

fn resolve(machine: &str, key: &[u8; 32], sealed: &SealedPush) -> Option<Destination> {
    let key = Zeroizing::new(URL_SAFE_NO_PAD.encode(key));
    let (session, title) = match open_push(&key, sealed) {
        Ok(call) => (call.session, call.title),
        Err(PushOpenError::Content) => {
            let form = open_surface_push(&key, sealed).ok()?;
            (form.session, form.title)
        }
        Err(_) => return None,
    };
    (!session.as_str().is_empty()).then(|| Destination {
        machine: machine.into(),
        session: session.as_str().into(),
        title,
    })
}

#[cfg(target_os = "ios")]
mod apple {
    use super::*;
    use crate::phone::{self, keep::Keychain};
    use nsh_extra::push::{self, PushEvent};
    use std::sync::LazyLock;

    // Before the root mounts there is one pending destination: the latest tap.
    type Press = Option<SealedPush>;
    pub(super) static TAPS: LazyLock<(async_channel::Sender<Press>, Receiver<Press>)> =
        LazyLock::new(|| async_channel::bounded(1));

    pub(crate) fn install(registry: &mut Registry) {
        nsh_extra::parts::push(registry);
        push::set_foreground_presentation(
            push::ForegroundPresentation::default()
                .banner(false)
                .sound(false),
        );
        push::on_event(|event| {
            if let PushEvent::Press(notification) = event {
                let _ = TAPS.0.force_send(envelope(&notification.payload));
            }
        });
    }
    pub(super) fn open(sealed: &SealedPush) -> Option<Destination> {
        let machines = phone::keep::read(&phone::machines_path()).ok()?;
        machines.into_iter().find_map(|m| {
            let data = Zeroizing::new(phone::keychain::Device.push(&m.id).ok()??);
            let key = Zeroizing::new(m.committed_key(&data)?);
            resolve(&m.id, &key, sealed)
        })
    }
}
#[cfg(target_os = "ios")]
pub(crate) use apple::install;

#[cfg(all(test, not(target_os = "ios")))]
#[derive(Clone)]
struct Fixture {
    taps: Receiver<Option<SealedPush>>,
    key: [u8; 32],
}

pub(crate) fn listen(live: Live, navigate: impl Fn(Option<Destination>) + 'static) {
    #[cfg(target_os = "ios")]
    let (taps, open) = (apple::TAPS.1.clone(), apple::open);
    #[cfg(not(target_os = "ios"))]
    let (taps, open) = {
        let Some(fixture) = use_context::<Fixture>() else {
            return;
        };
        (fixture.taps, move |sealed: &SealedPush| {
            resolve("desk", &fixture.key, sealed)
        })
    };
    spawn(async move {
        while let Ok(tap) = taps.recv().await {
            let target = tap.as_ref().and_then(&open).filter(|d| {
                live.client
                    .get_untracked()
                    .machine_pairing(&d.machine)
                    .is_some()
            });
            navigate(target);
        }
    });
}

#[cfg(all(test, not(target_os = "ios")))]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::FakeMachine;
    use rho_protocol::{
        AskFingerprint, InputRequestId, PushContent, SessionId, SurfacePushContent, seal_push,
        seal_surface_push,
    };
    use x25519_dalek::{PublicKey, StaticSecret};

    #[derive(Clone, PartialEq, Props)]
    struct Launch {
        removed: bool,
        /// The machine's bot has the chat `atlas`, which doesn't load.
        bot: bool,
    }

    fn launch(props: Launch) -> Headless {
        Headless::start(EngineConfig::new(Root::new::<Phone>(move || props.clone()))).unwrap()
    }

    fn press(sealed: &SealedPush) -> Option<SealedPush> {
        envelope(&serde_json::json!({"rho":sealed,"session":"not-the-destination"}))
    }

    #[component]
    fn Phone(props: Launch) -> impl IntoElement {
        use crate::machines::{SavedMachine, Token};
        let (send, taps) = async_channel::bounded(1);
        let mut key = [0; 32];
        getrandom::fill(&mut key).expect("test randomness");
        let secret = StaticSecret::from(key);
        let public = URL_SAFE_NO_PAD.encode(PublicKey::from(&secret).as_bytes());
        let request = PushContent::new(
            SessionId::new("survey"),
            InputRequestId(2),
            AskFingerprint::new("fixture"),
            "Survey",
            "Ready?",
        );
        let sealed = seal_push(&public, &request).expect("seal request");
        let content =
            SurfacePushContent::new(SessionId::new("atlas"), "Release", "Deploy a service");
        let form = seal_surface_push(&public, &content).expect("seal form");
        if !props.removed && !props.bot {
            assert!(send.try_send(press(&form)).is_ok());
            let _ = send.force_send(press(&sealed));
        }
        let mut key_for_other_pairing = [0; 32];
        getrandom::fill(&mut key_for_other_pairing).expect("test randomness");
        let other = StaticSecret::from(key_for_other_pairing);
        let other = URL_SAFE_NO_PAD.encode(PublicKey::from(&other).as_bytes());
        let wrong = seal_push(&other, &request).expect("seal for another pairing");
        let server = if props.bot {
            let server = FakeMachine::picture_chat();
            server.hold(rho_mobile_core::Answers::Attaches);
            server
        } else {
            let server = FakeMachine::start();
            server.save_session("atlas", "Release");
            server
        };
        server.save_session("survey", "Survey");
        let m = server.machine(if props.removed { "another" } else { "desk" }.into());
        stored(server);
        let saved = stored(m);
        let inbox = stored(Fixture { taps, key });
        let actions = stored([
            ("request", press(&sealed)),
            ("form", press(&form)),
            ("wrong pairing", press(&wrong)),
            (
                "unreadable",
                envelope(&serde_json::json!({"session":"survey","machine":"desk"})),
            ),
        ]);
        crate::app_window().id("main").content(move || {
            provide_context(inbox.with(|f| f.clone()));
            let saved = saved.with(|m| {
                vec![(
                    SavedMachine {
                        id: m.id.clone(),
                        label: "Work".into(),
                        address: m.address.clone(),
                    },
                    Token::Kept(m.token.clone()),
                )]
            });
            crate::palette::install();
            let buttons = actions
                .with(|actions| actions.clone())
                .map(|(name, value)| {
                    let send = send.clone();
                    nsh_base::button()
                        .accessibility_label(name)
                        .on_press(move || {
                            assert!(send.try_send(value.clone()).is_ok());
                        })
                        .child(text(name))
                });
            view()
                .flex_1()
                .children(buttons)
                .child(crate::application(saved))
        })
    }

    #[test]
    fn cold_request_then_warm_form_and_unreadable_tap() -> Result<(), String> {
        let mut app = launch(Launch::default());
        app.wait_for("id:composer")?;
        app.wait_for("text:Survey")?;
        app.press("label:Back")?;
        app.wait_for("label:Release")?;
        app.press("label:Release")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "ui")?;
        app.press("id:send")?;
        app.wait_for("label:Answer Deploy a service")?;
        app.press("label:request")?;
        app.wait_for("text:Survey")?;
        app.wait_for("id:composer")?;
        app.press("label:form")?;
        app.wait_for("text:Release")?;
        app.wait_for("label:Answer Deploy a service")?;
        app.press("label:Answer Deploy a service")?;
        app.wait_for("label:Service")?;
        app.press("label:unreadable")?;
        app.wait_for("label:Settings")?;
        app.press("label:Settings")?;
        app.wait_for("id:theme")?;
        app.press("id:theme")?;
        app.wait_for("id:appearance-System")?;
        app.press("label:request")?;
        app.wait_for("id:composer")?;
        app.press("label:wrong pairing")?;
        app.wait_for("label:Settings")?;
        app.wait_for("label:Survey")
    }

    /// A notification names only the session, and the list has its bot.
    #[test]
    fn a_tap_opens_a_bot_chat_with_its_face_before_it_loads() -> Result<(), String> {
        let mut app = launch(Launch {
            bot: true,
            ..Launch::default()
        });
        app.wait_for("label:Atlas")?;
        app.press("label:form")?;
        app.wait_until("its face", std::time::Duration::from_secs(5), |screen| {
            screen.layout_nodes().iter().any(|node| {
                node.kind == nsh_core::ViewKind::Image && node.bounds.size.width == px(28.)
            })
        })?;
        assert!(!app.screen().matches("id:chat-details")?, "it loaded");
        Ok(())
    }

    #[test]
    fn a_removed_machines_tap_returns_home_even_if_its_key_still_opens() -> Result<(), String> {
        let mut app = launch(Launch {
            removed: true,
            ..Launch::default()
        });
        app.wait_for("label:Release")?;
        app.press("label:Release")?;
        app.wait_for("id:composer")?;
        app.press("label:request")?;
        app.wait_for("label:Settings")?;
        app.wait_for("label:Survey")
    }
}
