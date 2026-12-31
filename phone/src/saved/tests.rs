use super::*;

fn sent(text: &str, key: &PromptKey) -> crate::session::Submission {
    let mut send = crate::session::Submission::new(text.into(), vec![], None);
    send.key = key.clone();
    send
}

fn has_key(path: &std::path::Path, key: &PromptKey) -> bool {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => panic!("could not check the receipt store"),
    };
    let key = serde_json::to_vec(key).unwrap();
    bytes.windows(key.len()).any(|part| part == key)
}

#[test]
fn reading_after_a_restart_is_private_to_the_pairing_and_tolerates_damage() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drafts");
    let restart = || Store::open(path.clone());
    let target = |machine: &str| BoxId::Session {
        machine: machine.into(),
        session: "same".into(),
    };
    let a = target("a");
    let b = target("b");
    let store = restart();
    store.replace(&a, "earlier").unwrap();
    store.replace(&a, "latest").unwrap();
    store.replace(&b, "separate").unwrap();
    store.replace(&BoxId::New, "new").unwrap();
    drop(store);
    let store = restart();
    assert!(store.text(&a) == "latest");
    let first = PromptKey::new();
    let second = PromptKey::new();
    store
        .sending(&a, &sent("latest", &first), "", false, None)
        .unwrap();
    store
        .sending(&b, &sent("separate", &second), "", false, None)
        .unwrap();
    assert!(has_key(&path, &first) && has_key(&path, &second));
    assert!(
        store
            .forget("a", false, || {
                let staged =
                    || serde_json::from_slice::<Rotation>(&fs::read(&path).unwrap()).unwrap();
                assert!(staged().finish(Some(false)).iter().any(|d| d.target == a));
                assert!(!staged().finish(Some(true)).iter().any(|d| d.target == a));
                Err(())
            })
            .is_err()
    );
    assert!(has_key(&path, &first) && restart().text(&a) == "latest");
    let other = BoxId::Session {
        machine: "a".into(),
        session: "another".into(),
    };
    store.replace(&other, "also private").unwrap();
    let late = store.pending().into_iter().find(|d| d.target == a).unwrap();
    store.forget("a", false, || Ok(())).unwrap();
    assert!(store.confirm(&late).is_none());
    assert!(restart().text(&other).is_empty());
    assert!(!has_key(&path, &first) && has_key(&path, &second));
    drop(store);
    let store = restart();
    assert!(store.text(&a).is_empty());
    assert!(store.text(&b) == "separate");
    assert!(store.text(&BoxId::New) == "new");
    store.replace(&b, "").unwrap();
    assert!(restart().text(&b).is_empty());
    assert!(!has_key(&path, &second));
    fs::write(&path, b"{").unwrap();
    assert!(restart().text(&BoxId::New).is_empty());
}

fn reply(id: &str) -> Reply {
    serde_json::from_value(serde_json::json!({
        "machine": "desk", "session": "atlas",
        "about": {"message": {"kind": "tool_call", "id": id}, "author": "bot", "text": id, "act": {"kind": "reply"}}
    })).unwrap()
}

fn target() -> BoxId {
    BoxId::Session {
        machine: "desk".into(),
        session: "atlas".into(),
    }
}

