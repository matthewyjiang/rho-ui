use super::{Answers, FakeMachine};
use crate::{
    Client, ClientEvent, ConnectionState, PermissionMode, PromptKey, ReasoningLevel,
    SessionSettings, Setting, TurnState,
};
use std::{future::Future, time::Duration};

fn run(test: impl Future<Output = ()>) {
    smol::block_on(smol::future::or(test, async {
        smol::Timer::after(Duration::from_secs(10)).await;
        panic!("settings test timed out");
    }));
}

async fn open(fake: &FakeMachine, id: &str) -> Client {
    let client = Client::new();
    client
        .connect(&fake.machine("desk".into()))
        .expect("connect");
    while !matches!(
        client.next_event().await,
        ClientEvent::Connection {
            state: ConnectionState::Connected,
            ..
        }
    ) {}
    attach(&client, id).await;
    if id == "old" {
        until(&client, |s| s.mode.is_some()).await;
    }
    client
}
async fn attach(client: &Client, id: &str) {
    client.attach("desk", id).await.expect("attach");
    while !matches!(client.next_event().await, ClientEvent::TimelineReplaced{session,..} if session==id)
    {
    }
}
fn read(client: &Client) -> SessionSettings {
    client
        .session_settings("desk", "old")
        .expect("editable session")
}
async fn until(client: &Client, done: impl Fn(&SessionSettings) -> bool) {
    while !client
        .session_settings("desk", "old")
        .as_ref()
        .is_some_and(&done)
    {
        client.next_event().await;
    }
}

#[test]
fn a_refusal_restores_the_previous_mode() {
    run(async {
        let fake = FakeMachine::start();
        let client = open(&fake, "old").await;
        let before = read(&client);
        let mode = before
            .modes
            .into_iter()
            .find(|m| Some(*m) != before.mode)
            .expect("another mode");
        fake.daemon.refuse_mode(mode);
        client
            .change_setting("desk", "old", Setting::Mode(mode))
            .expect("offered");
        until(&client, |s| s.error.is_some()).await;
        assert_eq!(read(&client).mode, before.mode);
    });
}

#[test]
fn choices_during_a_turn_can_be_cancelled_or_carried_out() {
    run(async {
        let fake = FakeMachine::start();
        let client = open(&fake, "old").await;
        client
            .prompt("desk", "old", "flaky", vec![], &PromptKey::new())
            .await
            .expect("prompt");
        while !matches!(
            client.next_event().await,
            ClientEvent::TurnChanged {
                state: TurnState::Running { .. },
                ..
            }
        ) {}
        let before = read(&client);
        let mode = if before.mode == Some(PermissionMode::Plan) {
            PermissionMode::Supervised
        } else {
            PermissionMode::Plan
        };
        let level = if before.reasoning == Some(ReasoningLevel::Low) {
            ReasoningLevel::High
        } else {
            ReasoningLevel::Low
        };
        let to = before
            .models
            .into_iter()
            .find(|m| m != &before.model)
            .expect("another model");
        let change = |setting| {
            client
                .change_setting("desk", "old", setting)
                .expect("offered")
        };
        fake.daemon.hold(Answers::Configures);
        change(Setting::Mode(mode));
        change(Setting::Reasoning(level));
        let confirmed_from = change(Setting::Model {
            to: to.clone(),
            confirmed_from: None,
        });
        assert_eq!(confirmed_from.as_ref(), Some(&before.model));
        let switch = Setting::Model {
            to: to.clone(),
            confirmed_from,
        };
        change(switch.clone());
        let shown = read(&client);
        assert_eq!((shown.mode, shown.reasoning), (Some(mode), Some(level)));
        assert!(shown.waiting, "the turn holds the switch");
        change(Setting::CancelSwitch);
        assert_eq!(read(&client).switching, None);
        while fake.daemon.waiting(Answers::Configures) < 2 {
            smol::future::yield_now().await;
        }
        fake.daemon.release(Answers::Configures);
        change(switch);
        assert_eq!(read(&client).model, before.model);
        client.stop("desk", "old", None).await.expect("stop");
        until(&client, |s| s.model == to && s.switching.is_none()).await;
        client.detach("desk", "old").await.expect("detach");
        attach(&client, "old").await;
        let after = read(&client);
        assert_eq!(
            (after.mode, after.reasoning, after.model),
            (Some(mode), Some(level), to)
        );
    });
}

#[test]
fn suspend_does_not_wait_for_a_setting() {
    run(async {
        let fake = FakeMachine::start();
        let client = open(&fake, "old").await;
        fake.daemon.hold(Answers::Configures);
        client
            .change_setting("desk", "old", Setting::Mode(PermissionMode::Plan))
            .expect("offered");
        while fake.daemon.waiting(Answers::Configures) == 0 {
            smol::future::yield_now().await;
        }
        client.begin_suspend();
        client.suspend().await;
        fake.daemon.release(Answers::Configures);
    });
}

