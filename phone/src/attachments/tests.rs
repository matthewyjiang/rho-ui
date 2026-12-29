use std::{io::Cursor, sync::Arc};

use image::{ImageDecoder, codecs::jpeg::JpegDecoder};
use nsh_core::{picker::PickedFile, prelude::*};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use rho_mobile_core::{Client, ClientEvent, FakeMachine, TimelineRow};

use super::{Source, photo::tagged_photo};
use crate::session::Open;

#[component]
fn PhotoPrompt() -> impl IntoElement {
    let machine = FakeMachine::start();
    machine.save_session("atlas", "Map");
    let client = Arc::new(Client::new());
    client.connect(&machine.machine("desk".into())).unwrap();
    let machine = stored(machine);
    let open = Open::new(
        signal_with(client.clone(), SignalEquals::Never),
        "desk".into(),
        "atlas".into(),
    );
    let checked = signal(false);
    spawn(async move {
        open.attach().await;
        while !open.writable() {
            open.apply(client.next_event().await);
            open.refresh_settings();
        }
        open.draft.set("Compare these photos".into());
        for source in [Source::Library, Source::Camera, Source::Files] {
            let file = PickedFile::new("photo.jpg", "image/jpeg", tagged_photo().into());
            open.attachments.receive(source, vec![file]).await;
        }
        let notes = PickedFile::new("Küste 2.txt", "text/plain", b"Coast".to_vec().into());
        open.attachments.receive(Source::Files, vec![notes]).await;
        let mut paste = PasteEvent::default();
        paste
            .files
            .push(PastedFile::new("photo.jpg", "image/jpeg", tagged_photo()));
        open.attachments.paste(&paste);

        while machine.with(|m| m.prompts("atlas")) == 0 {
            client.next_event().await;
        }
        // Replay on a separate client so the local pending row can't satisfy the test.
        let client = Client::new();
        client
            .connect(&machine.with(|m| m.machine("echo".into())))
            .unwrap();
        client.attach("echo", "atlas").await.unwrap();
        loop {
            let event = client.next_event().await;
            if !matches!(
                event,
                ClientEvent::TimelineChanged { .. } | ClientEvent::TimelineReplaced { .. }
            ) {
                continue;
            }
            let timeline = client.timeline("echo", "atlas").unwrap();
            let Some(images) = timeline.rows.into_iter().find_map(|row| match row {
                TimelineRow::User {
                    images,
                    text,
                    files,
                    origin: None,
                    ..
                } if text == "Compare these photos" => {
                    assert_eq!(files.as_slice(), ["Küste 2.txt"]);
                    Some(images)
                }
                _ => None,
            }) else {
                continue;
            };
            assert_eq!(machine.with(|m| m.prompts("atlas")), 1);
            assert_eq!(images.len(), 4);
            for image in images {
                let bytes = client.image("echo", "atlas", image).await.unwrap();
                let mut jpeg = JpegDecoder::new(Cursor::new(bytes)).unwrap();
                assert!(
                    jpeg.exif_metadata().unwrap().is_none(),
                    "EXIF reached the daemon"
                );
                assert_eq!(jpeg.dimensions(), (1, 2));
            }
            checked.set(true);
            break;
        }
    });
    nsh_base::button()
        .test_id("send")
        .on_press(move || open.submit())
        .child(text(move || {
            if checked.get() {
                "Checked"
            } else if !open.attachments.loading()
                && open.attachments.items.with(|items| items.len() == 5)
            {
                "Ready"
            } else {
                "Preparing"
            }
        }))
}

#[test]
fn sent_message_keeps_the_text_filename_and_rotates_all_four_photo_inputs_without_exif()
-> Result<(), String> {
    let mut app = Headless::start(EngineConfig::new(Root::of::<PhotoPrompt>())).unwrap();
    app.wait_for("text:Ready")?;
    app.press("id:send")?;
    app.wait_for("text:Checked")
}

#[test]
fn larger_text_files_need_uploads_and_scans_fit_from_files_or_paste() {
    use image::{ImageEncoder, codecs::png::PngEncoder};
    let text = "P1: fix the crash";
    let file = PickedFile::new("todo.txt", "text/plain", text.as_bytes().to_vec().into());
    let item = super::prepare(Source::Files, &file).unwrap();
    assert!(matches!(
        item.attachment.as_ref(),
        rho_mobile_core::OutgoingAttachment::Resource { text: body, .. } if body == text
    ));
    let notes = PickedFile::new("notes.txt", "text/plain", vec![b'a'; 312 << 10].into());
    assert!(matches!(
        super::prepare(Source::Files, &notes),
        Ok(super::Item::File(_))
    ));
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&[0; 8192 * 2], 8192, 2, image::ExtendedColorType::L8)
        .unwrap();
    let scan = PickedFile::new("scan.png", "image/png", bytes.into());
    for source in [Source::Files, Source::Paste] {
        let item = super::prepare(source, &scan).unwrap();
        let rho_mobile_core::OutgoingAttachment::Image { bytes, .. } =
            item.inline().unwrap().as_ref()
        else {
            panic!("not a picture")
        };
        let png = image::codecs::png::PngDecoder::new(Cursor::new(bytes)).unwrap();
        assert_eq!(png.dimensions(), (4096, 1));
    }
}

#[component]
fn TwoPictures() -> impl IntoElement {
    let draft = super::Attachments::new();
    let second = signal(None);
    spawn(async move {
        draft.add_photo().await;
        draft.add_photo().await;
        second.set(draft.snapshot().pop());
    });
    view().child(draft.strip(|| false)).child(text(move || {
        let items = draft.snapshot();
        if items.len() == 1
            && second.with(|s| s.as_ref().is_some_and(|last| Arc::ptr_eq(last, &items[0])))
        {
            "Second remains"
        } else {
            ""
        }
    }))
}

#[test]
fn only_the_corner_removes_its_picture() -> Result<(), String> {
    let mut app = Headless::start(EngineConfig::new(Root::of::<TwoPictures>())).unwrap();
    let first = "label:Remove attachment 1";
    let second = "label:Remove attachment 2";
    app.wait_for(second)?;
    let area = app.screen().layout(first)?.unwrap().bounds;
    let tile = "id:attachment >> nth=0";
    let origin = app.screen().layout(tile)?.unwrap().bounds.origin;
    // Headless targets a named view, not a coordinate. Check both the tile and its overlay.
    let lower_left = point(px(4.), px(52.));
    assert!(!area.contains(&(origin + lower_left)));
    assert!(app.press_at(tile, lower_left).is_err());
    assert!(app.screen().matches(second)?);
    assert_eq!(area.size.width, px(44.));
    assert_eq!(area.size.height, px(44.));
    assert_eq!(area.origin, origin + point(px(12.), px(0.)));
    app.press_at(first, point(px(34.), px(10.)))?;
    app.wait_for("text:Second remains")
}
