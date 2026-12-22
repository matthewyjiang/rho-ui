//! A dialog's popups stay over it however many dialogs the window has
//! opened.

use super::*;

/// GPUI Kit 0.13.0 drew each dialog a window opened a layer above the last,
/// closed ones too, and popups at a fixed one, so the 92nd dialog hid its
/// own dropdowns. Only what is drawn tells, as a hidden row still reads as
/// visible and still takes a click.
#[test]
fn a_dropdown_shows_over_its_dialog_after_many_dialogs() {
    let mut ui = Harness::start("dialog-layers", Script::default());
    for _ in 0..91 {
        ui.act(|window, cx| {
            crate::confirm::open_dialog(window, cx, |dialog, _, _| dialog);
        });
        ui.act(gpui_kit::component::WindowExt::close_dialog);
        ui.settle();
    }
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Rho");
    let picker = "setting-general.title_model";
    ui.wait_until("the model picker", |window, _, _| is_usable(window, picker));
    ui.settle();
    let before = capture(&mut ui);

    ui.click(picker);
    let row = "setting-model-fake/large";
    ui.wait_until("the models listed", |window, _, _| is_visible(window, row));
    ui.settle();
    ui.shot("listed");
    let after = capture(&mut ui);
    let row = ui.bounds_of(row);
    let dialog = ui.bounds_of("settings-view");
    assert!(
        dialog.contains(&row.origin),
        "the row at {row:?} opens over the dialog at {dialog:?}"
    );
    let drawn = before.enumerate_pixels().any(|(x, y, pixel)| {
        let logical = |device: u32| px(f32::from(u16::try_from(device).expect("a shot's size")));
        let scale = f32::from(u16::try_from(before.width()).expect("a shot's size")) / 1200.;
        let at = gpui_kit::point(logical(x) / scale, logical(y) / scale);
        row.intersect(&dialog).contains(&at) && after.get_pixel(x, y) != pixel
    });
    assert!(drawn, "the dialog hides the listed row at {row:?}");
}

/// What the window draws.
fn capture(ui: &mut Harness) -> image::RgbaImage {
    ui.frame();
    ui.cx
        .capture_screenshot(ui.window)
        .expect("the window renders offscreen")
}
