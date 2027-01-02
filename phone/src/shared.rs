//! What was shared in a bot's chat: its links, pull requests, pictures,
//! videos and files, by day, newest first. Which ones, and how they stand, is
//! rho-ui-core's, as on the desktop.

use std::collections::HashSet;

use chrono::{Local, NaiveDate};
use nsh_base::{MenuButtonItem, SheetEvent, button, input, menu_button, sheet, theme};
use nsh_core::{AccessibilityActionDef, prelude::*};
use rho_mobile_core::ImageRef;
use rho_ui_core::{
    chat::SearchLocation,
    shared::{
        Shared, SharedList, Synced, Voice,
        lines::{Above, Fold, Item, Kind, Line, Shown, day_name, lines},
    },
};

use crate::{
    bot_chat::navigation::Search,
    controls,
    design::{
        self, BLOCK, BODY, GROUP, Icon, PART, SIBLING, SMALL, SWAP_MS, XSMALL, icon, ink, quiet,
    },
    images::{self, Picture},
    session::Open,
    transcript,
};

/// The least a picture is wide, which three keep on a small phone.
const TILE_LEAST: f32 = 96.;

/// How much of the window the sheet takes, whatever it shows: choosing a kind
/// then moves nothing but the list.
const HEIGHT: f32 = 0.85;

pub(crate) fn sheet_of(open: Open, search: Search) -> impl IntoElement {
    let close = move || open.shared.set(false);
    sheet()
        .open(move || Some(open.shared.get()))
        .close_on_swipe(true)
        .accessibility_label("Shared")
        .backdrop_style(|s| s.bg(design::backdrop))
        .on_open_change(move |event: &SheetEvent| {
            if let SheetEvent::OpenChange(false, _) = event {
                close();
            }
        })
        .child(when(
            move || open.shared.get(),
            move || Page::new(open, search).draw(),
        ))
}

/// What was read by now.
#[derive(Clone, Default, PartialEq)]
struct Read {
    items: Vec<Item>,
    /// There are messages before those read.
    more: bool,
    /// Until then it has nothing for another reason than that nothing was
    /// shared.
    begun: bool,
}

/// How the messages before those read are.
#[derive(Clone, Copy, PartialEq)]
enum Older {
    /// To be read once the list's end shows.
    Waiting,
    Reading,
    Failed,
}

/// What lies over the list.
#[derive(Clone, PartialEq)]
enum Over {
    /// What can be done with an item.
    Actions(Item),
    /// The clip at this path, by its name.
    Clip(String, String),
}

impl Over {
    fn title(&self) -> String {
        match self {
            Self::Actions(item) => item.name(),
            Self::Clip(name, _) => name.clone(),
        }
    }
}

#[derive(Clone, Copy)]
struct Page {
    /// What is being read belongs to the page, not to the row or the change
    /// in the chat that asked for it.
    owner: Owner,
    open: Open,
    search: Search,
    list: Stored<SharedList>,
    read: Signal<Read>,
    /// Messages are being read apart from the page.
    parsing: Signal<bool>,
    older: Signal<Older>,
    kind: Signal<Kind>,
    query: Signal<String>,
    unfolded: Signal<HashSet<NaiveDate>>,
    over: Signal<Option<Over>>,
}

impl Page {
    fn new(open: Open, search: Search) -> Self {
        let page = Self {
            owner: Owner::current(),
            open,
            search,
            list: stored(SharedList::new(Voice::Replies)),
            read: signal(Read::default()),
            parsing: signal(false),
            older: signal(Older::Waiting),
            kind: signal(Kind::All),
            query: signal(String::new()),
            unfolded: signal(HashSet::new()),
            over: signal(None),
        };
        effect(move || {
            open.timeline.with(|_| ());
            untracked(|| page.sync());
        });
        page
    }

