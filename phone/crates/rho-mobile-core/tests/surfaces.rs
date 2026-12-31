//! The A2UI surfaces rho-ui-core's fake daemon shows, as the app draws,
//! edits and presses them through the `Client`.

use std::{collections::HashMap, future::Future, time::Duration};

use rho_mobile_core::{
    Client, ClientError, ClientEvent, ConnectionState, ImageRef, Machine, PromptKey, Resume,
    SessionTimeline, Surface, SurfaceButton, SurfaceEdit, SurfaceField, SurfaceInput,
    SurfaceMoment, SurfaceNode, SurfaceState, SurfaceTarget, TimelineRow,
};
use rho_ui_core::{
    fake_bridge::FakeBridge,
    fake_daemon::{
        surface::{FORM_SURFACE, GALLERY_SURFACE, REFUSED_EVENT},
        FakeDaemon, Script,
    },
    SessionId,
};
use serde_json::json;
use smol::block_on;

const TOKEN: &str = "rho_daemon_0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";

/// The app on a session of a fake machine: the surfaces and the
/// timeline it was told of.
struct Phone {
    fake: FakeDaemon,
    bridge: FakeBridge,
    client: Client,
    session: &'static str,
    surfaces: HashMap<String, Surface>,
}

impl Phone {
    async fn on(session: &'static str) -> Self {
        let fake = FakeDaemon::start(Script::default());
        let bridge = FakeBridge::start(fake.socket(), TOKEN);
        let client = Client::new();
        client
            .connect(&Machine {
                id: "devbox".to_owned(),
                address: bridge.address().to_string(),
                token: TOKEN.to_owned(),
            })
            .expect("a valid machine");
        let mut phone = Self {
            fake,
            bridge,
            client,
            session,
            surfaces: HashMap::new(),
        };
        phone.connected().await;
        phone
            .client
            .attach("devbox", session)
            .await
            .expect("it attaches");
        phone.replayed(Resume::Reset).await;
        phone
    }

    /// Takes the next event as the app does.
    async fn next(&mut self) -> ClientEvent {
        let event = within(self.client.next_event()).await;
        if let ClientEvent::SurfaceChanged { surface, .. } = &event {
            let older = (self.surfaces.get(&surface.id))
                .is_some_and(|held| held.revision > surface.revision);
            if !older {
                self.surfaces.insert(surface.id.clone(), surface.clone());
            }
        }
        event
    }

    /// Takes events until an attach's replay, `resume` of it, is in.
    async fn replayed(&mut self, want: Resume) {
        loop {
            if let ClientEvent::TimelineReplaced { resume, .. } = self.next().await {
                assert_eq!(resume, want, "how the attach resumed");
                break;
            }
        }
    }

    async fn connected(&mut self) {
        while !matches!(
            self.next().await,
            ClientEvent::Connection {
                state: ConnectionState::Connected,
                ..
            }
        ) {}
    }

    /// Prompts `text`, and takes events until the app has a surface as
    /// `want` says.
    async fn prompt(&mut self, text: &str, want: impl Fn(&Self) -> bool) {
        self.client
            .prompt("devbox", self.session, text, Vec::new(), &PromptKey::new())
            .await
            .expect("the prompt starts a turn");
        self.until(want).await;
    }

    async fn until(&mut self, want: impl Fn(&Self) -> bool) {
        while !want(self) {
            self.next().await;
        }
    }

    fn root(&self, surface: &str) -> &SurfaceNode {
        self.surfaces[surface].root.as_ref().expect("it shows")
    }

    fn edit(&mut self, surface: &str, component: &str, edit: SurfaceEdit) {
        let now = self
            .client
            .edit_surface("devbox", self.session, surface, &control(component), edit)
            .expect("it is attached")
            .expect("the control changed");
        self.surfaces.insert(surface.to_owned(), now);
    }

    fn edit_text(&mut self, surface: &str, component: &str, text: &str) {
        let text = text.to_owned();
        self.edit(surface, component, SurfaceEdit::Text { text });
    }

    async fn press(&self, surface: &str, component: &str) -> Result<Vec<String>, ClientError> {
        within(self.client.press_surface(
            "devbox",
            self.session,
            surface,
            &control(component),
            self.surfaces[surface].revision,
        ))
        .await
    }

    fn timeline(&self) -> SessionTimeline {
        self.client
            .timeline("devbox", self.session)
            .expect("attached")
    }

    /// The last agent reply says `text`.
    fn replied(&self, text: &str) -> bool {
        matches!(self.timeline().rows.last(), Some(TimelineRow::Agent { text: said, .. }) if said == text)
    }
}

