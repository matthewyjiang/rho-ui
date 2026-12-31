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
        item.inline().unwrap().as_ref(),
        rho_mobile_core::OutgoingAttachment::Resource { text: body, .. } if body == text
    ));
    let named = PickedFile::new("Küste 2?#.txt", "text/plain", b"hello".to_vec().into());
    assert!(
        matches!(super::prepare(Source::Files, &named), Ok(super::Item::File(f)) if f.name == named.name)
    );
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
        assert_eq!(png.dimensions(), (8192, 2));
    }
}

/// Keep the full chart until the phone has inspected its pixels, but let ImageIO
/// reduce a large photo before the encoded size check would reject it.
#[test]
fn iphone_photos_keeps_charts_and_resizes_over_budget_stills_before_admission() {
    use nsh_core::picker::{Encoding, PickFormat};

    let request = super::pick::library_request(true);
    assert_eq!(request.limit, 6);
    assert_eq!(request.format, PickFormat::Compatible);
    let chart = Size::new(DevicePixels(2400), DevicePixels(6435));
    for mime in ["image/jpeg", "image/png", "image/webp", "image/gif"] {
        assert_eq!(request.needs_encoding(mime, chart), Encoding::Keep);
    }
    assert_eq!(
        super::pick::library_request(false).max_dimension,
        Some(DevicePixels(4096))
    );

    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode(&[0; 5000], 5000, 1, image::ExtendedColorType::L8)
        .unwrap();
    bytes.resize(
        usize::try_from(rho_mobile_core::attachment_limits().image_bytes).unwrap(),
        0,
    );
    let file = PickedFile::new("photo.jpg", "image/jpeg", bytes.into());
    let ready = super::photo::library(file, |_, name, request| {
        assert_eq!(request.max_dimension, Some(DevicePixels(4096)));
        Some(PickedFile::new(name, "image/jpeg", tagged_photo().into()))
    })
    .unwrap();
    super::prepare(Source::Library, &ready).unwrap();
}

/// A giant GIF canvas cannot be decoded just to find a second frame.
#[test]
fn only_a_complete_single_frame_gif_can_go_to_imageio() {
    let make = |frames| {
        let mut bytes = Vec::new();
        let mut encoder =
            gif::Encoder::new(&mut bytes, 8000, 6000, &[0, 0, 0, 255, 255, 255]).unwrap();
        for _ in 0..frames {
            encoder
                .write_frame(&gif::Frame::from_indexed_pixels(1, 1, vec![0], None))
                .unwrap();
        }
        drop(encoder);
        bytes
    };
    let file = |bytes: Vec<u8>| PickedFile::new("scan.gif", "image/gif", bytes.into());
    let ready = super::photo::library(file(make(1)), |_, name, _| {
        Some(PickedFile::new(name, "image/jpeg", tagged_photo().into()))
    })
    .unwrap();
    super::prepare(Source::Library, &ready).unwrap();
    let mut truncated = make(1);
    truncated.pop();
    for bytes in [make(2), truncated] {
        assert!(
            super::photo::library(file(bytes), |_, _, _| panic!(
                "would flatten an unverified GIF"
            ))
            .is_err()
        );
    }
}

/// A scan beyond the full decoder's budget still sends its thin rules, not just sampled rows.
#[test]
fn a_large_scan_keeps_a_single_white_line() {
    use image::{ImageEncoder, codecs::png::PngEncoder};

    let mut scan = vec![0; 1024 * 24576];
    scan[..1024].fill(255);
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&scan, 1024, 24576, image::ExtendedColorType::L8)
        .unwrap();
    drop(scan);
    let file = PickedFile::new("chart.png", "image/png", bytes.into());
    let file = super::photo::library(file, |_, _, _| {
        panic!("a streamable PNG needs no native resize")
    })
    .unwrap();
    let item = super::prepare(Source::Files, &file).unwrap();
    let rho_mobile_core::OutgoingAttachment::Image { bytes, .. } = item.inline().unwrap().as_ref()
    else {
        panic!("not a picture")
    };
    let sent = image::load_from_memory(bytes).unwrap().into_rgba8();
    assert_eq!(sent.dimensions(), (170, 4096));
    assert_eq!(sent.get_pixel(0, 0).0, [43, 43, 43, 255]);
    assert_eq!(sent.get_pixel(0, 1).0, [0, 0, 0, 255]);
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

