//! Design trial, not for merging: pictures of the conversation with the rail
//! and without it.

use rho_ui_core::{
    fake_daemon::{Asks as U, Delivered, FakeCard, FakeSubject, Started, Tone as T},
    NotificationOutcome as O, Origin,
};

use super::*;

const SCROLL: (&str, &str) = ("w1", "Fix laggy session scrolling");
const MENU: (&str, &str) = ("w2", "Close the menu on Escape");
const DOCS: (&str, &str) = ("w3", "Describe leads in the guide");

type Item = (O, U, T, &'static str);

fn card(
    id: &'static str,
    subject: FakeSubject,
    items: &'static [Item],
    body: &'static str,
) -> FakeCard {
    FakeCard {
        id,
        title: items[0].3,
        subject,
        items,
        body,
    }
}

fn pr(id: &'static str, number: u32, items: &'static [Item]) -> FakeCard {
    let subject = FakeSubject::PullRequest {
        repo: "matthewyjiang/rho-ui",
        number,
    };
    card(id, subject, items, items[0].3)
}

fn save(ui: &mut Harness, step: &str) {
    let mode = if crate::transcript::told::is_trial() {
        "after"
    } else {
        "before"
    };
    let sizes = [((1200., 1500.), "desktop"), ((390., 1500.), "phone")];
    for (size, name) in sizes {
        scale_window(ui, 100, size);
        ui.settle();
        shots(ui, &format!("{mode}-{step}-{name}"));
    }
}

fn labelled(ui: &mut Harness, part: &str) -> &'static str {
    let mut found = None;
    let entries = ui.session().entries().len();
    ui.act(|window, _| {
        for ix in 0..entries {
            for kind in ["news", "from"] {
                let id = format!("{kind}-{ix}");
                let node = window.try_find(SharedString::from(id.clone()));
                if node.is_some_and(|node| node.label().is_some_and(|l| l.contains(part))) {
                    found = Some(&*id.leak());
                }
            }
        }
    });
    found.unwrap_or_else(|| panic!("no line says {part}"))
}

