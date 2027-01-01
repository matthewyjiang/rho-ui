//! Agents opens from Home or the current conversation. List indices belong to one snapshot.
use crate::{
    design::{BODY, GROUP, Icon, PART, SIBLING, SMALL, icon, ink, quiet},
    live::Live,
    rows,
    session::Open,
};
use nsh_base::{SheetEvent, button, sheet, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{AgentItem, AgentPart, AgentsListing, InboxActivity, ListRow};

#[derive(Clone, Copy)]
pub(crate) struct Browser {
    target: Signal<Option<(String, String)>>,
    open: Stored<Box<dyn Fn(ListRow)>>,
    cancel_pending: Stored<Box<dyn Fn()>>,
}
impl Browser {
    pub fn new(open: impl Fn(ListRow) + 'static, cancel_pending: impl Fn() + 'static) -> Self {
        Self {
            target: signal(None),
            cancel_pending: stored(Box::new(cancel_pending) as Box<dyn Fn()>),
            open: stored(Box::new(open) as Box<dyn Fn(ListRow)>),
        }
    }
    fn present(self, key: (String, String)) {
        self.cancel_pending.with(|cancel| cancel());
        self.target.set(Some(key));
    }
    pub fn dismiss(self) {
        self.target.set(None);
    }
    fn visit(self, row: ListRow) {
        self.dismiss();
        self.open.with(|open| open(row));
    }
}

fn tree() -> impl IntoElement {
    image(asset!("rows/agents.svg"))
        .size(px(19.))
        .tint_color(|| theme().primary)
}

/// What a row says of its agents: how they are, and the only one that asks.
pub fn activity(
    live: Live,
    row: &ListRow,
    activity: Option<InboxActivity>,
) -> Option<(InboxActivity, Option<ListRow>)> {
    let (mut a, request) = if let Some(a) = activity {
        let request = a
            .only_request
            .and_then(|i| live.sessions.with(|s| s.rows.get(i as usize).cloned()));
        (a, request)
    } else {
        // Project results include leads omitted from a folded section.
        let listing = live.client.get().agents(&row.machine, &row.id)?;
        let waiting = listing
            .parts
            .iter()
            .find(|part| part.part == AgentPart::NeedsYou)?;
        let requests = waiting
            .lines
            .iter()
            .filter_map(|line| match line.item {
                AgentItem::Ask { row, .. } | AgentItem::Agent { row, .. } => Some(row),
                _ => None,
            })
            .collect::<std::collections::HashSet<_>>();
        let request = requests
            .iter()
            .next()
            .filter(|_| requests.len() == 1)
            .map(|&i| listing.rows[i as usize].clone());
        (
            InboxActivity {
                waiting: requests.len() as u32,
                ..InboxActivity::default()
            },
            request,
        )
    };
    // An index into the list that was read, which moves as others do.
    a.only_request = None;
    Some((a, request.filter(|row| !row.heard_only)))
}

pub fn badge(
    row: &ListRow,
    (a, request): (InboxActivity, Option<ListRow>),
    now: Signal<std::time::SystemTime>,
) -> nsh_base::ButtonElement {
    let browser = use_context::<Browser>().unwrap();
    let key = (row.machine.clone(), row.id.clone());
    let (label, word) = if a.waiting == 1 {
        ("1 needs you".into(), Some("Needs you"))
    } else if a.waiting > 1 {
        (format!("{} need you", a.waiting), Some("Needs you"))
    } else if a.lost > 0 {
        (format!("{} lost", a.lost), Some("Lost"))
    } else if a.failing > 0 {
        (format!("{} failing", a.failing), Some("Failing"))
    } else if a.working > 0 {
        (format!("{} working", a.working), Some("Working"))
    } else {
        let summary = if a.total > 0 {
            format!("{}/{} merged", a.merged, a.total)
        } else {
            "Agents".into()
        };
        (summary, None)
    };
    let mut badge = button()
        .min_h(px(44.))
        .min_w(px(44.))
        .pr_4()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(PART)
        .on_press(move || {
            dismiss_keyboard();
            if let Some(row) = &request {
                browser.visit(row.clone())
            } else {
                browser.present(key.clone())
            }
        })
        .child(
            image(asset!("rows/agents.svg"))
                .size(SMALL * font_scale())
                .tint_color(quiet),
        );
    if let Some(word) = word {
        badge = badge.accessibility_label(label).child(
            text(word)
                .text_size(SMALL)
                .line_height(px(20.))
                .text_color(if a.waiting > 0 {
                    rows::WARNING
                } else {
                    quiet()
                }),
        );
    } else {
        let status = rows::visible_mark(row.status.as_ref()).map(|mark| mark.word.clone());
        let updated = row.updated;
        let says = status.is_some() || updated.is_some();
        badge = badge
            .accessibility_label(move || {
                let state = status
                    .clone()
                    .or_else(|| Some(rows::age(updated?, now.get())));
                Some(SharedString::from(match state {
                    Some(state) => format!("{label}, {state}"),
                    None => label.clone(),
                }))
            })
            .children(says.then(|| {
                rows::state(
                    row.status.as_ref(),
                    row.updated,
                    now,
                    rows::StatusPlace::Agents,
                )
            }));
    }
    badge
}

fn header_activity(agents: &AgentsListing) -> (usize, usize) {
    let mut seen = std::collections::HashSet::new();
    let mut waiting = 0;
    // Needs you comes first, so an asking workstream won't also count as working.
    for part in &agents.parts {
        if part.part == AgentPart::Finished {
            continue;
        }
        for line in &part.lines {
            let row = match line.item {
                AgentItem::Ask { row, .. }
                | AgentItem::Stream { row, .. }
                | AgentItem::Agent { row, .. } => row,
                AgentItem::Worker { .. } => continue,
            };
            if seen.insert(row) && part.part == AgentPart::NeedsYou {
                waiting += 1;
            }
        }
    }
    (seen.len() - waiting, waiting)
}

fn header_icon(waiting: bool) -> impl IntoElement {
    view()
        .child(
            image(asset!("rows/agents.svg"))
                .size(px(19.))
                .tint_color(quiet),
        )
        .children(waiting.then(|| {
            view()
                .absolute()
                .right(px(-4.))
                .top(px(-4.))
                .size(px(12.))
                .rounded_full()
                .bg(|| theme().background)
                .items_center()
                .justify_center()
                .child(view().size(px(8.)).rounded_full().bg(rows::WARNING))
        }))
}

pub fn header(open: Open) -> impl IntoElement {
    let live = use_context::<Live>().unwrap();
    let browser = use_context::<Browser>().unwrap();
    view()
        .child(dynamic(move || {
            let mut slot = view();
            if live.open.get() != Some(open) {
                return slot;
            }
            live.sessions.with(|_| ());
            let (machine, id) = open.target.get();
            if let Some(agents) = live
                .client
                .get()
                .agents(&machine, &id)
                .filter(|l| l.count > 0)
            {
                let (working, waiting) = header_activity(&agents);
                let mut label = String::from("Agents");
                if working > 0 {
                    label.push_str(&format!(", {working} working"));
                }
                match waiting {
                    0 => {}
                    1 => label.push_str(", 1 needs you"),
                    n => label.push_str(&format!(", {n} need you")),
                }
                slot = slot.child(
                    button()
                        .accessibility_label(label)
                        .test_id("agents")
                        .min_w(px(48.))
                        .min_h(px(44.))
                        .justify_center()
                        .items_center()
                        .on_press(move || {
                            dismiss_keyboard();
                            browser.present(open.target.get());
                        })
                        .child(header_icon(waiting > 0)),
                );
            }
            slot
        }))
        .child(sheet_for(Some(open)))
}

pub fn sheet_for(parent: Option<Open>) -> impl IntoElement {
    let live = use_context::<Live>().unwrap();
    let browser = use_context::<Browser>().unwrap();
    let list = computed(move || {
        let (machine, id) = browser.target.get()?;
        if live.open.get() != parent {
            return None;
        }
        live.sessions.with(|_| ());
        live.client.get().agents(&machine, &id)
    });
    sheet()
        .open(move || Some(list.with(Option::is_some)))
        .close_on_swipe(true)
        .accessibility_label("Agents")
        .backdrop_style(|s| s.bg(crate::design::backdrop))
        .on_open_change(move |e: &SheetEvent| {
            if let SheetEvent::OpenChange(false, _) = e {
                browser.target.set(None)
            }
        })
        .child(when(
            move || list.with(Option::is_some),
            move || {
                let finished = signal(false);
                dynamic(move || {
                    list.get()
                        .map_or_else(view, |listing| panel(browser, listing, finished))
                })
            },
        ))
}

fn panel(browser: Browser, listing: AgentsListing, finished: Signal<bool>) -> View {
    let now = signal(std::time::SystemTime::now());
    let mut items = view();
    for part in listing.parts {
        if part.part == AgentPart::Finished {
            let expanded = finished.get();
            items = items.child(
                button()
                    .min_h(px(48.))
                    .flex_row()
                    .items_center()
                    .gap(PART)
                    .accessibility_label("Finished")
                    .expanded(Some(expanded))
                    .on_press(move || finished.set(!expanded))
                    .child(
                        text(format!("Finished · {}", part.count))
                            .text_color(quiet)
                            .text_size(SMALL),
                    )
                    .child(icon(
                        if expanded { Icon::Open } else { Icon::Folded },
                        14.,
                        quiet,
                    )),
            );
            if !expanded {
                continue;
            }
        } else {
            items = items.child(
                text(part.title)
                    .py(GROUP)
                    .text_size(SMALL)
                    .text_color(quiet),
            );
        }
        for line in part.lines {
            let (i, mark, question, worker) = match line.item {
                AgentItem::Ask { row, question, .. } => (row, None, Some(question), false),
                AgentItem::Worker { row, mark } => (row, Some(mark), None, true),
                AgentItem::Stream { row, mark, .. } => (row, Some(mark), None, false),
                AgentItem::Agent { row, .. } => (row, None, None, false),
            };
            let row = listing.rows[i as usize].clone();
            let mut entry = button()
                .flex_row()
                .min_h(px(48.))
                .items_center()
                .gap(SIBLING)
                .accessibility_label(question.clone().unwrap_or_else(|| row.plain_title.clone()))
                .disabled(row.heard_only);
            if let Some(question) = question {
                entry = entry
                    .child(
                        image(asset!("rows/info.svg"))
                            .size(px(16.))
                            .tint_color(rows::WARNING),
                    )
                    .child(
                        view()
                            .flex_1()
                            .py(SIBLING)
                            .gap(PART)
                            .child(text(question).text_size(BODY).text_color(ink))
                            .child(
                                text(row.plain_title.clone())
                                    .text_size(SMALL)
                                    .text_color(quiet),
                            ),
                    )
                    .child(icon(Icon::Folded, 16., quiet));
            } else {
                if worker {
                    entry = entry.pl(px(24.)).child(icon(Icon::Folded, 16., quiet));
                } else if mark.is_some() {
                    entry = entry.child(tree());
                }
                entry = entry
                    .child(
                        text(row.plain_title.clone())
                            .flex_1()
                            .text_size(BODY)
                            .text_color(ink)
                            .number_of_lines(2),
                    )
                    .child(rows::status(
                        mark.as_ref().or(row.status.as_ref()),
                        row.updated,
                        now,
                    ));
            }
            items = items.child(entry.on_press(move || browser.visit(row.clone())));
        }
    }
    crate::design::sheet_body()
        .bg(|| theme().background)
        .rounded_t(px(20.))
        .px_4()
        .pt(SIBLING)
        .pb(|| safe_area().bottom + GROUP)
        .max_h(|| window().height - safe_area().top - keyboard_height() - SIBLING)
        .child(
            view().items_center().child(
                view()
                    .w(px(40.))
                    .h(PART)
                    .rounded(px(2.))
                    .bg(|| theme().input),
            ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .min_h(px(52.))
                .child(
                    text(format!("Agents · {}", listing.count))
                        .flex_1()
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink),
                )
                .child(
                    button()
                        .accessibility_label("Done")
                        .min_h(px(44.))
                        .min_w(px(44.))
                        .justify_center()
                        .on_press(move || browser.target.set(None))
                        .child(text("Done").text_size(BODY).text_color(|| theme().primary)),
                ),
        )
        .child(scroll().min_h(px(0.)).flex_shrink_1().child(items))
}

#[cfg(test)]
mod tests {
    use crate::tests::phone;
    use rho_mobile_core::FakeMachine;

    /// A question takes precedence over the same workstream's active line.
    #[test]
    fn header_counts_each_session_once() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_lead("maps", "Ship offline maps");
        desk.start_session("maps", "tiles", "Tile cache", "orchestrator");
        desk.start_session("tiles", "fonts", "Map fonts", "pr-worker");
        desk.start_session("tiles", "roads", "Road names", "pr-worker");
        desk.ask("fonts", "Keep both fonts?");
        desk.start_session("maps", "routes", "Route export", "pr-worker");
        desk.ask("routes", "Export routes?");
        let mut app = phone(&desk, None);
        app.wait_for("label:Ship offline maps")?;
        app.press("label:Ship offline maps")?;
        app.wait_for("label:Agents, 1 working, 2 need you")
    }

    #[test]
    fn header_keeps_finished_agents_with_no_spoken_total() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_session("maps", "Ship offline maps");
        desk.start_session("maps", "tiles", "Tile cache", "pr-worker");
        let mut app = phone(&desk, None);
        app.wait_for("label:Ship offline maps")?;
        app.press("label:Ship offline maps")?;
        app.wait_for("id:agents")?;
        app.press("label:Agents")?;
        app.wait_for("label:Finished")?;
        app.press("label:Finished")?;
        app.wait_for("label:Tile cache")
    }

    /// A late bot response must not move Home's sheet onto the bot conversation.
    #[test]
    fn home_sheet_supersedes_a_slow_bot() -> Result<(), String> {
        use rho_mobile_core::Answers;
        let desk = FakeMachine::two_bots();
        desk.save_lead("maps", "Ship offline maps");
        for (id, title) in [("tiles", "Tile cache"), ("routes", "Route export")] {
            desk.start_session("maps", id, title, "pr-worker");
            desk.ask(id, title);
        }
        let mut app = phone(&desk, None);
        app.wait_for("label:2 need you")?;
        app.wait_for("text:Needs you")?;
        assert!(!app.screen().matches("text:2 need you")?);
        app.wait_for("label:Pine")?;
        desk.hold(Answers::BotCalls);
        app.press("label:Pine")?;
        crate::tests::wait_for_request(&mut app, &desk, Answers::BotCalls);
        app.press("label:2 need you")?;
        app.wait_for("label:Done")?;
        desk.release(Answers::BotCalls);
        desk.start_session("maps", "legend", "Map legend", "pr-worker");
        desk.ask("legend", "Use metric units?");
        app.wait_for("label:Use metric units?")?;
        app.press("label:Use metric units?")?;
        app.wait_for("id:request")?;
        app.press("label:Back")?;
        app.wait_for("label:Ship offline maps")
    }

    /// Filtering by project must keep the shortcut to the sole waiting child.
    #[test]
    fn project_request() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_session("maps", "Ship offline maps");
        desk.start_session("maps", "tiles", "Tile cache", "pr-worker");
        desk.ask("tiles", "Keep both tile sizes?");
        desk.ask("maps", "Use metric units?");
        let mut app = phone(&desk, None);
        app.wait_for("label:1 needs you")?;
        app.press("label:Search")?;
        app.wait_for("label:Filter")?;
        app.press("label:Filter")?;
        app.wait_for("label:maps")?;
        app.press("label:maps")?;
        app.wait_for("label:1 needs you")?;
        app.press("label:1 needs you")?;
        app.wait_for("text:Tile cache")?;
        app.wait_for("id:request")?;
        app.press("label:Back")?;
        app.wait_for("label:Ship offline maps")
    }

    // Back before the child replay completes should leave just the lead followed.
    #[test]
    fn back_while_attaching() -> Result<(), String> {
        use rho_mobile_core::Answers;
        let desk = FakeMachine::start();
        desk.save_lead("maps", "Ship offline maps");
        desk.start_session("maps", "tiles", "Tile cache", "pr-worker");
        let mut app = phone(&desk, None);
        app.wait_for("label:Ship offline maps")?;
        app.press("label:Ship offline maps")?;
        app.wait_for("id:composer")?;
        desk.hold(Answers::Attaches);
        app.press("id:agents")?;
        app.wait_for("label:Tile cache")?;
        app.press("label:Tile cache")?;
        app.wait_for("text:Tile cache")?;
        crate::tests::wait_for_request(&mut app, &desk, Answers::Attaches);
        app.press("label:Back")?;
        let returned = app.wait_for("id:agents");
        desk.release(Answers::Attaches);
        returned?;
        app.wait_for("id:composer")?;
        // Nobody follows the child before its late attach either.
        crate::tests::wait_for_machine(&mut app, "the late attach", || desk.attaches("tiles") == 1);
        crate::tests::wait_for_followers(&mut app, &desk, "tiles", 0);
        crate::tests::wait_for_followers(&mut app, &desk, "maps", 1);
        Ok(())
    }

    // Back from a workstream must return to its lead with the unsent message intact.
    #[test]
    fn return_to_lead() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_lead("maps", "Ship offline maps");
        desk.start_session("maps", "tiles", "Tile cache", "pr-worker");
        let mut app = phone(&desk, None);
        app.wait_for("label:Ship offline maps")?;
        app.press("label:Ship offline maps")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "Remember the map key")?;
        app.wait_for("id:settings-picker")?;
        app.press("id:settings-picker")?;
        app.wait_for("id:settings-done")?;
        app.press("id:settings-done")?;
        app.wait_for_gone("id:settings-done", std::time::Duration::from_secs(5))?;
        app.press("id:agents")?;
        app.wait_for("label:Done")?;
        if app.screen().matches("label:Finished")? {
            app.press("label:Finished")?;
        }
        app.wait_for("label:Tile cache")?;
        app.press("label:Tile cache")?;
        app.wait_for("text:Tile cache")?;
        app.wait_for("id:composer")?;
        assert_eq!(app.screen().input_text("id:composer")?, Some(""));
        app.press("label:Back")?;
        app.wait_for("id:agents")?;
        app.wait_for("id:composer")?;
        assert_eq!(
            app.screen().input_text("id:composer")?,
            Some("Remember the map key")
        );
        Ok(())
    }
}
