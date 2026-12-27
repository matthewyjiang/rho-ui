//! The artifacts of a pull request
//! (`right_panel/pull_request/artifacts.rs`).

use rho_ui_core::PullRequestArtifact;

use super::*;

/// A PR shows whole while its artifacts are still read, as from a slow
/// forge. Then a Markdown one shows its pictures, and one Rho gives no
/// Markdown of, as an HTML document, opens on the forge.
#[test]
fn a_prs_artifacts_come_after_it_and_open_on_the_forge() {
    let pictures = picture::test::serve();
    let page = "https://github.com/acme/widgets/pull/12/artifacts";
    let picture = format!("{}/widget-1200x600.png", pictures.address);
    let report = format!(
        "The widget, in a wide window.\n\n| Before | After |\n| --- | --- |\n\
         | ![Before]({picture}) | ![After]({picture}) |\n\n\
         https://github.com/user-attachments/assets/0a1b2c3d\n"
    );
    let (mut ui, _) = open_pr_surface_with("pull-request-artifacts", None, |fake, session| {
        fake.open_pull_request(session, "");
        fake.hold(Answers::ForgeArtifacts);
        fake.set_artifacts(
            PullRequestId::new("github.com", "acme", "widgets", 12),
            vec![
                PullRequestArtifact::new("screenshots", format!("{page}/1"))
                    .with_commit_oid(Some("0".repeat(40)))
                    .with_body(Some(report)),
                PullRequestArtifact::new("test-report", format!("{page}/2")),
            ],
        );
    });
    let [markdown, html] =
        [1, 2].map(|n| SharedString::from(format!("pull-request-artifact-{page}/{n}")));
    ui.wait_for_daemon("the read", |daemon| {
        daemon.waiting(Answers::ForgeArtifacts) == 1
    });
    ui.act(|window, _| assert!(window.try_find(markdown.clone()).is_none()));

    ui.fake().release(Answers::ForgeArtifacts);
    ui.poll(
        WAIT,
        "the artifacts",
        |ui| {
            ui.frame();
            ui.cx
                .update_window(ui.window, |_, window, _| {
                    window.try_find(html.clone()).is_some()
                        && window.within(markdown.clone()).find_all("picture").len() == 2
                })
                .expect("window is open")
        },
        Harness::labels_seen,
    );
    let to_end = |ui: &mut Harness| {
        ui.act(|window, cx| {
            let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-4000.)));
            window.scroll("pull-request-body", down, cx);
        });
    };
    to_end(&mut ui);
    ui.shot("wide");
    scale_window(&mut ui, 100, (390., 844.));
    // The panel closes in a window this narrow.
    ui.toggle_pane("toggle-right-panel");
    to_end(&mut ui);
    ui.shot("390");
    // The name starts its row. Kit's `Link` isn't an element a test finds.
    let name = gpui_kit::point(px(20.), px(8.));
    ui.act(|window, cx| window.click_at(html.clone(), name, cx));
    let opened = crate::desktop::Handed::Page(format!("{page}/2"));
    assert_eq!(ui.handed.borrow().last(), Some(&opened));
}

/// A report published again shows its new pictures, however many the ones
/// before it had: those of a report no longer shown don't count.
#[test]
fn a_report_published_again_shows_its_new_pictures() {
    let pictures = picture::test::serve().address;
    let page = "https://github.com/acme/widgets/pull/12/artifacts/1";
    let publish = move |fake: &FakeDaemon, body: String| {
        let report = PullRequestArtifact::new("screenshots", page).with_body(Some(body));
        let id = PullRequestId::new("github.com", "acme", "widgets", 12);
        fake.set_artifacts(id, vec![report]);
    };
    // As many as a PR may load.
    let old: Vec<String> = (0..32)
        .map(|n| format!("![Old]({pictures}/gone-{n}.png)"))
        .collect();
    let (mut ui, _) = open_pr_surface_with("pull-request-report-again", None, |fake, session| {
        fake.open_pull_request(session, "");
        publish(fake, old.join("\n\n"));
    });
    // In the report alone: the description's diagram is a "picture" too.
    let report = SharedString::from(format!("pull-request-artifact-{page}"));
    let shows = |ui: &mut Harness, id: &'static str, count: usize| {
        ui.poll(
            WAIT,
            id,
            |ui| {
                ui.frame();
                ui.cx
                    .update_window(ui.window, |_, window, _| {
                        window.try_find(report.clone()).is_some()
                            && window.within(report.clone()).find_all(id).len() == count
                    })
                    .expect("window is open")
            },
            Harness::labels_seen,
        );
    };
    shows(&mut ui, "picture-retry", 32);

    publish(ui.fake(), format!("![New]({pictures}/new-1200x600.png)"));
    click_pr_menu_item(&mut ui, "Refresh");
    shows(&mut ui, "picture", 1);
}
