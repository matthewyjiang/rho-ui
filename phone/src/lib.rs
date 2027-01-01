//! rho's phone home and live sessions on Native Shell.

mod agents;
mod attachments;
mod bot_chat;
mod bot_editor;
mod bubble;
mod cards;
mod composer;
mod controls;
mod design;
mod draft;
mod images;
#[cfg(test)]
mod kept;
mod surfaces;

mod live;
mod machines;
#[cfg(any(test, target_os = "ios"))]
mod notifications;
mod pair;
mod palette;
mod portrait;
#[cfg(target_os = "ios")]
pub use palette::root as themed_root;
#[cfg(target_os = "ios")]
mod phone;
#[cfg(any(test, target_os = "ios"))]
mod registration;
mod rows;
mod saved;
mod search;
mod session;
mod settings;
mod terminal;
mod transcript;

use design::{BODY, GROUP, Icon, SIBLING, SMALL, icon, ink, quiet};
use nsh_base::{SheetEvent, button, sheet, theme};
use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;

/// The app's UI set (`nsh.json` `"rust"`).
#[native_module("app-nsh/native")]
fn native(registry: &mut Registry) {
    #[cfg(target_os = "ios")]
    notifications::install(registry);
    registry.register::<App>();
    registry.assets(assets!());
}

use nsh_base::{nav_page, nav_stack};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    New,
    Session(Signal<String>, Signal<session::Open>),
    Settings,
}

/// The phone home and its open session.
#[component]
pub fn App() -> impl IntoElement {
    attachments::upload::cleanup();
    transcript::video::sweep();
    startup(machines::load)
}

fn startup(load: impl Fn() -> Result<machines::Listing, ()> + Copy + 'static) -> impl IntoElement {
    palette::install();
    app_window().id("main").content(move || {
        let retry = signal(false);
        dynamic(move || {
            retry.get();
            untracked(|| match load() {
                Ok(saved) => application(saved).into_element(),
                Err(()) => {
                    pair::unreadable(move || retry.update(|value| *value = !*value)).into_element()
                }
            })
        })
    })
}

