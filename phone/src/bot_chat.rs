pub(crate) mod actions;
pub(crate) mod navigation;
pub(crate) mod quotes;
use crate::{
    bubble::{Reveal, Reveals, chat_frame},
    design::{BODY, Icon, PART, SIBLING, SMALL, chat_fill, icon, ink, quiet},
    session::Open,
    transcript::{self, bot_reply},
};
use actions::Hold;
use nsh_base::{MenuButtonItem, avatar, button, menu_button, theme};
use nsh_core::{element::ImageSrc, platform::Lifecycle, prelude::*};
use rho_mobile_core::{
    BotChatActivity as Activity, BotChatRow, BotHeader, BotReaction, DiscordChatLine, TimelineRow,
    WorkStep,
};
use std::time::Duration;

fn header(open: Open) -> Option<BotHeader> {
    open.timeline
        .with(|t| t.as_ref()?.bot_chat.as_ref()?.header.clone())
}

/// The header of a bot's private chat as its row in the list has it.
pub(crate) fn listed_header(row: &rho_mobile_core::ListRow) -> Option<BotHeader> {
    let Some(rho_mobile_core::ListBotKind::Chat { face, look, .. }) = &row.bot else {
        return None;
    };
    Some(BotHeader {
        name: row.plain_title.clone(),
        face: *face,
        look: look.clone(),
        channel: None,
        url: None,
    })
}

pub(crate) fn heading(session: Option<Open>, title: String) -> impl IntoElement {
    let live = use_context::<crate::live::Live>();
    let info = computed(move || {
        let open = session?;
        // The row a chat was opened from can be a stand-in with another id.
        // One opened from a notification has only its id, and can come before
        // the list.
        header(open).or_else(|| open.bot.get()).or_else(|| {
            let (machine, id) = open.target.get();
            live?.sessions.with(|list| {
                let row = (list.rows.iter()).find(|r| r.machine == machine && r.id == id)?;
                listed_header(row)
            })
        })
    });
    let known = computed(move || info.with(Option::is_some));
    view().flex_1().child(dynamic(move || {
        if !known.get() {
            return view()
                .child(
                    text(title.clone())
                        .line_height(px(20.))
                        .text_size(BODY)
                        .text_color(ink)
                        .font_weight(FontWeight::SEMIBOLD)
                        .number_of_lines(1),
                )
                .children(session.map(|open| {
                    when(
                        move || !crate::composer::compact(open),
                        move || crate::model(open),
                    )
                }))
                .into_element();
        };
        let portrait = move || {
            info.with(|h| {
                h.as_ref()
                    .map(|bot| crate::portrait::Portrait::from_bot(bot.face, bot.look.as_ref()))
                    .unwrap_or_default()
            })
        };
        view()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .child(
                view()
                    .flex_shrink_0()
                    .size(px(28.))
                    .child(crate::portrait::still(96, portrait)),
            )
            .child(
                text(move || info.get().map(|bot| bot.name).unwrap_or_default())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .text_size(BODY)
                    .line_height(px(20.))
                    .flex_shrink_1()
                    .truncate(),
            )
            .child(dynamic(move || {
                info.get()?.channel.map(|channel| {
                    text(format!("/  #{channel}"))
                        .text_size(SMALL)
                        .flex_1()
                        .text_color(quiet)
                        .truncate()
                })
            }))
            .into_element()
    }))
}

pub(crate) fn details(open: Open) -> impl IntoElement {
    when(
        move || {
            open.timeline.with(|t| {
                t.as_ref()
                    .and_then(|t| t.bot_chat.as_ref())
                    .is_some_and(|chat| chat.activity != Some(Activity::Loading))
            })
        },
        move || {
            let editors = use_context::<crate::bot_editor::Editors>();
            let edits = move || {
                let (machine, session) = open.target.get();
                editors?.of_chat(&machine, &session)
            };
            menu_button()
                .test_id("chat-details")
                .accessibility_label("Chat menu")
                .size(px(44.))
                .items_center()
                .justify_center()
                .items(move || {
                    let mut items = vec![];
                    if header(open).is_some_and(|h| h.url.is_some()) {
                        items.push(
                            MenuButtonItem::new("discord", "Open in Discord")
                                .icon("arrow.up.right.square"),
                        );
                    }
                    items.extend(
                        edits().map(|(words, _)| {
                            MenuButtonItem::new("edit-bot", words).icon("pencil")
                        }),
                    );
                    items.push(MenuButtonItem::new("shared", "Shared").icon("photo.on.rectangle"));
                    items
                        .push(MenuButtonItem::new("details", "Show details").icon("sidebar.right"));
                    items
                })
                .on_select(move |id: &SharedString| match id.as_ref() {
                    "details" => {
                        dismiss_keyboard();
                        open.details.set(true);
                    }
                    "shared" => {
                        dismiss_keyboard();
                        open.shared.set(true);
                    }
                    "edit-bot" => {
                        if let (Some(editors), Some((_, target))) = (editors, untracked(edits)) {
                            editors.show(&open.target.get_untracked().0, target);
                        }
                    }
                    "discord" => {
                        if let Some(url) = header(open).and_then(|h| h.url) {
                            spawn(async move {
                                if !open_url(url).await {
                                    open.error.set("Couldn't open Discord".into());
                                }
                            });
                        }
                    }
                    _ => {}
                })
                .child(
                    text("•••")
                        .allow_font_scaling(false)
                        .text_size(SMALL)
                        .text_color(ink),
                )
        },
    )
}

