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
                TimelineRow::User { images, text, .. } if text == "Compare these photos" => {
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
                && open.attachments.items.with(|items| items.len() == 4)
            {
                "Ready"
            } else {
                "Preparing"
            }
        }))
}

#[test]
fn photos_from_library_camera_files_and_paste_reach_rho_upright_without_exif() -> Result<(), String>
{
    let mut app = Headless::start(EngineConfig::new(Root::of::<PhotoPrompt>())).unwrap();
    app.wait_for("text:Ready")?;
    app.press("id:send")?;
    app.wait_for("text:Checked")
}

#[test]
fn files_measure_the_contents_and_long_scans_fit_from_files_or_paste() {
    use image::{ImageEncoder, codecs::png::PngEncoder};
    let notes = PickedFile::new("notes.txt", "text/plain", vec![b'a'; 312 << 10].into());
    assert_eq!(
        super::prepare(Source::Files, &notes).err().as_deref(),
        Some("312 KiB · limit 200 KiB")
    );
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&[0; 8192 * 2], 8192, 2, image::ExtendedColorType::L8)
        .unwrap();
    let scan = PickedFile::new("scan.png", "image/png", bytes.into());
    for source in [Source::Files, Source::Paste] {
        let item = super::prepare(source, &scan).unwrap();
        let rho_mobile_core::OutgoingAttachment::Image { bytes, .. } = item.attachment.as_ref()
        else {
            panic!("not a picture")
        };
        let png = image::codecs::png::PngDecoder::new(Cursor::new(bytes)).unwrap();
        assert_eq!(png.dimensions(), (4096, 1));
    }
}
