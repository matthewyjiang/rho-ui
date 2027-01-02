//! Permission reviews and settings must be scoped to the exact listing a person saw.
use super::*;
use rho_ui_core::fake_daemon::Answers;
use rho_ui_core::{
    ExtensionDefinition, ExtensionEntry, ExtensionOrigin, ExtensionSetting,
    ExtensionSettingValue as Value, ExtensionSettings, ExtensionStatus,
};

fn changed() -> ExtensionEntry {
    let mut build = ExtensionEntry::new(
        "project/build".into(),
        "Build".into(),
        ExtensionOrigin::Project,
        ExtensionStatus::PermissionsChanged {
            runs: vec!["cargo".into()],
            writes: vec![],
        },
    );
    build.revision = Some("reviewed".into());
    build.definition = Some(ExtensionDefinition::new(
        "Build".into(),
        "Sums up build failures".into(),
        "0.1.1".into(),
        "experimental-1".into(),
        vec!["make".into()],
        vec![],
    ));
    build.path = Some("/w/a/.rho/extensions/build.star".into());
    build.settings = Some(ExtensionSettings::new(
        "/home/ada/.rho/extension-settings/project/a/build.toml".into(),
        "settings".into(),
        vec![ExtensionSetting::new(
            "show_note".into(),
            "Add a note".into(),
            Value::Bool(true),
            vec![],
        )],
    ));
    build
}

/// A stale confirmation cannot enable a changed script, and correcting a setting
/// after revoking the old approval must not turn it back on.
#[test]
fn review_and_setting_edits_are_independent() {
    let mut ui = super::configured::open_with_s1("extension-review", Script::default());
    let mut build = changed();
    ui.fake().set_extensions(vec![build.clone()]);
    ui.wait_until("ready to refresh", |w, _, _| {
        is_usable(w, "configured-refresh")
    });
    ui.click("configured-refresh");
    open_settings_page(&mut ui, "Extensions");
    let review = "extension-review-project/build";
    ui.wait_until("review", |w, _, _| is_usable(w, review));
    ui.click(review);
    ui.wait_for_label("confirm-ok", "Turn on");
    build.revision = Some("later".into());
    ui.fake().set_extensions(vec![build.clone()]);
    ui.click("confirm-ok");
    ui.wait_until("stale review refused", |w, _, _| {
        is_visible(w, "extension-error") && is_usable(w, review)
    });
    assert_eq!(ui.fake().extensions(), [build]);
    ui.click(review);
    ui.wait_for_label("confirm-other", "Turn off");
    ui.click("confirm-other");
    ui.wait_for_label("extension-open-project/build", "Configure…");
    ui.click("extension-open-project/build");
    let note = "extension-project/build-show_note";
    ui.wait_until("note", |w, _, _| is_usable(w, note));
    ui.click(note);
    ui.wait_until("overridden", |w, _, _| {
        w.find(note).checked() == Some(false)
    });
    let entries = ui.fake().extensions();
    assert_eq!(entries[0].status, ExtensionStatus::Disabled);
    assert_eq!(
        entries[0].settings.as_ref().unwrap().fields[0].value,
        Some(Value::Bool(false))
    );
    ui.click("extension-reset-project/build-show_note");
    ui.wait_until("reset to the declared default", |w, _, _| {
        w.find(note).checked() == Some(true)
    });
    assert!(
        ui.fake().extensions()[0].settings.as_ref().unwrap().fields[0]
            .value
            .is_none()
    );
    ui.click("extension-toggle-project/build");
    ui.wait_for_label("confirm-ok", "Turn on");
    ui.click("confirm-ok");
    ui.wait_until("approved", |w, _, _| {
        w.try_find("extension-toggle-project/build")
            .is_some_and(|toggle| toggle.checked() == Some(true))
    });
    assert_eq!(ui.fake().extensions()[0].status, ExtensionStatus::Enabled);
}

