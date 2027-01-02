//! Signing in to AWS Bedrock through its form (`provider_form.rs`,
//! `fake_daemon/bedrock.rs`): the region and profile it asks for are saved
//! with the sign-in or not at all. The fakes of the other suites have no
//! Bedrock, as an older rho.

use rho_ui_core::fake_daemon::bedrock::{AWS_KEY, AWS_LOGIN, NOWHERE};
use rho_ui_core::fake_daemon::Pose;
use rho_ui_core::{ConfigTable, BEDROCK};
use serde_json::{json, Value};

use super::configured::wait_gone;
use super::onboarding::{next, unset};
use super::*;
use crate::onboarding::machine::{Journey, Step};

const PHONE: (f32, f32) = (390., 844.);
const WINDOW: (f32, f32) = (1200., 800.);

/// A daemon that offers Bedrock, with `entry` in its config.
fn with_bedrock(script: Script, entry: Option<Value>) -> FakeDaemon {
    let daemon = FakeDaemon::start(script);
    daemon.offer_bedrock();
    daemon.edit_config_table(ConfigTable::Providers, BEDROCK, entry);
    daemon
}

fn open(name: &'static str, daemon: FakeDaemon) -> Harness {
    Harness::open(name, daemon.target(), Some(daemon), Projects::default())
}

/// Saves `step` light and dark, in the window and on a phone.
fn all_shots(ui: &mut Harness, step: &str) {
    shots(ui, step);
    scale_window(ui, 100, PHONE);
    shots(ui, &format!("{step}-phone"));
    scale_window(ui, 100, WINDOW);
}

/// Types `text` in box `id`, in place of what it has.
fn fill(ui: &mut Harness, id: &str, text: &str) {
    ui.wait_until(id, |window, _, _| is_usable(window, id.to_owned()));
    ui.act(|window, cx| window.click(id.to_owned(), cx));
    ui.act(|window, cx| window.press("secondary-a", cx));
    if text.is_empty() {
        ui.act(|window, cx| window.press("backspace", cx));
    } else {
        ui.act(|window, cx| window.input(text, cx));
    }
}

/// Opens Settings → Providers, and picks what `query` finds in Add
/// provider.
fn add_provider(ui: &mut Harness, query: &str) {
    open_settings(ui);
    open_settings_page(ui, "Models");
    ui.click("providers-add");
    ui.act(|window, cx| window.input(query, cx));
    ui.act(|window, cx| window.press("enter", cx));
}

/// The first setup asks the region and profile, then waits for the AWS
/// CLI's login. Stopped at the link, it leaves no entry behind, which would
/// turn Bedrock on; finished, it leaves both.
#[test]
fn the_first_setup_leaves_nothing_until_it_signs_in() {
    let daemon = with_bedrock(unset(), None);
    daemon.expire_aws();
    let mut ui = open("bedrock-setup", daemon);
    next(&mut ui);
    ui.click("onboarding-more");
    ui.click("onboarding-provider-1");
    next(&mut ui);
    ui.wait_until("the region", |window, _, _| {
        is_visible(window, "provider-form-region") && is_usable(window, "provider-form-save")
    });
    all_shots(&mut ui, "empty");
    fill(&mut ui, "provider-form-region", "");
    ui.wait_until("no way on without a region", |window, _, _| {
        !is_usable(window, "provider-form-save")
    });
    fill(&mut ui, "provider-form-region", "us-west-2");
    fill(&mut ui, "provider-form-profile", "work");
    let both = json!({ "region": "us-west-2", "profile": "work" });

    ui.click("provider-form-save");
    ui.wait_until("the login's page", |window, _, _| {
        is_visible(window, "provider-form-prompt")
    });
    all_shots(&mut ui, "waiting");
    ui.click("onboarding-back");
    ui.wait_until("the login stopped", |_, cx, app| {
        app.auths().read(cx).login(&MachineId::local()).is_none()
    });
    assert_eq!(ui.fake().bedrock_entry(), None);

    next(&mut ui);
    fill(&mut ui, "provider-form-region", "us-west-2");
    fill(&mut ui, "provider-form-profile", "work");
    ui.click("provider-form-save");
    ui.wait_until("the login's page", |window, _, _| {
        is_visible(window, "provider-form-prompt")
    });
    ui.fake().approve_login();
    ui.wait_until("its models", |_, cx, app| {
        let journey = app.onboarding().read(cx).journey(&MachineId::local());
        matches!(journey.map(Journey::step), Some(Step::Model { .. }))
    });
    assert_eq!(ui.fake().bedrock_entry(), Some(both));
}