#[test]
fn restart_while_sending_checks_the_original_key_without_resending() {
    use rho_mobile_core::{ClientEvent, FakeMachine};
    let machine = FakeMachine::start();
    machine.save_session("atlas", "Map");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drafts");
    let restart = || Store::open(path.clone());
    let target = target();
    let key = PromptKey::new();
    let text = "Wait for the map";
    restart().replace(&target, text).unwrap();
    assert!(restart().text(&target) == text);
    restart()
        .sending(&target, &sent(text, &key), "", false, None)
        .unwrap();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let client = Client::new();
            let store = restart();
            let draft = store.pending().pop().unwrap();
            assert!(store.check(&client, &draft).await.is_none());
            assert!(restart().text(&target) == text);
            client.connect(&machine.machine("desk".into())).unwrap();
            client.attach("desk", "atlas").await.unwrap();
            while !matches!(
                client.next_event().await,
                ClientEvent::TimelineReplaced { .. }
            ) {}
            client
                .prompt("desk", "atlas", "flaky", vec![], &PromptKey::new())
                .await
                .unwrap();
            assert!(store.check(&client, &draft).await.is_none());
            assert!(restart().text(&target) == text);
            machine.hold_prompt_answers();
            {
                let mut send = Box::pin(client.steer("desk", "atlas", text, vec![], &key, None));
                std::future::poll_fn(|cx| {
                    assert!(send.as_mut().poll(cx).is_pending());
                    if machine.steer_texts("atlas").is_empty() {
                        cx.waker().wake_by_ref();
                        std::task::Poll::Pending
                    } else {
                        std::task::Poll::Ready(())
                    }
                })
                .await;
            }
            drop(client);
            machine.release_prompt_answers();
            let client = Client::new();
            client.connect(&machine.machine("desk".into())).unwrap();
            while !matches!(
                client.next_event().await,
                ClientEvent::Connection {
                    state: ConnectionState::Connected,
                    ..
                }
            ) {}
            let store = restart();
            let draft = store.pending().pop().unwrap();
            assert!(store.text(&target) == text);
            assert!(
                store
                    .check(&client, &draft)
                    .await
                    .is_some_and(|s| s.is_empty())
            );
            assert!(restart().text(&target).is_empty());
            assert!(!has_key(&path, &key));
            store
                .sending(&target, &sent(text, &key), "later", false, None)
                .unwrap();
            let store = restart();
            let draft = store.pending().pop().unwrap();
            assert!(
                store
                    .check(&client, &draft)
                    .await
                    .is_some_and(|s| s == "later")
            );
            assert!(restart().text(&target) == "later");
            assert!(!has_key(&path, &key));
            store
                .sending(&target, &sent(text, &key), "", false, None)
                .unwrap();
            let store = restart();
            let draft = store.pending().pop().unwrap();
            store.replace(&target, "new typing").unwrap();
            assert!(store.check(&client, &draft).await.is_none());
            assert!(restart().text(&target) == "new typing");
            assert!(!has_key(&path, &key));
            assert!(machine.steer_texts("atlas").len() == 1);
        });
}

/// The first upload has its own receipt, not a prompt to check or send on startup.
#[test]
fn interrupted_first_upload_retains_text_until_matching_acknowledgement() {
    let dir = tempfile::tempdir().unwrap();
    let restart = || Store::open(dir.path().join("drafts"));
    let send = crate::session::Submission::new("Map".into(), vec![], None);
    restart().replace(&BoxId::New, &send.text).unwrap();
    let store = restart();
    store.first(&target(), &send, true).unwrap();
    assert!(!has_key(&dir.path().join("drafts"), &send.key));
    assert!(restart().pending().is_empty());
    assert_eq!(restart().text(&target()), "Map");
    store.settle(&target(), &send, false).unwrap();
    assert_eq!(restart().text(&BoxId::New), "Map");
    store.first(&target(), &send, true).unwrap();
    store.settle(&target(), &send, true).unwrap();
    assert!(restart().text(&target()).is_empty());
    store.uploading(&target(), &send).unwrap();
    store.replace(&target(), "Map").unwrap();
    store.settle(&target(), &send, true).unwrap();
    assert_eq!(restart().text(&target()), "Map");
}

#[test]
fn damaged_receipt_keeps_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("drafts");
    let store = Store::open(file.clone());
    store
        .sending(
            &target(),
            &sent("waiting", &PromptKey::new()),
            "",
            false,
            None,
        )
        .unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert!(json[0]["pending"]["key"].is_string());
    json[0]["pending"]["key"] = serde_json::Value::Null;
    fs::write(&file, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(Store::open(file).text(&target()) == "waiting");
}

