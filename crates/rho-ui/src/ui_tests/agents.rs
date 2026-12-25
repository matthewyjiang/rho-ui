//! A session counts both started sessions and subagents in its activity
//! and lists both in its Agents tab. In its transcript, each
//! has a card after the call that started it, which opens
//! it; a subagent's result joins its card. Once a subagent's run ended,
//! the user can follow it up in its session, on rho's own loop.

use super::*;
use rho_ui_core::fake_daemon::{Pose, AGENTS_SESSION};

/// The draft's session, which the fake names first.
const PARENT: &str = "new-1";

/// Shoots the window as `step` with the pointer off the sidebar, where the
/// last click left it over whatever row slid under it.
fn shoot_unhovered(ui: &mut Harness, step: &str) {
    ui.act(|window, cx| {
        let off = window.find("session-title").bounds().center();
        window.pointer_move(off, None, cx);
    });
    ui.shot(step);
}

/// The starter's menu opens both kinds of agents even while it's busy.
#[test]
fn the_starters_menu_opens_agents_including_subagents() {
    let mut ui = Harness::start("agents", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.send("subagent");
    ui.wait_for_session("the turn to end with its subagent running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    let parent = ui.session().id().clone();
    assert_eq!(parent.as_str(), PARENT);
    let fake = ui.fake();
    fake.start_session(
        PARENT,
        "w1",
        "Port the tokenizer to logos",
        Started::Working,
    );
    fake.run_on_claude("w1");
    // Its pictures are never asked for: a row marks only the PR's state.
    fake.open_pull_request(&SessionId::from("w1"), "http://127.0.0.1:9");

    ui.search_sidebar("tokenizer");
    ui.wait_for_label("session-local-w1-pr", "#12, checks failing");
    ui.search_sidebar("");
    ui.act(|window, cx| window.right_click("session-local-new-1", cx));
    click_menu_item(&mut ui, "Open Agents");
    ui.settle();
    let rows = ["agents-item-local-sub-1", "agents-item-local-w1"];
    ui.wait_until("both in the Agents tab", |window, _, _| {
        rows.iter().all(|row| is_visible(window, *row))
            && !is_visible(window, "session-local-sub-1")
    });
    shoot_unhovered(&mut ui, "running");

    ui.click("agents-item-local-sub-1");
    ui.wait_for_session("the subagent's session, under its parent's", |session| {
        session.id().as_str() == "sub-1"
    });
    ui.act(|window, _| {
        assert!(is_visible(window, "title-parent-0"));
        assert!(!is_visible(window, "session-local-sub-1"), "still unlisted");
    });
    ui.click("title-back");
    ui.wait_for_session("its parent", |session| session.id().as_str() == "new-1");
}

/// The element ID of the card of the child linking session `child`, in
/// the session on screen, once it is placed, with `part` after it.
fn card_of(ui: &mut Harness, child: &str, part: &str) -> Option<SharedString> {
    let ix = ui.session().entries().iter().position(|entry| {
        matches!(entry, Entry::Child(call) if call.link().session().map(SessionId::as_str) == Some(child))
    })?;
    Some(format!("child-{ix}{part}").into())
}

/// A subagent and a session its parent started each show as a card after
/// the call that started them, saying what they are and do as their rows
/// in the Agents tab do, and marking a PR as the sidebar does. Once the
/// calls between them fold away, the two share a box. The
/// subagent's result joins its card as it arrives, and a click anywhere on
/// the card opens the subagent's session under its parent's.
#[test]
fn a_childs_card_shows_what_it_returned_and_opens_it() {
    let mut ui = Harness::start("agent-cards", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.send("agents");
    ui.wait_for_session("the turn to end with both children working", |session| {
        session.state() == &RunState::Idle
            && session
                .entries()
                .iter()
                .filter(|entry| matches!(entry, Entry::Child(_)))
                .count()
                == 2
    });
    let parent = ui.session().id().clone();
    let subagent = |ui: &mut Harness, part| card_of(ui, "sub-1", part).expect("its card");
    let started_runtime = card_of(&mut ui, AGENTS_SESSION, "-runtime").expect("its card");
    ui.wait_until("each card says its child's runtime", |window, _, _| {
        is_visible(window, started_runtime.clone())
    });
    for child in ["sub-1", AGENTS_SESSION] {
        let status = card_of(&mut ui, child, "-status").expect("its card");
        wait_for_jobs(&mut ui, "its card to say it works", |window| {
            label_of(window, status.clone()).as_deref() == Some("Working")
        });
    }
    let link = linked_pr(
        "github.com",
        19,
        "Run the corpus",
        PullRequestLinkOrigin::Agent,
    );
    ui.fake()
        .edit_pull_requests(&SessionId::from(AGENTS_SESSION), |set| {
            set.linked.push(link);
        });
    let started = card_of(&mut ui, AGENTS_SESSION, "").expect("its card");
    let started_pr = card_of(&mut ui, AGENTS_SESSION, "-pr").expect("its card");
    // The next list of the pull requests, up to a minute later.
    advance_until(&mut ui, Duration::from_secs(5), "its PR", |ui| {
        ui.label(started_pr.clone()).as_deref() == Some("#19, checks passing")
    });
    // The finished turn's working folds away, and the two cards share a
    // box, which counts them. Opened, the working parts them again.
    ui.frame();
    ui.cx.advance_clock(Duration::from_secs(1));
    let cards = [subagent(&mut ui, ""), started];
    share_a_box_until_the_working_opens(&mut ui, &cards);

    ui.fake().finish_subagent(&parent);
    let result = subagent(&mut ui, "-result");
    ui.wait_until("the result in the subagent's card", |window, _, _| {
        is_visible(window, result.clone())
    });
    assert_eq!(
        ui.label(result).as_deref(),
        Some("Conclusion: the parser lives in src/parse.rs."),
        "its first paragraph: the subagent's session holds the rest"
    );
    assert!(
        !ui.session().entries().iter().any(|entry| {
            matches!(entry, Entry::Notice(notice) if notice.is_card() && !notice.is_absorbed())
        }),
        "no card of its own for the result"
    );
    // The turn rho begins to read it says whose result it reads.
    ui.wait_for_session("rho's turn to read it", |session| {
        session
            .entries()
            .iter()
            .any(|entry| matches!(entry, Entry::Wake(_)))
    });
    let session = ui.session();
    let ix = session
        .entries()
        .iter()
        .position(|entry| matches!(entry, Entry::Wake(_)));
    let wake = SharedString::from(format!("wake-{}", ix.expect("a wake")));
    ui.wait_until("the wake's line", |window, _, _| {
        is_visible(window, wake.clone())
    });
    assert_eq!(ui.label(wake).as_deref(), Some("Read the parser returned"));
    shoot_unhovered(&mut ui, "returned");

    let card = subagent(&mut ui, "");
    ui.click(Box::leak(card.to_string().into_boxed_str()));
    ui.wait_for_session("the subagent's session", |session| {
        session.id().as_str() == "sub-1"
    });
    ui.act(|window, _| assert!(is_visible(window, "title-parent-0")));
}

/// The two `cards` of a finished turn share a box, whose header counts
/// them, while its working is folded. Opened, the working parts them;
/// folded again, they share it again, each measured anew.
fn share_a_box_until_the_working_opens(ui: &mut Harness, cards: &[SharedString; 2]) {
    let group: &'static str = Box::leak(format!("{}-group", cards[0]).into_boxed_str());
    ui.wait_for_label(group, "2 agents · 2 working");
    // Whether the second card starts where the first ends.
    let touching = |window: &Window| {
        let [first, second] = cards.clone().map(|card| window.find(card).bounds());
        first.bottom() == second.top()
    };
    // Past the fold's spring.
    let settle = |ui: &mut Harness| {
        ui.frame();
        ui.cx.advance_clock(Duration::from_secs(1));
        ui.frame();
    };
    ui.act(|window, _| assert!(touching(window), "one box"));
    shoot_unhovered(ui, "cards");
    ui.click("worked-0");
    settle(ui);
    ui.act(|window, _| {
        assert!(!is_visible(window, group), "no header");
        assert!(!touching(window), "the working between them");
    });
    shoot_unhovered(ui, "apart");
    ui.click("worked-0");
    settle(ui);
    ui.act(|window, _| {
        assert!(is_visible(window, group), "the header back");
        assert!(touching(window), "one box again");
    });
}

/// Sends "subagent" in a new session, which starts one and ends its turn
/// while the subagent's run goes on. Returns the session's id.
pub(super) fn start_a_subagent(ui: &mut Harness) -> SessionId {
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.send("subagent");
    ui.wait_for_session("the turn to end with its subagent running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    advance_until(ui, GATHER, "the subagent at work", its_job_runs);
    ui.session().id().clone()
}

/// Whether the app knows from the daemon's jobs that the subagent works.
fn its_job_runs(ui: &mut Harness) -> bool {
    let (app, child) = (ui.app.clone(), SessionKey::local("sub-1"));
    ui.cx.update(|cx| app.read(cx).listed_busy(&child, cx))
}

/// Opens the subagent's session from the list above its parent's
/// composer.
pub(super) fn open_the_subagent(ui: &mut Harness) {
    ui.click("background-0");
    ui.wait_for_session("the subagent's session", |session| {
        session.id().as_str() == "sub-1" && !session.is_replaying()
    });
}

/// Ends the subagent's run, and waits for the daemon to end the observe of
/// its session, as it unloads it, and for the app to know that it ended.
pub(super) fn end_its_run(ui: &mut Harness, parent: &SessionId) {
    ui.fake().finish_subagent(parent);
    end_of_observe(ui);
    advance_until(ui, GATHER, "its run over", |ui| !its_job_runs(ui));
}

/// Waits for the daemon to end the observe of the subagent's session on
/// screen, as it unloads it.
pub(super) fn end_of_observe(ui: &mut Harness) {
    let app = ui.app.clone();
    ui.wait_until("the end of the observe", |_, cx, _| {
        app.read(cx)
            .active_session()
            .is_some_and(|view| view.read(cx).is_unloaded())
    });
}

/// Waits for the view to let the subagent's session go, and unloads it.
pub(super) fn unload(ui: &mut Harness) {
    ui.wait_for_daemon("the session let go", |fake| fake.followers("sub-1") == 0);
    ui.fake().unload(&SessionId::from("sub-1"));
}

/// While a subagent's run writes its session, its view only watches. Once
/// the run ended, the view takes a message, still holding nothing, so its
/// parent can follow the subagent up; the user's message attaches it, and
/// goes, and the turn's questions come to the user.
#[test]
fn a_finished_subagent_takes_a_follow_up_that_attaches_it() {
    let mut ui = Harness::start("follow-up", Script::default());
    let parent = start_a_subagent(&mut ui);
    open_the_subagent(&mut ui);
    ui.act(|window, _| {
        assert!(!is_visible(window, "composer-attach"), "its run writes it");
    });

    end_its_run(&mut ui, &parent);
    ui.act(|window, _| {
        assert!(
            is_visible(window, "composer-attach"),
            "its run ended, so it takes a message"
        );
    });
    assert_eq!(ui.fake().attaches("sub-1"), 0, "watching holds nothing");
    ui.shot("ended");

    ui.send("look further");
    ui.wait_until("the follow-up's question", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    assert_eq!(ui.fake().attaches("sub-1"), 1, "the message attached it");
    assert_eq!(ui.fake().prompts("sub-1"), 1, "and went once");
    ui.shot("followed-up");

    // Answered, the turn ends; off screen, the view lets the session go.
    ui.click("approval-allow-once");
    ui.wait_for_session("the follow-up's turn to end", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
    ui.click("title-parent-0");
    ui.wait_for_session("the parent", |session| *session.id() == parent);
    unload(&mut ui);
    open_from_card(&mut ui);
    // Shown again, it is watched, holding nothing, as the parent may have
    // followed it up meanwhile.
    end_of_observe(&mut ui);
    assert_eq!(ui.fake().attaches("sub-1"), 1, "not attached again");
    ui.act(|window, _| {
        assert!(is_visible(window, "composer-attach"), "it takes a message");
    });
}

/// A finished subagent the user prompted is under its parent from a
/// restart's first draw on, and its question can be answered wherever they
/// come back to it from: its parent's card, a search, or, once the list
/// lacks its parent, a row of its own.
#[test]
fn a_prompted_subagent_nests_and_can_still_be_answered() {
    const ROW: &str = "session-local-sub-1";
    const TOP: &str = "session-local-new-1";
    let mut ui = Harness::start("reopened", Script::default());
    let parent = start_a_subagent(&mut ui);
    assert_eq!(parent.as_str(), PARENT);
    open_the_subagent(&mut ui);
    end_its_run(&mut ui, &parent);
    ui.send("look further");
    let answerable = |ui: &mut Harness| {
        ui.wait_for_session("the subagent's session", |session| {
            session.id().as_str() == "sub-1" && !session.is_replaying()
        });
        ui.wait_until("its question", |window, _, _| {
            is_visible(window, "approval-allow-once")
        });
    };
    answerable(&mut ui);

    let mut ui = ui.reopen("reopened-again");
    ui.wait_until("the parent's row", |window, _, _| is_visible(window, TOP));
    ui.act(|window, _| assert!(!is_visible(window, ROW), "no row of its own"));
    ui.click(TOP);
    ui.wait_for_session("the parent", |session| *session.id() == parent);
    let status = card_of(&mut ui, "sub-1", "-status").expect("its card");
    ui.wait_for_label(Box::leak(status.to_string().into_boxed_str()), "Needs you");
    ui.shot("parent");
    open_from_card(&mut ui);
    answerable(&mut ui);
    ui.shot("open");

    let mut ui = ui.reopen("reopened-search");
    ui.wait_until("the parent's row", |window, _, _| is_visible(window, TOP));
    ui.search_sidebar(SUBAGENT_TASK);
    ui.wait_until("it found", |window, _, _| is_visible(window, ROW));
    ui.click(ROW);
    answerable(&mut ui);

    ui.fake().finish(PARENT);
    ui.fake().take_folder(PARENT);
    let mut ui = ui.reopen("reopened-alone");
    ui.wait_until("a row of its own", |window, _, _| is_visible(window, ROW));
    ui.shot("alone");
    ui.click(ROW);
    answerable(&mut ui);

    // Listed again, its parent takes the view opened without it.
    ui.act(|window, _| assert!(!is_visible(window, "title-parent-0")));
    ui.fake().return_folder(PARENT);
    // A new session has the app read the list again.
    ui.fake().start_session("s1", "next", "Next", Started::Idle);
    wait_for_jobs(&mut ui, "the parent's row", |window| {
        is_visible(window, TOP)
    });
    ui.click(TOP);
    ui.wait_for_session("the parent", |session| *session.id() == parent);
    open_from_card(&mut ui);
    answerable(&mut ui);
    ui.act(|window, _| assert!(is_visible(window, "title-parent-0")));

    ui.click("approval-allow-once");
    ui.wait_for_session("its turn to end", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });
}

/// Opens the subagent's session from its card in its parent's, on screen.
pub(super) fn open_from_card(ui: &mut Harness) {
    let open = card_of(ui, "sub-1", "-open").expect("its card");
    ui.click(Box::leak(open.to_string().into_boxed_str()));
    ui.wait_for_session("the subagent's session", |session| {
        session.id().as_str() == "sub-1" && !session.is_replaying()
    });
}

/// A subagent's session belongs to the turn under way in it, not to the one
/// its view was opened in. Opened during a turn a client prompted, it is
/// answered there, and left, goes back to its parent, whose follow-up it
/// then only watches. Prompted again from elsewhere, the same view answers,
/// opened again, come back to by its name in a title bar, or on screen all
/// along.
#[test]
fn an_open_subagents_view_follows_whose_turn_runs() {
    let child = SessionId::from("sub-1");
    let mut ui = Harness::start("own-turns", Script::default());
    let parent = start_a_subagent(&mut ui);
    ui.fake().finish_subagent(&parent);
    let to_parent = |ui: &mut Harness| {
        ui.click("title-parent-0");
        ui.wait_for_session("the parent", |session| *session.id() == parent);
    };
    let answer = |ui: &mut Harness, attaches: usize| {
        ui.wait_until("its question", |window, _, _| {
            is_visible(window, "approval-allow-once")
        });
        assert_eq!(ui.fake().attaches("sub-1"), attaches);
        ui.click("approval-allow-once");
        ui.wait_for_session("its turn to end", |session| {
            session.state() == &RunState::Idle && session.inputs().is_empty()
        });
    };
    let status_is = |ui: &mut Harness, said: &str| {
        let status = card_of(ui, "sub-1", "-status").expect("its card");
        ui.wait_for_label(Box::leak(status.to_string().into_boxed_str()), said);
    };

    // Another client's prompt, whose approval no session holds.
    ui.fake().prompt_from_starter("sub-1", "look further");
    status_is(&mut ui, "Needs you");
    open_from_card(&mut ui);
    answer(&mut ui, 1);
    to_parent(&mut ui);
    unload(&mut ui);

    ui.fake().follow_up_subagent(&child);
    open_from_card(&mut ui);
    ui.wait_for_session("the parent's run", |session| {
        session.state() == &RunState::Running
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "composer-attach"), "its run writes it");
        assert!(!is_visible(window, "session-error"), "nothing was refused");
    });
    assert_eq!(ui.fake().attaches("sub-1"), 1, "watching holds nothing");
    ui.fake().fail_subagent_follow_up(&child);
    end_of_observe(&mut ui);

    to_parent(&mut ui);
    status_is(&mut ui, "Failed");
    ui.fake().prompt_from_starter("sub-1", "look once more");
    status_is(&mut ui, "Needs you");
    open_from_card(&mut ui);
    answer(&mut ui, 2);

    // One that begins while the view only watches, on screen.
    to_parent(&mut ui);
    // The later turn's end, not the failed run's, which is listed last.
    status_is(&mut ui, "Done");
    unload(&mut ui);
    open_from_card(&mut ui);
    end_of_observe(&mut ui);
    ui.fake().prompt_from_starter("sub-1", "look at the rest");
    answer(&mut ui, 3);

    // One that begins while a subagent of its own is on screen, whose title
    // bar leads back to it.
    ui.send("subagent");
    ui.wait_for_session("its subagent running", |session| {
        session.state() == &RunState::Idle && !session.background().is_empty()
    });
    ui.click("background-0");
    ui.wait_for_session("its subagent's session", |session| {
        *session.id() != child && !session.is_replaying()
    });
    ui.fake().finish_subagent(&child);
    end_of_observe(&mut ui);
    // The turn that reads its result.
    ui.fake().finish("sub-1");
    ui.wait_for_daemon("its session let go", |fake| fake.followers("sub-1") == 0);
    ui.fake().prompt_from_starter("sub-1", "look at it all");
    // The list has the turn, so only coming back can attach the view.
    ui.wait_for_label("session-local-new-1-status", "1 needs you");
    ui.click("title-parent-1");
    answer(&mut ui, 4);
}

/// A refused attach isn't repeated by itself while the same turn runs,
/// however often the job list changes: opening the session again repeats
/// it, and its next turn attaches by itself.
#[test]
fn a_refused_attach_waits_for_a_click_or_the_next_turn() {
    let child = SessionId::from("sub-1");
    let mut ui = Harness::start("own-turn-refused", Script::default());
    let parent = start_a_subagent(&mut ui);
    ui.fake().finish_subagent(&parent);
    let to_parent = |ui: &mut Harness| {
        ui.click("title-parent-0");
        ui.wait_for_session("the parent", |session| *session.id() == parent);
    };
    let observed = |ui: &mut Harness| {
        ui.wait_for_session("its turn, observed", |session| {
            session.state() == &RunState::NeedsAction && !session.is_replaying()
        });
    };
    let refused = |ui: &mut Harness, times: usize| {
        ui.wait_for_daemon("the attach", |fake| fake.refused_attaches("sub-1") >= times);
        observed(ui);
        assert_eq!(ui.fake().refused_attaches("sub-1"), times);
    };
    open_from_card(&mut ui);
    end_of_observe(&mut ui);

    ui.fake().refuse_attaches(&child);
    ui.fake().prompt_from_starter("sub-1", "look further");
    refused(&mut ui, 1);
    for busy in [true, false, true] {
        if busy {
            ui.fake().pose("s1", Pose::Working);
        } else {
            ui.fake().finish("s1");
        }
        wait_for_jobs(&mut ui, "the changed job list", |window| {
            says(window, "session-local-s1", "Working") == busy
        });
        observed(&mut ui);
    }
    to_parent(&mut ui);
    open_from_card(&mut ui);
    refused(&mut ui, 2);

    ui.fake().take_attaches(&child);
    ui.fake().finish("sub-1");
    // Later in the same job list, so its turn is known to be over.
    ui.fake().finish("s1");
    wait_for_jobs(&mut ui, "the turns over", |window| {
        !says(window, "session-local-s1", "Working")
    });
    ui.fake().prompt_from_starter("sub-1", "look once more");
    ui.wait_until("its question", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    assert_eq!(ui.fake().attaches("sub-1"), 1);
}

/// A subagent on Claude Code stays read-only once its run ended: the
/// daemon continues no other runtime's subagent.
#[test]
fn a_finished_subagent_on_claude_code_takes_no_message() {
    let mut ui = Harness::start("follow-up-claude", Script::default());
    ui.fake().start_subagents_on_claude();
    let parent = start_a_subagent(&mut ui);
    let runtime = card_of(&mut ui, "sub-1", "-runtime").expect("its card");
    ui.wait_until("its card to say it runs on Claude Code", |window, _, _| {
        is_visible(window, runtime.clone())
    });
    open_the_subagent(&mut ui);

    end_its_run(&mut ui, &parent);
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "composer-attach"),
            "no box it can't send from"
        );
    });
    assert_eq!(ui.fake().attaches("sub-1"), 0);
}

