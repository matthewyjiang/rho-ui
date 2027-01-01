//! A live card belongs to one showing of one call. Keep the press outside
//! virtual rows: scrolling, replay or a second tap must not send it twice.

mod choices;
mod fields;
pub(crate) mod page;
mod tree;

use crate::{
    composer::DOUBLE_TAP,
    design::{
        BODY, BODY_LINE, GROUP, Icon, SMALL, SMALL_LINE, chat_fill, icon, ink, on_primary, quiet,
    },
    session::Open,
};
use nsh_base::{button, text_view::Parser, theme};
use nsh_core::{prelude::*, time};
use rho_mobile_core::{
    BotChatRow, Surface, SurfaceButton, SurfaceNode, SurfaceState, SurfaceTarget, TimelineRow,
};
use std::{collections::HashMap, rc::Rc};

const NOT_SENT: &str = "Couldn’t send answer";

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Cards {
    owner: Owner,
    shown: Signal<HashMap<String, Rc<Surface>>>,
    pub(crate) visible: Signal<Option<(usize, usize)>>,
    sending: Signal<HashMap<String, SurfaceTarget>>,
    last: Signal<Option<time::Instant>>,
    pub(crate) page: Signal<Option<(String, String)>>,
}

enum Activation {
    Press(SurfaceTarget),
    Link(String),
}

/// What of a card needs drawing anew when it changes.
#[derive(Clone, PartialEq)]
enum Shape {
    Line(Icon, Option<String>, &'static str),
    Form(String),
    Card(SurfaceNode),
}

/// The card `id` as it is now, for a button that stays while it changes.
#[derive(Clone)]
struct Live {
    open: Open,
    id: String,
}

impl Live {
    /// The button `target`, and the revision of the card it is in.
    fn button(&self, target: &SurfaceTarget) -> Option<(SurfaceButton, u64)> {
        let card = (self.open.surfaces.shown).with(|cards| cards.get(&self.id).cloned())?;
        let mut current = None;
        page::visit(card.root.as_ref()?, &mut |node| {
            if let SurfaceNode::Button(button) = node
                && button.target == *target
            {
                current = Some(button.clone());
            }
        });
        Some((current?, card.revision))
    }

    /// The button whose answer is on its way.
    fn pending(&self) -> Option<SurfaceTarget> {
        let sending = self.open.surfaces.sending;
        sending.with(|all| all.get(&self.id).cloned())
    }

    /// Presses what was drawn of `revision`, and nothing that replaced it.
    fn press(&self, revision: u64) -> impl Fn(Activation) + Clone + 'static {
        let Self { open, id } = self.clone();
        move |action| (open.surfaces).activate(open, id.clone(), revision, action)
    }

    fn link(&self, url: String) {
        let cards = self.open.surfaces.shown;
        let now = cards.with_untracked(|cards| cards.get(&self.id).map(|card| card.revision));
        if let Some(revision) = now {
            self.press(revision)(Activation::Link(url));
        }
    }
}

impl Cards {
    pub(crate) fn new() -> Self {
        Self {
            owner: Owner::current(),
            shown: signal(HashMap::new()),
            visible: signal(None),
            sending: signal(HashMap::new()),
            last: signal(None),
            page: signal(None),
        }
    }

    pub(crate) fn changed(self, mut surface: Surface) {
        self.shown.update(|cards| {
            if let Some(old) = cards.get(&surface.id) {
                if old.revision >= surface.revision {
                    return;
                }
                if surface.call.is_none() && surface.state == SurfaceState::Closed {
                    surface.call.clone_from(&old.call);
                }
            }
            if self.page.with_untracked(|shown| {
                shown.as_ref().is_some_and(|(id, call)| {
                    id == &surface.id
                        && (Some(call) != surface.call.as_ref()
                            || matches!(
                                surface.state,
                                SurfaceState::Closed | SurfaceState::Answered
                            ))
                })
            }) {
                dismiss_keyboard();
                self.page.set(None);
            }
            cards.insert(surface.id.clone(), Rc::new(surface));
        });
    }