/// Clicking the switch leaves the number input. Its blur-save must not
/// swallow the subsequent confirmation while that save is in flight.
#[test]
fn approving_an_extension_while_the_last_field_saves() {
    let mut build = changed();
    build.status = ExtensionStatus::Disabled;
    build.settings.as_mut().unwrap().fields = vec![ExtensionSetting::new(
        "lines".into(),
        "Lines to keep".into(),
        Value::Int(5),
        vec![],
    )];
    let mut ui = super::configured::open_with_s1("extension-blur", Script::default());
    ui.fake().set_extensions(vec![build]);
    ui.wait_until("refresh", |w, _, _| is_usable(w, "configured-refresh"));
    ui.click("configured-refresh");
    open_settings_page(&mut ui, "Extensions");
    ui.wait_for_label("extension-open-project/build", "Configure…");
    ui.click("extension-open-project/build");
    ui.wait_until("lines", |w, _, _| {
        is_usable(w, "extension-project/build-lines")
    });
    ui.act(|window, _| window.activate_window());
    ui.fake().hold(Answers::EntryWrites);
    super::configured::retype(&mut ui, "extension-project/build-lines", "8");
    ui.click("extension-toggle-project/build");
    ui.wait_for_label("confirm-ok", "Turn on");
    ui.wait_for_daemon("saving the field", |fake| {
        fake.waiting(Answers::EntryWrites) == 1
    });
    ui.click("confirm-ok");
    ui.fake().release(Answers::EntryWrites);
    ui.wait_until("approved", |w, _, _| {
        w.try_find("extension-toggle-project/build")
            .is_some_and(|toggle| toggle.checked() == Some(true))
    });
    let entries = ui.fake().extensions();
    assert_eq!(
        entries[0].settings.as_ref().unwrap().fields[0].value,
        Some(Value::Int(8))
    );
}

use rho_ui_core::{
    ExtensionAction as Action, ExtensionInstall, ExtensionReview, ExtensionUpdate,
    ExtensionsPrepareParams as Request, ExtensionsPrepareResponse as Response,
};

fn request(action: Action) -> Request {
    Request::new(Some("/w/a".into()), action)
}

fn review(entry: &ExtensionEntry) -> ExtensionReview {
    ExtensionReview::new(
        entry.id.clone(),
        entry.path.clone().unwrap(),
        entry.install.clone().unwrap(),
        entry.definition.clone().unwrap(),
        "proposal".into(),
    )
}

/// Selection must preserve the project, source and ref. Applying the preview
/// opens the installed copy, without authorizing the script to run.
#[test]
fn add_a_project_extension_from_a_repository() {
    let mut ui = super::configured::open_with_s1("extension-install", Script::default());
    open_settings_page(&mut ui, "Extensions");
    let source = "https://github.com/atlas/tools";
    let add = |path| {
        request(Action::Add {
            source: source.into(),
            origin: ExtensionOrigin::Project,
            git_ref: Some("stable".into()),
            path,
        })
    };
    let mut build = changed();
    build.status = ExtensionStatus::Disabled;
    build.install = Some(ExtensionInstall::new(
        source.into(),
        Some("build".into()),
        Some("stable".into()),
        Some("83cc454".into()),
    ));
    ui.fake().expect_extension_change(
        add(None),
        Response::Select {
            names: vec!["notes".into(), "build".into()],
        },
        vec![],
    );
    ui.fake().expect_extension_change(
        add(Some("build".into())),
        Response::Review {
            preview: Box::new(review(&build)),
        },
        vec![build.clone()],
    );
    ui.wait_until("empty list", |w, _, _| is_usable(w, "extension-add"));
    ui.click("extension-add");
    ui.wait_until("source", |w, _, _| is_visible(w, "extension-source"));
    ui.act(|w, cx| w.input(source, cx));
    ui.click("extension-project");
    ui.click("extension-options");
    ui.wait_until("git options", |w, _, _| is_usable(w, "extension-ref"));
    ui.click("extension-ref");
    ui.act(|w, cx| w.input("stable", cx));
    ui.click("extension-continue");
    ui.wait_until("second package", |w, _, _| {
        is_usable(w, "extension-choice-1")
    });
    ui.click("extension-choice-1");
    ui.click("extension-continue");
    ui.wait_for_label("confirm-ok", "Add");
    assert_eq!(ui.fake().extensions(), []);
    ui.fake().hold(Answers::EntryWrites);
    ui.click("confirm-ok");
    ui.wait_for_daemon("applying the reviewed copy", |fake| {
        fake.waiting(Answers::EntryWrites) == 1
    });
    ui.settle();
    let before = ui.fake().configured_reads().len();
    ui.click("configured-refresh");
    ui.wait_for_daemon("refresh during apply", |fake| {
        fake.configured_reads().len() > before
    });
    ui.wait_until("refresh complete", |w, _, _| {
        is_usable(w, "configured-refresh")
    });
    ui.fake().release(Answers::EntryWrites);
    ui.wait_for_label("extension-update", "Check for updates");
    assert_eq!(ui.fake().extensions(), [build.clone()]);
    ui.fake().expect_extension_change(
        request(Action::Remove {
            id: build.id.clone(),
        }),
        Response::Review {
            preview: Box::new(review(&build)),
        },
        vec![],
    );
    ui.click("extension-remove");
    ui.wait_for_label("confirm-ok", "Remove");
    ui.click("confirm-cancel");
    ui.settle();
    assert_eq!(ui.fake().extensions(), [build]);
}

