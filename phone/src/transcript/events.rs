use std::time::Duration;

use nsh_base::{button, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{
    HandoffRow, HandoffStage, NoticeLine, NoticeTone, RunningTurn, TimelineRow, ToolState,
    TurnDelay, Urgency, running_text, tokens_text,
};

use crate::design::{self, BODY, GROUP, Icon, SIBLING, SMALL, icon, ink, quiet};

use crate::session::Open;
use rho_mobile_core::{MarkKind, SessionTimeline, TurnState, WorkRow};

pub(super) fn current(
    open: Open,
    entry: u32,
    lines: &[NoticeLine],
    detail: &Option<String>,
    fallback: &[usize],
) -> Option<TimelineRow> {
    let (machine, id) = open.target.get();
    let selected = open.client.get().current_news(&machine, &id, entry);
    let lines = match selected
        .as_deref()
        .or_else(|| (!fallback.is_empty()).then_some(fallback))
    {
        Some(items) => items
            .iter()
            .filter_map(|&i| lines.get(i).cloned())
            .collect(),
        None => lines.to_vec(),
    };
    (!lines.is_empty()).then(|| TimelineRow::Notice {
        entry,
        lines,
        detail: detail.clone(),
    })
}

/// Only join work runs. A surface, message, or agent card between them
/// keeps its original slot and its own interaction.
pub(super) fn work(
    open: Open,
    timeline: &SessionTimeline,
    index: usize,
    work: &WorkRow,
) -> Option<WorkRow> {
    let active = match &timeline.state {
        TurnState::Running { turn } | TurnState::NeedsYou { turn } => turn.index,
        _ => None,
    };
    let Some((turn, span)) = timeline.turns.iter().enumerate().find_map(|(i, turn)| {
        let span = turn.working.as_ref()?;
        (span.start as usize <= index && index < span.end as usize).then_some((i, span))
    }) else {
        return Some(work.clone());
    };
    if active == Some(turn as u32)
        || (active.is_none()
            && matches!(
                timeline.state,
                TurnState::Running { .. } | TurnState::NeedsYou { .. }
            ))
    {
        return Some(work.clone());
    }
    let rows = timeline.rows.get(span.start as usize..span.end as usize)?;
    if rows.iter().any(|row| matches!(row, TimelineRow::Work(run) if run.steps.iter().any(super::conversation::is_message))) {
        return Some(work.clone());
    }
    let mut runs = rows.iter().filter_map(|row| match row {
        TimelineRow::Work(run) => Some(run),
        _ => None,
    });
    let first = runs.next()?;
    if first.entry != work.entry {
        return None;
    }
    let mut joined = first.clone();
    for run in runs {
        if joined.worst_ending.is_none()
            || run.worst_ending == Some(rho_mobile_core::BadEnding::Failed)
        {
            joined.worst_ending = run.worst_ending;
        }
        joined.steps.extend_from_slice(&run.steps);
    }
    if joined.steps.len() != first.steps.len() {
        let (machine, id) = open.target.get();
        if let Some(summary) = open.client.get().work_summary(&machine, &id, first.entry) {
            joined.summary = summary;
        }
    }
    Some(joined)
}

pub(super) fn activity(open: Open) -> impl IntoElement {
    let running = computed(move || {
        if open.messaging.get() != rho_mobile_core::Messaging::Direct {
            return None;
        }
        open.timeline.with(|t| {
            let timeline = t.as_ref()?;
            match &timeline.state {
                TurnState::Running { turn } if timeline.bot_chat.is_none() => Some(turn.clone()),
                _ => None,
            }
        })
    });
    dynamic(move || running.get().map(working))
}

fn working(turn: RunningTurn) -> AnyElement {
    let label = match turn.delay {
        None => "Working",
        Some(TurnDelay::Queued) => "Queued",
        Some(TurnDelay::Compacting) => "Compacting",
        Some(TurnDelay::Retrying { .. }) => "Retrying",
    };
    let elapsed = move || running_text(turn.since.elapsed().unwrap_or_default());
    let time = signal(elapsed());
    let timer = set_interval(Duration::from_secs(1), move || time.set(elapsed()));
    cleanup(move || timer.cancel());
    view()
        .min_h(px(44.))
        .flex_row()
        .items_center()
        .gap(px(7.))
        .child(
            image(asset!("rows/circle-dashed.svg"))
                .size(px(16.))
                .tint_color(quiet)
                .when(!reduce_motion(), |i| i.animate_spin()),
        )
        .child(
            text(label)
                .text_size(SMALL)
                .line_height(px(20.))
                .text_color(quiet),
        )
        .child(
            text(move || time.get())
                .text_size(SMALL)
                .line_height(px(20.))
                .text_color(quiet),
        )
        .into_element()
}

pub(super) fn news(lines: Vec<NoticeLine>, detail: Option<String>) -> AnyElement {
    let title = view()
        .items_center()
        .children(lines.into_iter().map(|notice| {
            let urgent = notice.urgency == Urgency::NeedsYou || notice.tone == NoticeTone::Error;
            let tint = if urgent { design::removed } else { quiet };
            let glyph = match notice.tone {
                NoticeTone::Success => Icon::Check,
                NoticeTone::Error => Icon::Failed,
                _ if notice.is_process => Icon::Execute,
                _ => Icon::Mark,
            };
            view()
                .flex_row()
                .items_center()
                .gap(SIBLING)
                .child(icon(glyph, 16., tint))
                .child(text(notice.text).text_size(SMALL).text_color(tint))
        }));
    let Some(detail) = detail else {
        return title.into_element();
    };
    disclosure(title, detail, "notice")
}

fn disclosure(title: impl IntoElement, detail: String, id: &'static str) -> AnyElement {
    let expanded = signal(false);
    view()
        .gap(SIBLING)
        .child(
            button()
                .test_id(id)
                .min_h(px(44.))
                .active(|s| s.opacity(0.65))
                .flex_row()
                .items_center()
                .justify_center()
                .gap(SIBLING)
                .on_press(move || expanded.update(|v| *v = !*v))
                .child(title)
                .child(
                    when(expanded, || icon(Icon::Open, 16., quiet))
                        .otherwise(|| icon(Icon::Folded, 16., quiet)),
                ),
        )
        .child(when(expanded, move || super::reply(detail.clone())))
        .into_element()
}

pub(super) fn returned(reports: Vec<(String, Option<String>)>) -> AnyElement {
    view()
        .children(reports.into_iter().map(|(name, result)| {
            let title = text(format!("↳ {name} returned"))
                .text_size(SMALL)
                .text_color(quiet);
            match result.filter(|body| !body.trim().is_empty()) {
                Some(body) => disclosure(title, body, "agent-return"),
                None => view().items_center().child(title).into_element(),
            }
        }))
        .into_element()
}

type Reports = Signal<std::collections::HashSet<(u32, Option<String>)>>;

pub(super) fn cards(open: Open, rows: Vec<TimelineRow>, reports: Reports) -> AnyElement {
    let mut group = view()
        .rounded(GROUP)
        .px(GROUP)
        .border_1()
        .border_color(|| theme().border);
    for (i, row) in rows.into_iter().enumerate() {
        if let TimelineRow::Child {
            label,
            status,
            result,
            session,
            entry,
            run,
        } = row
        {
            if i > 0 {
                group = group.child(view().h(px(1.)).bg(|| theme().border));
            }
            if let Some(body) = result.filter(|body| !body.trim().is_empty()) {
                group = group.child(report(
                    heading(label, status, None),
                    body,
                    reports,
                    (entry, run),
                ));
            } else if matches!(status, None | Some(ToolState::Running)) {
                let asked = session.clone();
                let questions = computed(move || {
                    let id = asked.as_deref()?;
                    let live = use_context::<crate::live::Live>()?;
                    live.sessions
                        .with(|_| open.client.get().agent_questions(&open.target.get().0, id))
                });
                let open_id = session.clone();
                let title = label.clone();
                group = group.child(dynamic(move || {
                    tappable_child(
                        heading(label.clone(), status, questions.get()).py(GROUP),
                        open_id.clone(),
                        title.clone(),
                    )
                }));
            } else {
                group = group.child(tappable_child(
                    heading(label.clone(), status, None).py(GROUP),
                    session,
                    label,
                ));
            }
        }
    }
    group.into_element()
}

fn tappable_child(card: View, session: Option<String>, title: String) -> AnyElement {
    let Some(id) = session else {
        return card.into_element();
    };
    let Some(open_child) = use_context::<crate::transcript::OpenChild>() else {
        return card.into_element();
    };
    button()
        .test_id("child-card")
        .accessibility_label(title.clone())
        .min_h(px(44.))
        .active(|s| s.opacity(0.65))
        .on_press(move || open_child.visit(id.clone(), title.clone()))
        .child(card)
        .into_element()
}

fn heading(label: String, status: Option<ToolState>, questions: Option<Vec<String>>) -> View {
    let mark = if questions.is_some() {
        Some((MarkKind::NeedsYou, "Needs you"))
    } else {
        status.map(|state| match state {
            ToolState::Done => (MarkKind::Done, "Done"),
            ToolState::Failed => (MarkKind::Failed, "Failed"),
            ToolState::Cancelled => (MarkKind::Stopped, "Stopped"),
            ToolState::Pending | ToolState::Running => (MarkKind::Working, "Working"),
        })
    };
    let heading = view()
        .flex_row()
        .items_center()
        .gap(SIBLING)
        .child(
            text(label)
                .flex_1()
                .text_size(BODY)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink),
        )
        .children(mark.map(|(kind, word)| crate::rows::status_mark(kind, word.into())));
    view().gap(SIBLING).child(heading).children(
        questions
            .into_iter()
            .flatten()
            .map(|q| text(q).text_size(SMALL).text_color(quiet)),
    )
}