async fn within<T>(future: impl Future<Output = T>) -> T {
    smol::future::or(async { Some(future.await) }, async {
        smol::Timer::after(Duration::from_secs(10)).await;
        None
    })
    .await
    .expect("it took over ten seconds")
}

fn control(component: &str) -> SurfaceTarget {
    SurfaceTarget {
        component: component.to_owned(),
        item: None,
    }
}

/// `node` and all under it that shows.
fn nodes(node: &SurfaceNode) -> Vec<&SurfaceNode> {
    let mut all = vec![node];
    match node {
        SurfaceNode::Row { children, .. } => {
            all.extend(children.iter().flat_map(|child| nodes(&child.node)));
        }
        SurfaceNode::Column { children, .. } => all.extend(children.iter().flat_map(nodes)),
        SurfaceNode::Card { child } => all.extend(nodes(child)),
        SurfaceNode::Tabs {
            body: Some(body), ..
        } => all.extend(nodes(body)),
        _ => {}
    }
    all
}

fn button<'a>(root: &'a SurfaceNode, id: &str) -> &'a SurfaceButton {
    nodes(root)
        .into_iter()
        .find_map(|node| match node {
            SurfaceNode::Button(button) if button.target.component == id => Some(button),
            _ => None,
        })
        .expect("the button")
}

fn field<'a>(root: &'a SurfaceNode, id: &str) -> &'a SurfaceField {
    nodes(root)
        .into_iter()
        .find_map(|node| match node {
            SurfaceNode::Field(field) if field.input.target.component == id => Some(field),
            _ => None,
        })
        .expect("the field")
}

fn messages(input: &SurfaceInput) -> Vec<&str> {
    (input.failures.iter())
        .map(|failure| failure.message.as_str())
        .collect()
}

/// The call whose row draws the form, and the calls of the surface rows.
fn drawn(phone: &Phone) -> (Option<String>, Vec<String>) {
    let calls = (phone.timeline().rows.iter())
        .filter_map(|row| match row {
            TimelineRow::Surface { surface, call, .. } if surface == FORM_SURFACE => {
                Some(call.clone())
            }
            _ => None,
        })
        .collect();
    (phone.surfaces[FORM_SURFACE].call.clone(), calls)
}

#[test]
fn a_form_is_filled_in_and_sent() {
    block_on(async {
        let mut phone = Phone::on("s1").await;
        phone
            .prompt("ui", |phone| phone.surfaces.contains_key(FORM_SURFACE))
            .await;
        assert_eq!(phone.surfaces[FORM_SURFACE].state, SurfaceState::Waiting);
        let root = phone.root(FORM_SURFACE);
        assert_eq!(
            messages(&field(root, "name").input),
            ["Name the service to deploy"]
        );
        let deploy = button(root, "deploy");
        assert!(!deploy.enabled, "its check fails");
        assert_eq!(deploy.failures, [], "the field says it already");
        assert!(button(root, "cancel").enabled);

        phone.edit_text(FORM_SURFACE, "name", "api");
        assert!(button(phone.root(FORM_SURFACE), "deploy").enabled);

        // What isn't a number stays in the field and out of the model, and
        // holds back every button that would send the number before it.
        phone.edit_text(FORM_SURFACE, "timeout", "3x");
        let root = phone.root(FORM_SURFACE);
        assert_eq!(field(root, "timeout").value, "3x");
        assert_eq!(messages(&field(root, "timeout").input), ["Enter a number"]);
        assert!(!button(root, "deploy").enabled);
        assert!(matches!(
            phone.press(FORM_SURFACE, "deploy").await,
            Err(ClientError::SurfaceRefused { .. })
        ));
        phone.edit_text(FORM_SURFACE, "timeout", "45");

        phone.edit(FORM_SURFACE, "env", SurfaceEdit::Option { option: 1 });
        phone.edit(
            FORM_SURFACE,
            "notify",
            SurfaceEdit::Checked { checked: false },
        );
        phone.edit(FORM_SURFACE, "replicas", SurfaceEdit::Slid { value: 6.6 });
        let moment = Some(SurfaceMoment {
            year: 2027,
            month: 2,
            day: 3,
            hour: 0,
            minute: 0,
        });
        phone.edit(FORM_SURFACE, "when", SurfaceEdit::Moment { moment });

        assert_eq!(phone.press(FORM_SURFACE, "deploy").await, Ok(Vec::new()));
        phone
            .until(|phone| phone.surfaces[FORM_SURFACE].state == SurfaceState::Answered)
            .await;
        assert_eq!(field(phone.root(FORM_SURFACE), "name").value, "");
        let sent = phone.fake.surface_actions(&SessionId::from("s1"));
        assert_eq!(sent.len(), 1, "the refused press sent nothing");
        assert_eq!(
            sent[0].action["action"]["context"],
            json!({"name": "api", "env": ["production"]})
        );
        let model = sent[0]
            .data_model
            .as_ref()
            .expect("the form sends its data");
        assert_eq!(
            model["surfaces"][FORM_SURFACE],
            json!({"name": "api", "notes": "", "env": ["production"], "notify": false,
                "replicas": 7, "timeout": "45", "when": "2027-02-03"})
        );
    });
}