pub(crate) fn activity(open: Open) -> impl IntoElement {
    let state = computed(move || {
        open.timeline.with(|t| {
            let chat = t.as_ref()?.bot_chat.as_ref()?;
            let what = chat.activity?;
            if what == Activity::Loading {
                return None;
            }
            Some(what)
        })
    });
    dynamic(move || Some(indicator_of(open, state.get()?)))
}

/// What shows that the bot of `open` does `what`.
pub(crate) fn indicator_of(open: Open, what: Activity) -> impl IntoElement {
    let portrait = computed(move || {
        header(open)
            .map(|h| crate::portrait::Portrait::from_bot(h.face, h.look.as_ref()))
            .unwrap_or_default()
    });
    let shell = use_context::<crate::TerminalPage>();
    let active = use_context::<crate::ActiveConversation>();
    let gallery = crate::images::showing();
    let shown = move || {
        lifecycle() == Lifecycle::Active
            && active.is_none_or(|a| a.0.get() == Some(open))
            && !gallery()
            && !open.details.get()
            && open.surfaces.page.get().is_none()
            && !shell.is_some_and(|s| s.0.get())
    };
    view()
        .pb(px(6.))
        .pt(px(8.))
        // The mascot's picture has room around it to move in.
        .when(what == Activity::Working, |v| v.ml(px(-4. - 32. / 6.)))
        .justify_center()
        .child(indicator(what, move || portrait.get(), shown))
}

fn indicator(
    what: Activity,
    portrait: impl Fn() -> crate::portrait::Portrait + Copy + 'static,
    shown: impl Fn() -> bool + Copy + 'static,
) -> AnyElement {
    if what == Activity::Working {
        return crate::portrait::working(portrait, shown).into_element();
    }
    let frame = signal(0u32);
    effect(move || {
        if shown() && !reduce_motion() {
            let timer = set_interval(Duration::from_millis(40), move || {
                frame.update(|n| *n = n.wrapping_add(1))
            });
            cleanup(move || timer.cancel());
        }
    });

    view()
        .label("Typing")
        .child(dynamic(move || {
            let t = f64::from(frame.get()) * 0.04;
            let body = portrait().body();
            let edge = rho_ui_core::contrast::edge(body, page());
            view()
                .flex_row()
                .h(px(26.))
                .items_center()
                .gap(PART)
                .children((0..3).map(|i| {
                    let lift = if reduce_motion() {
                        0.
                    } else {
                        (t * 7. - f64::from(i)).sin().max(0.) as f32 * 5.
                    };
                    view()
                        .size(px(6.))
                        .rounded(px(3.))
                        .bg(solid(body))
                        .when_some(edge, |dot, edge| dot.border_1().border_color(solid(edge)))
                        .mb(px(lift))
                }))
                .into_element()
        }))
        .into_element()
}

fn solid([r, g, b]: [u8; 3]) -> AdaptiveColor {
    let color = u32::from_be_bytes([0, r, g, b]);
    AdaptiveColor::rgb(color, color)
}

fn page() -> [u8; 3] {
    let page = color(theme().background).to_rgb();
    [page.r, page.g, page.b].map(|part| (part * 255.).round() as u8)
}

fn files_row(files: Vec<String>) -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .justify_end()
        .gap(PART)
        .children(files.into_iter().map(|name| {
            view()
                .max_w_full()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(12.))
                .bg(chat_fill)
                .child(
                    text(name)
                        .text_size(SMALL)
                        .line_height(px(20.))
                        .text_color(ink),
                )
        }))
}

/// The reaction a message has now.
pub(crate) type Mark = Memo<Option<BotReaction>>;

pub(crate) fn mark(row: &BotChatRow) -> Option<BotReaction> {
    match row {
        BotChatRow::Person { reaction, .. }
        | BotChatRow::Post { reaction, .. }
        | BotChatRow::Discord { reaction, .. } => reaction.clone(),
        BotChatRow::Detail { .. } | BotChatRow::Ending { .. } => None,
    }
}

/// `row` without what changes while its message stays: its [`mark`], and
/// whether it just arrived.
pub(crate) fn unmarked(row: &BotChatRow) -> BotChatRow {
    let mut row = row.clone();
    match &mut row {
        BotChatRow::Person { reaction, .. } | BotChatRow::Discord { reaction, .. } => {
            *reaction = None;
        }
        BotChatRow::Post {
            reaction, arrived, ..
        } => {
            *reaction = None;
            *arrived = false;
        }
        BotChatRow::Detail { .. } | BotChatRow::Ending { .. } => {}
    }
    row
}