    fn shown(self, id: &str, call: &str) -> Option<Rc<Surface>> {
        self.shown
            .with(|all| all.get(id).cloned())
            .filter(|card| card.call.as_deref() == Some(call))
    }

    /// Whether `row` is a card of which only a line is left.
    pub(crate) fn ended(self, row: &TimelineRow) -> bool {
        let TimelineRow::Surface { surface, call, .. } = row else {
            return false;
        };
        self.shown(surface, call)
            .is_some_and(|card| matches!(card.state, SurfaceState::Answered | SurfaceState::Closed))
    }

    pub(crate) fn row(self, open: Open, id: &str, call: &str) -> Option<AnyElement> {
        let pair = (id.to_owned(), call.to_owned());
        // A press changes only buttons. Drawn anew, a picture would blink.
        let shape = computed(move || {
            let card = self.shown(&pair.0, &pair.1)?;
            let name = title(&card);
            Some(match card.state {
                SurfaceState::Answered => Shape::Line(Icon::Check, name, "Answered"),
                SurfaceState::Closed => Shape::Line(Icon::Stopped, name, "Form closed"),
                _ => {
                    let mut root = card.root.clone()?;
                    if inline(&root) {
                        page::layout(&mut root);
                        Shape::Card(root)
                    } else {
                        Shape::Form(name.unwrap_or_else(|| "Form".to_owned()))
                    }
                }
            })
        });
        Some(match shape.get()? {
            Shape::Line(glyph, name, status) => ended(glyph, name, status).into_element(),
            Shape::Form(name) => {
                let pair = (id.to_owned(), call.to_owned());
                entry(name, "Answer", move || self.enter(pair.clone())).into_element()
            }
            Shape::Card(root) => {
                let live = Live {
                    open,
                    id: id.to_owned(),
                };
                tree::card(&live, &root)
            }
        })
    }

    fn enter(self, pair: (String, String)) {
        dismiss_keyboard();
        self.page.set(Some(pair));
    }

    fn activate(self, open: Open, id: String, revision: u64, action: Activation) {
        if !self.begin(&id, revision, &action) {
            return;
        }
        let target = match action {
            Activation::Press(target) => target,
            Activation::Link(url) => {
                drop(open_url(url));
                return;
            }
        };

        // Some buttons only open a link or change the card.
        let mut sends = false;
        self.shown.with_untracked(|cards| {
            if let Some(root) = cards.get(&id).and_then(|card| card.root.as_ref()) {
                page::visit(root, &mut |node| {
                    sends |=
                        matches!(node, SurfaceNode::Button(b) if b.target == target && b.sends);
                });
            }
        });

        // Sending redraws the button. Its task belongs to the session, not the button.
        self.owner.run(|| {
            spawn(async move {
                let (machine, session) = open.target.get();
                let result = open
                    .client
                    .get()
                    .press_surface(&machine, &session, &id, &target, revision)
                    .await;
                self.sending.update(|pending| {
                    pending.remove(&id);
                });
                match result {
                    Ok(links) => {
                        if sends && open.error.with_untracked(|error| error == NOT_SENT) {
                            open.error.set(String::new());
                        }
                        for link in links {
                            drop(open_url(link));
                        }
                    }
                    Err(_) => open.error.set(NOT_SENT.to_owned()),
                }
            });
        });
    }

    fn begin(self, id: &str, revision: u64, action: &Activation) -> bool {
        let now = time::now();
        if self
            .sending
            .with_untracked(|pending| pending.contains_key(id))
            || self
                .last
                .get_untracked()
                .is_some_and(|at| now.duration_since(at) < DOUBLE_TAP)
            || self
                .shown
                .with_untracked(|all| all.get(id).is_none_or(|s| s.revision != revision))
        {
            return false;
        }
        self.last.set(Some(now));
        if let Activation::Press(target) = action {
            self.sending.update(|pending| {
                pending.insert(id.to_owned(), target.clone());
            });
        }
        true
    }