#[test]
fn trial_busy_session() {
    let (mut ui, bot) = bot::open_chat("no-rail");
    ui.fake()
        .edit_bot(|bot| bot.as_mut().expect("the bot").name = "embot".into());
    ui.click("session-local-s1");
    let id = SessionId::from("s1");
    ui.wait_for_session("s1", |s| s.id().as_str() == "s1" && !s.is_replaying());
    for (parent, (id, title), started) in [
        ("s1", SCROLL, Started::Idle),
        ("s1", MENU, Started::Idle),
        ("old", DOCS, Started::Idle),
    ] {
        ui.fake().start_session(parent, id, title, started);
    }
    let from = |(id, title): (&str, &str)| Origin::Session {
        id: id.into(),
        title: Some(title.into()),
        on: None,
    };
    let embot = Origin::Session {
        id: bot,
        title: Some("embot".into()),
        on: None,
    };
    let trigger = card(
        "n-trigger",
        FakeSubject::Trigger("Nightly triage"),
        &[(O::Update, U::Routine, T::Neutral, "Nightly triage ran on schedule")],
        "Read the new issues, close duplicates and label the rest.\n\n```text\n#412 Sidebar flickers on resize\n#413 Crash when a machine sleeps\n#414 Sidebar flickers\n#415 Add a compact mode\n```",
    );
    let pr91 = pr(
        "a1",
        91,
        &[(
            O::ChecksPassed,
            U::Routine,
            T::Success,
            "All checks passed on 4f2a91c",
        )],
    );
    let pr92 = pr(
        "a2",
        92,
        &[(
            O::Merged,
            U::Notable,
            T::Success,
            "Merged into main by matthewyjiang",
        )],
    );
    let pr93 = pr(
        "a3",
        93,
        &[(
            O::NewCommits,
            U::Routine,
            T::Neutral,
            "New commits: the head is now 81bc02e",
        )],
    );
    let pr93b = pr(
        "a4",
        93,
        &[(
            O::Merged,
            U::Notable,
            T::Success,
            "Merged into main by matthewyjiang",
        )],
    );
    let job = card(
        "a5",
        FakeSubject::Process("p1"),
        &[(
            O::Completed,
            U::Routine,
            T::Success,
            "Completed · cargo clippy --all-targets",
        )],
        "Finished in 1m 32s.",
    );
    let failed = card(
        "a6",
        FakeSubject::Process("p2"),
        &[(O::Failed, U::NeedsYou, T::Error, "Failed (exit 101) · cargo test -p rho-ui")],
        "```\ntest ui_tests::keeps_scroll_on_resize ... FAILED\n\ntest result: FAILED. 1628 passed; 1 failed\n```",
    );
    let pr94 = pr(
        "a7",
        94,
        &[(O::NewComments, U::Notable, T::Accent, "2 new comments")],
    );
    let pr96 = pr(
        "a12",
        96,
        &[(
            O::NewCommits,
            U::Routine,
            T::Neutral,
            "New commits: the head is now 1d0c77e",
        )],
    );
    let pr95 = pr(
        "a8",
        95,
        &[(
            O::ChecksPassed,
            U::Routine,
            T::Success,
            "All checks passed on 0aa31bd",
        )],
    );
    let reported = card(
        "a9",
        FakeSubject::Session("w1"),
        &[(
            O::Reported,
            U::Notable,
            T::Success,
            "Done · Fix laggy session scrolling",
        )],
        "It is 6 ms a frame now, from 41. Shall I open the pull request?",
    );
    let menu = card(
        "a10",
        FakeSubject::Session("w2"),
        &[(
            O::Completed,
            U::Notable,
            T::Success,
            "Completed · Close the menu on Escape",
        )],
        "Escape closes the menu now.",
    );
    let solo = pr(
        "a11",
        95,
        &[(
            O::Merged,
            U::Notable,
            T::Success,
            "Merged into main by matthewyjiang",
        )],
    );
    use Delivered::{Card, Message, Prompt, Tell, Tool};
    let turns: Vec<(Vec<Delivered<'_>>, &str)> = vec![
        (
            vec![
                Prompt("Scrolling is slow on my phone. Get it fixed."),
                Tell("prompt", SCROLL, "Measure it, then fix it.", Ok(())),
                Tell("prompt", MENU, "Escape should close the menu.", Ok(())),
            ],
            "Two sessions are on it.",
        ),
        (
            vec![Card(&trigger), Tool("gh issue list")],
            "Four new issues, one a duplicate. I closed that one.",
        ),
        (
            vec![
                Card(&reported),
                Tell("prompt", SCROLL, "Yes, open it.", Ok(())),
            ],
            "Scrolling is fixed. Its pull request is on the way.",
        ),
        (
            vec![Card(&pr91), Card(&pr92), Card(&pr93), Tool("gh pr view 91")],
            "#92 is in. #91 is ready for you.",
        ),
        (vec![Card(&solo)], "#95 is in too."),
        (
            vec![
                Card(&menu),
                Message(from(DOCS), "The guide page is ready."),
                Card(&pr93b),
                Card(&job),
                Tool("git fetch"),
            ],
            "The menu and the guide are done.",
        ),
        (
            vec![
                Card(&pr94),
                Card(&pr95),
                Card(&failed),
                Card(&pr96),
                Tool("cargo test -p rho-ui"),
            ],
            "One test failed because of a stale snapshot. I updated it and it passes now.",
        ),
        (
            vec![
                Message(embot.clone(), "Which of these goes in the release?"),
                Message(embot, "Also say when the guide is merged."),
            ],
            "#92, #93 and #95.",
        ),
    ];
    for (turn, reply) in &turns {
        ui.fake().deliver_messages(&id, turn, reply);
        ui.settle();
    }
    ui.settle();
    save(&mut ui, "busy");
    // Work lines open.
    let turns = ui.session().entries().len();
    let mut lines = Vec::new();
    ui.act(|window, _| {
        for n in 0..turns {
            let id: &'static str = format!("worked-{n}").leak();
            if window.try_find(id).is_some() {
                lines.push(id);
            }
        }
    });
    if let Some(line) = lines.last().copied() {
        ui.click(line);
        ui.settle();
        save(&mut ui, "open");
        ui.click(line);
        ui.settle();
    }
    if crate::transcript::told::is_trial() {
        opens(&mut ui);
    }
    // A job that failed and nobody picked up.
    scale_window(&mut ui, 100, (1200., 800.));
    ui.settle();
    ui.send("background");
    ui.wait_for_session("the job", |s| {
        !s.background().is_empty() && s.state() == &RunState::Idle
    });
    ui.fake().finish_background_held(&id, 101);
    ui.settle();
    for (size, name) in [((1200., 700.), "desktop"), ((390., 844.), "phone")] {
        scale_window(&mut ui, 100, size);
        ui.settle();
        let mode = if crate::transcript::told::is_trial() {
            "after"
        } else {
            "before"
        };
        shots(&mut ui, &format!("{mode}-unread-{name}"));
    }
}

/// What each line opens.
fn opens(ui: &mut Harness) {
    let sizes = [((1200., 1000.), "desktop"), ((390., 844.), "phone")];
    for (size, name) in sizes {
        scale_window(ui, 100, size);
        ui.settle();
        for (line, item, step) in [
            (
                "exit 101",
                "Failed (exit 101) · cargo test -p rho-ui",
                "job",
            ),
            ("Nightly", "", "trigger"),
            ("Message from Fix laggy", "", "message"),
        ] {
            scale_window(ui, 100, (size.0, 1500.));
            ui.settle();
            let line = labelled(ui, line);
            ui.click(line);
            ui.settle();
            if !item.is_empty() {
                shots(ui, &format!("after-list-{name}"));
                click_label(ui, item);
                ui.settle();
            }
            ui.wait_until("the story", |window, _, _| {
                is_usable(window, "messages-close")
            });
            scale_window(ui, 100, size);
            ui.settle();
            shots(ui, &format!("after-opens-{step}-{name}"));
            ui.act(|window, cx| window.press("escape", cx));
            ui.settle();
        }
    }
}