fn application(saved: machines::Listing) -> impl IntoElement {
    let live = live::Live::start(saved);
    portrait::install(live.sessions);
    provide_context(live);
    let owner = Owner::current();
    let sessions = stored(HashMap::new());
    saved::recover(live, move |pairing, machine, id, text| {
        sessions.with(|map: &mut HashMap<_, session::Open>| {
            if let Some(open) = map.get(&(pairing, machine.to_owned(), id.to_owned())) {
                open.confirmed_after_restart(text);
            }
        });
    });
    let page = signal(None);
    let themes = signal(false);
    let shell = signal(false);
    provide_context(TerminalPage(shell));
    let editors = bot_editor::Editors::new(live);
    provide_context(editors);
    let pair = pair::Pair::new();
    let query = signal(String::new());
    let filter = signal(None::<search::Filter>);
    let closing = signal(false);
    let children = signal(Vec::<(String, session::Open)>::new());
    let active = move || match page.get() {
        Some(Page::Session(_, root)) => {
            Some(children.with(|stack| stack.last().map_or(root.get(), |item| item.1)))
        }
        _ => None,
    };
    provide_context(ActiveConversation(computed(active)));
    // A late attach can create a subscription after detach. Order operations for
    // the same session without blocking Back on another session's network reply.
    let follows = stored(HashMap::<_, Spawned<()>>::new());
    let revision = stored(0_u64);
    let switch = move |from: Option<session::Open>, to: Option<session::Open>| {
        let client = live.client.get();
        live.open.set(None);
        let ticket = revision.with(|n| {
            *n += 1;
            *n
        });
        if let Some(old) = from {
            let key = old.target.get();
            let pairing = client.machine_pairing(&key.0);
            let leaving = to.is_none() && old.timeline.with_untracked(Option::is_some);
            if leaving {
                closing.set(true);
            }
            let attaching = follows.with(|tasks| tasks.remove(&key));
            let task = owner.run(|| {
                spawn(async move {
                    if let Some(attaching) = attaching {
                        attaching.await;
                    }
                    if old.client.get().machine_pairing(&old.target.get().0) == pairing {
                        old.close().await;
                        sessions.with(|map: &mut HashMap<_, session::Open>| {
                            map.values()
                                .for_each(|open| open.forget_unless_remembered());
                        });
                    }
                    if leaving {
                        closing.set(false);
                    }
                })
            });
            follows.with(|tasks| tasks.insert(key, task));
        }
        if let Some(next) = to {
            let key = next.target.get();
            client.on_screen(&key.0, &key.1);
            let closing = follows.with(|tasks| tasks.remove(&key));
            let task = owner.run(|| {
                spawn(async move {
                    if let Some(closing) = closing {
                        closing.await;
                    }
                    if revision.with(|n| *n == ticket) && active() == to {
                        live.open.set(to);
                        next.attach().await;
                    }
                })
            });
            follows.with(|tasks| tasks.insert(key, task));
        } else {
            client.off_screen();
        }
    };
    #[derive(PartialEq)]
    struct Visit {
        from: Option<session::Open>,
        machine: String,
        pairing: u64,
        id: String,
        title: String,
        bot: Option<rho_mobile_core::ListBotKind>,
        header: Option<rho_mobile_core::BotHeader>,
    }
    let pending = signal(None::<Rc<Visit>>);
    let visit = move |machine: String, id, title, bot, header| {
        dismiss_keyboard();
        pending.set(
            live.client
                .get_untracked()
                .machine_pairing(&machine)
                .map(|pairing| Visit {
                    from: untracked(active),
                    machine,
                    pairing,
                    id,
                    title,
                    bot,
                    header,
                })
                .map(Rc::new),
        );
    };
    // Close once, then open just the most recent destination, on its original pairing.
    effect(move || {
        if closing.get() {
            return;
        }
        let Some(request) = pending.get() else { return };
        owner.run(|| {
            spawn(async move {
                let client = live.client.get_untracked();
                // Equal consecutive taps coalesce, but A → B → A is a new attempt.
                let current = || {
                    pending
                        .get_untracked()
                        .is_some_and(|latest| Rc::ptr_eq(&latest, &request))
                };
                if !current() {
                    return;
                }
                let machine = &request.machine;
                let pairing = request.pairing;
                if client.machine_pairing(machine) != Some(pairing) {
                    pending.set(None);
                    return;
                }
                use rho_mobile_core::ListBotKind;
                let id = match request.bot.clone() {
                    Some(ListBotKind::Chat { id, .. }) => client.open_bot(machine, id).await,
                    Some(ListBotKind::Channel {
                        open_channel_id: Some(channel),
                        owner,
                    }) => client.open_bot_channel(machine, &channel, owner).await,
                    _ => Ok(request.id.clone()),
                };
                if !current() {
                    return;
                }
                pending.set(None);
                let Ok(id) = id else { return };
                if active() != request.from
                    || (request.from.is_none() && page.get().is_some())
                    || client.machine_pairing(machine) != Some(pairing)
                {
                    return;
                }
                let title = request.title.clone();
                let open = sessions.with(|map| {
                    *map.entry((pairing, machine.clone(), id.clone()))
                        .or_insert_with(|| {
                            session::Open::new(live.client, machine.clone(), id.clone())
                        })
                });
                if request.header.is_some() {
                    open.bot.set(request.header.clone());
                }
                if request.from.is_some() {
                    children.update(|stack| stack.push((title, open)));
                } else {
                    page.set(Some(Page::Session(signal(title), signal(open))));
                }
                switch(request.from, Some(open));
            });
        });
    });
    let open = move |row: rho_mobile_core::ListRow| {
        if !row.heard_only && page.get().is_none() {
            let header = bot_chat::listed_header(&row);
            visit(row.machine, row.id, row.title, row.bot, header);
        }
    };
    let browser = agents::Browser::new(
        move |row| {
            if !row.heard_only {
                let header = bot_chat::listed_header(&row);
                visit(row.machine, row.id, row.title, row.bot, header);
            }
        },
        move || pending.set(None),
    );
    provide_context(browser);
    let draft = draft::Draft::new(live);
    let new = move || {
        if page.get().is_none() {
            pending.set(None);
            draft.show(filter.get());
            page.set(Some(Page::New));
        }
    };
    let started = move |open: session::Open, title: String| {
        let (machine, id) = open.target.get();
        let client = live.client.get();
        if let Some(pairing) = client.machine_pairing(&machine) {
            sessions.with(|map| map.insert((pairing, machine.clone(), id.clone()), open));
        }
        dismiss_keyboard();
        client.on_screen(&machine, &id);
        page.set(Some(Page::Session(signal(title), signal(open))));
    };
    let settings = move || {
        dismiss_keyboard();
        pending.set(None);
        page.set(Some(Page::Settings));
    };
    let leave = move || {
        pending.set(None);
        browser.dismiss();
        if page.get() == Some(Page::New) {
            draft.leave();
        } else if let Some(open) = active() {
            switch(Some(open), None);
            children.set(Vec::new());
        }
        page.set(None);
    };
    let back = move || {
        if let Some(open) = active()
            && !children.with(Vec::is_empty)
        {
            pending.set(None);
            children.update(|stack| {
                stack.pop();
            });
            switch(Some(open), active());
        } else {
            leave();
        }
    };
    let removed = move |id: &str| {
        editors.removed(id);
        if let Some(open) = untracked(active)
            && open.target.with_untracked(|(machine, _)| machine == id)
        {
            shell.set(false);
            dismiss_keyboard();
            leave();
        }
        follows.with(|tasks| tasks.retain(|(machine, _), _| machine != id));
        sessions.with(|map| map.retain(|(_, machine, _), _| machine != id));
        if matches!(filter.get(),Some(search::Filter::Machine{id: ref selected,..}) if selected==id)
        {
            filter.set(None);
        }
    };
    #[cfg(any(test, target_os = "ios"))]
    notifications::listen(live, move |destination| {
        pair.dismiss();
        editors.close();
        pending.set(None);
        browser.dismiss();
        shell.set(false);
        themes.set(false);
        if let Some(open) = untracked(active) {
            surfaces::page::leave(open);
            if let Some(d) = &destination
                && let Some(pairing) = live.client.get_untracked().machine_pairing(&d.machine)
                && sessions.with(|map| {
                    map.get(&(pairing, d.machine.clone(), d.session.clone())) == Some(&open)
                })
            {
                return;
            }
        }
        dismiss_keyboard();
        leave();
        if let Some(d) = destination {
            visit(d.machine, d.session, d.title, None, None);
        } else {
            filter.set(None);
            query.set(String::new());
        }
    });
    let pages = nav_stack()
        .flex_1()
        .child(
            nav_page()
                .header_visible(false)
                .child(home(open, settings, new, pair, query, filter)),
        )
        .child(when(
            move || page.get().is_some(),
            move || {
                nav_page()
                    .header_visible(false)
                    .on_dismiss(back)
                    .child(dynamic(move || {
                        let current = page.get();
                        untracked(|| {
                            let body = view().flex_1().bg(move || theme().background);
                            let Some(current) = current else {
                                return body;
                            };
                            match current {
                                Page::New => {
                                    body.pb_keyboard().child(draft.screen(back, owner, started))
                                }
                                Page::Session(title, open) => {
                                    body.child(conversation(title.get(), open.get(), owner, back))
                                }
                                Page::Settings => body
                                    .child(header("Settings".into(), back, None))
                                    .child(pair.settings(live, move || themes.set(true))),
                            }
                        })
                    }))
            },
        ))
        .child(each(
            children,
            |(_, open)| open.target.get_untracked(),
            move |item, _| {
                let (title, open) = item.get_untracked();
                nav_page()
                    .header_visible(false)
                    .on_dismiss(move || {
                        if active() == Some(open) {
                            back()
                        }
                    })
                    .child(
                        view()
                            .flex_1()
                            .bg(|| theme().background)
                            .child(conversation(title, open, owner, back)),
                    )
            },
        ))
        .child(when(
            move || {
                live.open
                    .get()
                    .is_some_and(|open| open.surfaces.page.get().is_some())
            },
            move || {
                let open = live.open.get_untracked().unwrap();
                surfaces::page::screen(open)
            },
        ))
        .child(when(
            move || shell.get() && live.open.get().is_some(),
            move || {
                let open = live.open.get_untracked().unwrap();
                let (machine, session) = open.target.get_untracked();
                let client = live.client.get_untracked();
                let folder = client
                    .terminal_folder(&machine, &session)
                    .unwrap_or_default();
                let leave = move || shell.set(false);
                nav_page()
                    .header_visible(false)
                    .on_dismiss(leave)
                    .child(terminal::page(client, machine, session, folder, leave))
            },
        ))
        .child(when(
            move || themes.get(),
            move || {
                let leave = move || themes.set(false);
                nav_page().header_visible(false).on_dismiss(leave).child(
                    view()
                        .flex_1()
                        .bg(|| theme().background)
                        .child(header("Theme".into(), leave, None))
                        .child(palette::page()),
                )
            },
        ))
        .child(pair.machine.detail(live, pair, removed))
        .child(pair.machine.devices(live, removed))
        .child(editors.page())
        .child(pair.page(live, move || {
            query.set(String::new());
            filter.set(None);
            back();
        }));
    view().flex_1().child(pages).child(editors.notice())
}