    /// Takes what the chat shows now.
    fn sync(self) {
        let (machine, session) = self.open.target.get_untracked();
        let client = self.open.client.get_untracked();
        match self
            .list
            .with(|list| client.sync_shared(&machine, &session, list))
        {
            Synced::Same => {}
            Synced::Changed => self.show(),
            Synced::Unread(messages) if !self.parsing.get_untracked() => {
                self.parsing.set(true);
                let read = async move {
                    // A long message takes too long to be read between two
                    // frames.
                    let read = tokio::task::spawn_blocking(move || messages.read()).await;
                    self.parsing.set(false);
                    if let Ok(read) = read {
                        self.list.with(|list| list.take(read));
                        self.sync();
                    }
                };
                self.owner.run(|| {
                    spawn(read);
                });
            }
            // It asks again once it is done with the others.
            Synced::Unread(_) => {}
        }
    }

    fn show(self) {
        self.read.set(self.list.with(|list| Read {
            items: list.items().into_iter().cloned().map(Item::new).collect(),
            more: list.earlier().is_some(),
            begun: list.has_begun(),
        }));
    }

    fn read_older(self) {
        let Some((through, voice)) = self
            .list
            .with(|list| Some((list.earlier()?.clone(), list.voice())))
        else {
            return;
        };
        self.older.set(Older::Reading);
        let (machine, session) = self.open.target.get_untracked();
        let client = self.open.client.get_untracked();
        let read = async move {
            let page = client.shared_page(&machine, &session, &through, voice);
            match page.await {
                Ok(page) => {
                    self.list.with(|list| list.add(page));
                    self.show();
                    self.older.set(Older::Waiting);
                }
                Err(_) => self.older.set(Older::Failed),
            }
        };
        self.owner.run(|| {
            spawn(read);
        });
    }

    fn draw(self) -> impl IntoElement {
        let covered = move || self.over.with(Option::is_some);
        let viewer = images::viewer(self.open);
        let title = move || {
            self.over.with(|over| {
                over.as_ref()
                    .map_or_else(|| "Shared".to_owned(), Over::title)
            })
        };
        controls::sheet_frame()
            .h(|| window().height * HEIGHT)
            .child(
                controls::sheet_title_row()
                    .child(when(covered, move || {
                        controls::sheet_back("Back to shared", move || self.over.set(None))
                    }))
                    .child(controls::sheet_title_beside(title, || {
                        controls::sheet_action_width("Done")
                    }))
                    .child(controls::sheet_done(move || self.open.shared.set(false))),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(
                        // It stays under what lies over it, where it was.
                        view()
                            .flex_1()
                            .min_h(px(0.))
                            .accessibility_elements_hidden(covered)
                            .child(self.controls())
                            .child(self.rows()),
                    )
                    .child(dynamic(move || {
                        let over = self.over.get()?;
                        Some(
                            view()
                                .absolute()
                                .size_full()
                                .bg(|| theme().background)
                                .when(!reduce_motion(), |v| {
                                    v.bind_motion(
                                        &motion().entering(
                                            MotionSpec::new(KeyframeTiming::new(SWAP_MS))
                                                .values(MotionChannel::Opacity, [0., 1.]),
                                        ),
                                    )
                                })
                                .child(match over {
                                    Over::Actions(item) => self.actions(item).into_element(),
                                    Over::Clip(_, path) => self.clip(&path).into_element(),
                                }),
                        )
                    })),
            )
            .child(viewer)
    }

    /// The field that narrows the list, and beside it the kinds.
    fn controls(self) -> impl IntoElement {
        let focused = signal(false);
        let field = input()
            .test_id("shared-query")
            .label("Search shared")
            .placeholder("Search")
            .value(self.query)
            .on_change(move |words: &str| self.query.set(words.into()));
        let kinds = menu_button()
            .test_id("shared-kinds")
            .accessibility_label("Filter")
            .min_h(px(44.))
            .flex_row()
            .items_center()
            .gap(PART)
            .items(move || {
                let kinds = Kind::ALL.into_iter();
                let kinds = kinds.map(|kind| {
                    MenuButtonItem::new(kind.id(), kind.label()).checked(kind == self.kind.get())
                });
                kinds.collect::<Vec<_>>()
            })
            .on_select(move |id: &SharedString| {
                let kind = Kind::ALL.into_iter().find(|kind| kind.id() == id.as_ref());
                self.kind.set(kind.unwrap_or(Kind::All));
            })
            .child(
                text(move || self.kind.get().label())
                    .text_size(BODY)
                    .text_color(ink),
            )
            .child(icon(Icon::Open, 16., quiet));
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .flex_shrink_0()
            .gap(GROUP)
            .child(
                controls::search_field(focused, field)
                    .flex_1()
                    .min_w(px(160.)),
            )
            .child(kinds)
    }

