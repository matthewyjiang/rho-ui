//! Copying a picture (`copy_image.rs`).

use super::*;

/// The picture on the clipboard, taken off it, with its pixels.
fn copied(ui: &mut Harness) -> Option<(ClipboardItem, image::RgbaImage)> {
    let item = ui.cx.update(|cx| cx.read_from_clipboard())?;
    let image = item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::Image(image) => Some(image),
        ClipboardEntry::String(_) | ClipboardEntry::ExternalPaths(_) => None,
    })?;
    assert_eq!(image.format(), ImageFormat::Png, "what every app takes");
    let pixels = image::load_from_memory(image.bytes()).expect("the copy decodes");
    ui.cx
        .update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(String::new())));
    Some((item, pixels.into_rgba8()))
}

fn wait_for_copy(ui: &mut Harness) -> (ClipboardItem, image::RgbaImage) {
    let mut copy = None;
    ui.poll(
        WAIT,
        "the copy",
        |ui| {
            copy = copied(ui);
            copy.is_some()
        },
        |_| "nothing on the clipboard".to_owned(),
    );
    copy.expect("polled until there was one")
}

fn right_click(ui: &mut Harness, inside: &'static str, id: &'static str) {
    ui.act(|window, cx| {
        let at = window.within(inside).find(id).bounds().center();
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Right, cx);
        window.pointer_up(at, MouseButton::Right, cx);
    });
}

/// A reply's GIF copies as a PNG of its first frame at full size, from the
/// lightbox's button and copy key, and from its menu, which leaves the
/// keyboard in the message box: a paste then attaches the copy, once.
#[test]
fn a_picture_copies_from_the_lightbox_and_its_menu() {
    let gif = super::gif::red_then_blue();
    let (_dir, mut ui, [plot, _]) = reply_with_pictures("copy-image", gif);
    ui.wait_until("the picture", |window, _, _| is_visible(window, "picture"));
    let is_whole = |copy: &image::RgbaImage| {
        assert_eq!(copy.dimensions(), (320, 160), "its full size");
        assert_eq!(copy.get_pixel(160, 80).0, RED, "its first frame");
    };

    ui.act(|window, cx| window.within(plot).click("picture", cx));
    ui.wait_until("the lightbox", |window, _, _| {
        is_visible(window, "lightbox-copy")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    shots(&mut ui, "lightbox");
    ui.click("lightbox-copy");
    is_whole(&wait_for_copy(&mut ui).1);
    shots(&mut ui, "copied");
    ui.act(|window, cx| window.press("secondary-c", cx));
    is_whole(&wait_for_copy(&mut ui).1);
    scale_window(&mut ui, 100, (390., 844.));
    ui.cx.advance_clock(Duration::from_secs(3));
    ui.act(|window, _| {
        let stage = window.find("lightbox-stage").bounds();
        let dialog = window.find("lightbox").bounds();
        assert!(stage.right() < dialog.right(), "{stage:?} in {dialog:?}");
    });
    shots(&mut ui, "lightbox-phone");
    scale_window(&mut ui, 100, (1200., 800.));
    ui.act(|window, cx| window.press("escape", cx));
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.wait_until("the lightbox closed", |window, _, _| {
        !is_visible(window, "lightbox")
    });

    right_click(&mut ui, plot, "picture");
    ui.wait_until("the menu", |window, _, _| {
        !window.find_all_by_role(gpui_kit::Role::MenuItem).is_empty()
    });
    shots(&mut ui, "menu");
    click_menu_item(&mut ui, "Copy image");
    let (item, copy) = wait_for_copy(&mut ui);
    is_whole(&copy);
    // The message box has the keyboard again.
    ui.act(|window, cx| {
        cx.write_to_clipboard(item);
        window.press("secondary-v", cx);
    });
    ui.wait_until("the attachment", |window, _, _| {
        is_visible(window, "composer-attachment-1")
    });
    ui.act(|window, _| {
        assert!(window.try_find("composer-attachment-2").is_none(), "once");
    });
}

/// A diagram copies as it shows, on the theme's background rather than on
/// nothing, where a dark theme's white lines would be lost in another app.
#[test]
fn a_diagram_copies_on_its_background() {
    let mut ui = Harness::start("copy-diagram", Script::default());
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.send("figures");
    ui.wait_for_session("the reply", |session| {
        session.state() == &RunState::Idle
            && matches!(session.entries().last(), Some(Entry::Agent(_)))
    });
    let wide: &'static str = match ui.session().entries().last() {
        Some(Entry::Agent(message)) => {
            let start = message.text().find("```mermaid\nflowchart LR");
            format!("diagram-{}", start.expect("the wide diagram")).leak()
        }
        other => panic!("the reply is last: {other:?}"),
    };
    ui.wait_until("the diagram", |window, _, _| is_visible(window, wide));
    right_click(&mut ui, wide, "picture");
    click_menu_item(&mut ui, "Copy image");
    let (_, copy) = wait_for_copy(&mut ui);
    let background: gpui_kit::Rgba = ui.cx.update(|cx| cx.theme().background).into();
    assert_eq!(
        copy.get_pixel(0, 0).0,
        u32::from(background).to_be_bytes(),
        "its corner"
    );
    let first = copy.get_pixel(0, 0);
    assert!(copy.pixels().any(|pixel| pixel != first), "it is drawn");
}

/// A picture whose pixels don't read says that it wasn't copied, and leaves
/// the clipboard as it was.
#[test]
fn a_picture_that_does_not_decode_says_it_was_not_copied() {
    let mut cut = crate::attachments::png(640, 320, RED);
    cut.truncate(cut.len() / 2);
    let mut ui = Harness::start("copy-cut-short", Script::default());
    ui.choose_new("Session");
    ui.wait_until("the draft", |window, _, _| is_visible(window, "draft-view"));
    ui.paste(gpui_kit::Image::from_bytes(ImageFormat::Png, cut));
    ui.wait_until("the attachment", |window, _, _| {
        is_visible(window, "composer-attachment-1")
    });
    ui.click("composer-send");
    ui.wait_until("the sent one", |window, _, _| {
        is_visible(window, "user-0-attachment-0")
    });
    ui.cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("kept".to_owned()));
    });
    ui.click("user-0-attachment-0");
    ui.wait_until("the lightbox", |window, _, _| {
        is_visible(window, "lightbox-copy")
    });
    ui.click("lightbox-copy");
    ui.wait_until("the notice", |window, _, _| {
        is_visible(window, "notice-words")
    });
    ui.cx.advance_clock(Duration::from_secs(1));
    ui.shot("notice");
    let kept = ui.cx.update(|cx| cx.read_from_clipboard()?.text());
    assert_eq!(kept.as_deref(), Some("kept"));
}