pub(crate) fn draw(
    row: BotChatRow,
    mark: Mark,
    open: Open,
    showing: Signal<bool>,
    steps: Signal<Vec<WorkStep>>,
    reveals: Reveals,
) -> Option<AnyElement> {
    let plain = |row| transcript::draw(row, None, open, showing, steps);
    Some(match row {
        BotChatRow::Person {
            entry,
            at,
            text,
            images,
            files,
            ..
        } => {
            let picture = !images.is_empty();
            let hold = Hold::new(open, Some(entry), true, text.clone(), at, Some(mark));
            provide_context(hold);
            let (machine, session) = open.target.get_untracked();
            let quote = open
                .client
                .get_untracked()
                .chat_quote(&machine, &session, entry);
            if picture {
                provide_context(PictureMark(hold, true, mark));
            }
            let (above, body) = quotes::sent(open, hold, text, quote);
            let parts = view()
                .items_end()
                .gap(PART)
                .children(above)
                .children(picture.then(|| crate::images::chat_tiles(images)))
                .children((!files.is_empty()).then(|| files_row(files)))
                .children(body);
            bubble(hold, true, parts, Some(mark), picture, false)
        }
        BotChatRow::Post {
            entry,
            at,
            text,
            mentions,
            ..
        } => {
            let (picture, only_picture) = message_images(&text);
            let copy = if only_picture && mentions.is_empty() {
                String::new()
            } else if mentions.is_empty() {
                text.clone()
            } else {
                format!("{mentions}\n{text}")
            };
            let hold = Hold::new(open, Some(entry), false, copy, at, Some(mark));
            provide_context(hold);
            if picture {
                provide_context(PictureMark(hold, false, mark));
            }
            let content = view()
                .gap(PART)
                .children((!mentions.is_empty()).then(|| {
                    nsh_core::prelude::text(mentions)
                        .text_color(ink)
                        .text_size(SMALL)
                        .line_height(px(20.))
                }))
                .child(bot_reply(text));
            bubble(
                hold,
                false,
                transcript::sending::grown(open, chat_frame(false), content),
                Some(mark),
                picture,
                false,
            )
        }
        BotChatRow::Detail {
            row: TimelineRow::Surface { surface, call, .. },
        } => open.surfaces.row(open, &surface, &call)?,
        BotChatRow::Detail { row } => plain(row),
        BotChatRow::Ending {
            text, failed: true, ..
        } => line(Icon::Failed, text),
        BotChatRow::Ending { text, .. } => line(Icon::Stopped, text),
        BotChatRow::Discord {
            messages,
            folded,
            older_left_out,
            approval,
            entry,
            ..
        } => {
            let key = Reveal::Earlier(entry);
            let expanded = computed(move || reveals.with(|open| open.contains(&key)));
            let n = messages.len();
            view()
                .gap(px(14.))
                .children((folded > 0).then(|| {
                    button()
                        .min_h(px(44.))
                        .flex_row()
                        .items_center()
                        .gap(px(7.))
                        .on_press(move || key.toggle(reveals))
                        .child(dynamic(move || {
                            icon(
                                if expanded.get() {
                                    Icon::Open
                                } else {
                                    Icon::Folded
                                },
                                16.,
                                quiet,
                            )
                        }))
                        .child(
                            text(move || {
                                if expanded.get() {
                                    "Show less".into()
                                } else if folded == 1 {
                                    "1 earlier message".into()
                                } else {
                                    format!("{folded} earlier messages")
                                }
                            })
                            .text_color(quiet)
                            .text_size(SMALL)
                            .line_height(px(20.)),
                        )
                }))
                .child(when(
                    move || older_left_out && (expanded.get() || folded == 0),
                    || line(Icon::Mark, "Earlier messages omitted".into()),
                ))
                .child(dynamic(move || {
                    let skip = if expanded.get() { 0 } else { folded as usize };
                    view().gap(px(14.)).children(
                        messages
                            .iter()
                            .enumerate()
                            .skip(skip)
                            .map(|(i, m)| discord(open, entry, m, (i + 1 == n).then_some(mark))),
                    )
                }))
                .children(approval.map(|label| line(Icon::Mark, label)))
                .into_element()
        }
    })
}

pub(crate) fn line(glyph: Icon, label: String) -> AnyElement {
    let color = move || {
        if glyph == Icon::Failed {
            theme().destructive
        } else {
            quiet()
        }
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(7.))
        .child(icon(glyph, 16., color))
        .child(
            text(label)
                .flex_1()
                .text_size(SMALL)
                .line_height(px(20.))
                .text_color(color),
        )
        .into_element()
}

