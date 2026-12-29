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
}

#[component]
fn Interrupted(props: Connection) -> impl IntoElement {
    let live = Live::start(vec![(
        SavedMachine {
            id: "desk".into(),
            label: "Desk".into(),
            address: props.address,
        },
        Token::Kept(props.token),
    )]);
    let draft = Draft::new(live);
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