    pub(crate) fn waiting(self, open: Open, list: ElementRef) -> impl IntoElement {
        let waiting = computed(move || {
            if !open.inputs.with(Vec::is_empty) {
                return None;
            }
            self.shown.with(|cards| {
                if !cards.values().any(|s| s.state == SurfaceState::Waiting) {
                    return None;
                }
                let find = |index: usize, row: &TimelineRow| {
                    let TimelineRow::Surface { surface, call, .. } = row else {
                        return None;
                    };
                    let card = cards.get(surface)?;
                    if card.state != SurfaceState::Waiting || card.call.as_ref() != Some(call) {
                        return None;
                    }
                    let page = card
                        .root
                        .as_ref()
                        .filter(|node| !inline(node))
                        .map(|_| (surface.clone(), call.clone()));
                    Some((
                        index,
                        title(card).unwrap_or_else(|| "Form".to_owned()),
                        page,
                    ))
                };
                open.timeline.with(|timeline| {
                    let timeline = timeline.as_ref()?;
                    if let Some(chat) = &timeline.bot_chat {
                        chat.rows.iter().enumerate().find_map(|(i, row)| match row {
                            BotChatRow::Detail { row } => find(i, row),
                            _ => None,
                        })
                    } else {
                        timeline
                            .rows
                            .iter()
                            .enumerate()
                            .find_map(|(i, row)| find(i, row))
                    }
                })
            })
        });
        dynamic(move || {
            let (index, title, page) = waiting.get()?;
            if self
                .visible
                .get()
                .is_none_or(|(first, last)| (first..=last).contains(&index))
            {
                return None;
            }
            let index = u32::try_from(index).ok()?;
            let action = if page.is_some() { "Answer" } else { "View" };
            Some(
                view()
                    .pt(GROUP)
                    .pl(|| safe_area().left + GROUP)
                    .pr(|| safe_area().right + GROUP)
                    .pb(move || {
                        if open.writable() {
                            px(0.)
                        } else {
                            safe_area().bottom + GROUP
                        }
                    })
                    .child(entry(title, action, move || {
                        if let Some(pair) = &page {
                            self.enter(pair.clone());
                        } else {
                            list.scroll_to_index(index, percentage(0.5), px(0.), !reduce_motion());
                        }
                    })),
            )
        })
    }
}

fn entry(title: String, action: &'static str, press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .accessibility_label(format!("{action} {title}"))
        .on_press(press)
        .flex_row()
        .items_center()
        .gap(px(14.))
        .min_h(px(56.))
        .pl(px(14.))
        .pr(px(10.))
        .rounded(px(24.))
        .bg(chat_fill)
        .active(|s| s.opacity(0.65))
        .child(icon(Icon::Edit, 20., quiet))
        .child(
            text(title)
                .flex_1()
                .text_size(BODY)
                .line_height(BODY_LINE)
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink)
                .number_of_lines(1),
        )
        // The whole block is the button; this is only its look.
        .child(
            view()
                .flex_shrink_0()
                .min_h(px(36.))
                .justify_center()
                .px(px(16.))
                .py(px(8.))
                .my(px(10.))
                .rounded(px(18.))
                .bg(|| theme().primary)
                .child(
                    text(action)
                        .text_size(SMALL)
                        .line_height(SMALL_LINE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(on_primary),
                ),
        )
}