fn message_images(text: &str) -> (bool, bool) {
    use nsh_base::text_view::mdast::Node;
    fn image(node: &Node) -> bool {
        match node {
            Node::Image(_) | Node::ImageReference(_) => true,
            Node::Link(_) | Node::LinkReference(_) | Node::Paragraph(_) => node
                .children()
                .is_some_and(|children| !children.is_empty() && children.iter().all(image)),
            _ => false,
        }
    }
    if !text.contains("![") {
        return (false, false);
    }
    let Some(Node::Root(root)) = rho_ui_core::chat::parse_markdown(text) else {
        return (false, false);
    };
    let first = root
        .children
        .first()
        .and_then(Node::children)
        .and_then(|line| line.first());
    (
        first.is_some_and(image),
        !root.children.is_empty() && root.children.iter().all(image),
    )
}

pub(crate) fn waiting(open: Open, text: String, content: impl IntoElement) -> AnyElement {
    let hold = Hold::new(open, None, true, text, None, None);
    bubble(
        hold,
        true,
        crate::transcript::sending::aimed(chat_frame(true)).child(content),
        None,
        false,
        false,
    )
}

#[derive(Clone, Copy)]
pub(crate) struct PictureMark(Hold, bool, Mark);
impl PictureMark {
    pub(crate) fn contained(self, frame: View, aspect: impl Fn() -> Option<f32> + 'static) -> View {
        let bounds = signal(size(px(0.), px(0.)));
        let inset = computed(move || {
            let Some(ratio) = aspect() else {
                return point(px(0.), px(0.));
            };
            let Size { width, height } = bounds.get();
            point(
                (width - height * ratio).max(px(0.)) * 0.5,
                (height - width / ratio).max(px(0.)) * 0.5,
            )
        });
        frame
            .on_layout(move |b: &Bounds<Points>| bounds.set(b.size))
            .child(self.place(move |v| {
                v.top(move || inset.get().y - px(15.))
                    .when(self.1, |v| v.left(move || inset.get().x - px(15.)))
                    .when(!self.1, |v| v.right(move || inset.get().x - px(15.)))
            }))
    }

    pub(crate) fn draw(self) -> AnyElement {
        self.place(|v| v.top(px(-14.)))
    }

    fn place(self, at: impl Fn(View) -> View + 'static) -> AnyElement {
        dynamic(move || {
            self.2
                .with(|mark| Some(at(reaction_mark(self.0, self.1, mark.as_ref()?, true))))
        })
    }
}

fn reaction_mark(hold: Hold, mine: bool, mark: &BotReaction, ring: bool) -> View {
    let fill = if mark.mine {
        chat_fill
    } else {
        crate::design::bot_fill
    };
    view()
        .absolute()
        .top(px(0.))
        .when(mine, |v| v.left(px(-15.)))
        .when(!mine, |v| v.right(px(-15.)))
        .size(px(30.))
        .rounded_full()
        .items_center()
        .justify_center()
        .bg(fill)
        .when(ring, |v| {
            v.border(px(2.)).border_color(|| theme().background)
        })
        .opacity(if mark.taken { 1. } else { 0.5 })
        .on_long_press(move || hold.show())
        .child(
            text(mark.shown.clone())
                .label(mark.label.clone())
                .text_size(|| px(17.) / font_scale())
                .line_height(px(22.)),
        )
}

fn bubble(
    hold: Hold,
    mine: bool,
    content: impl IntoElement,
    mark: Option<Mark>,
    picture: bool,
    channel: bool,
) -> AnyElement {
    let width = 0.86;
    let clip = use_context::<crate::transcript::video::Bubble>();
    let frame = view()
        .max_w(relative(width))
        .when(!mine, |v| {
            v.min_w(move || {
                relative(if clip.is_some_and(|c| c.0.get()) {
                    width
                } else {
                    0.
                })
            })
        })
        .when_some(mark, |v, mark| {
            v.pt(move || px(if mark.with(Option::is_some) { 14. } else { 0. }))
        })
        .child(content)
        .children(mark.filter(|_| !picture).map(|mark| {
            dynamic(move || {
                mark.with(|mark| Some(reaction_mark(hold, mine, mark.as_ref()?, channel && !mine)))
            })
        }));
    view()
        .when(mine, |v| v.items_end())
        .when(!mine, |v| v.items_start())
        .child(hold.bind(frame))
        .into_element()
}