/// A key goes with a region alone. A region rho refuses leaves the entry as
/// it was, and says why under its box; a good one keeps what the form
/// doesn't show.
#[test]
fn a_key_is_saved_with_its_region() {
    let before = json!({ "region": "eu-west-1", "cache": "long" });
    let daemon = with_bedrock(Script::default(), Some(before.clone()));
    let mut ui = open("bedrock-key", daemon);
    add_provider(&mut ui, "bedrock · api");
    ui.wait_until("the boxes", |window, _, _| {
        is_visible(window, "provider-form-region") && !is_visible(window, "provider-form-profile")
    });
    all_shots(&mut ui, "prefilled");
    fill(&mut ui, "provider-form-key", "bedrock-key");
    fill(&mut ui, "provider-form-region", "nowhere");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("why not", |window, _, _| {
        is_visible(window, "provider-form-region-line")
    });
    all_shots(&mut ui, "failed");
    assert_eq!(ui.fake().bedrock_entry(), Some(before));

    fill(&mut ui, "provider-form-region", "us-west-2");
    ui.click("provider-form-save");
    ui.wait_for_daemon("the key saved", |fake| fake.signed_in(AWS_KEY));
    assert_eq!(
        ui.fake().bedrock_entry(),
        Some(json!({ "region": "us-west-2", "cache": "long" }))
    );
}

/// A login succeeds in a region AWS doesn't have, as its models alone tell:
/// the row says so once signed in.
#[test]
fn a_region_without_models_says_so() {
    let mut ui = open("bedrock-nowhere", with_bedrock(Script::default(), None));
    add_provider(&mut ui, "aws login");
    let id = |part: &str| format!("providers-{AWS_LOGIN}-{part}");
    fill(&mut ui, "provider-form-region", NOWHERE);
    ui.click("provider-form-save");
    ui.wait_until("signed in, with the note", |window, _, _| {
        is_visible(window, id("logout")) && is_visible(window, id("note"))
    });
    all_shots(&mut ui, "unlisted");
}

/// The card of a session whose model needs the form says why it can't open
/// while the providers couldn't be read, and opens it once they are.
#[test]
fn the_card_reads_the_providers_again_for_its_form() {
    let script = Script {
        failed_provider_lists: 1,
        ..Script::default()
    };
    let daemon = with_bedrock(script, None);
    keep(&daemon, &["s1"]);
    daemon.run_on_bedrock(&SessionId::from("s1"));
    let mut ui = open("bedrock-unread", daemon);
    ui.wait_until("the session", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_until("why it can't sign in", |window, _, _| {
        is_visible(window, "sign-in-providers-note") && !is_visible(window, "sign-in-form")
    });
    all_shots(&mut ui, "card");
    ui.click("sign-in-retry");
    ui.wait_until("the providers", |window, _, _| {
        is_usable(window, "sign-in-form")
    });
    ui.click("sign-in-form");
    ui.wait_until("the form", |window, _, _| {
        is_visible(window, "provider-form-region")
    });
}

/// A turn that fails as the AWS CLI's session expired offers its sign-in
/// above the composer, though rho counts it as signed in. It asks for
/// nothing, and keeps the region and profile, even when cancelled.
#[test]
fn an_expired_login_signs_in_again_as_it_was() {
    let entry = json!({ "region": "us-west-2", "profile": "work" });
    let daemon = with_bedrock(Script::default(), Some(entry.clone()));
    keep(&daemon, &["s1", "old"]);
    daemon.run_on_bedrock(&SessionId::from("s1"));
    daemon.expire_aws();
    let mut ui = open("bedrock-expired", daemon);
    ui.wait_until("the session", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.click("session-local-s1");
    ui.wait_until("the session open", |window, _, _| {
        is_visible(window, "session-view") && !is_visible(window, "sign-in-card")
    });
    ui.send("hello");
    ui.wait_until("the card", |window, _, _| {
        is_usable(window, "sign-in-login") && !is_visible(window, "sign-in-region")
    });
    all_shots(&mut ui, "card");

    ui.click("sign-in-login");
    ui.click("sign-in-cancel");
    ui.wait_until("the card again", |window, _, _| {
        is_usable(window, "sign-in-login")
    });
    assert_eq!(ui.fake().bedrock_entry(), Some(entry.clone()));

    ui.click("sign-in-login");
    ui.wait_until("the login's page", |window, _, _| {
        is_visible(window, "sign-in-prompt")
    });
    all_shots(&mut ui, "card-waiting");
    ui.fake().approve_login();
    wait_gone(&mut ui, "sign-in-card");
    assert_eq!(ui.fake().bedrock_entry(), Some(entry));

    // Hours later, it expires again, in a session that isn't open.
    let old = SessionId::from("old");
    ui.fake().run_on_bedrock(&old);
    ui.fake().pose("old", Pose::Working);
    ui.fake().expire_aws_in_turn(&old);
    ui.click("session-local-old");
    ui.click("sign-in-login");
    ui.wait_until("the login's page", |window, _, _| {
        is_visible(window, "sign-in-prompt")
    });
    ui.fake().approve_login();
    wait_gone(&mut ui, "sign-in-card");
    ui.click("session-local-s1");
    ui.send("hello");
    ui.wait_for_session("the turn under way", |session| {
        session.state() == &RunState::NeedsAction
    });
}