#[component]
fn Resend() -> impl IntoElement {
    let machine = FakeMachine::start();
    machine.save_session("atlas", "Map");
    machine.hold_uploads();
    let client = Arc::new(Client::new());
    client.connect(&machine.machine("desk".into())).unwrap();
    let machine = stored(machine);
    let open = Open::new(
        signal_with(client.clone(), SignalEquals::Never),
        "desk".into(),
        "atlas".into(),
    );
    spawn(async move {
        open.attach().await;
        while !open.writable() {
            open.apply(client.next_event().await);
            open.refresh_settings();
        }
        open.draft.set("Check the map".into());
        let file = PickedFile::new("map.pdf", "application/pdf", vec![0; 100].into());
        open.attachments.receive(Source::Files, vec![file]).await;
        open.attachments.transfer.set(super::upload::State::Editing);
    });
    view()
        .child(crate::composer::extras(open))
        .child(crate::composer::composer(
            open,
            element_ref(),
            Owner::current(),
        ))
        .child(text(move || {
            if !open.busy.get()
                && !open.attachments.loading()
                && open.attachments.editing_uncertain()
                && open.draft.get() == "Check the map"
                && machine.with(|m| m.prompts("atlas")) == 0
            {
                "Needs confirmation"
            } else {
                "Waiting"
            }
        }))
}

/// Cancelling the second attempt says nothing about the first delivery.
#[test]
fn cancelling_a_resend_keeps_the_draft_and_the_next_send_requires_confirmation()
-> Result<(), String> {
    let mut app = Headless::start(EngineConfig::new(Root::of::<Resend>())).unwrap();
    app.answer_dialogs_myself();
    let confirm = |app: &mut Headless| {
        app.wait_until(
            "duplicate warning",
            std::time::Duration::from_secs(3),
            |s| !s.dialogs().is_empty(),
        )
    };
    app.wait_for("text:Needs confirmation")?;
    app.press("id:send")?;
    confirm(&mut app)?;
    app.answer_dialog(nsh_testing::DialogAnswer::Press("Send again".into()))?;
    app.wait_for("label:Cancel upload")?;
    app.press("id:send")?;
    app.wait_for("label:Remove attachment 1")?;
    app.wait_for("text:Needs confirmation")?;
    app.press("id:send")?;
    confirm(&mut app)
}

/// Binary, text, and normalized pictures picked in Files share one budget.
#[test]
fn files_count_original_sizes_and_report_a_single_excess_byte() {
    let text = PickedFile::new("notes.txt", "text/plain", vec![b'x'].into());
    let photo = PickedFile::new("photo.jpg", "image/jpeg", tagged_photo().into());
    for file in [text, photo] {
        assert_eq!(
            super::prepare(Source::Files, &file)
                .unwrap()
                .selected_bytes(),
            file.data.len() as u64
        );
    }
    let over = PickedFile::too_large("map.pdf", "application/pdf", (20 << 20) + 1);
    assert_eq!(
        super::prepare(Source::Files, &over).err().as_deref(),
        Some("20971521 bytes · limit 20.0 MiB")
    );
}

/// A renamed photo we can't normalize must not fall back to a verbatim file upload.
#[test]
fn unsupported_photos_do_not_bypass_metadata_removal() {
    for data in [
        b"II*\0\x08\0\0\0".as_slice(),
        b"\0\0\0\x18ftypheic",
        b"BM\0\0\0\0",
        b"\0\0\0\x18ftyphevc",
        b"\0\0\0\x14ftypisom\0\0\0\0heic",
        b"\0\0\0\x0cjP  \r\n\x87\n",
        b"\xff\x4f\xff\x51",
    ] {
        let file = PickedFile::new("map.bin", "application/octet-stream", data.to_vec().into());
        assert!(super::prepare(Source::Files, &file).is_err());
    }
}