fn report(summary: View, body: String, reports: Reports, key: (u32, Option<String>)) -> AnyElement {
    let id = key.clone();
    let expanded = computed(move || reports.with(|set| set.contains(&id)));
    let preview = body.lines().take(2).collect::<Vec<_>>().join("\n");
    view()
        .py(GROUP)
        .gap(SIBLING)
        .child(
            button()
                .test_id("agent-card")
                .min_h(px(44.))
                .active(|s| s.opacity(0.65))
                .on_press(move || {
                    reports.update(|set| {
                        if !set.remove(&key) {
                            set.insert(key.clone());
                        }
                    })
                })
                .child(summary.w_full().child(when(
                    move || !expanded.get(),
                    move || {
                        text(preview.clone())
                            .number_of_lines(2)
                            .text_size(SMALL)
                            .text_color(quiet)
                    },
                ))),
        )
        .child(when(expanded, move || super::reply(body.clone())))
        .into_element()
}

pub(super) fn rule(label: String) -> AnyElement {
    let divider = || view().flex_1().h(px(1.)).bg(|| theme().border);
    view()
        .flex_row()
        .items_center()
        .gap(SIBLING)
        .py(SIBLING)
        .child(divider())
        .child(
            text(label)
                .flex_shrink_1()
                .text_center()
                .text_size(SMALL)
                .text_color(quiet),
        )
        .child(divider())
        .into_element()
}