#[test]
fn a_surface_shown_again_moves_to_the_later_call() {
    block_on(async {
        let mut phone = Phone::on("s1").await;
        phone
            .prompt("ui", |phone| phone.surfaces.contains_key(FORM_SURFACE))
            .await;
        phone.edit_text(FORM_SURFACE, "name", "api");
        phone
            .press(FORM_SURFACE, "deploy")
            .await
            .expect("it is sent");
        phone.until(|phone| phone.replied("you sent deploy")).await;
        let (first, _) = drawn(&phone);
        let old = phone.surfaces[FORM_SURFACE].revision;

        phone
            .prompt("widen", |phone| phone.surfaces[FORM_SURFACE].call != first)
            .await;
        let (now, calls) = drawn(&phone);
        assert_eq!(calls.len(), 2, "a row for each call");
        assert_eq!(first.as_ref(), calls.first());
        assert_eq!(now.as_ref(), calls.last(), "the later one draws it");
        assert_eq!(field(phone.root(FORM_SURFACE), "name").placeholder, "web");
        assert_eq!(phone.surfaces[FORM_SURFACE].state, SurfaceState::Available);
        let late = phone
            .client
            .press_surface(
                "devbox",
                phone.session,
                FORM_SURFACE,
                &control("cancel"),
                old,
            )
            .await;
        assert!(matches!(late, Err(ClientError::SurfaceRefused { .. })));
        assert_eq!(phone.fake.surface_actions(&SessionId::from("s1")).len(), 1);
    });
}

#[test]
fn a_form_the_session_no_longer_has_closes() {
    block_on(async {
        let mut phone = Phone::on("s1").await;
        phone
            .prompt("ui", |phone| phone.surfaces.contains_key(FORM_SURFACE))
            .await;
        phone.edit_text(FORM_SURFACE, "name", "api");
        assert_eq!(phone.press(FORM_SURFACE, "stale").await, Ok(Vec::new()));
        phone
            .until(|phone| phone.surfaces[FORM_SURFACE].stale.is_some())
            .await;
        let sent = phone.fake.surface_actions(&SessionId::from("s1"));
        assert_eq!(sent[0].action["action"]["name"], REFUSED_EVENT);
        let root = phone.root(FORM_SURFACE);
        assert!(!button(root, "deploy").enabled);
        let name = field(root, "name");
        assert_eq!(phone.surfaces[FORM_SURFACE].state, SurfaceState::Closed);
        assert_eq!((name.value.as_str(), name.input.editable), ("", false));
    });
}

/// The gallery's picture is fetched, its link opens on the phone, and its
/// secret stays out of `Debug`.
#[test]
fn a_gallery_serves_its_picture_and_link() {
    block_on(async {
        let mut phone = Phone::on("s1").await;
        phone
            .prompt("gallery", |phone| {
                phone.surfaces.contains_key(GALLERY_SURFACE)
            })
            .await;
        assert!(!format!("{:?}", phone.surfaces).contains("hunter2"));
        let original = field(phone.root(GALLERY_SURFACE), "secret").clone();
        let call = phone.surfaces[GALLERY_SURFACE].call.clone().expect("shown");
        assert!(phone
            .client
            .leave_surface("devbox", phone.session, GALLERY_SURFACE, &call)
            .is_none());
        phone.edit_text(GALLERY_SURFACE, "secret", "not-for-debug");
        let secret = field(phone.root(GALLERY_SURFACE), "secret");
        assert_eq!(secret.value.len(), "not-for-debug".len());
        let refusal = phone
            .press(GALLERY_SURFACE, "secret")
            .await
            .expect_err("not a button");
        assert!(!format!("{secret:?} {refusal:?} {refusal}").contains(&secret.value));
        let restored = phone
            .client
            .leave_surface("devbox", phone.session, GALLERY_SURFACE, &call)
            .expect("edited field");
        assert_eq!(
            field(restored.root.as_ref().expect("gallery"), "secret"),
            &original
        );
        phone.surfaces.insert(restored.id.clone(), restored);
        assert_eq!(
            phone.press(GALLERY_SURFACE, "link").await,
            Ok(vec!["https://a2ui.org".to_owned()])
        );
        assert_eq!(phone.fake.surface_actions(&SessionId::from("s1")), []);

        phone.edit(GALLERY_SURFACE, "tabs", SurfaceEdit::Tab { tab: 1 });
        let image = nodes(phone.root(GALLERY_SURFACE))
            .into_iter()
            .find_map(|node| match node {
                SurfaceNode::Picture { image, .. } => Some(image.clone()),
                _ => None,
            })
            .expect("the picture");
        assert!(matches!(image, ImageRef::Surface { .. }));
        let bytes = phone.client.image("devbox", "s1", image).await;
        assert!(bytes.expect("the picture").starts_with(b"\x89PNG"));
    });
}