fn discord(open: Open, entry: u32, m: &DiscordChatLine, mark: Option<Mark>) -> AnyElement {
    let hold = Hold::new(open, Some(entry), m.owner, m.text.clone(), None, mark);
    let bubble = bubble(
        hold,
        m.owner,
        chat_frame(m.owner).child(
            text(m.text.clone())
                .text_size(BODY)
                .line_height(px(22.))
                .text_color(ink),
        ),
        mark,
        false,
        true,
    );
    if m.owner {
        return bubble.into_element();
    }
    let name = if m.bot {
        format!("{} · Bot", m.name)
    } else {
        m.name.clone()
    };
    let member = m.member_avatar_url.clone();
    let account = m.avatar_url.clone();
    let failed = signal(false);
    view()
        .flex_row()
        .items_start()
        .gap(SIBLING)
        .child(
            avatar()
                .rounded(px(14.))
                .overflow_hidden()
                .fallback_class("items-center justify-center bg-muted text-foreground text-xs")
                .name(m.name.clone())
                .src(move || {
                    if failed.get() {
                        account.clone()
                    } else {
                        member.clone().or_else(|| account.clone())
                    }
                    .map(ImageSrc::from)
                })
                .on_status_change(move |status: &nsh_base::AvatarStatus| {
                    if *status == nsh_base::AvatarStatus::Error {
                        failed.set(true);
                    }
                })
                .size(px(28.))
                .mt(px(22.)),
        )
        .child(
            view()
                .flex_1()
                .gap(PART)
                .child(text(name).text_size(SMALL).text_color(quiet).truncate())
                .child(bubble),
        )
        .into_element()
}
#[cfg(test)]
pub(crate) mod tests {
    use nsh_core::prelude::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::{DragOptions, Headless};
    use rho_mobile_core::{
        BotChat, BotChatRow, Client, Composing, SessionTimeline, SessionWriter, TimelineRow,
        TurnState,
    };
    use std::sync::Arc;

