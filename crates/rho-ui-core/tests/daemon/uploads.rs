use std::{fs, future::pending, path::Path};

use rho_ui_core::{
    fake_daemon::{FakeDaemon, Script, TuiJob, TUI_SESSION},
    AttachedFile, Attachment, During, Entry, Prompt, Prompted, RemoteSendError, SelectedFile,
    Session, SessionId, UploadAction, UploadReceipt, MAX_PROMPT_ATTACHMENT_BYTES,
};
use smol::block_on;

use super::{connect, new_session, until};

const PROMPT: UploadAction = UploadAction::Prompt(During::Wait);

fn picked(path: &Path) -> Attachment {
    Attachment::File(SelectedFile::read(path).expect("fixture file").linked())
}

/// A mixed prompt dispatches only on its original connection and session.
/// A reconnect may look up the prompt but cannot dispatch it.
#[test]
fn uploaded_links_replace_only_selections_and_never_authorize_a_second_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Küste 2.pdf");
    fs::write(&path, b"binary\0").unwrap();
    let inline = Attachment::File(AttachedFile::resource("docs:notes".to_owned(), "notes"));
    let original = Prompt::new(
        "review".to_owned(),
        vec![picked(&path), inline.clone(), picked(&path)],
    );
    assert!(!format!("{original:?}").contains("Küste"));
    let fake = FakeDaemon::start(Script {
        mesh: super::MeshMethods::Served,
        ..Script::default()
    });
    fake.enable_named_uploads();
    block_on(async {
        let (daemon, mut events) = connect(&fake).await;
        let mut session = new_session(&daemon).await;
        let id = session.id().clone();
        let mut acks = Vec::new();
        let prepared = daemon
            .prepare_remote(&id, &original, PROMPT, pending(), |p| {
                acks.push((p.file, p.acknowledged));
            })
            .await
            .unwrap();
        assert_eq!(acks, [(0, 0), (0, 7), (1, 0), (1, 7)]);
        let (other, _events) = connect(&fake).await;
        assert!(matches!(
            other.dispatch_upload(&id, &prepared).await,
            Err(RemoteSendError::TargetChanged)
        ));
        assert!(matches!(
            daemon
                .dispatch_upload(&SessionId::from("other"), &prepared)
                .await,
            Err(RemoteSendError::TargetChanged)
        ));
        assert_eq!(fake.prompts(id.as_str()), 0);
        let UploadReceipt::Prompt(turn) = daemon.dispatch_upload(&id, &prepared).await.unwrap()
        else {
            panic!("prompt")
        };
        fake.finish(id.as_str());
        daemon
            .prompt(&id, &"later".into(), &super::PromptKey::generate())
            .await
            .unwrap();
        assert_eq!(other.prompt_sent(&id, &prepared).await.unwrap(), Some(turn));
        assert_eq!(fake.prompts(id.as_str()), 2);
        until(&mut events, &mut session, |s| !s.entries().is_empty()).await;
        let Entry::User(user) = &session.entries()[0] else {
            panic!("user echo")
        };
        let [Attachment::File(first), middle, Attachment::File(last)] = user.attachments() else {
            panic!("three attachments")
        };
        assert_eq!(middle, &inline);
        assert_eq!(first.name(), "Küste 2.pdf");
        assert_eq!(first.uri(), "file:///C:/Rho%20UI/1/0/K%C3%BCste%202.pdf");
        assert_eq!(last.uri(), "file:///C:/Rho%20UI/1/1/K%C3%BCste%202.pdf");
        assert_eq!(
            first.path().as_deref(),
            Some(Path::new(r"C:\Rho UI\1\0\Küste 2.pdf"))
        );
        let replay = Prompt::new(String::new(), user.attachments().to_vec());
        assert!(matches!(
            daemon
                .prepare_remote(&id, &replay, PROMPT, pending(), |_| panic!())
                .await,
            Err(RemoteSendError::Source { .. })
        ));
        // With a new file beside them, that one alone is uploaded.
        let mut attachments = user.attachments().to_vec();
        attachments.push(picked(&path));
        let again = Prompt::new(String::new(), attachments);
        let mut files = Vec::new();
        daemon
            .prepare_remote(&id, &again, PROMPT, pending(), |p| {
                files.push((p.file, p.acknowledged));
            })
            .await
            .unwrap();
        assert_eq!(files, [(0, 0), (0, 7)]);
    });
}

/// A stale or text-only steer must not send just the text or reach a later turn.
#[test]
fn uploaded_steer_requires_the_attached_turn_and_attachment_support() {
    let file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
    let prompt = Prompt::new("wait".to_owned(), vec![picked(&file)]);
    let fake = FakeDaemon::start(Script {
        tui_job: TuiJob::Running,
        ..Script::default()
    });
    fake.enable_uploads();
    block_on(async {
        let (d, _events) = connect(&fake).await;
        let id = SessionId::from(TUI_SESSION);
        let mut session = Session::new(id.clone());
        session.attached(d.attach(&id, None).await.unwrap());
        let action = UploadAction::Steer(session.running_turn().unwrap().clone());
        let prepared = d
            .prepare_remote(&id, &prompt, action.clone(), pending(), |_| {})
            .await
            .unwrap();
        let other = new_session(&d).await;
        let begun = d
            .prompt(other.id(), &"hold".into(), &super::PromptKey::generate())
            .await;
        let Ok(Prompted::Began(turn)) = begun else {
            panic!("a turn")
        };
        let stale = d
            .prepare_remote(&id, &prompt, UploadAction::Steer(turn), pending(), |_| {})
            .await
            .unwrap();
        assert!(matches!(
            d.dispatch_upload(&id, &stale).await,
            Err(RemoteSendError::Busy)
        ));
        let UploadReceipt::Steer(receipt) = d.dispatch_upload(&id, &prepared).await.unwrap() else {
            panic!("steer")
        };
        assert!(
            matches!(d.dispatch_upload(&id, &prepared).await, Ok(UploadReceipt::Steer(id)) if id == receipt)
        );
        let requests = fake.steers(TUI_SESSION);
        let [_, accepted, repeated] = requests.as_slice() else {
            panic!("stale, accepted and repeated requests")
        };
        assert_eq!(accepted, repeated);
        assert!(
            matches!(accepted.attachments(), [Attachment::File(file)] if file.uri() == "file:///C:/Rho%20UI/1/0")
        );
        fake.steer_with_text_alone();
        let (earlier, _events) = connect(&fake).await;
        assert!(matches!(
            earlier
                .prepare_remote(&id, &prompt, action, pending(), |_| panic!())
                .await,
            Err(RemoteSendError::Unsupported)
        ));
    });
}