#[test]
fn a_failed_write_does_not_hide_an_unconfirmed_message() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("drafts");
    let store = Store::open(file.clone());
    store
        .sending(
            &target(),
            &sent("waiting", &PromptKey::new()),
            "",
            false,
            None,
        )
        .unwrap();
    let tmp = file.with_extension("new");
    fs::create_dir(&tmp).unwrap();
    assert!(store.replace(&target(), "later").is_err());
    assert!(store.text(&target()) == "waiting");
    fs::remove_dir(tmp).unwrap();
    store.replace(&target(), "later").unwrap();
    assert!(Store::open(file).text(&target()) == "later");
}

#[test]
fn restart_after_an_idle_prompt_started_but_before_its_answer() {
    use crate::session::Submission;
    use rho_mobile_core::{ClientEvent, FakeMachine};

    let machine = FakeMachine::start();
    machine.retain_prompt_receipts();
    machine.save_session("atlas", "Map");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drafts");
    let restart = || Store::open(path.clone());
    let send = Submission::new("flaky".into(), vec![], None);
    restart().replace(&BoxId::New, &send.text).unwrap();
    restart().first(&target(), &send, false).unwrap();
    assert!(restart().text(&BoxId::New).is_empty());
    restart().settle(&target(), &send, false).unwrap();
    assert!(restart().text(&BoxId::New) == send.text);
    assert!(!has_key(&path, &send.key));
    restart().first(&target(), &send, false).unwrap();
    assert!(has_key(&path, &send.key));
    assert!(send.receipt(false, "new typing").is_none());
    restart().replace(&target(), &send.text).unwrap();
    restart().settle(&target(), &send, true).unwrap();
    assert!(restart().text(&target()) == send.text);
    restart().replace(&target(), "").unwrap();
    restart().first(&target(), &send, false).unwrap();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let client = Client::new();
            client.connect(&machine.machine("desk".into())).unwrap();
            client.attach("desk", "atlas").await.unwrap();
            while !matches!(
                client.next_event().await,
                ClientEvent::TimelineReplaced { .. }
            ) {}
            machine.hold_prompt_answers();
            {
                let mut prompt =
                    Box::pin(client.prompt("desk", "atlas", &send.text, vec![], &send.key));
                std::future::poll_fn(|cx| {
                    assert!(prompt.as_mut().poll(cx).is_pending());
                    if machine.prompts("atlas") == 0 {
                        cx.waker().wake_by_ref();
                        std::task::Poll::Pending
                    } else {
                        std::task::Poll::Ready(())
                    }
                })
                .await;
            }
            drop(client);
            machine.release_prompt_answers();
            let store = restart();
            assert!(store.text(&target()) == send.text);
            let draft = store.pending().pop().unwrap();
            let client = Client::new();
            client.connect(&machine.machine("desk".into())).unwrap();
            while !matches!(
                client.next_event().await,
                ClientEvent::Connection {
                    state: ConnectionState::Connected,
                    ..
                }
            ) {}
            assert!(
                store
                    .check(&client, &draft)
                    .await
                    .is_some_and(|s| s.is_empty())
            );
            assert!(restart().text(&target()).is_empty());
            assert!(!has_key(&path, &send.key));
            assert!(machine.prompts("atlas") == 1);
        });
}