/// What is left of a card that takes no more answers. A long name gives way
/// to the status.
fn ended(glyph: Icon, name: Option<String>, status: &'static str) -> impl IntoElement {
    let words = |words: String| {
        text(words)
            .text_size(SMALL)
            .line_height(SMALL_LINE)
            .text_color(quiet)
            .number_of_lines(1)
    };
    let (label, status) = match &name {
        Some(name) => (format!("{name} · {status}"), format!("\u{a0}· {status}")),
        None => (status.to_owned(), status.to_owned()),
    };
    view()
        .accessible(true)
        .label(label)
        .flex_row()
        .items_center()
        .min_h(px(44.))
        .child(icon(glyph, 16., quiet))
        .child(view().w(px(7.)).flex_shrink_0())
        .children(name.map(|name| words(name).flex_shrink_1().min_w(px(0.))))
        .child(words(status).flex_shrink_0())
}

/// The first line of the first text that isn't a caption, without its
/// Markdown.
fn title(card: &Surface) -> Option<String> {
    let parts = tree::leaves(card.root.as_ref()?, true);
    let text = parts.into_iter().find_map(|part| match part {
        SurfaceNode::Text {
            text,
            caption: false,
        } => Some(text),
        _ => None,
    })?;
    let name = Parser::new().markdown(text).plain_text();
    let name = name.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(name.to_owned())
}