/// The first file that can't be read stops the batch, but one after it is
/// named too, and one that can be read is not.
#[test]
fn a_failed_upload_names_every_file_that_failed() {
    let dir = tempfile::tempdir().unwrap();
    let paths = ["gone", "kept", "changed"].map(|name| dir.path().join(name));
    for path in &paths {
        fs::write(path, b"one").unwrap();
    }
    let original = Prompt::new(
        String::new(),
        paths.iter().map(|path| picked(path)).collect(),
    );
    fs::remove_file(&paths[0]).unwrap();
    fs::write(&paths[2], b"another").unwrap();
    let fake = FakeDaemon::start(Script::default());
    fake.enable_uploads();
    block_on(async {
        let (d, _events) = connect(&fake).await;
        let s = new_session(&d).await;
        assert!(matches!(
            d.prepare_remote(s.id(), &original, PROMPT, pending(), |_| {})
                .await,
            Err(RemoteSendError::Source { files }) if files == [0, 2]
        ));
    });
}

/// A replacement, growth after the last acknowledgement or cancellation
/// must fail the whole batch, including a sibling that already arrived.
#[test]
fn upload_fails_closed_after_selection_and_through_eof() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("picked");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("original");
    fs::write(&path, b"one").unwrap();
    let other = dir.path().join("other");
    fs::write(&other, b"two").unwrap();
    let original = Prompt::new(String::new(), vec![picked(&other), picked(&path)]);
    fs::rename(&path, dir.path().join("moved")).unwrap();
    fs::write(&path, b"two").unwrap();
    let fake = FakeDaemon::start(Script::default());
    block_on(async {
        let (old, _events) = connect(&fake).await;
        fake.enable_uploads();
        let (d, _events) = connect(&fake).await;
        let s = new_session(&d).await;
        let id = s.id();
        assert!(matches!(
            old.prepare_remote(id, &original, PROMPT, pending(), |_| panic!())
                .await,
            Err(RemoteSendError::Unsupported)
        ));
        let mut first = 0;
        assert!(matches!(
            d.prepare_remote(id, &original, PROMPT, pending(), |p| first =
                p.acknowledged)
                .await,
            Err(RemoteSendError::Source { files }) if files == [1]
        ));
        assert_eq!(first, 3);
        let (cancelled, cancel) = futures::channel::oneshot::channel::<()>();
        let mut send = Some(cancelled);
        assert!(matches!(
            d.prepare_remote(
                id,
                &original,
                PROMPT,
                async { cancel.await.unwrap() },
                |p| if p.acknowledged > 0 {
                    send.take().unwrap().send(()).unwrap();
                }
            )
            .await,
            Err(RemoteSendError::Cancelled)
        ));
        #[cfg(unix)]
        {
            let big = dir.path().join("large");
            let file = fs::File::create(&big).unwrap();
            let size = u64::try_from(SelectedFile::INLINE_BYTES).unwrap() + 1;
            file.set_len(size).unwrap();
            let growing = Prompt::new(String::new(), vec![picked(&big)]);
            let mut first_ack = None;
            let result = d
                .prepare_remote(id, &growing, PROMPT, pending(), |p| {
                    if p.acknowledged > 0 {
                        assert!(
                            first_ack.replace(p.acknowledged).is_none(),
                            "a second chunk escaped"
                        );
                        file.set_len(size + 1).unwrap();
                    }
                })
                .await;
            assert!(first_ack.is_some());
            assert!(matches!(result, Err(RemoteSendError::Source { .. })));
            for replacement in [false, true] {
                let changed = Prompt::new(String::new(), vec![picked(&path)]);
                let result = d
                    .prepare_remote(id, &changed, PROMPT, pending(), |p| {
                        if p.acknowledged == 0 {
                            return;
                        }
                        if replacement {
                            // The open descriptor still reads EOF. Only the path changed.
                            fs::rename(&folder, dir.path().join("old")).unwrap();
                            fs::create_dir(&folder).unwrap();
                            fs::write(&path, b"sibling").unwrap();
                        } else {
                            fs::write(&path, b"lengths").unwrap();
                        }
                    })
                    .await;
                assert!(matches!(result, Err(RemoteSendError::Source { .. })));
            }
        }
        let large = Prompt::new("x".repeat(MAX_PROMPT_ATTACHMENT_BYTES), vec![picked(&path)]);
        let prepared = d
            .prepare_remote(id, &large, PROMPT, pending(), |_| {})
            .await
            .unwrap();
        assert!(
            matches!(d.dispatch_upload(id,&prepared).await,Err(RemoteSendError::Limit{asked,limit,..}) if asked>limit)
        );
        assert_eq!(fake.prompts(id.as_str()), 0);
    });
}