#[test]
fn an_older_machine_allows_messages_as_soon_as_the_list_arrives() {
    run(async {
        let fake = FakeMachine::start();
        fake.hold_session_lists();
        let client = Client::new();
        client
            .connect(&fake.machine("desk".into()))
            .expect("connect");
        while !fake.session_lists_waiting() {
            smol::future::yield_now().await;
        }
        assert_eq!(client.messaging("desk", "old"), crate::Messaging::Unknown);
        fake.release_session_lists();
        while client.messaging("desk", "old") == crate::Messaging::Unknown {
            client.next_event().await;
        }
        assert_eq!(client.messaging("desk", "old"), crate::Messaging::Direct);
    });
}

#[test]
fn the_channel_names_its_bot_and_offers_no_composer_settings() {
    run(async {
        let fake = FakeMachine::two_bots();
        fake.save_session("garden", "Garden");
        let client = open(&fake, "garden").await;
        while client.bots().len() < 2 {
            client.next_event().await;
        }
        assert_eq!(
            client.messaging("desk", "garden"),
            crate::Messaging::Channel(Some("Pine".into()))
        );
        assert_eq!(client.session_settings("desk", "garden"), None);
        assert!(
            client
                .change_setting("desk", "garden", Setting::Mode(PermissionMode::Plan))
                .is_err(),
            "the core rejects it too"
        );
    });
}

#[test]
fn a_second_mode_reaches_the_daemon_before_the_first_answer() {
    run(async {
        let fake = FakeMachine::start();
        let client = open(&fake, "old").await;
        fake.daemon.hold(Answers::Configures);
        for mode in [PermissionMode::Plan, PermissionMode::Supervised] {
            client
                .change_setting("desk", "old", Setting::Mode(mode))
                .expect("mode offered");
        }
        assert_eq!(read(&client).mode, Some(PermissionMode::Supervised));
        while fake.daemon.waiting(Answers::Configures) < 2 {
            smol::future::yield_now().await;
        }
        fake.daemon.release(Answers::Configures);
    });
}

async fn held_switch(fake: &FakeMachine) -> (Client, crate::ModelPick) {
    let client = open(fake, "old").await;
    fake.daemon
        .hand_off_model_changes(&rho_ui_core::SessionId::from("old"));
    client
        .prompt("desk", "old", "flaky", vec![], &PromptKey::new())
        .await
        .expect("start turn");
    until(&client, |s| s.running).await;
    let before = read(&client);
    let to = before
        .models
        .into_iter()
        .find(|m| *m != before.model)
        .expect("second model");
    client
        .change_setting(
            "desk",
            "old",
            Setting::Model {
                to: to.clone(),
                confirmed_from: Some(before.model),
            },
        )
        .expect("switch");
    assert!(read(&client).waiting, "the switch is still local");
    (client, to)
}

#[test]
fn a_switch_held_across_suspend_runs_after_replay() {
    run(async {
        let fake = FakeMachine::start();
        let (client, to) = held_switch(&fake).await;
        client.begin_suspend();
        client.suspend().await;
        fake.daemon
            .finish_retry(&rho_ui_core::SessionId::from("old"));
        client.resume_now();
        while !matches!(
            client.next_event().await,
            ClientEvent::TimelineReplaced { .. }
        ) {}
        until(&client, |s| s.switching.is_none() && s.model == to).await;
    });
}

#[test]
fn leaving_hands_the_waiting_switch_to_the_daemon() {
    run(async {
        let fake = FakeMachine::start();
        let (client, to) = held_switch(&fake).await;
        fake.daemon.hold(Answers::Configures);
        client
            .detach("desk", "old")
            .await
            .expect("leave before the turn ends");
        while fake.daemon.waiting(Answers::Configures) == 0 {
            smol::future::yield_now().await;
        }
        fake.daemon.release(Answers::Configures);
        fake.daemon
            .finish_retry(&rho_ui_core::SessionId::from("old"));
        attach(&client, "old").await;
        until(&client, |s| s.model == to).await;
    });
}