/// What the person entered outlasts a reconnect, as when the app comes back
/// to the front.
#[test]
fn a_half_filled_form_outlasts_a_reconnect() {
    block_on(async {
        let mut phone = Phone::on("s1").await;
        phone
            .prompt("ui", |phone| phone.surfaces.contains_key(FORM_SURFACE))
            .await;
        phone.edit_text(FORM_SURFACE, "name", "api");
        phone.edit_text(FORM_SURFACE, "timeout", "3x");

        phone.client.begin_suspend();
        phone.client.suspend().await;
        phone.client.resume_now();
        phone.connected().await;
        phone.replayed(Resume::Tail).await;
        // Read back through an edit of another control.
        phone.edit_text(FORM_SURFACE, "notes", "soon");
        let root = phone.root(FORM_SURFACE);
        assert_eq!(field(root, "name").value, "api");
        assert_eq!(field(root, "timeout").value, "3x");
    });
}

/// A daemon that restarted before the session saved an entry replays the
/// whole conversation. The same question gets its draft back.
#[test]
fn a_whole_replay_restores_the_same_forms_draft() {
    block_on(async {
        let mut phone = Phone::on("s1").await;
        phone
            .prompt("ui", |phone| phone.surfaces.contains_key(FORM_SURFACE))
            .await;
        phone.edit_text(FORM_SURFACE, "name", "api");
        phone.fake.restart();
        phone.replayed(Resume::Rewind).await;
        let (now, calls) = drawn(&phone);
        assert_eq!(calls.len(), 1, "the replay shows the form");
        assert_eq!(now.as_ref(), calls.last());
        assert_eq!(field(phone.root(FORM_SURFACE), "name").value, "api");
    });
}

#[test]
fn leaving_keeps_drafts_until_the_machine_is_removed() {
    block_on(async {
        let mut phone = Phone::on("s1").await;
        phone
            .prompt("ui", |phone| phone.surfaces.contains_key(FORM_SURFACE))
            .await;
        phone.edit_text(FORM_SURFACE, "name", "api");
        phone.edit_text(FORM_SURFACE, "timeout", "3x");
        for remove in [false, true] {
            phone
                .client
                .detach("devbox", phone.session)
                .await
                .expect("detach");
            if remove {
                phone.surfaces.clear();
                phone.client.remove("devbox");
                phone
                    .client
                    .connect(&Machine {
                        id: "devbox".to_owned(),
                        address: phone.bridge.address().to_string(),
                        token: TOKEN.to_owned(),
                    })
                    .expect("connect again");
                phone.connected().await;
            }
            phone
                .client
                .attach("devbox", phone.session)
                .await
                .expect("reattach");
            (phone.replayed(if remove { Resume::Reset } else { Resume::Tail })).await;
            let root = phone.root(FORM_SURFACE);
            assert_eq!(field(root, "name").value, if remove { "" } else { "api" });
            assert_eq!(field(root, "timeout").value == "3x", !remove);
        }
    });
}

#[test]
fn a_second_device_answers_the_waiting_call() {
    block_on(async {
        let mut phone = Phone::on("s1").await;
        phone
            .prompt("ui", |phone| phone.surfaces.contains_key(FORM_SURFACE))
            .await;
        phone.edit_text(FORM_SURFACE, "name", "unsent");
        let other = Client::new();
        other
            .connect(&Machine {
                id: "devbox".to_owned(),
                address: phone.bridge.address().to_string(),
                token: TOKEN.to_owned(),
            })
            .expect("connect");
        other.attach("devbox", phone.session).await.expect("attach");
        let revision = loop {
            if let ClientEvent::SurfaceChanged { surface, .. } = within(other.next_event()).await {
                break surface.revision;
            }
        };
        while !matches!(
            within(other.next_event()).await,
            ClientEvent::TimelineReplaced { .. }
        ) {}
        other
            .press_surface(
                "devbox",
                phone.session,
                FORM_SURFACE,
                &control("cancel"),
                revision,
            )
            .await
            .expect("answer");
        phone
            .until(|phone| phone.surfaces[FORM_SURFACE].state == SurfaceState::Answered)
            .await;
        assert_eq!(field(phone.root(FORM_SURFACE), "name").value, "");
    });
}