/// A follow-up the daemon refuses, as while the parent follows the
/// subagent up itself, has the view observe the session again, showing
/// that run; the message goes back in its box, and goes once the run ended.
#[test]
fn a_refused_follow_up_waits_out_the_parents() {
    let mut ui = Harness::start("follow-up-refused", Script::default());
    let parent = start_a_subagent(&mut ui);
    open_the_subagent(&mut ui);
    end_its_run(&mut ui, &parent);
    let child = SessionId::from("sub-1");
    ui.fake().follow_up_subagent(&child);

    ui.send("look further");
    wait_for_jobs(
        &mut ui,
        "word that its parent's run holds the message back",
        |window| is_visible(window, "subagent-kept"),
    );
    assert_eq!(
        ui.session().state(),
        &RunState::Running,
        "the parent's run, observed"
    );
    ui.act(|window, _| {
        assert!(
            !is_visible(window, "composer-attach"),
            "the parent's run writes it"
        );
    });
    ui.act(|window, _| {
        assert!(!is_visible(window, "session-error"), "nothing failed");
    });
    assert_eq!(ui.fake().prompts("sub-1"), 0);
    ui.shot("refused");

    ui.fake().end_subagent_follow_up(&child);
    wait_for_jobs(&mut ui, "it to take the follow-up again", |window| {
        is_visible(window, "composer-attach")
    });
    assert_eq!(ui.composer_text(), "look further", "the message is back");
    ui.send("");
    ui.wait_until("the follow-up's question", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    assert_eq!(ui.fake().attaches("sub-1"), 1);
    assert_eq!(ui.fake().prompts("sub-1"), 1);
}

/// Once rho no longer lists a finished subagent's run, its card still says
/// how the run ended, from the result it holds, and what the subagent was
/// called, as the sidebar last said, rather than the call that started it.
#[test]
fn a_childs_card_outlives_its_run_in_the_job_list() {
    const RETITLED: &str = "Map the parser's exports";
    let mut ui = Harness::start("agent-unlisted", Script::default());
    ui.wait_until("saved sessions", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.open_draft();
    ui.send("agents");
    ui.wait_for_session("the turn to end with both children working", |session| {
        session.state() == &RunState::Idle
            && session
                .entries()
                .iter()
                .filter(|entry| matches!(entry, Entry::Child(_)))
                .count()
                == 2
    });
    let parent = ui.session().id().clone();
    ui.fake().finish_subagent(&parent);
    let result = card_of(&mut ui, "sub-1", "-result").expect("its card");
    ui.wait_until("the result in its card", |window, _, _| {
        is_visible(window, result.clone())
    });
    // The run names itself after its call showed it as its task.
    ui.fake().retitle("sub-1", RETITLED);
    let card = card_of(&mut ui, "sub-1", "").expect("its card");
    ui.wait_for_label(Box::leak(card.to_string().into_boxed_str()), RETITLED);

    ui.toggle_panel_key();
    ui.wait_for_label("panel-tab-agents", "Agents · 2");
    ui.fake().unlist_subagent("sub-1");
    // The session list no longer has it, nor the Agents tab that reads it.
    ui.wait_for_label("panel-tab-agents", "Agents · 1");
    let status = card_of(&mut ui, "sub-1", "-status").expect("its card");
    assert_eq!(ui.label(status).as_deref(), Some("Done"));
    assert_eq!(
        ui.label(card).as_deref(),
        Some(RETITLED),
        "the title the sidebar gave it, not the call's"
    );
    shoot_unhovered(&mut ui, "unlisted");
}

/// A lead's title, as long as real ones run.
const STARTER: &str = "rho-ui 0.5.0 and rho 3.8.0 takeaways for the next release";

/// A question rho gave the session that started a child's turn is that
/// session's to answer: the child's row says it asks that session, and
/// neither the starter's activity nor the rail counts it as needing the user, though
/// it stays answerable once opened. Once rho takes it back from the
/// starter it needs the user, open or not: from a rho before 3.12, as
/// here, only the jobs say so; a later one's stream does too (see
/// `rho-ui-core`'s session tests). An approval on the same child needs the
/// user too.
#[test]
fn a_question_for_its_starter_does_not_need_the_user() {
    let fake = FakeDaemon::start(Script::default());
    fake.name_no_holders();
    fake.retitle("s1", STARTER);
    fake.start_session("s1", "w1", "Write the parser", Started::Idle);
    keep(&fake, &["s1", "old"]);
    let target = fake.target();
    let mut ui = Harness::open("asking-starter", target, Some(fake), Projects::default());
    let summary = "session-local-s1-status";
    ui.wait_until("the starter", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.fake().prompt_from_starter("w1", "questions");
    ui.open_working();
    ui.wait_for_label(summary, "Working");
    ui.search_sidebar("parser");
    ui.wait_for_label("session-local-w1-status", "Asking");
    ui.shot("asking");
    ui.toggle_pane("toggle-sidebar");
    ui.wait_until("the rail", |window, _, _| {
        is_visible(window, "sidebar-rail")
    });
    assert_eq!(
        ui.label("rail-working").as_deref(),
        Some("1 session working")
    );
    ui.act(|window, _| assert!(!is_visible(window, "rail-waiting")));
    ui.toggle_pane("toggle-sidebar");

    // Open, its question is answerable, and the row still asks the starter.
    ui.click("session-local-w1");
    ui.wait_until("its question", |window, _, _| {
        is_visible(window, "question-lang-rust")
    });
    ui.wait_for_label("session-local-w1-status", "Asking");
    // The starter's turn ended without answering it.
    ui.fake().move_question("w1", None);
    ui.wait_until("the question now needs the user", |window, _, _| {
        label_of(window, "session-local-w1-status")
            .is_some_and(|label| label.starts_with("Needs you"))
    });
    ui.search_sidebar("");
    ui.wait_for_label(summary, "1 needs you");
    ui.click("question-lang-rust");
    ui.click("questions-next");
    ui.click("questions-submit");
    ui.wait_for_session("the answered turn", |session| {
        session.state() == &RunState::Idle && session.inputs().is_empty()
    });

    // The starter's next turn asks an approval, which only the user gives.
    ui.click("session-local-old");
    ui.wait_for_session("another session open", |session| {
        session.id().as_str() == "old"
    });
    ui.fake().prompt_from_starter("w1", "ls");
    ui.wait_for_label(summary, "1 needs you");
    ui.click(summary);
    ui.wait_for_session("the worker needing approval", |session| {
        session.id().as_str() == "w1" && session.waits_on_person()
    });
    ui.wait_until("the approval to answer", |window, _, _| {
        is_visible(window, "approval-allow-once")
    });
    assert!(
        session_card::facts(&mut ui, "session-local-s1").is_empty(),
        "the starter's card would lie on it"
    );

    // With one of the starter's own there are two, which the tab lists.
    ui.fake().pose("s1", Pose::Approval("make deploy"));
    ui.wait_for_label(summary, "2 need you");
    ui.click_into_panel(summary);
    ui.wait_for_session("the starter", |session| session.id().as_str() == "s1");
    ui.wait_until("its agents", |window, _, _| {
        is_visible(window, "agents-item-local-w1")
    });
}