fn inline(node: &SurfaceNode) -> bool {
    match node {
        SurfaceNode::Card { child } => inline(child),
        SurfaceNode::Column { children, .. } => children.iter().all(inline),
        SurfaceNode::Row { children, .. } => children.iter().all(|child| inline(&child.node)),
        SurfaceNode::Field(_)
        | SurfaceNode::CheckBox { .. }
        | SurfaceNode::Moment { .. }
        | SurfaceNode::Choices { .. }
        | SurfaceNode::Slider { .. }
        | SurfaceNode::Tabs { .. }
        | SurfaceNode::Modal { .. }
        | SurfaceNode::Collapsible { .. } => false,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::{
        Align, ButtonVariant, Justify, SurfaceChild, SurfaceLabel, SurfaceWidth,
    };
    use rho_ui_core::fake_daemon::{StreamPart, surface::FAILED_EVENT};
    use serde_json::json;

    #[component]
    fn LiveCard() -> impl IntoElement {
        use rho_mobile_core::{Client, ClientEvent, FakeMachine, PromptKey};
        let desk = FakeMachine::start();
        desk.save_session("proof", "Print");
        let client = std::sync::Arc::new(Client::new());
        client.connect(&desk.machine("desk".into())).unwrap();
        let open = Open::new(
            signal_with(std::sync::Arc::clone(&client), SignalEquals::Never),
            "desk".into(),
            "proof".into(),
        );
        let call = signal(None);
        spawn(async move {
            let _desk = desk;
            client.attach("desk", "proof").await.unwrap();
            while !matches!(
                client.next_event().await,
                ClientEvent::TimelineReplaced { .. }
            ) {}
            client
                .prompt("desk", "proof", "ui", vec![], &PromptKey::new())
                .await
                .unwrap();
            loop {
                let ClientEvent::SurfaceChanged { mut surface, .. } = client.next_event().await
                else {
                    continue;
                };
                call.set(surface.call.clone());
                // Present the fake form's Cancel as a one-button result card.
                surface.root = Some(SurfaceNode::Button(SurfaceButton {
                    target: SurfaceTarget {
                        component: "cancel".into(),
                        item: None,
                    },
                    label: SurfaceLabel {
                        text: "Cancel".into(),
                        icon: None,
                    },
                    accessible_name: "Cancel".into(),
                    variant: ButtonVariant::Default,
                    enabled: true,
                    sends: true,
                    failures: vec![],
                }));
                open.surfaces.changed(surface);
            }
        });
        open.error.set("Couldn’t save draft".into());
        view()
            .child(dynamic(move || {
                open.surfaces.row(open, "deploy", &call.get()?)
            }))
            .child(text(move || open.error.get()))
    }

    #[test]
    fn a_card_press_finishes_after_the_button_redraws() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<LiveCard>())).unwrap();
        app.wait_for("label:Cancel")?;
        app.press("label:Cancel")?;
        app.wait_for("text:Answered")?;
        // An answer ends only the failure of an answer.
        app.wait_for("text:Couldn’t save draft")
    }

    #[component]
    fn Results() -> impl IntoElement {
        let open = Open::new(
            signal_with(
                std::sync::Arc::new(rho_mobile_core::Client::new()),
                SignalEquals::Never,
            ),
            "desk".into(),
            "work".into(),
        );
        let cards = open.surfaces;
        let shown = |revision| Surface {
            id: "proof".into(),
            revision,
            call: Some(format!("show-{revision}")),
            state: SurfaceState::Waiting,
            parts: vec![],
            stale: None,
            refused: vec![],
            root: Some(SurfaceNode::Button(SurfaceButton {
                target: SurfaceTarget {
                    component: "print".into(),
                    item: None,
                },
                label: SurfaceLabel {
                    text: "Print".into(),
                    icon: None,
                },
                accessible_name: "Print".into(),
                variant: ButtonVariant::Primary,
                enabled: true,
                sends: true,
                failures: vec![],
            })),
        };
        cards.changed(shown(1));
        let sent = signal(0);
        // Each press that counts is answered by another card at once.
        effect(move || {
            if cards.last.get().is_some() {
                untracked(|| {
                    sent.update(|n| *n += 1);
                    let revision = cards.shown.with(|all| all["proof"].revision);
                    cards.changed(shown(revision + 1));
                });
            }
        });
        view()
            .child(dynamic(move || {
                let call = cards.shown.with(|all| all["proof"].call.clone())?;
                cards.row(open, "proof", &call)
            }))
            .child(
                button()
                    .test_id("finish")
                    .on_press(move || cards.sending.set(HashMap::new()))
                    .child(text("Finish")),
            )
            .child(
                button()
                    .test_id("hold")
                    .on_press(move || {
                        let target = SurfaceTarget {
                            component: "print".into(),
                            item: None,
                        };
                        cards.sending.set(HashMap::from([("proof".into(), target)]));
                    })
                    .child(text("Hold")),
            )
            .child(text(move || format!("Sent {}", sent.get())))
    }

    fn words(text: &str, caption: bool) -> SurfaceNode {
        SurfaceNode::Text {
            text: text.into(),
            caption,
        }
    }

    fn column(children: Vec<SurfaceNode>) -> SurfaceNode {
        SurfaceNode::Column {
            children,
            align: Align::Stretch,
        }
    }

    fn proof(root: SurfaceNode) -> Surface {
        Surface {
            id: "proof".into(),
            revision: 1,
            call: Some("show".into()),
            state: SurfaceState::Waiting,
            parts: vec![],
            stale: None,
            refused: vec![],
            root: Some(root),
        }
    }

    /// The line left of an answered card must say which card it was.
    #[test]
    fn a_card_is_named_by_its_first_words() {
        let icon = SurfaceNode::Icon { name: None };
        let card = |parts| title(&proof(column(parts)));
        let heading = words("## Print **80** copies?\nUncoated", false);
        let parts = vec![icon.clone(), words("Draft", true), heading];
        assert_eq!(card(parts).as_deref(), Some("Print 80 copies?"));
        assert_eq!(card(vec![icon, words("Draft", true)]), None);
    }

    fn action(label: &str, variant: ButtonVariant) -> SurfaceChild {
        SurfaceChild {
            node: SurfaceNode::Button(SurfaceButton {
                target: SurfaceTarget {
                    component: label.into(),
                    item: None,
                },
                label: SurfaceLabel {
                    text: label.into(),
                    icon: None,
                },
                accessible_name: label.into(),
                variant,
                enabled: true,
                sends: true,
                failures: vec![],
            }),
            width: SurfaceWidth::Own,
        }
    }

    #[component]
    fn Pair() -> impl IntoElement {
        let open = Open::new(
            signal_with(
                std::sync::Arc::new(rho_mobile_core::Client::new()),
                SignalEquals::Never,
            ),
            "desk".into(),
            "work".into(),
        );
        open.surfaces.changed(proof(SurfaceNode::Row {
            children: vec![
                action("Try another", ButtonVariant::Default),
                action("Use this one", ButtonVariant::Primary),
            ],
            justify: Justify::Start,
            align: Align::Start,
        }));
        view().children(open.surfaces.row(open, "proof", "show"))
    }

    /// Words that don't fit in half the card must not be cut.
    #[test]
    fn two_answers_stand_under_each_other_when_their_words_need_it() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Pair>())).unwrap();
        app.wait_for("label:Use this one")?;
        let bounds = |app: &Headless, name| app.screen().layout(name).unwrap().unwrap().bounds;
        let (other, strong) = ("label:Try another", "label:Use this one");
        let (left, right) = (bounds(&app, other), bounds(&app, strong));
        assert!(left.right() <= right.left() && left.size == right.size);
        app.set_environment("large text", |e| e.font_scale = 53. / 17.)?;
        assert!(bounds(&app, strong).bottom() <= bounds(&app, other).top());
        Ok(())
    }

    #[test]
    fn a_second_tap_never_answers_the_replacement() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Results>())).unwrap();
        app.wait_for("label:Print")?;
        app.press("label:Print")?;
        app.press("id:finish")?;
        app.press("label:Print")?;
        app.wait(DOUBLE_TAP)?;
        assert!(app.screen().matches("text:Sent 1")?);
        app.press("label:Print")?;
        app.wait(DOUBLE_TAP)?;
        app.press("id:hold")?;
        assert!(app.press("label:Sending…").is_err(), "a button is disabled");
        assert!(app.screen().matches("text:Sent 2")?);
        Ok(())
    }

    /// A failure that stays after the retry makes one send the answer again.
    #[test]
    fn a_retried_answer_clears_the_failure_before_it() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::start();
        desk.save_session("atlas", "Release");
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Release")?;
        app.press("label:Release")?;
        app.wait_for("id:composer")?;
        desk.begin("atlas", "Publish it");
        let catalog = "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";
        let card = json!({"version": "1.0", "createSurface": {"surfaceId": "board",
        "catalogId": catalog, "components": [
            {"id": "root", "component": "Row", "children": ["fail", "read", "send"]},
            {"id": "fail", "component": "Button", "child": "no",
                "action": {"event": {"name": FAILED_EVENT}}},
            {"id": "no", "component": "Text", "text": "Fail"},
            {"id": "read", "component": "Button", "child": "notes", "action": {
                "functionCall": {"@call": "openUrl", "args": {"url": "https://a2ui.org"}}}},
            {"id": "notes", "component": "Text", "text": "Notes"},
            {"id": "send", "component": "Button", "child": "yes",
                "action": {"event": {"name": "send"}}},
            {"id": "yes", "component": "Text", "text": "Publish"},
        ]}});
        let atlas = "atlas".into();
        desk.shells()
            .stream(&atlas, StreamPart::Surface("ui-1", "board", &[card]));
        desk.end("atlas", "Shall I?");
        let failed = "text:Couldn’t send answer";
        let timeout = std::time::Duration::from_secs(5);
        app.wait_for("label:Fail")?;
        app.press("label:Fail")?;
        app.wait_for(failed)?;
        app.wait(DOUBLE_TAP)?;
        // A link sends no answer.
        app.press("label:Notes")?;
        app.wait_until("the link opened", timeout, |screen| {
            !screen.opened_urls().is_empty()
        })?;
        app.wait(DOUBLE_TAP)?;
        assert!(app.screen().matches(failed)?);
        app.press("label:Publish")?;
        app.wait_for_gone(failed, timeout)
    }
}