    pub(crate) fn choose(app: &mut Headless, label: &str) -> Result<(), String> {
        for node in app.screen().layout_nodes() {
            let selector = format!("view:{}", node.id);
            let Ok(Some(menu)) = app.screen().native_component(&selector) else {
                continue;
            };
            if menu.name.as_ref() != nsh_core::platform::MENU_BUTTON_COMPONENT {
                continue;
            }
            if let Some(item) = menu.props["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["label"] == label)
            {
                return app.native_event(&selector, "select", item["id"].clone());
            }
        }
        Err(format!("No menu item {label}"))
    }

    #[component]
    fn Activity() -> impl IntoElement {
        let shown = signal(true);
        let typing = signal(false);
        let visible = move || shown.get() && lifecycle() == super::Lifecycle::Active;
        view()
            .child(dynamic(move || {
                super::indicator(
                    if typing.get() {
                        super::Activity::Typing
                    } else {
                        super::Activity::Working
                    },
                    Default::default,
                    visible,
                )
            }))
            .child(text("Visibility").on_press(move || shown.update(|v| *v = !*v)))
            .child(text("Type").on_press(move || typing.set(true)))
    }

    #[test]
    fn activity_only_moves_while_visible_and_motion_is_allowed() -> Result<(), String> {
        use std::{
            sync::atomic::{AtomicUsize, Ordering},
            time::Duration,
        };
        let mut app = Headless::start(EngineConfig::new(Root::of::<Activity>())).unwrap();
        let changes = Arc::new(AtomicUsize::new(0));
        let seen = changes.clone();
        // Headless does not decode raw images. Deliver the load event the native view sends.
        let control = app.engine().control();
        app.observe(move |_, batch| {
            for item in &batch.items {
                if let nsh_core::MountItem::Image { id, .. } = item {
                    control.dispatch_event(
                        *id,
                        nsh_core::EventKind::Load,
                        nsh_core::EventPayload::Image(Default::default()),
                    );
                }
            }
            seen.fetch_add(batch.items.len(), Ordering::Relaxed);
        });
        let moves = |app: &mut Headless| -> Result<bool, String> {
            app.wait(Duration::from_millis(100))?;
            changes.store(0, Ordering::Relaxed);
            app.wait(Duration::from_millis(200))?;
            Ok(changes.load(Ordering::Relaxed) > 0)
        };
        for label in ["Working", "Typing"] {
            if label == "Typing" {
                app.press("text:Type")?;
            }
            app.wait_for(&format!("label:{label}"))?;
            assert!(moves(&mut app)?, "{label} is still");
            app.press("text:Visibility")?;
            assert!(!moves(&mut app)?, "hidden {label} still moves");
            app.press("text:Visibility")?;
            app.set_environment("reduce motion", |e| e.reduce_motion = true)?;
            assert!(!moves(&mut app)?, "{label} ignores Reduce Motion");
            app.set_environment("motion", |e| e.reduce_motion = false)?;
            assert!(moves(&mut app)?, "{label} did not resume");
        }
        Ok(())
    }

    #[component]
    fn Typing() -> impl IntoElement {
        use crate::portrait::Portrait;
        use rho_mobile_core::{BotFace, BotLook};
        let look = signal(None);
        let recolor = move || {
            look.set(Some(BotLook {
                shape: "ghost".into(),
                body: "#e5484d".into(),
                eyes: "#ffffff".into(),
                material: "flat".into(),
                depth: 6,
            }))
        };
        view()
            .child(super::indicator(
                super::Activity::Typing,
                move || look.with(|look| Portrait::from_bot(BotFace::Cat, look.as_ref())),
                || true,
            ))
            .child(text("Recolor").on_press(recolor))
    }

    /// A bot without a look of its own has its face's color, and a new look
    /// reaches the dots of a post it is already typing.
    #[test]
    fn typing_dots_have_the_bots_color_as_it_changes() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Typing>())).unwrap();
        let dots = |app: &Headless| -> Result<Vec<_>, String> {
            let screen = app.screen();
            let nodes = screen.layout_nodes();
            let dots = nodes.iter().filter(|node| node.bounds.size.width == px(6.));
            dots.map(|node| {
                let style = screen.view_style(&format!("view:{}", node.id))?;
                Ok(style.and_then(|style| style.background_color))
            })
            .collect()
        };
        app.wait_for("label:Typing")?;
        assert_eq!(dots(&app)?, [Some(0xf8a0_1cff); 3], "the cat's");
        app.press("text:Recolor")?;
        assert_eq!(dots(&app)?, [Some(0xe548_4dff); 3], "the look's");
        Ok(())
    }

    #[component]
    fn Chat() -> impl IntoElement {
        fixture(true)
    }

    #[component]
    fn BeforeRoster() -> impl IntoElement {
        fixture(false)
    }

    fn fixture(known: bool) -> impl IntoElement {
        let open = crate::session::Open::new(
            signal_with(Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "chat".into(),
        );
        open.timeline.set(Some(SessionTimeline {
            rows: vec![TimelineRow::Agent {
                entry: 0,
                text: "Check the forecast".into(),
            }],
            bot_chat: known.then_some(BotChat {
                header: None,
                rows: vec![
                    BotChatRow::Post {
                        reaction: None,
                        at: None,
                        entry: 1,
                        text: "Clear skies".into(),
                        mentions: String::new(),
                        arrived: false,
                    },
                    BotChatRow::Post {
                        reaction: None,
                        at: None,
                        entry: 3,
                        text: "[Forecast](https://example.org/weather)".into(),
                        mentions: String::new(),
                        arrived: false,
                    },
                    BotChatRow::Person {
                        entry: 4,
                        at: None,
                        images: vec![],
                        files: vec![],
                        reaction: None,
                        text: "[Launch](other-app://weather)".into(),
                    },
                    BotChatRow::Discord {
                        entry: 5,
                        folded: 1,
                        older_left_out: false,
                        approval: None,
                        reaction: None,
                        messages: ["Sunrise", "Sunset"]
                            .map(|text| super::DiscordChatLine {
                                owner: true,
                                name: String::new(),
                                text: text.into(),
                                bot: false,
                                avatar_url: None,
                                member_avatar_url: None,
                            })
                            .into(),
                    },
                    BotChatRow::Ending {
                        entry: 2,
                        text: "Stopped".into(),
                        failed: false,
                    },
                ],
                activity: None,
            }),
            turns: vec![],
            state: TurnState::Failed {
                message: "Connection closed".into(),
            },
            earlier: None,
            inputs: vec![],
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
        }));
        view()
            .flex_1()
            .child(text("Approve").on_press(move || {
                open.timeline.update(|t| {
                    for row in &mut t.as_mut().unwrap().bot_chat.as_mut().unwrap().rows {
                        if let BotChatRow::Discord { approval, .. } = row {
                            *approval = Some("Approved".into());
                        }
                    }
                })
            }))
            .child(super::details(open))
            .child(crate::transcript::transcript(open, element_ref()))
    }

    #[test]
    fn a_failure_before_the_turn_starts_survives_an_older_ending() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Chat>())).unwrap();
        app.wait_for("text:Stopped")?;
        app.wait_for("text:Failed · Connection closed")?;
        Ok(())
    }

    #[test]
    fn reactions_in_a_private_chat() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::picture_chat();
        desk.post("atlas", "Map ready");
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Atlas")?;
        app.press("label:Atlas")?;
        app.wait_for("text:Map ready")?;
        app.long_press("text:Map ready")?;
        app.wait_for("label:More emoji")?;
        app.press("label:thumbs up")?;
        app.wait_for("label:You reacted with 👍")?;
        app.long_press("text:Map ready")?;
        app.wait_for("label:thumbs up")?;
        app.press("label:thumbs up")?;
        app.wait_for_gone(
            "label:You reacted with 👍",
            std::time::Duration::from_secs(5),
        )
    }

    /// Holding any part of a message presses in all of it, and lets go when
    /// the menu opens or the finger lifts. A picture and a quote also take
    /// taps, so the bubble around them hears nothing of the hold itself.
    #[test]
    fn a_held_message_presses_in_until_its_menu_opens() -> Result<(), String> {
        use std::{sync::Mutex, time::Duration};
        let desk = rho_mobile_core::FakeMachine::picture_chat();
        desk.post("atlas", "![Map](plot.png)");
        desk.post("atlas", "Map ready");
        let mut app = crate::tests::phone(&desk, None);
        let scales = Arc::new(Mutex::new(Vec::new()));
        let seen = scales.clone();
        app.observe(move |_, batch| {
            for item in &batch.items {
                if let nsh_core::MountItem::ViewStyle { id, style } = item {
                    seen.lock().unwrap().extend(
                        style
                            .transform
                            .ops()
                            .iter()
                            .filter(|op| op.kind == nsh_core::TransformKind::Scale)
                            .map(|op| (*id, op.value)),
                    );
                }
            }
        });
        // Other bubbles fade behind the menu: follow the one that was pressed.
        let moves = move || {
            let mut all = std::mem::take(&mut *scales.lock().unwrap());
            let pressed = all.first().map(|(id, _)| *id);
            all.retain(|(id, _)| Some(*id) == pressed);
            all.dedup();
            all.into_iter().map(|(_, scale)| scale).collect::<Vec<_>>()
        };
        app.wait_for("label:Atlas")?;
        app.press("label:Atlas")?;
        app.wait_for("text:Map ready")?;
        app.long_press("text:Map ready")?;
        app.press("text:Reply")?;
        app.type_text("id:composer", "Thanks")?;
        app.press("id:send")?;
        app.wait_for("label:Atlas Map ready")?;
        app.wait_for("id:markdown-picture")?;
        for (part, held, menu) in [
            ("label:Map", 300, false),
            ("label:Map", 600, true),
            ("text:Map ready >> nth=0", 600, true),
            ("label:Atlas Map ready", 600, true),
        ] {
            moves();
            let hold = DragOptions::default().hold(Duration::from_millis(held));
            app.drag_and_hold(part, point(px(0.), px(0.)), hold)?;
            if menu {
                app.wait_for("text:Copy message ID")?;
                assert_eq!(moves(), [0.96, 1.], "{part}, finger still down");
            }
            app.drop_held()?;
            app.wait(Duration::from_millis(100))?;
            if menu {
                app.press("text:Copy message ID")?;
            } else {
                assert_eq!(moves(), [0.96, 1.], "{part}, lifted early");
            }
        }
        Ok(())
    }

    /// A picture's name would hide the reason it didn't load from VoiceOver.
    #[test]
    fn a_failed_picture_is_read_by_its_error() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::picture_chat();
        desk.post("atlas", "![Map](plot.png)");
        desk.post("atlas", "![Chart lost](lost.png)");
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Atlas")?;
        app.press("label:Atlas")?;
        app.wait_for("text:Chart lost")?;
        app.wait_for("label:Map")?;
        assert!(!app.screen().matches("label:Chart lost")?);
        Ok(())
    }

    #[test]
    fn a_private_bot_chat_keeps_the_composer() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::two_bots();
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Pine")?;
        app.wait_for("label:Settled")?;
        app.press("label:Pine")?;
        app.wait_for("id:chat-details")?;
        app.wait_for("id:composer")
    }

    /// A private chat nobody opened yet has only a stand-in in the list, with
    /// another id than the session that opens.
    #[test]
    fn the_header_names_a_bot_before_its_first_chat_loads() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::two_bots();
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Pine")?;
        desk.hold(rho_mobile_core::Answers::Attaches);
        app.press("label:Pine")?;
        app.wait_until(
            "the chat asked for",
            std::time::Duration::from_secs(5),
            |_| desk.waiting(rho_mobile_core::Answers::Attaches),
        )?;
        app.wait_until("its face", std::time::Duration::from_secs(5), |screen| {
            screen.layout_nodes().iter().any(|node| {
                node.kind == nsh_core::ViewKind::Image && node.bounds.size.width == px(28.)
            })
        })?;
        assert!(!app.screen().matches("id:chat-details")?, "it loaded");
        desk.release(rho_mobile_core::Answers::Attaches);
        app.wait_for("id:chat-details")
    }

    #[test]
    fn opening_a_chat_pages_past_work_that_hides_the_last_post() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::two_bots();
        desk.save_session("garden", "Garden");
        desk.post("garden", "The gate is open.");
        // Each note fills a replay window. Neither gives the reader a row to scroll.
        for _ in 0..2 {
            desk.deliver("garden", &"notes".repeat(16_384));
        }
        desk.history_pages(rho_mobile_core::HistoryPages::Refused);
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Pine")?;
        app.press("label:Search")?;
        app.type_text("id:search-input", "garden")?;
        app.wait_for("label:/[Gg]arden/")?;
        app.press("label:/[Gg]arden/")?;
        app.wait_for("id:chat-details")?;
        app.wait_for("text:Couldn't load older messages")?;
        desk.history_pages(rho_mobile_core::HistoryPages::Served);
        app.press("text:Retry")?;
        app.wait_for("text:The gate is open.")
    }

    #[test]
    fn a_channel_names_its_bot_and_takes_answers_but_not_prompts() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::two_bots();
        desk.save_session("garden", "Garden");
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Pine")?;
        app.press("label:Search")?;
        app.type_text("id:search-input", "garden")?;
        app.wait_for("label:/[Gg]arden/")?;
        app.press("label:/[Gg]arden/")?;
        app.wait_for("id:chat-details")?;
        assert!(!app.screen().matches("id:composer")?);
        desk.post("garden", "The gate is open.");
        app.wait_for("text:The gate is open.")?;
        app.wait_for("text:Pine")?;
        assert!(!app.screen().matches("id:settings-picker")?);
        choose(&mut app, "Open in Discord")?;
        app.wait_until(
            "channel opened",
            std::time::Duration::from_secs(5),
            |screen| screen.opened_urls() == ["https://discord.com/channels/server/room"],
        )?;
        desk.ask("garden", "Configure the project");
        app.wait_for("id:request")?;
        app.wait(crate::composer::DOUBLE_TAP)?;
        app.press("label:Rust")?;
        app.press("id:request >> label:Send")?;
        let timeout = std::time::Duration::from_secs(5);
        app.wait_for_gone("id:request", timeout)?;
        app.set_environment("background", |e| {
            e.lifecycle = nsh_core::platform::Lifecycle::Background
        })?;
        crate::tests::wait_for_followers(&mut app, &desk, "garden", 0);
        app.set_environment("foreground", |e| {
            e.lifecycle = nsh_core::platform::Lifecycle::Active
        })?;
        crate::tests::wait_for_followers(&mut app, &desk, "garden", 1);
        app.wait_for("id:chat-details")?;
        app.wait_for("text:Pine")?;
        assert!(!app.screen().matches("id:composer")?);
        Ok(())
    }

    // A link can finish replay before the machine tells us this is a bot.
    #[test]
    fn the_transcript_does_not_show_notes_while_waiting_for_the_roster() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<BeforeRoster>())).unwrap();
        app.wait_for("id:transcript")?;
        assert!(!app.screen().matches("text:Check the forecast")?);
        Ok(())
    }

    #[test]
    fn consecutive_bot_posts_group_until_the_person_answers() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Chat>())).unwrap();
        app.wait_for("text:Launch")?;
        let bounds = |name| app.screen().layout(name).unwrap().unwrap().bounds;
        let first = bounds("text:Clear skies");
        let second = bounds("text:Forecast >> nth=0");
        let answer = bounds("text:Launch >> nth=0");
        assert_eq!(second.top() - first.bottom(), px(9. + 4. + 9.));
        assert_eq!(answer.top() - second.bottom(), px(9. + 14. + 9.));
        Ok(())
    }

    #[test]
    fn holding_a_post_offers_copy_and_select_text() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Chat>())).unwrap();
        app.wait_for("text:Clear skies")?;
        app.long_press("text:Clear skies")?;
        app.wait_for("text:Copy text")?;
        assert!(app.screen().matches("text:Select text")?);
        app.press("text:Copy text")?;
        app.wait_until("clipboard", std::time::Duration::from_secs(5), |screen| {
            screen.clipboard() == Some("Clear skies")
        })
    }

    #[test]
    fn links_still_open_without_a_menu() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Chat>())).unwrap();
        app.wait_for("text:Forecast")?;
        app.press("text:Forecast >> nth=1")?;
        assert!(!app.screen().matches("text:Copy text")?);
        app.press("text:Launch >> nth=1")?;
        assert_eq!(app.screen().opened_urls(), ["https://example.org/weather"]);
        Ok(())
    }

    #[test]
    fn approval_keeps_earlier_messages_available_for_copy() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Chat>())).unwrap();
        app.wait_for("text:1 earlier message")?;
        app.press("text:1 earlier message")?;
        app.wait_for("text:Sunrise")?;
        app.press("text:Approve")?;
        app.wait_for("text:Approved")?;
        assert!(app.screen().matches("text:Sunrise")?);
        app.long_press("text:Sunset")?;
        app.wait_for("text:Copy text")?;
        app.press("text:Copy text")?;
        assert_eq!(app.screen().clipboard(), Some("Sunset"));
        Ok(())
    }

    #[test]
    fn notes_are_only_in_details() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Chat>())).unwrap();
        app.wait_for("id:transcript")?;
        assert!(app.screen().layout("text:Check the forecast")?.is_none());
        app.wait_for("text:Clear skies")?;
        choose(&mut app, "Show details")?;
        app.wait_for("text:Check the forecast")?;
        Ok(())
    }

    /// A screenshot from a tool is not a message the bot sent. It belongs
    /// only in Details, where it can still be opened and dismissed.
    #[test]
    fn tool_pictures_stay_in_details() -> Result<(), String> {
        let desk = rho_mobile_core::FakeMachine::two_bots();
        let mut app = crate::tests::phone(&desk, None);
        app.wait_for("label:Pine")?;
        app.wait_for("label:Settled")?;
        app.press("label:Pine")?;
        app.wait_for("id:composer")?;
        app.type_text("id:composer", "pictures")?;
        app.press("id:send")?;
        app.wait_for("label:Send")?;
        assert_eq!(app.screen().count("id:picture-tile")?, 0);
        choose(&mut app, "Show details")?;
        app.wait_for("label:Image 1")?;
        app.press("label:Image 1")?;
        app.wait_for("label:Close")?;
        app.press("label:Close")?;
        app.press("id:done")?;
        app.wait_for_gone("id:done", std::time::Duration::from_secs(5))?;
        assert_eq!(app.screen().count("id:picture-tile")?, 0);
        Ok(())
    }
}
