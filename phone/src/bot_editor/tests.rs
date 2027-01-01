use std::time::Duration;

use nsh_core::Checked;
use nsh_testing::Headless;
use rho_mobile_core::FakeMachine;

use crate::{
    bot_chat::tests::choose,
    tests::{phone, wait_for_machine},
};

fn machine_page(desk: &FakeMachine) -> Result<Headless, String> {
    let mut app = phone(desk, None);
    app.wait_for("label:Settings")?;
    app.press("label:Settings")?;
    app.wait_for("label:Desk, Connected")?;
    app.press("label:Desk, Connected")?;
    app.wait_for("text:Bots")?;
    Ok(app)
}

/// The Discord box follows the first change of the look, then only him.
#[test]
fn an_edit_sends_his_look_but_no_discord_picture_he_unticked() -> Result<(), String> {
    const BOX: &str = "label:Update Discord picture";
    let desk = FakeMachine::two_bots();
    let mut app = machine_page(&desk)?;
    app.wait_for("label:Pine")?;
    app.press("label:Pine")?;
    app.wait_for("text:Edit bot")?;
    let ticked = |app: &Headless| {
        let node = app.screen().accessibility(Some(BOX)).unwrap().unwrap();
        node.checked == Some(Checked::True)
    };
    assert!(!ticked(&app));
    app.press("label:Rocket")?;
    app.wait_until("its first change ticks it", Duration::from_secs(5), |s| {
        s.accessibility(Some(BOX))
            .is_ok_and(|node| node.is_some_and(|node| node.checked == Some(Checked::True)))
    })?;
    app.press(BOX)?;
    app.press("label:Ghost")?;
    assert!(!ticked(&app));
    app.press("label:Save")?;
    app.wait_for_gone("text:Edit bot", Duration::from_secs(20))?;
    let pine = desk.shells().bots()[1].bot.clone().unwrap();
    assert_eq!(pine.look.unwrap().shape.as_str(), "ghost");
    let (picture, on_discord) = desk.shells().bot_picture();
    assert!(picture.is_some() && !on_discord);
    Ok(())
}

#[test]
fn a_new_bot_needs_a_name() -> Result<(), String> {
    let desk = FakeMachine::two_bots();
    let mut app = machine_page(&desk)?;
    app.wait_for("label:Add bot")?;
    app.press("label:Add bot")?;
    app.wait_for("id:bot-name")?;
    app.press("label:Add")?;
    app.wait_for("text:Name it.")?;
    app.type_text("id:bot-name", "Pip")?;
    app.wait_for_gone("text:Name it.", Duration::from_secs(5))?;
    app.press("label:Add")?;
    // The machine's page lists it once the editor is gone.
    app.wait_for_within("label:Pip", Duration::from_secs(20))?;
    assert_eq!(desk.shells().bots().len(), 3);
    Ok(())
}

/// Rho before looks refuses a request that has one.
#[test]
fn an_older_rho_takes_a_face_then_a_name() -> Result<(), String> {
    let desk = FakeMachine::start_with_bot();
    let mut app = machine_page(&desk)?;
    app.wait_for("label:Add bot")?;
    app.press("label:Add bot")?;
    app.wait_for("label:Bunny")?;
    app.press("label:Bunny")?;
    app.type_text("id:bot-name", "Pip")?;
    app.press("label:Add")?;
    app.wait_for("label:Pip")?;
    let bot = desk.shells().bot().unwrap();
    assert_eq!(bot.face, rho_ui_core::BotFace::Bunny);
    app.press("label:Pip")?;
    app.wait_for("text:Rename bot")?;
    app.type_text("id:bot-name", "py")?;
    app.press("label:Rename")?;
    wait_for_machine(&mut app, "the new name", || {
        desk.shells().bot().is_some_and(|bot| bot.name == "Pippy")
    });
    Ok(())
}

#[test]
fn a_chats_menu_opens_the_editor_of_its_bot() -> Result<(), String> {
    let desk = FakeMachine::two_bots();
    let mut app = phone(&desk, None);
    app.wait_for("label:Pine")?;
    app.press("label:Pine")?;
    app.wait_for("id:chat-details")?;
    choose(&mut app, "Edit bot")?;
    app.wait_for("id:bot-name")?;
    assert_eq!(app.screen().input_text("id:bot-name")?, Some("Pine"));
    Ok(())
}