/// An update that only starts checking commands or connects another Git host
/// changes what the extension may do, which its review must say before the new
/// copy is approved.
#[test]
fn an_update_that_may_do_more_says_so() {
    let mut build = changed();
    build.status = ExtensionStatus::Enabled;
    build.install = Some(ExtensionInstall::new(
        "https://github.com/atlas/tools".into(),
        Some("build".into()),
        None,
        Some("83cc454".into()),
    ));
    let mut next = build.clone();
    let definition = next.definition.as_mut().unwrap();
    definition.guard = true;
    definition.git_hosts = vec!["git.example.com".into()];
    let mut preview = review(&next);
    preview.update = Some(ExtensionUpdate::new(
        build.definition.clone().unwrap(),
        None,
        None,
        true,
        true,
    ));
    let mut ui = super::configured::open_with_s1("extension-checks", Script::default());
    ui.fake().set_extensions(vec![build.clone()]);
    ui.fake().expect_extension_change(
        request(Action::Update { id: build.id }),
        Response::Review {
            preview: Box::new(preview),
        },
        vec![next.clone()],
    );
    ui.wait_until("refresh", |w, _, _| is_usable(w, "configured-refresh"));
    ui.click("configured-refresh");
    open_settings_page(&mut ui, "Extensions");
    ui.wait_for_label("extension-open-project/build", "Configure…");
    ui.click("extension-open-project/build");
    ui.wait_for_label("extension-update", "Check for updates");
    ui.click("extension-update");
    ui.wait_for_label("confirm-ok", "Update");
    ui.act(|window, _| {
        for row in ["Checks commands", "Connects to"] {
            assert!(is_visible(window, row), "{row}");
        }
    });
    shots(&mut ui, "update");
    ui.click("confirm-ok");
    ui.wait_for_daemon("the update", |fake| fake.extensions() == [next.clone()]);
}

/// What ships with Rho is turned off and on with its switch alone, without the
/// review that someone else's script gets.
#[test]
fn a_built_in_extension_needs_no_review() {
    let mut gitea = ExtensionEntry::new(
        "built-in/gitea".into(),
        "Gitea and Codeberg".into(),
        ExtensionOrigin::BuiltIn,
        ExtensionStatus::Enabled,
    );
    gitea.revision = Some("shipped".into());
    gitea.definition = Some(ExtensionDefinition::new(
        "Gitea and Codeberg".into(),
        "Show pull requests from codeberg.org and gitea.com".into(),
        "0.1.0".into(),
        "experimental-1".into(),
        vec!["tea".into()],
        vec![],
    ));
    let mut ui = super::configured::open_with_s1("extension-built-in", Script::default());
    ui.fake().set_extensions(vec![changed(), gitea]);
    ui.wait_until("refresh", |w, _, _| is_usable(w, "configured-refresh"));
    ui.click("configured-refresh");
    open_settings_page(&mut ui, "Extensions");
    let toggle = "extension-toggle-built-in/gitea";
    ui.wait_until("the switch", |w, _, _| is_usable(w, toggle));
    shots(&mut ui, "built-in");
    for status in [ExtensionStatus::Disabled, ExtensionStatus::Enabled] {
        ui.wait_until("the switch", |w, _, _| is_usable(w, toggle));
        ui.click(toggle);
        let on = status == ExtensionStatus::Enabled;
        ui.wait_until("switched", |w, _, _| w.find(toggle).checked() == Some(on));
        assert_eq!(ui.fake().extensions()[1].status, status);
    }
}