/// A line of pull requests lists them, and one opens in the panel.
#[test]
fn trial_pull_requests() {
    let (mut ui, key) = open_pr_session("no-rail-prs", None, |fake, session| {
        fake.open_pull_request(session, &serve_pictures());
    });
    let checks = FakeCard {
        subject: FakeSubject::PullRequest {
            repo: "acme/widgets",
            number: 12,
        },
        ..pr(
            "p1",
            12,
            &[(O::NewComments, U::Notable, T::Accent, "2 new comments")],
        )
    };
    let other = pr(
        "p2",
        92,
        &[(
            O::Merged,
            U::Notable,
            T::Success,
            "Merged into main by matthewyjiang",
        )],
    );
    let third = pr(
        "p3",
        93,
        &[(
            O::ChecksPassed,
            U::Routine,
            T::Success,
            "All checks passed on 4f2a91c",
        )],
    );
    let turn = [
        Delivered::Card(&checks),
        Delivered::Card(&other),
        Delivered::Card(&third),
        Delivered::Tool("gh pr view 12"),
    ];
    ui.fake().deliver_messages(
        &key.id,
        &turn,
        "#92 is in, and #12 has two comments to answer.",
    );
    ui.settle();
    if !crate::transcript::told::is_trial() {
        return;
    }
    for (size, name) in [((1500., 900.), "desktop"), ((390., 844.), "phone")] {
        scale_window(&mut ui, 100, size);
        ui.settle();
        let line = labelled(&mut ui, "#12");
        ui.click(line);
        ui.settle();
        shots(&mut ui, &format!("after-list-{name}"));
        click_label(&mut ui, "widgets#12: 2 new comments");
        ui.wait_until("the PR", |window, _, _| shows_pr(window, "Add widgets"));
        ui.settle();
        shots(&mut ui, &format!("after-opens-{name}"));
        ui.toggle_panel_key();
        ui.settle();
    }
}

#[test]
fn trial_bot_chat() {
    let (mut ui, id) = bot::open_chat("no-rail-bot");
    ui.fake()
        .edit_bot(|bot| bot.as_mut().expect("the bot").name = "embot".into());
    ui.fake()
        .start_session("s1", SCROLL.0, SCROLL.1, Started::Idle);
    let post = |text| Delivered::Post("", text, Ok(()));
    let trigger = card(
        "n-trigger",
        FakeSubject::Trigger("Morning brief"),
        &[(
            O::Update,
            U::Routine,
            T::Neutral,
            "Morning brief ran on schedule",
        )],
        "Say what changed overnight.",
    );
    let news: Vec<FakeCard> = [91, 92, 93, 94, 95]
        .iter()
        .enumerate()
        .map(|(n, &number)| {
            let id: &'static str = format!("b{n}").leak();
            pr(
                id,
                number,
                &[(O::ChecksPassed, U::Routine, T::Success, "All checks passed")],
            )
        })
        .collect();
    let reported = card(
        "a9",
        FakeSubject::Session("w1"),
        &[(
            O::Reported,
            U::Notable,
            T::Success,
            "Done · Fix laggy session scrolling",
        )],
        "It is 6 ms a frame now, from 41.",
    );
    let turns: Vec<Vec<Delivered<'_>>> = vec![
        vec![
            Delivered::Prompt("Get the scrolling fixed."),
            Delivered::Tell("prompt", SCROLL, "Fix it.", Ok(())),
            post("A session is on it."),
        ],
        vec![
            Delivered::Card(&trigger),
            Delivered::Tool("gh pr list"),
            post("Three pull requests merged overnight."),
        ],
        vec![
            Delivered::Card(&news[0]),
            Delivered::Card(&news[1]),
            Delivered::Card(&news[2]),
            Delivered::Card(&news[3]),
            Delivered::Card(&news[4]),
            Delivered::Tool("gh pr list"),
            post("All five are green."),
        ],
        vec![
            Delivered::Card(&reported),
            post("Scrolling is fixed: 6 ms a frame, from 41."),
        ],
    ];
    for turn in &turns {
        ui.fake().deliver_messages(&id, turn, "");
        ui.settle();
    }
    for (size, name) in [((1200., 900.), "desktop"), ((390., 844.), "phone")] {
        scale_window(&mut ui, 100, size);
        ui.settle();
        let mode = if crate::transcript::told::is_trial() {
            "after"
        } else {
            "before"
        };
        shots(&mut ui, &format!("{mode}-chat-{name}"));
    }
}