fn home(
    open: impl Fn(rho_mobile_core::ListRow) + Copy + 'static,
    settings: impl Fn() + Copy + 'static,
    new: impl Fn() + Copy + 'static,
    pair: pair::Pair,
    query: Signal<String>,
    filter: Signal<Option<search::Filter>>,
) -> impl IntoElement {
    let controls_height = signal(Points::ZERO);
    let live = use_context::<live::Live>().unwrap();
    effect(move || live.client.get().search(&query.get()));
    effect(move || {
        live.client.get().filter(match filter.get() {
            Some(search::Filter::Machine { id, .. }) => Some(id),
            _ => None,
        })
    });
    view()
        .flex_1()
        .bg(|| theme().background)
        .pt(|| safe_area().top)
        .child(
            view()
                .flex_row()
                .items_center()
                .min_h(composer::header_height)
                .pl(|| safe_area().left + px(16.))
                .pr(|| safe_area().right + px(4.))
                .gap(SIBLING)
                .child(icon(Icon::Mark, 24., || theme().primary))
                .child(
                    text("Rho")
                        .flex_1()
                        .text_size(px(22.))
                        .line_height(px(28.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(ink),
                )
                .child(
                    button()
                        .accessibility_label("Settings")
                        .size(px(44.))
                        .items_center()
                        .justify_center()
                        .active(|s| s.opacity(0.65))
                        .on_press(settings)
                        .child(icon(Icon::Settings, 20., design::quiet)),
                ),
        )
        .child(rows::connections(live))
        .child(
            when(
                move || live.machines().with(Vec::is_empty),
                move || pair.empty(),
            )
            .otherwise(move || {
                view()
                    .flex_1()
                    .child(rows::rows(query, filter, open, controls_height))
                    .child(search::controls(query, filter, new, controls_height))
            }),
        )
}

#[derive(Clone, Copy)]
struct ActiveConversation(Memo<Option<session::Open>>);

#[derive(Clone, Copy)]
struct TerminalPage(Signal<bool>);

fn terminal_button(open: session::Open) -> impl IntoElement {
    let live = use_context::<live::Live>().unwrap();
    let TerminalPage(showing) = use_context::<TerminalPage>().unwrap();
    when(
        move || {
            live.machines().get();
            // The session says its folder once it is open.
            open.replay.get();
            let client = live.client.get();
            let (machine, id) = open.target.get();
            client.can_open_terminal(&machine, &id) || !client.terminals(&machine, &id).is_empty()
        },
        move || {
            button()
                .test_id("terminal")
                .accessibility_label("Terminal")
                .size(px(44.))
                .items_center()
                .justify_center()
                .on_press(move || {
                    dismiss_keyboard();
                    showing.set(true);
                })
                .child(icon(Icon::Execute, 20., quiet))
        },
    )
}

fn conversation(
    title: String,
    open: session::Open,
    owner: Owner,
    back: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    provide_context(composer::EditorHeight(signal(px(24.))));
    let writable = computed(move || open.writable());
    let list = element_ref();
    view()
        .flex_1()
        .pb_keyboard()
        .pt(|| safe_area().top)
        .child(header(title, back, Some(open)))
        .child(transcript::transcript(open, list))
        .child(cards::stack(
            open,
            page_notices(open).child(when(move || writable.get(), move || composer::extras(open))),
        ))
        .child(
            when(
                move || writable.get(),
                move || {
                    view()
                        .on_layout(move |bounds: &Bounds<Points>| {
                            open.message_box.set(bounds.size.height);
                        })
                        .child(composer::composer(open, list, owner))
                },
            )
            .otherwise(|| {
                view().h(move || {
                    if keyboard_height() > px(0.) {
                        px(0.)
                    } else {
                        safe_area().bottom
                    }
                })
            }),
        )
}

fn page_notices(open: session::Open) -> View {
    let queued = move || open.timeline.with(|t| t.as_ref()?.composing.queued.clone());
    view()
        .child(when(
            move || queued().is_some(),
            move || {
                view()
                    .flex_row()
                    .items_center()
                    .gap(SIBLING)
                    .mx_4()
                    .mt(SIBLING)
                    .px(GROUP)
                    .py(SIBLING)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(|| theme().border)
                    .bg(|| theme().secondary)
                    .child(
                        scroll()
                            .flex_1()
                            .min_w(px(0.))
                            .max_h(|| px(20.) * font_scale() * 4.)
                            .child(
                                text(move || {
                                    queued().unwrap_or_default().replace(['\r', '\n'], " ")
                                })
                                .text_size(SMALL)
                                .line_height(px(20.))
                                .text_color(ink),
                            ),
                    )
            },
        ))
        .child(when(
            move || !open.error.get().is_empty(),
            move || {
                view()
                    .test_id("session-error")
                    .flex_row()
                    .items_center()
                    .gap(SIBLING)
                    .px_4()
                    .py(SIBLING)
                    .child(icon(Icon::Failed, 16., || theme().destructive))
                    .child(
                        text(move || open.error.get())
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(SMALL)
                            .text_color(|| theme().destructive),
                    )
            },
        ))
}

fn header_row() -> View {
    view()
        .bg(design::chrome)
        .border_b_1()
        .border_color(|| theme().border)
        .flex_row()
        .items_center()
        .pt(|| safe_area().top)
        .pl(|| safe_area().left)
        .pr(|| safe_area().right + px(16.))
        .min_h(|| safe_area().top + px(56.))
}

fn header(
    title: String,
    back: impl Fn() + 'static,
    session: Option<session::Open>,
) -> impl IntoElement {
    let chat = session.is_some();
    let row = session
        .map_or_else(view, |open| open.menu.fade(view()))
        .flex_row()
        .items_center()
        .bg(|| theme().background)
        .pl(|| safe_area().left)
        .pr(|| safe_area().right + px(10.));
    let row = if let Some(open) = session {
        row.min_h(move || {
            if composer::compact(open) {
                px(44.)
            } else {
                composer::header_height()
            }
        })
        .style_when(move || composer::hide_header(open), |s| s.hidden())
    } else {
        row.flex_shrink_0()
            .pt(|| safe_area().top)
            .min_h(|| safe_area().top + composer::header_height())
    };
    row.child(
        button()
            .accessibility_label("Back")
            .size(px(44.))
            .mr(px(4.))
            .items_center()
            .justify_center()
            .active(|s| s.opacity(0.65))
            .on_press(back)
            .child(icon(Icon::Back, 22., ink)),
    )
    .child(if chat {
        bot_chat::heading(session, title).into_element()
    } else {
        text(title)
            .flex_1()
            .text_size(BODY)
            .line_height(px(20.))
            .text_color(ink)
            .font_weight(FontWeight::SEMIBOLD)
            .number_of_lines(1)
            .into_element()
    })
    .children(session.map(terminal_button))
    .children(session.map(agents::header))
    .children(session.map(bot_chat::details))
}
fn model(open: session::Open) -> impl IntoElement {
    let model = move || {
        if let Some(name) = open.settings.with(|settings| {
            let s = settings.as_ref()?;
            if let Some(next) = &s.switching {
                let when = if s.waiting { " after turn" } else { "…" };
                return Some(format!("{} → {}{when}", s.model.label, next.label));
            }
            Some(match s.reasoning {
                Some(level) => format!("{} · {}", s.model.label, level.label()),
                None => s.model.label.clone(),
            })
        }) {
            return name;
        }
        open.timeline.with(|t| {
            let Some(t) = t else { return String::new() };
            [
                t.composing.model.as_deref(),
                t.composing.reasoning.as_deref(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
        })
    };
    let waiting = move || {
        open.settings
            .with(|s| s.as_ref().is_some_and(|s| s.waiting))
    };
    view()
        .flex_row()
        .items_center()
        .child(
            text(model)
                .text_size(px(13.))
                .line_height(px(16.))
                .flex_1()
                .text_color(move || if waiting() { theme().primary } else { quiet() })
                .number_of_lines(1),
        )
        .child(when(waiting, move || {
            button()
                .min_w(px(48.))
                .min_h(px(44.))
                .items_center()
                .justify_center()
                .accessibility_label("Cancel switch")
                .on_press(move || {
                    open.choose(rho_mobile_core::Setting::CancelSwitch);
                })
                .child(icon(Icon::Failed, 18., || theme().primary))
        }))
}

fn panel(
    showing: Signal<bool>,
    title: impl Into<String>,
    content: impl IntoElement,
) -> impl IntoElement {
    let title = title.into();
    sheet()
        .open(move || Some(showing.get()))
        .close_on_swipe(true)
        .accessibility_label(title.clone())
        .backdrop_style(|s| s.bg(design::backdrop))
        .on_open_change(move |e: &SheetEvent| {
            if let SheetEvent::OpenChange(next, _) = e {
                showing.set(*next);
            }
        })
        .child(
            design::sheet_body()
                .rounded_t(px(20.0))
                .bg(move || theme().card)
                .px_4()
                .pt(SIBLING)
                .pb(move || safe_area().bottom + SIBLING)
                .child(
                    view().items_center().child(
                        view()
                            .w(px(48.0))
                            .h(px(4.0))
                            .rounded(px(2.0))
                            .bg(move || theme().input),
                    ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(
                            text(title)
                                .text_size(BODY)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ink)
                                .flex_1(),
                        )
                        .child(
                            button()
                                .test_id("done")
                                .min_w(px(48.0))
                                .min_h(px(48.0))
                                .justify_center()
                                .on_press(move || showing.set(false))
                                .child(
                                    text("Done")
                                        .text_size(BODY)
                                        .text_color(move || theme().primary),
                                ),
                        ),
                )
                .child(content),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::FakeMachine;
    use std::time::Duration;

    #[test]
    fn a_reply_picture_reads_the_session_folder_and_opens_in_the_viewer() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_pictures_session("atlas", "Chart routes");
        desk.deliver("atlas", "![Route](plot.png)");
        let mut app = phone(&desk, None);
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:markdown-picture")?;
        app.press("label:Route")?;
        app.wait_for("label:Close")
    }

    #[test]
    fn header_keeps_back_inside_the_safe_area() -> Result<(), String> {
        #[component]
        fn PageHeader() -> impl IntoElement {
            app_window().content(|| header("Settings".into(), || {}, None))
        }
        let mut config = EngineConfig::new(Root::of::<PageHeader>());
        config.environment.safe_area.top = px(59.);
        config.environment.safe_area.left = px(44.);
        let mut app = Headless::start(config).unwrap();
        app.wait_for("label:Back")?;
        let back = app.screen().layout("label:Back")?.unwrap().bounds;
        assert!(back.top() >= px(59.) && back.left() >= px(44.));
        Ok(())
    }

    #[derive(Clone, PartialEq, Props)]
    struct TestProps {
        address: String,
        token: String,
        other: Option<String>,
    }

    #[component]
    fn TestApp(props: TestProps) -> impl IntoElement {
        let props = stored(props);
        startup(move || {
            let props = props.with(|props| props.clone());
            let saved = [("Desk", Some(props.address)), ("Laptop", props.other)]
                .into_iter()
                .filter_map(|(name, addr)| {
                    Some((
                        machines::SavedMachine {
                            id: name.into(),
                            address: addr?,
                            label: name.into(),
                        },
                        machines::Token::Kept(props.token.clone()),
                    ))
                })
                .collect();
            Ok(saved)
        })
    }
    pub(super) fn phone(machine: &FakeMachine, second: Option<&FakeMachine>) -> Headless {
        Headless::start(phone_config(machine, second)).unwrap()
    }
    pub(super) fn phone_config(
        machine: &FakeMachine,
        second: Option<&FakeMachine>,
    ) -> EngineConfig {
        let first = machine.machine("Desk".into());
        let other = second.map(|m| m.machine("Laptop".into()).address);
        EngineConfig::new(Root::new::<TestApp>(move || TestProps {
            address: first.address.clone(),
            token: first.token.clone(),
            other: other.clone(),
        }))
    }
    #[test]
    fn a_quoted_photo_is_cleared_only_after_its_receipt() -> Result<(), String> {
        let desk = FakeMachine::picture_chat();
        desk.hold_prompts();
        desk.post("atlas", "Clouds today");
        let mut app = phone(&desk, None);
        app.wait_for("label:Atlas")?;
        app.press("label:Atlas")?;
        app.wait_for("text:Clouds today")?;
        app.long_press("text:Clouds today")?;
        app.wait_for("text:Reply")?;
        app.press("text:Reply")?;
        app.wait_for("label:Cancel reply")?;
        app.type_text("id:composer", "Check this map")?;
        let mut paste = PasteEvent::default();
        paste.files.push(PastedFile::new(
            "map.png",
            "image/png",
            include_bytes!("../crates/rho-mobile-core/src/testing/plot.png").to_vec(),
        ));
        app.paste("id:composer", &paste)?;
        app.wait_for("label:Remove attachment 1")?;
        app.press("id:send")?;
        app.wait_until("photo reached Rho", Duration::from_secs(5), |_| {
            desk.prompt_waiting()
        })?;
        assert!(
            app.screen()
                .accessibility(Some("label:Cancel reply"))?
                .unwrap()
                .disabled
        );
        desk.release(rho_mobile_core::Answers::Prompts);
        app.wait_for("label:Atlas Clouds today")?;
        app.wait_until("photo and caption cleared", Duration::from_secs(5), |s| {
            s.matches("label:Remove attachment 1") == Ok(false)
                && s.input_text("id:composer") == Ok(Some(""))
        })?;
        assert_eq!(desk.prompts("atlas"), 1);
        Ok(())
    }

    #[test]
    fn an_approval_and_reply_share_the_space_above_send() -> Result<(), String> {
        let desk = FakeMachine::picture_chat();
        desk.post("atlas", "Clouds today");
        let mut app = phone(&desk, None);
        app.wait_for("label:Atlas")?;
        app.press("label:Atlas")?;
        app.wait_for("text:Clouds today")?;
        app.long_press("text:Clouds today")?;
        app.wait_for("text:Reply")?;
        app.press("text:Reply")?;
        app.wait_for("label:Cancel reply")?;
        let mut paste = PasteEvent::default();
        paste.files.push(PastedFile::new(
            "map.png",
            "image/png",
            include_bytes!("../crates/rho-mobile-core/src/testing/plot.png").to_vec(),
        ));
        paste
            .files
            .push(PastedFile::new("broken.png", "image/png", vec![0]));
        app.paste("id:composer", &paste)?;
        app.wait_for("label:Remove attachment 1")?;
        app.wait_for("text:broken.png")?;
        desk.ask_approval("atlas");
        app.wait_for("id:request")?;
        app.type_text("id:answer-field", "Later")?;
        app.set_viewport(size(px(844.), px(390.)))?;
        app.set_environment("landscape keyboard", |e| {
            e.safe_area.left = px(59.);
            e.safe_area.right = px(59.);
            e.safe_area.bottom = px(21.);
            e.keyboard_height = px(216.);
            e.font_scale = 53. / 17.;
        })?;
        let area = "id:conversation-controls";
        let bounds =
            |app: &Headless, name: &str| app.screen().layout(name).unwrap().unwrap().bounds;
        let visible = |app: &Headless, name: &str| {
            let target = bounds(app, name);
            let viewport = bounds(app, area);
            assert!(
                target.top() >= viewport.top() && target.bottom() <= viewport.bottom(),
                "{name}: {target:?} in {viewport:?}"
            );
            assert!(viewport.bottom() <= bounds(app, "id:composer").top());
            assert!(bounds(app, "id:send").bottom() <= px(390. - 216.));
        };
        visible(&app, "id:answer-field");
        visible(&app, "label:Deny");
        for target in ["label:Cancel reply", "label:Remove attachment 1"] {
            let (control, viewport) = (bounds(&app, target), bounds(&app, area));
            if control.top() < viewport.top() || control.bottom() > viewport.bottom() {
                app.scroll(area, control.top() - viewport.top())?;
            }
            visible(&app, target);
            app.press(target)?;
            assert!(!app.screen().matches(target)?);
        }
        assert_eq!(app.screen().input_text("id:answer-field")?, Some("Later"));
        Ok(())
    }

    #[test]
    fn send_stays_above_the_landscape_keyboard() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_session("trails", "Plot a route");
        let mut app = phone(&desk, None);
        app.wait_for("label:Plot a route")?;
        app.press("label:Plot a route")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "Start")?;
        // Pixel 5 with Gboard, 440 dpi, cutout on the left.
        let point = |pixels: f32| px(pixels / 2.75);
        app.set_viewport(size(point(2340.), point(1080.)))?;
        app.set_environment("landscape", |env| {
            env.safe_area.left = point(136.);
            env.safe_area.top = point(66.);
            env.safe_area.bottom = point(66.);
            env.keyboard_height = point(683.);
        })?;
        for draft in [" here", "one\ntwo\nthree\nfour\nfive\nsix"] {
            app.type_text("id:composer", draft)?;
            let send = app.screen().layout("id:send")?.unwrap().bounds;
            let editor = app.screen().layout("id:composer")?.unwrap().bounds;
            assert!(send.bottom() <= point(397.), "{send:?}");
            assert!(
                editor.right() <= send.left() && editor.bottom() <= point(397.),
                "{editor:?}"
            );
            app.set_environment("dismiss", |env| env.keyboard_height = px(0.))?;
            app.wait_for("label:Back")?;
            app.set_environment("reopen", |env| env.keyboard_height = point(683.))?;
        }
        app.press("id:send")?;
        app.wait_for("label:Allow once")?;
        assert_eq!(desk.prompts("trails"), 1);
        Ok(())
    }

    #[test]
    fn unreadable_roster_names_its_machine_and_still_allows_sending() -> Result<(), String> {
        let desk = FakeMachine::unreadable_bots();
        desk.save_session("atlas", "Chart routes");
        let mut app = phone(&desk, None);
        app.wait_for("text:Can't read bots on Desk.")?;
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "flaky")?;
        app.press("id:send")?;
        app.wait_for("label:Stop")?;
        assert_eq!(desk.prompts("atlas"), 1);
        Ok(())
    }

    /// A channel has no composer, so the last message must sit above the home
    /// indicator instead of under it.
    #[test]
    fn a_read_only_channel_clears_the_bottom_safe_area() -> Result<(), String> {
        let desk = FakeMachine::two_bots();
        desk.save_session("garden", "Garden");
        desk.post("garden", "The gate is open.");
        let mut app = phone(&desk, None);
        app.set_viewport(size(px(393.), px(852.)))?;
        app.set_environment("safe-area", |e| {
            e.safe_area.top = px(59.);
            e.safe_area.bottom = px(34.);
        })?;
        app.wait_for("label:Pine")?;
        app.press("label:Search")?;
        app.type_text("id:search-input", "garden")?;
        app.wait_for("label:/[Gg]arden/")?;
        app.press("label:/[Gg]arden/")?;
        app.wait_for("id:chat-details")?;
        app.wait_for("text:The gate is open.")?;
        assert!(!app.screen().matches("id:composer")?);
        let transcript = app.screen().layout("id:transcript")?.unwrap().bounds;
        assert!(
            transcript.bottom() <= px(852. - 34.),
            "read-only transcript intrudes into bottom safe area: {transcript:?}"
        );
        Ok(())
    }

    /// Search, Filter and Cancel stay on screen when Dynamic Type is large.
    #[test]
    fn search_controls_fit_the_viewport_at_standard_and_large_type() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_session("atlas", "Chart routes");
        let mut app = phone(&desk, None);
        app.set_viewport(size(px(393.), px(852.)))?;
        app.wait_for("label:Search")?;
        app.press("label:Search")?;
        app.wait_for("id:search-input")?;
        let cancel = app.screen().layout("label:Cancel")?.unwrap().bounds;
        let filter = app.screen().layout("label:Filter")?.unwrap().bounds;
        assert!(cancel.right() <= px(393.), "Cancel overflows: {cancel:?}");
        assert!(
            filter.right() <= cancel.left(),
            "Filter overlaps Cancel: {filter:?} {cancel:?}"
        );

        app.set_environment("xxl", |e| e.font_scale = 2.5)?;
        app.wait_for("id:search-input")?;
        let input = app.screen().layout("id:search-input")?.unwrap().bounds;
        let filter = app.screen().layout("label:Filter")?.unwrap().bounds;
        let cancel = app.screen().layout("label:Cancel")?.unwrap().bounds;
        assert!(
            filter.top() >= input.bottom(),
            "Filter ({filter:?}) should stack below Search ({input:?}) at XXL"
        );
        assert!(
            cancel.right() <= px(393.),
            "Cancel overflows viewport at XXL: {cancel:?}"
        );
        assert!(
            filter.size.height > px(48.),
            "Filter should grow with Dynamic Type: {filter:?}"
        );
        Ok(())
    }

    /// The last session row can scroll fully above Search, including the stacked bar.
    #[test]
    fn home_rows_scroll_above_search_at_large_type() -> Result<(), String> {
        let desk = FakeMachine::start();
        for (id, title) in [
            ("atlas", "Chart routes"),
            ("first", "first"),
            ("garden", "Garden"),
            ("harbor", "Harbor"),
            ("meadow", "Meadow"),
        ] {
            desk.save_session(id, title);
        }
        let mut app = phone(&desk, None);
        app.set_viewport(size(px(393.), px(852.)))?;
        app.set_environment("xxl", |e| {
            e.safe_area.top = px(59.);
            e.safe_area.bottom = px(34.);
            e.font_scale = 47. / 17.;
        })?;
        app.wait_for("id:home-list")?;
        app.wait_for("label:Meadow")?;
        let clear = |app: &mut Headless, cover: &str, row: &str| -> Result<(), String> {
            if let Err(err) = app.scroll("id:home-list", px(10000.))
                && !err.contains("cannot scroll")
            {
                return Err(err);
            }
            let cover = app.screen().layout(cover)?.unwrap().bounds;
            let row = app.screen().layout(row)?.unwrap().bounds;
            assert!(row.bottom() <= cover.top(), "{row:?} stays under {cover:?}");
            Ok(())
        };
        clear(&mut app, "label:Search", "label:Chart routes")?;
        app.press("label:Search")?;
        app.wait_for("id:search-input")?;
        clear(&mut app, "id:search-input", "label:Chart routes")
    }

    #[test]
    #[cfg(unix)]
    fn terminal_switches_shells_and_ctrl_only_changes_one_key() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_pictures_session("atlas", "Chart routes");
        let mut app = phone(&desk, None);
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:terminal")?;
        app.press("id:terminal")?;
        app.wait_for("id:terminal-grid")?;
        app.press("id:terminals")?;
        app.wait_for("id:new-terminal")?;
        app.press("id:new-terminal")?;
        app.wait_for("text:Terminal 2")?;
        app.press("id:terminal-grid")?;
        app.wait_for("id:terminal-keys")?;
        // Ctrl-U must erase the comment marker or the shell ignores `exit`.
        app.press_char("#")?;
        app.press("label:Ctrl")?;
        app.press_char("u")?;
        for c in ["e", "x", "i", "t"] {
            app.press_char(c)?;
        }
        app.press_key("Enter")?;
        app.wait_for("id:shell-ended")?;
        app.press("id:terminals")?;
        app.wait_for("id:terminal-1")?;
        app.press("id:terminal-1")?;
        app.wait_for_gone("id:shell-ended", Duration::from_secs(5))?;
        app.press("id:terminal-back")?;
        app.wait_for("id:composer")?;
        Ok(())
    }

    // A change at the fake daemon need not produce a screen batch to wake wait_until.
    pub(super) fn wait_for_machine(app: &mut Headless, what: &str, done: impl Fn() -> bool) {
        let start = std::time::Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "waiting for {what}"
            );
            app.next_batch(Duration::from_millis(10));
        }
    }

    pub(super) fn wait_for_followers(
        app: &mut Headless,
        machine: &FakeMachine,
        session: &str,
        count: u64,
    ) {
        wait_for_machine(app, &format!("{count} followers of {session}"), || {
            machine.followers(session) == count
        });
    }

    #[test]
    fn filter_and_return_to_list() -> Result<(), String> {
        let desk = FakeMachine::start();
        let laptop = FakeMachine::start();
        desk.save_session("atlas", "Chart routes");
        laptop.save_session("trails", "Compare routes");
        let mut app = phone(&desk, Some(&laptop));
        app.wait_for("label:Search")?;
        app.press("label:Search")?;
        app.type_text("id:search-input", "routes")?;
        app.wait_for("label:Chart routes")?;
        app.wait_for("label:Compare routes")?;
        app.press("label:Filter")?;
        app.press("label:Laptop")?;
        app.wait_for_gone("label:Chart routes", Duration::from_secs(5))?;
        app.press("label:Compare routes")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "Later")?;
        app.press("label:Back")?;
        app.wait_for("label:Compare routes")?;
        wait_for_followers(&mut app, &laptop, "trails", 0);
        assert!(!app.screen().matches("label:Chart routes")?);
        app.press("label:Compare routes")?;
        app.wait_for("id:composer")?;
        assert_eq!(app.screen().input_text("id:composer")?, Some("Later"));
        Ok(())
    }
    #[test]
    fn send_steer_stop_and_resume() -> Result<(), String> {
        let machine = FakeMachine::start();
        machine.save_session("atlas", "Chart routes");
        let mut app = phone(&machine, None);
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "flaky")?;
        app.press("id:send")?;
        app.wait_for("label:Stop")?;
        assert_eq!(machine.prompts("atlas"), 1);
        machine.hold_prompt_answers();
        app.type_text("id:composer", "wait")?;
        app.press("id:send")?;
        app.wait_for("text:wait")?;
        app.type_text("id:composer", "My draft")?;
        app.set_environment("background", |e| {
            e.lifecycle = nsh_core::platform::Lifecycle::Background
        })?;
        machine.release_prompt_answers();
        wait_for_followers(&mut app, &machine, "atlas", 0);
        app.set_environment("foreground", |e| {
            e.lifecycle = nsh_core::platform::Lifecycle::Active
        })?;
        wait_for_followers(&mut app, &machine, "atlas", 1);
        app.wait_until("answer", Duration::from_secs(5), |s| {
            s.enabled("id:send").unwrap_or(false)
        })?;
        assert_eq!(app.screen().input_text("id:composer")?, Some("My draft"));
        assert_eq!(app.screen().count("text:wait")?, 1);
        assert_eq!(machine.steer_texts("atlas"), ["wait"]);
        app.clear("id:composer")?;
        app.wait(Duration::from_millis(350))?;
        let removal = rho_mobile_core::Answers::QueueRemovals;
        machine.hold(removal);
        app.press("id:send")?;
        app.wait_for("label:Send")?;
        wait_for_request(&mut app, &machine, removal);
        app.type_text("id:composer", "My draft")?;
        app.set_environment("background", |e| {
            e.lifecycle = nsh_core::platform::Lifecycle::Background
        })?;
        machine.release(removal);
        wait_for_followers(&mut app, &machine, "atlas", 0);
        app.set_environment("foreground", |e| {
            e.lifecycle = nsh_core::platform::Lifecycle::Active
        })?;
        wait_for_followers(&mut app, &machine, "atlas", 1);
        app.wait_until("stopped steer in the draft", Duration::from_secs(5), |s| {
            s.input_text("id:composer").ok().flatten() == Some("wait\n\nMy draft")
        })?;
        assert_eq!(app.screen().count("text:wait")?, 0);
        Ok(())
    }

    fn held_start(
        machine: &FakeMachine,
        stage: rho_mobile_core::Answers,
    ) -> Result<Headless, String> {
        machine.save_session("atlas", "Chart routes");
        let mut app = phone(machine, None);
        app.wait_for("label:Chart routes")?;
        app.press("label:New session")?;
        app.wait_for("label:atlas · Desk")?;
        machine.hold(stage);
        app.type_text("id:composer", "flaky")?;
        app.press("id:send")?;
        app.wait_for("label:Opening")?;
        wait_for_request(&mut app, machine, stage);
        Ok(app)
    }

    pub(super) fn wait_for_request(
        app: &mut Headless,
        machine: &FakeMachine,
        stage: rho_mobile_core::Answers,
    ) {
        wait_for_machine(app, &format!("{stage:?}"), || machine.waiting(stage));
    }

    #[test]
    fn a_later_row_tap_wins_while_a_bot_is_opening() -> Result<(), String> {
        use rho_mobile_core::Answers;
        let desk = FakeMachine::two_bots();
        desk.save_session("atlas", "Chart routes");
        let mut app = phone(&desk, None);
        app.wait_for("label:Pine")?;
        app.wait_for("label:Chart routes")?;
        desk.hold(Answers::BotCalls);
        app.press("label:Pine")?;
        wait_for_request(&mut app, &desk, Answers::BotCalls);
        app.press("label:Chart routes")?;
        let opened = app.wait_for("id:composer");
        desk.release(Answers::BotCalls);
        opened?;
        app.type_text("id:composer", "flaky")?;
        app.press("id:send")?;
        app.wait_for("label:Stop")?;
        assert_eq!(desk.prompts("atlas"), 1);
        app.wait_for("text:Chart routes")
    }

    #[test]
    fn the_first_send_is_not_revived_by_reopening_the_pencil() -> Result<(), String> {
        use rho_mobile_core::Answers;
        for stage in [Answers::Attaches, Answers::PromptAnswers] {
            let machine = FakeMachine::start();
            let mut app = held_start(&machine, stage)?;
            app.press("label:Back")?;
            app.wait_for("label:Chart routes")?;
            app.press("label:New session")?;
            app.wait_for("label:Opening")?;
            machine.release(stage);
            app.wait_for("label:Send")?;
            wait_for_followers(&mut app, &machine, "new-1", 0);
            let taken = stage == Answers::PromptAnswers;
            assert_eq!(machine.prompts("new-1"), u64::from(taken));
            assert_eq!(
                app.screen().input_text("id:composer")?,
                Some(if taken { "" } else { "flaky" })
            );
        }
        Ok(())
    }

    #[test]
    fn the_first_send_survives_a_cut_at_each_stage() -> Result<(), String> {
        use nsh_core::platform::Lifecycle;
        use rho_mobile_core::Answers;
        for stage in [
            Answers::NewSessions,
            Answers::Attaches,
            Answers::PromptAnswers,
        ] {
            let machine = FakeMachine::start();
            let mut app = held_start(&machine, stage)?;
            assert_eq!(app.screen().input_text("id:composer")?, Some("flaky"));
            if stage == Answers::PromptAnswers {
                assert_eq!(machine.prompts("new-1"), 1);
                app.set_environment("background", |e| e.lifecycle = Lifecycle::Background)?;
                machine.lose_answer(stage);
                app.set_environment("foreground", |e| e.lifecycle = Lifecycle::Active)?;
            } else {
                machine.lose_answer(stage);
            }
            if stage != Answers::NewSessions {
                // The fake retains an unsaved session across a cut attach.
                // Both that attach and a lost prompt answer recover in place.
                app.wait_for_within("label:Stop", Duration::from_secs(60))?;
                assert_eq!(machine.prompts("new-1"), 1);
                assert_eq!(machine.cwd("new-2"), None);
                assert_eq!(app.screen().input_text("id:composer")?, Some(""));
            } else {
                app.wait_for_within("label:Send", Duration::from_secs(60))?;
                assert_eq!(app.screen().input_text("id:composer")?, Some("flaky"));
                assert_eq!(machine.prompts("new-1"), 0);
                assert_eq!(machine.followers("new-1"), 0);
            }
        }
        Ok(())
    }

    #[test]
    fn a_lost_reply_does_not_start_a_second_turn() -> Result<(), String> {
        let machine = FakeMachine::start();
        machine.save_session("atlas", "Chart routes");
        let mut app = phone(&machine, None);
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:composer")?;
        machine.hold_prompts();
        app.type_text("id:composer", "flaky")?;
        app.press("id:send")?;
        let start = std::time::Instant::now();
        while !machine.prompt_waiting() {
            assert!(start.elapsed() < Duration::from_secs(5));
            app.next_batch(Duration::from_millis(10));
        }
        machine.lose_prompt_reply();
        app.wait_for_within("label:Stop", Duration::from_secs(60))?;
        assert_eq!(machine.prompts("atlas"), 1);
        assert_eq!(app.screen().input_text("id:composer")?, Some(""));
        Ok(())
    }

    #[test]
    fn history_keeps_the_visible_question_in_place() -> Result<(), String> {
        let machine = FakeMachine::start_history();
        machine.hold_history();
        let mut app = phone(&machine, None);
        app.wait_for("label:Settled")?;
        app.press("label:Settled")?;
        app.wait_for("label:History")?;
        app.press("label:History")?;
        app.wait_for("id:composer")?;
        app.scroll("id:transcript", px(-100000.))?;
        wait_for_machine(&mut app, "earlier page", || machine.history_waiting());
        let (selector, before) = (1..60)
            .find_map(|i| {
                let selector = format!("text:Question {i}: what does this do?");
                let layout = app.screen().layout(&selector).ok()??;
                (!layout.clipped).then_some((selector, layout.bounds.top()))
            })
            .expect("a visible question");
        machine.release_history();
        app.next_change(Duration::from_secs(5))?;
        app.wait_for(&selector)?;
        assert_eq!(
            app.screen().layout(&selector)?.unwrap().bounds.top(),
            before
        );
        app.wait_for("label:Jump to latest")?;
        assert!(!app.screen().matches("text:New reply")?);
        machine.deliver("old", "Found the walker.");
        app.wait_for("text:New reply")?;
        assert_eq!(
            app.screen().layout(&selector)?.unwrap().bounds.top(),
            before
        );
        app.press("label:New reply, jump to latest")?;
        app.wait_for_gone("id:jump-latest", Duration::from_secs(5))?;
        app.wait_for("text:Found the walker.")
    }
}
