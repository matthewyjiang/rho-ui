//! Signing in to AWS Bedrock (`bedrock_form.rs`, `auths/bedrock.rs`,
//! `fake_daemon/bedrock.rs`): its region and profile are rho's config, set
//! before the sign-in and put back unless it succeeds. The fakes of the
//! other suites have no Bedrock, as an older rho.

use rho_ui_core::fake_daemon::bedrock::{AWS_KEY, AWS_LOGIN, NOWHERE};
use rho_ui_core::fake_daemon::{Answers, Pose};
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
        is_visible(window, "onboarding-region") && is_usable(window, "onboarding-continue")
    });
    all_shots(&mut ui, "empty");
    fill(&mut ui, "onboarding-region", "");
    ui.wait_until("no way on without a region", |window, _, _| {
        !is_usable(window, "onboarding-continue")
    });
    fill(&mut ui, "onboarding-region", "us-west-2");
    fill(&mut ui, "onboarding-profile", "work");
    let both = json!({ "region": "us-west-2", "profile": "work" });

    next(&mut ui);
    ui.wait_until("the login's page", |window, _, _| {
        is_visible(window, "onboarding-prompt")
    });
    assert_eq!(ui.fake().bedrock_entry(), Some(both.clone()));
    all_shots(&mut ui, "waiting");
    ui.click("onboarding-back");
    ui.wait_for_daemon("the entry gone", |fake| fake.bedrock_entry().is_none());

    next(&mut ui);
    next(&mut ui);
    ui.wait_until("the login's page", |window, _, _| {
        is_visible(window, "onboarding-prompt")
    });
    ui.fake().approve_login();
    ui.wait_until("its models", |_, cx, app| {
        let journey = app.onboarding().read(cx).journey(&MachineId::local());
        matches!(journey.map(Journey::step), Some(Step::Model { .. }))
    });
    assert_eq!(ui.fake().bedrock_entry(), Some(both));
}

/// A key goes with a region alone, without which rho refuses it. A region
/// rho refuses leaves the entry as it was, what no box shows included, and
/// says why.
#[test]
fn a_key_is_saved_with_its_region() {
    let before = json!({ "region": "eu-west-1", "cache": "long" });
    let daemon = with_bedrock(Script::default(), Some(before.clone()));
    let mut ui = open("bedrock-key", daemon);
    add_provider(&mut ui, "bedrock api");
    let id = |part: &str| format!("providers-{AWS_KEY}-{part}");
    ui.wait_until("the boxes", |window, _, _| {
        is_visible(window, id("region")) && !is_visible(window, id("profile"))
    });
    all_shots(&mut ui, "prefilled");
    fill(&mut ui, &id("key"), "bedrock-key");

    fill(&mut ui, &id("region"), "nowhere");
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("why not", |window, _, _| is_visible(window, id("note")));
    all_shots(&mut ui, "failed");
    assert_eq!(ui.fake().bedrock_entry(), Some(before));

    fill(&mut ui, &id("region"), "us-west-2");
    fill(&mut ui, &id("key"), "bedrock-key");
    click_label(&mut ui, "Defaults");
    click_label(&mut ui, "Providers");
    ui.act(|window, cx| window.click(id("save"), cx));
    ui.wait_for_daemon("the key saved", |fake| fake.signed_in(AWS_KEY));
    assert_eq!(
        ui.fake().bedrock_entry(),
        Some(json!({ "region": "us-west-2", "cache": "long" }))
    );
}

/// While a key's region waits on the key's check, the AWS login can be
/// neither made, as its success would keep that region though the key is
/// refused, nor signed out of, which would take the region away.
#[test]
fn a_key_being_checked_keeps_its_region_to_itself() {
    let before = json!({ "region": "eu-west-1" });
    let daemon = with_bedrock(Script::default(), Some(before.clone()));
    let mut ui = open("bedrock-both", daemon);
    add_provider(&mut ui, "bedrock api");
    let id = |part: &str| format!("providers-{AWS_KEY}-{part}");
    fill(&mut ui, &id("region"), "us-west-2");
    fill(&mut ui, &id("key"), REFUSED_KEY);
    ui.fake().hold(Answers::AuthKeys);
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_daemon("the key's check", |fake| {
        fake.waiting(Answers::AuthKeys) == 1
    });
    let login = |part: &str| format!("providers-{AWS_LOGIN}-{part}");
    ui.act(|window, cx| window.click(login("login"), cx));
    ui.wait_until("the login's end", |window, cx, app| {
        app.auths().read(cx).login(&MachineId::local()).is_none()
            && is_visible(window, login("note"))
    });
    ui.act(|window, cx| window.click(login("logout"), cx));
    ui.wait_until("the sign-out's end", |window, cx, app| {
        !(app.auths().read(cx)).is_busy(&MachineId::local(), AWS_LOGIN)
            && is_visible(window, login("note"))
    });
    ui.fake().release(Answers::AuthKeys);
    ui.wait_until("the refusal", |window, _, _| is_visible(window, id("note")));
    assert_eq!(ui.fake().bedrock_entry(), Some(before));
}

/// A login succeeds in a region AWS doesn't have, as its models alone tell:
/// the row says so once signed in.
#[test]
fn a_region_without_models_says_so() {
    let mut ui = open("bedrock-nowhere", with_bedrock(Script::default(), None));
    add_provider(&mut ui, "aws login");
    let id = |part: &str| format!("providers-{AWS_LOGIN}-{part}");
    fill(&mut ui, &id("region"), NOWHERE);
    ui.act(|window, cx| window.click(id("login"), cx));
    ui.wait_until("signed in, with the note", |window, _, _| {
        is_visible(window, id("logout")) && is_visible(window, id("note"))
    });
    all_shots(&mut ui, "unlisted");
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

/// A login lost with its connection is put back once the machine is back,
/// as its daemon ended it.
#[test]
fn a_login_lost_with_its_connection_is_put_back() {
    let daemon = with_bedrock(Script::default(), None);
    daemon.expire_aws();
    let mut ui = open("bedrock-lost", daemon);
    add_provider(&mut ui, "aws login");
    let id = |part: &str| format!("providers-{AWS_LOGIN}-{part}");
    ui.wait_until("the region", |window, _, _| is_usable(window, id("login")));
    ui.act(|window, cx| window.click(id("login"), cx));
    ui.wait_until("the login's page", |window, _, _| {
        is_visible(window, id("prompt"))
    });
    assert!(ui.fake().bedrock_entry().is_some());
    ui.fake().restart();
    ui.wait_for_daemon("the entry gone", |fake| fake.bedrock_entry().is_none());
}