/// A refusal is not a reason to change mode, or to show the requested runtime.
#[test]
fn a_refused_handoff_can_be_retried_in_the_same_mode() {
    run(async {
        let fake = FakeMachine::start();
        let client = open(&fake, "old").await;
        until(&client, |s| !s.others.is_empty()).await;
        let before = read(&client);
        let to = before
            .others
            .iter()
            .find(|r| r.runtime == crate::Runtime::ClaudeCode)
            .unwrap()
            .models[0]
            .clone();
        let switch = |confirmed_from| {
            client
                .change_setting(
                    "desk",
                    "old",
                    Setting::Model {
                        to: to.clone(),
                        confirmed_from,
                    },
                )
                .unwrap()
        };
        let id = rho_ui_core::SessionId::from("old");
        fake.daemon.script_handoff(
            &id,
            rho_ui_core::fake_daemon::NextHandoff::Refused("Save the summary first".into()),
        );
        assert_eq!(switch(None), Some(before.model.clone()));
        switch(Some(before.model.clone()));
        until(&client, |s| s.error.is_some()).await;
        let refused = read(&client);
        assert!(refused.error.unwrap().contains("Save the summary first"));
        assert_eq!(refused.model, before.model);
        assert_eq!(refused.mode, before.mode);
        switch(Some(before.model));
        until(&client, |s| {
            s.runtime == crate::Runtime::ClaudeCode && s.switching.is_none()
        })
        .await;
        let after = read(&client);
        assert_eq!(after.model, to);
        assert_eq!(after.others, []);
    });
}

/// A lead moves to Claude Code and back in place, offered only the
/// runtimes a lead runs on. A stop cancels a switch that still writes its
/// summary, and nothing calls that stop a failure.
#[test]
fn a_lead_switches_both_ways_and_a_stop_cancels_a_switch() {
    use crate::{ModelPick, Runtime};
    run(async {
        let fake = FakeMachine::start_switching_leads();
        fake.daemon.set_agent("old", rho_ui_core::LEAD_AGENT);
        let client = open(&fake, "old").await;
        let reply = |text: &'static str| {
            let client = &client;
            async move {
                client
                    .prompt("desk", "old", text, vec![], &PromptKey::new())
                    .await
                    .expect("prompt");
                while !matches!(
                    client.next_event().await,
                    ClientEvent::TurnChanged {
                        state: TurnState::Idle,
                        ..
                    }
                ) {}
            }
        };
        let switch = |to: &ModelPick| {
            let change = |confirmed_from| {
                let to = to.clone();
                let setting = Setting::Model { to, confirmed_from };
                client
                    .change_setting("desk", "old", setting)
                    .expect("offered")
            };
            let from = change(None);
            assert!(from.is_some(), "it asks first");
            assert_eq!(change(from), None);
        };
        let handing_off = || {
            let shown = client.timeline("desk", "old").expect("followed");
            shown.composing.handing_off
        };

        reply("report").await;
        until(&client, |s| !s.others.is_empty()).await;
        let on_rho = read(&client);
        assert_eq!(on_rho.fixed, None);
        let offered: Vec<_> = on_rho.others.iter().map(|r| r.runtime).collect();
        assert_eq!(offered, [Runtime::ClaudeCode]);
        assert_eq!((on_rho.one_way, on_rho.hidden_tools), (vec![], None));
        let claude = on_rho.others[0].models[0].clone();

        fake.hold_model_switch("old");
        switch(&claude);
        while !handing_off() {
            client.next_event().await;
        }
        client.stop("desk", "old", None).await.expect("stop");
        until(&client, |s| s.switching.is_none()).await;
        while handing_off() {
            client.next_event().await;
        }
        let stopped = read(&client);
        assert_eq!((stopped.runtime, stopped.error), (Runtime::Rho, None));

        switch(&claude);
        until(&client, |s| {
            s.runtime == Runtime::ClaudeCode && !s.others.is_empty()
        })
        .await;
        reply("move").await;
        let on_claude = read(&client);
        assert_eq!(on_claude.fixed, None);
        let offered: Vec<_> = on_claude.others.iter().map(|r| r.runtime).collect();
        assert_eq!(offered, [Runtime::Rho]);
        assert_eq!(on_claude.hidden_tools, Some(Runtime::ClaudeCode));

        switch(&on_rho.model);
        until(&client, |s| s.runtime == Runtime::Rho).await;
        let agent = client.timeline("desk", "old").expect("followed").composing;
        assert_eq!(agent.agent.as_deref(), Some(rho_ui_core::LEAD_AGENT));
    });
}

#[test]
fn a_rho_only_lead_offers_no_switch_to_claude_code() {
    run(async {
        let fake = FakeMachine::start_switching_leads();
        fake.daemon.keep_leads_on_rho();
        fake.daemon.set_agent("old", rho_ui_core::LEAD_AGENT);
        let client = open(&fake, "old").await;
        until(&client, |s| s.fixed.is_some() || !s.others.is_empty()).await;
        assert_eq!(read(&client).others, vec![]);
    });
}