    fn rows(self) -> impl IntoElement {
        let shown = computed(move || {
            let query = self.query.get().to_lowercase();
            self.read.with(|read| {
                let mut lines = self.unfolded.with(|open| {
                    lines(
                        &read.items,
                        &Shown {
                            kind: self.kind.get(),
                            query: &query,
                            columns: columns(),
                            open,
                        },
                    )
                });
                if read.more {
                    lines.push(Line::Older);
                }
                lines
            })
        });
        let none = move || shown.with(Vec::is_empty) && self.read.with(|read| read.begun);
        when(none, move || {
            let words = move || {
                if self.query.with(String::is_empty) {
                    self.kind.get().none()
                } else {
                    "No matches"
                }
            };
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .child(controls::row_detail(words))
        })
        .otherwise(move || {
            list(
                move || shown.with(Vec::len),
                move |at| {
                    let line = computed(move || shown.with(|lines| lines.get(at.index()).cloned()));
                    dynamic(move || line.get().map(|line| self.line(line)))
                },
            )
            .test_id("shared-list")
            .flex_1()
            .estimated_item_size(px(56.))
            .fading_edge_length(|| nsh_core::FadingEdge {
                start: GROUP,
                end: px(0.),
            })
            .content_padding_bottom(controls::sheet_bottom)
        })
    }

    fn line(self, line: Line) -> AnyElement {
        match line {
            Line::Day(above, day) => controls::section_heading(day_name(day, today()))
                .font_weight(FontWeight::MEDIUM)
                .pt(room(above))
                .pb(SIBLING)
                .into_element(),
            Line::Tiles(above, items) => self.tiles(above, items).into_element(),
            Line::Row(above, item) => view().pt(room(above)).child(self.row(item)).into_element(),
            Line::More(day, fold) => self.more(day, fold).into_element(),
            Line::Older => self.older().into_element(),
        }
    }

    fn tiles(self, above: Above, items: Vec<Item>) -> View {
        let missing = columns().saturating_sub(items.len());
        view()
            .flex_row()
            .gap(SIBLING)
            .pt(if above == Above::Same {
                SIBLING
            } else {
                room(above)
            })
            .children(items.into_iter().map(|item| self.tile(item)))
            // The last ones are as wide as those above them.
            .children((0..missing).map(|_| view().flex_1()))
    }

    fn tile(self, item: Item) -> View {
        let name = item.name();
        let held = {
            let item = item.clone();
            move || self.hold(&item)
        };
        let picture = match &item.shared.what {
            Shared::Picture { src } => Some(Picture::Ref(ImageRef::File {
                // No message of the page is named, so each cut reads it anew.
                entry: u32::MAX,
                src: src.clone(),
            })),
            Shared::Pasted(pasted) => Some(Picture::Pasted(pasted.clone())),
            _ => None,
        };
        let shown = match picture {
            Some(picture) => images::filling(picture, name.clone(), held, GROUP).into_element(),
            None => {
                let path = item.address().to_owned();
                let title = name.clone();
                view()
                    .role(AccessibilityRole::Button)
                    .focusable(true)
                    .size_full()
                    .rounded(GROUP)
                    .bg(|| theme().secondary)
                    .items_center()
                    .justify_center()
                    .label(format!("Play {name}"))
                    .active(|s| s.opacity(0.65))
                    .on_press(move || {
                        dismiss_keyboard();
                        self.over.set(Some(Over::Clip(title.clone(), path.clone())));
                    })
                    .accessibility_actions(actions)
                    .on_accessibility_action({
                        let held = held.clone();
                        move |_: &str| held()
                    })
                    .on_long_press(held)
                    .child(
                        image(asset!("rows/circle-play.svg"))
                            .size(px(28.))
                            .tint_color(ink),
                    )
                    .into_element()
            }
        };
        view()
            .flex_1()
            .gap(PART)
            .child(
                view().w_full().aspect_ratio(1.).child(shown).child(
                    // A dark screenshot has no edge of its own on a dark page.
                    view()
                        .absolute()
                        .size_full()
                        .rounded(GROUP)
                        .border(px(1.))
                        .border_color(|| theme().border)
                        .pointer_events(PointerEvents::None),
                ),
            )
            .child(
                text(name)
                    .text_size(XSMALL)
                    .line_height(px(16.))
                    .text_color(quiet),
            )
    }

