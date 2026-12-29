//! What the person answered on a surface, as a card in the conversation.

use rho_ui_core::fake_daemon::{Delivered, FakeCard, FakeSubject, ANSWERED};

use super::*;

const STORES: FakeCard = FakeCard {
    id: "n-stores",
    title: "2 answers: Keyring, Email me",
    subject: FakeSubject::Answer(&[
        (Some("Which store?"), "Keyring"),
        (None, "Email me\n\nonce *it* is done"),
    ]),
    body: "- **Which store?** Keyring\n- Email me  \n    \n  once \\*it\\* is done",
    ..ANSWERED
};

/// From a rho that says it as text alone.
const COLOR: FakeCard = FakeCard {
    id: "n-color",
    body: "- **Which color?** Blue",
    ..ANSWERED
};

/// Runs a turn that `card` came in between steps, and gives the card's ID.
fn answer(ui: &mut Harness, id: &SessionId, card: &FakeCard, reply: &str) -> SharedString {
    let start = ui.session().entries().len();
    let turn = [
        Delivered::Prompt("Go on."),
        Delivered::Tool("cargo check"),
        Delivered::Card(card),
        Delivered::Tool("cargo test"),
        Delivered::Post("", reply, Ok(())),
    ];
    ui.fake().deliver_messages(id, &turn, reply);
    ui.wait_for_session("the turn", |session| {
        session.entries().len() > start && !session.state().is_busy()
    });
    ui.settle();
    ui.entry_id("answered", start + 2)
}

/// An answer stands where it was given once the steps around it fold, and in
/// a bot's chat that shows no steps. It has every question and answer as
/// typed, without the surface's ID, and Find looks in it there.
#[test]
fn an_answer_stands_in_the_conversation() {
    let (mut ui, id) = bot::open_chat("answers");
    scale_window(&mut ui, 100, (1000., 1600.));
    let stores = answer(&mut ui, &id, &STORES, "Noted.");
    let color = answer(&mut ui, &id, &COLOR, "Painted.");
    let said = "Which store?\nKeyring\n\nEmail me\n\nonce *it* is done";
    assert_eq!(ui.label(stores.clone()).as_deref(), Some(said));
    let said = ui.label(color).unwrap_or_default();
    assert_eq!(said, COLOR.body, "no word of the surface");
    ui.shot("chat");

    bot::show_details(&mut ui);
    ui.settle();
    assert!(ui.label(stores).is_some(), "it folded with the steps");
    ui.shot("details");

    ui.act(|window, cx| window.press("secondary-f", cx));
    for typed in ["which store", "once *it*", "which color"] {
        ui.act(|window, cx| {
            window.press("secondary-a", cx);
            window.input(typed, cx);
        });
        ui.settle();
        assert_eq!(ui.label("find-count").as_deref(), Some("1 of 1"), "{typed}");
        ui.act(|window, _| assert!(window.try_find("messages").is_none(), "{typed}"));
    }
    ui.shot("found");
}