#[test]
fn restart_reports_lost_attachments_even_without_text_until_removed_or_confirmed() {
    let dir = tempfile::tempdir().unwrap();
    let restart = || Store::open(dir.path().join("drafts"));
    for id in [BoxId::New, target()] {
        for text in ["Map", ""] {
            restart().write(&id, text, true, None, None).unwrap();
            assert_eq!(restart().restore(&id), (text.into(), true, None));
            restart().replace(&id, text).unwrap();
            assert_eq!(restart().restore(&id), (text.into(), false, None));
        }
    }
    let send = crate::session::Submission::new(String::new(), vec![], None);
    restart().write(&BoxId::New, "", true, None, None).unwrap();
    let store = restart();
    store.first(&target(), &send, true).unwrap();
    assert!(restart().restore(&target()).1);
    store.settle(&target(), &send, false).unwrap();
    assert!(restart().restore(&BoxId::New).1);
    store.first(&target(), &send, true).unwrap();
    store.settle(&target(), &send, true).unwrap();
    assert!(!restart().restore(&target()).1);
    assert!(!restart().restore(&BoxId::New).1);
    let mut photo_send = sent("", &send.key);
    photo_send.attachments.push(std::sync::Arc::new(
        rho_mobile_core::OutgoingAttachment::Image {
            bytes: vec![1],
            mime_type: "image/png".into(),
        },
    ));
    restart()
        .sending(&target(), &photo_send, "", false, None)
        .unwrap();
    let photo = restart().pending().pop().unwrap();
    assert!(restart().restore(&target()).1);
    restart().return_held(&target(), "held", None).unwrap();
    assert!(restart().restore(&target()).1);
    assert_eq!(restart().confirm(&photo).as_deref(), Some("held"));
    assert!(!restart().restore(&target()).1);
    restart()
        .sending(&target(), &sent("Earlier", &send.key), "", true, None)
        .unwrap();
    let earlier = restart().pending().pop().unwrap();
    restart().confirm(&earlier).unwrap();
    assert_eq!(restart().restore(&target()), (String::new(), true, None));
}

/// A receipt owns the sent quote, never a later quote-only draft. The same
/// draft file must still load text from older versions and unrelated sessions.
#[test]
fn restart_and_receipt_keep_the_right_quote() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drafts");
    let restart = || Store::open(path.clone());
    fs::write(&path, br#"[{"target":"New","text":"earlier"}]"#).unwrap();
    let mut send = sent("sent", &PromptKey::new());
    send.reply = Some(reply("original"));
    let later = reply("later");
    restart()
        .sending(&target(), &send, "", false, Some(later.clone()))
        .unwrap();
    let pending = restart().pending().pop().unwrap();
    assert_eq!(
        restart().restore(&target()),
        ("sent".into(), false, send.reply.clone())
    );
    restart().confirm(&pending).unwrap();
    assert_eq!(
        restart().restore(&target()),
        (String::new(), false, Some(later))
    );
    assert_eq!(restart().text(&BoxId::New), "earlier");
    let other = BoxId::Session {
        machine: "other".into(),
        session: "atlas".into(),
    };
    restart()
        .write(&other, "unrelated", false, send.reply.clone(), None)
        .unwrap();
    assert_eq!(restart().restore(&other), ("unrelated".into(), false, None));
    restart().uploading(&target(), &send).unwrap();
    assert_eq!(
        restart().restore(&target()),
        ("sent".into(), true, send.reply)
    );
}

#[test]
fn cancelling_a_restored_quote_keeps_the_missing_attachment_warning() -> Result<(), String> {
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::sync::Arc;

    #[component]
    fn RestoredReply() -> impl IntoElement {
        let desk = rho_mobile_core::FakeMachine::picture_chat();
        let client = Arc::new(Client::new());
        client.connect(&desk.machine("desk".into())).unwrap();
        let open = crate::session::Open::new(
            signal_with(client.clone(), SignalEquals::Never),
            "desk".into(),
            "atlas".into(),
        );
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("drafts");
        Store::open(file.clone())
            .write(&target(), "Caption", true, Some(reply("Map")), None)
            .unwrap();
        let (text, missing, reply) = Store::open(file).restore(&target());
        open.draft.set(text);
        open.attachments.missing.set(missing);
        open.reply.set(reply);
        spawn(async move {
            let _desk = desk;
            open.attach().await;
            loop {
                open.apply(client.next_event().await);
            }
        });
        view().child(when(
            move || open.writable(),
            move || crate::composer::extras(open),
        ))
    }
    let mut app = Headless::start(EngineConfig::new(Root::of::<RestoredReply>())).unwrap();
    let warning = "text:Attachments weren’t restored.";
    app.wait_for(warning)?;
    app.press("label:Cancel reply")?;
    app.wait_for_gone("label:Cancel reply", std::time::Duration::from_secs(5))?;
    assert!(app.screen().matches(warning)?);
    Ok(())
}
