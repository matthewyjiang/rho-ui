use super::*;
use crate::machines::{SavedMachine, Token};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use rho_mobile_core::{Answers, FakeMachine};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Props)]
struct Connection {
    address: String,
    token: String,
    laptop: Option<String>,
}

#[component]
fn Interrupted(props: Connection) -> impl IntoElement {
    let live = Live::start(vec![(
        SavedMachine {
            id: "desk".into(),
            label: "Desk".into(),
            address: props.address,
        },
        Token::Kept(props.token.clone()),
    )]);
    let draft = Draft::new(live);
    let laptop = props.laptop.map(|address| SavedMachine {
        id: "laptop".into(),
        label: "Laptop".into(),
        address,
    });
    let token = stored(props.token.clone());
    let laptop = stored(laptop);
    let connect = move || {
        laptop.with(|row| {
            if let Some(row) = row {
                live.add(row.clone(), token.with(|t| t.clone()));
            }
        })
    };
    connect();
    draft.show(None);
    let started = signal(String::new());
    let cuts = signal(0);
    view()
        .flex_1()
        .child(text(move || started.get()))
        .child(
            button()
                .accessibility_label("Cut follow")
                .on_press(move || {
                    let (machine, id) = live.open.get().unwrap().target.get();
                    spawn(async move {
                        live.client.get().detach(&machine, &id).await.unwrap();
                        cuts.update(|n| *n += 1);
                    });
                })
                .child(text(move || format!("Cuts: {}", cuts.get()))),
        )
        .child(
            button()
                .accessibility_label("Remove Laptop")
                .on_press(move || live.client.get().remove("laptop"))
                .child(text("Remove")),
        )
        .child(
            button()
                .accessibility_label("Restore Laptop")
                .on_press(connect)
                .child(text("Restore")),
        )
        .child(text(move || {
            live.machines().with(|rows| {
                if rows
                    .iter()
                    .any(|r| r.saved.id == "laptop" && r.state == ConnectionState::Connected)
                {
                    "Paired"
                } else {
                    "Absent"
                }
            })
        }))
        .child(draft.screen(
            || {},
            Owner::current(),
            move |open, _| started.set(open.target.get().1),
        ))
}

fn two_cuts(second: Answers) -> Result<(), String> {
    let fake = FakeMachine::start();
    fake.save_session("atlas", "Map routes");
    let machine = fake.machine("desk".into());
    let mut app = Headless::start(EngineConfig::new(Root::new::<Interrupted>(move || {
        Connection {
            address: machine.address.clone(),
            token: machine.token.clone(),
            laptop: None,
        }
    })))
    .unwrap();
    app.wait_for("label:atlas · Desk")?;
    app.type_text("id:composer", "flaky")?;
    for (index, stage) in [Answers::PromptAnswers, second].into_iter().enumerate() {
        fake.hold(stage);
        app.press("id:send")?;
        let start = Instant::now();
        while !fake.waiting(stage) {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "waiting for {stage:?}"
            );
            app.next_batch(Duration::from_millis(10));
        }
        assert_eq!(fake.prompts("new-1"), 1);
        app.press("label:Cut follow")?;
        app.wait_for(&format!("text:Cuts: {}", index + 1))?;
        fake.release(stage);
        app.wait_for("label:Send")?;
        app.wait_for("text:Waiting for Desk")?;
        assert_eq!(app.screen().input_text("id:composer")?, Some("flaky"));
    }
    app.press("id:send")?;
    app.wait_for("text:new-1")?;
    assert_eq!(fake.prompts("new-1"), 1);
    assert_eq!(fake.cwd("new-2"), None);
    Ok(())
}

#[test]
fn second_cut_at_attach_keeps_the_first_session() -> Result<(), String> {
    two_cuts(Answers::Attaches)
}

#[test]
fn second_cut_during_prompt_keeps_the_first_session() -> Result<(), String> {
    two_cuts(Answers::Prompts)
}

#[test]
fn waiting_can_move_to_another_machine_only_by_picking_a_project() -> Result<(), String> {
    for removed in [true, false] {
        let desk = FakeMachine::start();
        let laptop = FakeMachine::start();
        desk.save_session("survey", "Review changes");
        laptop.save_session("atlas", "Map routes");
        let machine = desk.machine("desk".into());
        let other = laptop.machine("laptop".into());
        let mut app = Headless::start(EngineConfig::new(Root::new::<Interrupted>(move || {
            Connection {
                address: machine.address.clone(),
                token: machine.token.clone(),
                laptop: Some(other.address.clone()),
            }
        })))
        .unwrap();
        app.wait_for("text:Paired")?;
        app.wait_for("label:In folder")?;
        if !app.screen().matches("label:atlas · Laptop")? {
            app.press("id:project")?;
            app.wait_for("label:atlas · Laptop")?;
            app.press("label:atlas · Laptop")?;
            app.wait_for_gone("label:Project", Duration::from_secs(5))?;
        }
        laptop.hold(Answers::PromptAnswers);
        app.type_text("id:composer", "flaky")?;
        app.press("id:send")?;
        let start = Instant::now();
        while !laptop.waiting(Answers::PromptAnswers) {
            assert!(start.elapsed() < Duration::from_secs(5));
            app.next_batch(Duration::from_millis(10));
        }
        app.press("label:Cut follow")?;
        app.wait_for("text:Cuts: 1")?;
        laptop.release(Answers::PromptAnswers);
        app.wait_for("text:Waiting for Laptop")?;
        if removed {
            app.press("label:Remove Laptop")?;
            app.wait_for("text:Absent")?;
        }
        app.press("id:project")?;
        app.wait_for("label:survey · Desk")?;
        assert!(!app.screen().matches("label:atlas · Laptop")?);
        assert!(!app.screen().matches("label:Browse Laptop")?);
        app.back()?;
        app.wait_for_gone("label:Project", Duration::from_secs(5))?;
        if removed {
            app.wait_for_gone("text:Waiting for Laptop", Duration::from_secs(5))?;
            assert_eq!(app.screen().input_text("id:composer")?, Some(""));
        } else {
            app.wait_for("text:Waiting for Laptop")?;
            app.press("id:project")?;
            app.wait_for("label:survey · Desk")?;
            app.press("label:survey · Desk")?;
            app.wait_for_gone("label:Project", Duration::from_secs(5))?;
        }
        app.wait_for("label:survey · Desk")?;
        let expected = if removed { "" } else { "flaky" };
        assert_eq!(app.screen().input_text("id:composer")?, Some(expected));
        app.type_text("id:composer", " revised")?;
        assert!(
            app.screen()
                .input_text("id:composer")?
                .unwrap()
                .contains("revised")
        );
        assert_eq!(desk.cwd("new-1"), None);
        app.press("id:send")?;
        app.wait_for("text:new-1")?;
        if !removed {
            app.press("label:Remove Laptop")?;
            app.wait_for("text:Absent")?;
        }
        app.press("label:Restore Laptop")?;
        app.wait_for("text:Paired")?;
        assert_eq!(laptop.prompts("new-1"), 1);
        assert_eq!(laptop.cwd("new-2"), None);
        assert_eq!(desk.prompts("new-1"), 1);
    }
    Ok(())
}