pub(super) fn handoff(open: Open, row: HandoffRow) -> AnyElement {
    let name = row.to.name;
    match row.stage {
        HandoffStage::Running => rule(format!("Handing off to {name}")),
        HandoffStage::Failed { reason, .. } => {
            super::line(Icon::Failed, format!("Handoff failed · {reason}")).into_element()
        }
        HandoffStage::Done { before, after, .. } => {
            let change = match row.from {
                Some(from) => format!("{} → {name}", from.name),
                None => format!("Handed off to {name}"),
            };
            let seam = rule(change);
            let direct = computed(move || {
                open.messaging.get() == rho_mobile_core::Messaging::Direct
                    && open
                        .timeline
                        .with(|t| t.as_ref().is_some_and(|t| t.bot_chat.is_none()))
            });
            let summary = direct
                .get()
                .then(|| {
                    let (machine, id) = open.target.get();
                    open.client.get().handoff_summary(&machine, &id, row.entry)
                })
                .flatten()
                .filter(|body| !body.trim().is_empty());
            let counts = format!("{} → {} tokens", tokens_text(before), tokens_text(after));
            let detail = match summary {
                Some(summary) => disclosure(
                    text("Summary").text_size(SMALL).text_color(quiet),
                    format!("{counts}\n\n{summary}"),
                    "handoff-summary",
                ),
                None => text(counts)
                    .text_center()
                    .text_size(SMALL)
                    .text_color(quiet)
                    .into_element(),
            };
            view().child(seam).child(detail).into_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::{
        BotChat, BotChatRow, Client, ClientEvent, Composing, HandoffModel, Messaging, Resume,
        SessionWriter, TimelineChange,
    };
    use std::{sync::Arc, time::SystemTime};

    #[component]
    fn Events() -> impl IntoElement {
        let open = Open::new(
            signal_with(Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "work".into(),
        );
        fixture(open)
    }

    fn fixture(open: Open) -> impl IntoElement {
        open.messaging.set(Messaging::Direct);
        let child = |status, result| TimelineRow::Child {
            entry: 0,
            label: "Review changes".into(),
            run: Some("first".into()),
            session: Some("review".into()),
            status: Some(status),
            result,
        };
        let replay = move || {
            open.apply(ClientEvent::TimelineReplaced {
                machine: "desk".into(),
                session: "work".into(),
                resume: Resume::Reset,
                timeline: SessionTimeline {
                    rows: vec![child(ToolState::Running, None)],
                    turns: vec![],
                    inputs: vec![],
                    earlier: None,
                    bot_chat: None,
                    state: TurnState::Running {
                        turn: RunningTurn {
                            key: None,
                            index: None,
                            since: SystemTime::now(),
                            delay: Some(TurnDelay::Queued),
                        },
                    },
                    composing: Composing {
                        queued: None,
                        waiting: vec![],
                        handing_off: false,
                        writer: SessionWriter::Person,
                        agent: None,
                        model: None,
                        reasoning: None,
                        context: None,
                    },
                },
            })
        };
        replay();
        let handoff = TimelineRow::Handoff(HandoffRow {
            entry: 1,
            from: None,
            to: HandoffModel {
                name: "Large".into(),
                logo: None,
            },
            stage: HandoffStage::Done {
                before: 800,
                after: 100,
                mode: None,
            },
        });
        let reviewed = move || {
            child(
                ToolState::Done,
                Some("No clipping\nAt phone width\n\nLast paragraph".into()),
            )
        };
        view()
            .flex_1()
            .child(super::super::transcript(open, element_ref()))
            .child(
                button()
                    .test_id("reviewed")
                    .on_press(move || {
                        open.apply(ClientEvent::TimelineChanged {
                            machine: "desk".into(),
                            session: "work".into(),
                            change: TimelineChange {
                                rows_from: 0,
                                rows: vec![
                                    reviewed(),
                                    TimelineRow::Child {
                                        entry: 1,
                                        label: "Test build".into(),
                                        run: Some("second".into()),
                                        session: Some("build".into()),
                                        status: Some(ToolState::Running),
                                        result: None,
                                    },
                                ],
                                truncated_entry: None,
                                turns_from: 0,
                                turns: vec![],
                                bot_chat: None,
                            },
                        });
                    })
                    .child(text("Reviewed")),
            )
            .child(
                button()
                    .test_id("finish")
                    .on_press(move || {
                        open.apply(ClientEvent::TimelineChanged {
                            machine: "desk".into(),
                            session: "work".into(),
                            change: TimelineChange {
                                rows_from: 0,
                                rows: vec![
                                    reviewed(),
                                    TimelineRow::Child {
                                        entry: 1,
                                        label: "Test build".into(),
                                        status: Some(ToolState::Failed),
                                        result: Some("Failed the build\n\nDifferent report".into()),
                                        run: Some("second".into()),
                                        session: None,
                                    },
                                    TimelineRow::Wake {
                                        entry: 2,
                                        returned: 2,
                                        runs: vec!["second".into(), "first".into()],
                                        explained: false,
                                    },
                                ],
                                truncated_entry: None,
                                turns_from: 0,
                                turns: vec![],
                                bot_chat: None,
                            },
                        });
                        open.apply(ClientEvent::TurnChanged {
                            machine: "desk".into(),
                            session: "work".into(),
                            state: TurnState::Idle,
                        });
                    })
                    .child(text("Finish")),
            )
            .child(
                button()
                    .test_id("reset")
                    .on_press(replay)
                    .child(text("Replay")),
            )
            .child(
                button()
                    .test_id("chat")
                    .on_press(move || {
                        open.apply(ClientEvent::TimelineChanged {
                            machine: "desk".into(),
                            session: "work".into(),
                            change: TimelineChange {
                                rows_from: 0,
                                rows: vec![
                                    child(ToolState::Done, Some("Private notes".into())),
                                    handoff.clone(),
                                ],
                                truncated_entry: None,
                                turns_from: 0,
                                turns: vec![],
                                bot_chat: Some(BotChat {
                                    header: None,
                                    activity: None,
                                    rows: vec![BotChatRow::Detail {
                                        row: handoff.clone(),
                                    }],
                                }),
                            },
                        });
                    })
                    .child(text("Chat")),
            )
            .child(
                button()
                    .test_id("details")
                    .on_press(move || open.details.set(true))
                    .child(text("Details")),
            )
    }

    #[derive(Clone, PartialEq, Props)]
    struct Desk {
        address: String,
        token: String,
    }

    #[component]
    fn Waiting(desk: Desk) -> impl IntoElement {
        let live = crate::live::Live::start(vec![(
            crate::machines::SavedMachine {
                id: "desk".into(),
                label: "Desk".into(),
                address: desk.address,
            },
            crate::machines::Token::Kept(desk.token),
        )]);
        provide_context(live);
        let open = Open::new(live.client, "desk".into(), "work".into());
        view().flex_1().child(fixture(open)).child(dynamic(move || {
            live.sessions
                .with(|_| live.client.get().agent_questions("desk", "other"))
                .map(|_| text("Other waiting"))
        }))
    }

    fn connected() -> (rho_mobile_core::FakeMachine, Headless) {
        let desk = rho_mobile_core::FakeMachine::start();
        desk.save_session("work", "Parent");
        desk.start_session("work", "review", "Review snapshots", "worker");
        desk.ask("work", "Another question");
        desk.save_session("other", "Unrelated");
        let machine = desk.machine("desk".into());
        let app = Headless::start(EngineConfig::new(Root::new::<Waiting>(move || Desk {
            address: machine.address.clone(),
            token: machine.token.clone(),
        })))
        .unwrap();
        (desk, app)
    }

    /// Neither an unrelated list change nor a sibling finishing should fold the report.
    #[test]
    fn an_open_report_survives_list_and_sibling_updates() -> Result<(), String> {
        let (desk, mut app) = connected();
        app.wait_for("text:Working")?;
        app.press("id:reviewed")?;
        app.wait_for("text:Test build")?;
        app.press("text:Review changes")?;
        app.wait_for("text:Last paragraph")?;
        desk.ask("other", "Unrelated question");
        app.wait_for("text:Other waiting")?;
        assert!(app.screen().matches("text:Last paragraph")?);
        app.press("id:finish")?;
        app.wait_for("text:Failed")?;
        assert!(app.screen().matches("text:Last paragraph")?);
        assert!(!app.screen().matches("text:Different report")?);
        Ok(())
    }

    /// The parent transcript never changes as another client answers the child.
    #[test]
    fn only_the_named_child_shows_its_question_until_answered() -> Result<(), String> {
        let (desk, mut app) = connected();
        app.wait_for("text:Working")?;
        desk.ask("review", "Keep the updated screenshots?");
        app.wait_for("text:Keep the updated screenshots?")?;
        assert!(app.screen().matches("text:Needs you")?);
        assert!(!app.screen().matches("text:Another question")?);
        desk.decline_elsewhere("review");
        app.wait_for("text:Working")?;
        assert!(!app.screen().matches("text:Keep the updated screenshots?")?);
        assert_eq!(desk.followers("review"), 0);
        Ok(())
    }

    /// The ring still mounts without an animation when Reduce Motion is set.
    #[test]
    fn working_spins_unless_motion_is_reduced() -> Result<(), String> {
        use std::sync::atomic::{AtomicBool, Ordering};
        for reduced in [false, true] {
            let mut config = EngineConfig::new(Root::of::<Events>());
            config.environment.reduce_motion = reduced;
            let mut app = Headless::start(config).unwrap();
            app.wait_for("text:Queued")?;
            app.press("id:finish")?;
            app.wait_for("text:Done")?;
            let spins = Arc::new(AtomicBool::new(false));
            let seen = spins.clone();
            app.observe(move |_, batch| {
                if batch.items.iter().any(|item|matches!(item, nsh_core::MountItem::ViewStyle {style,..} if style.animation.is_some())) {seen.store(true,Ordering::Relaxed);}
            });
            app.press("id:reset")?;
            app.wait_for("text:Queued")?;
            assert_eq!(spins.load(Ordering::Relaxed), !reduced);
        }
        Ok(())
    }

    /// A bot shares its handoff marker and child label, not the returned report.
    #[test]
    fn a_bot_keeps_reports_private_even_in_details() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Events>())).unwrap();
        app.wait_for("text:Queued")?;
        app.press("id:chat")?;
        app.wait_for("text:Handed off to Large")?;
        app.wait_for("text:800 → 100 tokens")?;
        assert!(!app.screen().matches("id:handoff-summary")?);
        app.press("id:details")?;
        app.wait_for("text:Review changes")?;
        assert!(!app.screen().matches("text:Private notes")?);
        Ok(())
    }

    /// Both the preview and the return must let the reader reach the end.
    #[test]
    fn the_card_and_return_open_the_full_report() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Events>())).unwrap();
        app.wait_for("text:Queued")?;
        app.press("id:finish")?;
        app.wait_for("text:Review changes")?;
        app.press("text:Review changes")?;
        app.wait_for("text:Last paragraph")?;
        app.press("text:Review changes")?;
        assert!(!app.screen().matches("text:Last paragraph")?);
        app.press("text:↳ Review changes returned")?;
        app.wait_for("text:Last paragraph")?;
        app.press("text:↳ Review changes returned")?;
        app.press("text:↳ Test build returned")?;
        app.wait_for("text:Different report")?;
        assert!(!app.screen().matches("text:Last paragraph")?);
        Ok(())
    }

    #[component]
    fn ChildVisit() -> impl IntoElement {
        let open = Open::new(
            signal_with(Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "work".into(),
        );
        let visited = signal(None::<String>);
        provide_context(crate::transcript::OpenChild::new(move |id, _| {
            visited.set(Some(id));
        }));
        view().flex_1().child(fixture(open)).child(text(move || {
            visited
                .get()
                .map(|id| format!("Opened {id}"))
                .unwrap_or_default()
        }))
    }

    /// A resultless child card opens that session on the children stack.
    #[test]
    fn a_resultless_child_card_opens_its_session() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<ChildVisit>())).unwrap();
        app.wait_for("text:Working")?;
        app.press("id:child-card")?;
        app.wait_for("text:Opened review")?;
        app.press("id:details")?;
        app.wait_for("id:child-row")?;
        app.press("id:child-row")?;
        app.wait_for("text:Opened review")?;
        Ok(())
    }

    /// Finishing updates the mounted card and clears the live line. A replay
    /// can reuse that same entry without inheriting the old result.
    #[test]
    fn a_returned_agent_updates_in_place_until_replay() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Events>())).unwrap();
        app.wait_for("text:Queued")?;
        app.press("id:finish")?;
        app.wait_for("text:No clipping\nAt phone width")?;
        assert!(!app.screen().matches("text:Queued")?);
        app.press("id:reset")?;
        app.wait_for("text:Working")?;
        assert!(!app.screen().matches("text:No clipping\nAt phone width")?);
        Ok(())
    }
}