    fn row(self, item: Item) -> impl IntoElement {
        let mark = match &item.shared.what {
            Shared::PullRequest { .. } => Icon::Branch.asset(),
            Shared::File { .. } => asset!("icons/file.svg"),
            _ => Icon::Fetch.asset(),
        };
        let clock = item
            .shared
            .at
            .map(|at| design::clock(at.with_timezone(&Local)));
        // Beside a name in large letters it would leave that no room.
        let (beside, below) = if font_scale() > 1.3 {
            (None, clock)
        } else {
            (clock, None)
        };
        let around = Some(item.shared.around.clone());
        let under: Vec<String> = [below, item.place(), around]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect();
        let name = item.name();
        let held = item.clone();
        view()
            .role(AccessibilityRole::Button)
            .focusable(true)
            .flex_row()
            .min_h(px(48.))
            .py(px(7.))
            .label(name.clone())
            .active(|s| s.opacity(0.65))
            .on_press(move || match &item.shared.what {
                Shared::Page { url } | Shared::PullRequest { url, .. } => {
                    transcript::open_link(url);
                }
                // The phone shows no files.
                _ => self.hold(&item),
            })
            .accessibility_actions(actions)
            .on_accessibility_action({
                let held = held.clone();
                move |_: &str| self.hold(&held)
            })
            .on_long_press(move || self.hold(&held))
            .child(
                // Centered on the name's first line.
                controls::row_icon(image(mark).size(px(20.)).tint_color(quiet))
                    .h(|| px(22.) * font_scale())
                    .justify_center(),
            )
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .child(controls::row_title(name))
                    .children(
                        (!under.is_empty())
                            .then(|| controls::row_detail(under.join(" · ")).number_of_lines(2)),
                    ),
            )
            .children(beside.map(|clock| {
                controls::row_detail(clock)
                    .ml(GROUP)
                    .flex_shrink_0()
                    .line_height(px(22.))
            }))
    }

    fn more(self, day: NaiveDate, fold: Fold) -> impl IntoElement {
        let is_open = fold == Fold::Open;
        button()
            .flex_row()
            .items_center()
            .min_h(px(44.))
            .accessibility_label("More pull requests")
            .expanded(Some(is_open))
            .active(|s| s.opacity(0.65))
            .on_press(move || {
                self.unfolded.update(|open| {
                    if !open.remove(&day) {
                        open.insert(day);
                    }
                });
            })
            .child(controls::row_icon(icon(
                if is_open { Icon::Open } else { Icon::Folded },
                16.,
                quiet,
            )))
            .child(controls::row_detail("More pull requests"))
    }

    /// The list's end, which reads what came before as it comes into view.
    fn older(self) -> impl IntoElement {
        effect(move || {
            if self.older.get() == Older::Waiting {
                untracked(|| self.read_older());
            }
        });
        view().min_h(px(48.)).items_center().justify_center().child(
            when(
                move || self.older.get() == Older::Failed,
                move || {
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        // Large text puts Retry under it.
                        .child(
                            view()
                                .py(px(12.))
                                .child(controls::row_detail("Couldn't load older items")),
                        )
                        .child(
                            button()
                                .min_h(px(44.))
                                .justify_center()
                                .px(GROUP)
                                .accessibility_label("Retry")
                                .active(|s| s.opacity(0.65))
                                .on_press(move || self.older.set(Older::Waiting))
                                .child(text("Retry").text_size(SMALL).text_color(ink)),
                        )
                },
            )
            .otherwise(|| controls::row_detail("Loading…")),
        )
    }

    fn hold(self, item: &Item) {
        dismiss_keyboard();
        self.over.set(Some(Over::Actions(item.clone())));
    }

    fn actions(self, item: Item) -> View {
        let line = |glyph: Icon, label: &'static str| {
            button()
                .flex_row()
                .items_center()
                .min_h(px(52.))
                .accessibility_label(label)
                .active(|s| s.opacity(0.65))
                .child(controls::row_icon(icon(glyph, 20., quiet)))
                .child(controls::row_title(label))
        };
        let copy = match &item.shared.what {
            Shared::Page { .. } | Shared::PullRequest { .. } => Some("Copy link"),
            Shared::Pasted(_) => None,
            _ => Some("Copy path"),
        };
        let address = item.address().to_owned();
        let target = SearchLocation::from(&item.shared.message);
        view()
            .child(line(Icon::Sessions, "Show in chat").on_press(move || {
                self.open.shared.set(false);
                self.search.find(target.clone());
            }))
            .children(copy.map(|label| {
                line(Icon::Copy, label).on_press(move || {
                    drop(set_clipboard_text(address.clone()));
                    self.over.set(None);
                })
            }))
    }

    fn clip(self, path: &str) -> View {
        let height = signal(px(0.));
        view()
            .flex_1()
            .on_layout(move |bounds: &Bounds<Points>| height.set(bounds.size.height))
            .child(transcript::video::alone(self.open, path, height))
    }
}

/// Holding an item, for who uses a screen reader.
pub(crate) fn actions() -> Vec<AccessibilityActionDef> {
    vec![AccessibilityActionDef {
        name: "actions".into(),
        label: Some("Show actions".into()),
    }]
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// How many pictures stand side by side. Large letters need wider names.
fn columns() -> usize {
    let least = px(TILE_LEAST) * font_scale().max(1.);
    let fits = (controls::page_width() + SIBLING) / (least + SIBLING);
    (fits as usize).max(2)
}

/// The room over a line.
fn room(above: Above) -> Points {
    match above {
        Above::Nothing => GROUP,
        Above::Day => BLOCK,
        Above::Heading | Above::Same => px(0.),
        Above::Kind => GROUP,
    }
}

#[cfg(test)]
mod tests {
    use crate::{bot_chat::tests::choose, tests::phone};
    use rho_mobile_core::FakeMachine;

    /// What the bot sent stands in the list, also what comes while it shows,
    /// and a chosen kind leaves the others out.
    #[test]
    fn what_a_chat_shared_is_listed_and_found_again() -> Result<(), String> {
        let desk = FakeMachine::picture_chat();
        desk.post("atlas", "The plan: [Route notes](https://maps.dev/notes)");
        desk.post("atlas", "See https://github.com/o/charts/pull/12");
        let mut app = phone(&desk, None);
        app.wait_for("label:Atlas")?;
        app.press("label:Atlas")?;
        app.wait_for("id:chat-details")?;
        choose(&mut app, "Shared")?;
        app.wait_for("label:Route notes")?;
        app.wait_for("label:o/charts#12")?;
        for n in 1..4 {
            desk.post("atlas", &format!("[Draft {n}](https://maps.dev/{n})"));
        }
        app.wait_for("label:Draft 3")?;
        app.wait_for("label:Draft 1")?;
        // The chat behind the sheet follows its end, far below the message.
        // The list keeps rows out of view, so only their place tells.
        let in_view = |screen: &nsh_testing::Screen| {
            let message = screen.layout("text:The plan: Route notes");
            message
                .is_ok_and(|it| it.is_some_and(|it| it.bounds.top() >= nsh_core::prelude::px(0.)))
        };
        let limit = std::time::Duration::from_secs(5);
        desk.post("atlas", &"A line of the plan.\n\n".repeat(60));
        app.wait_until("the message to leave", limit, |screen| !in_view(screen))?;
        choose(&mut app, "Pull requests")?;
        app.wait_for_gone("label:Route notes", limit)?;
        app.type_text("id:shared-query", "route")?;
        app.wait_for("text:No matches")?;
        choose(&mut app, "Links")?;
        app.wait_for("label:Route notes")?;
        app.long_press("label:Route notes")?;
        app.wait_for("label:Copy link")?;
        app.press("label:Show in chat")?;
        app.wait_for_gone("id:shared-list", limit)?;
        app.wait_until("the message to come", limit, in_view)
    }
}
