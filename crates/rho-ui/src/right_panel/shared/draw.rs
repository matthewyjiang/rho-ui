//! How the Shared tab draws.

use chrono::{Local, NaiveDate};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    list::ListItem,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, ElementExt as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, list, rems, AnyElement, App, Context, Div, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, Pixels, Rems, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{shared::Shared, text_links::FileUrl};

use super::{
    lines::{Above, Item, Kind, Line, RowId},
    Older, SharedSurface,
};
use crate::{
    attachments::file_icon,
    decoded::{self, Shape},
    design::{space, CHROME, FIELD, TOOL},
    held_menu::HeldMenuExt as _,
    link_menu::host_of,
    menus::{self, DropdownMenu as _},
    motion,
    on_reach::{OnReach, Reach},
    pictures::Load,
    pr_mark::state_shown,
    right_panel::message,
    row_keys, segmented, time,
    transcript::link_icon,
    work::Disclosure,
    FindInTranscript,
};

/// Between the tab's edges and what it shows.
const INSET: Rems = Rems(1.);
/// The least a picture is wide, which three keep at the panel's default
/// width.
const TILE_LEAST: Rems = Rems(6.25);
/// How tall a picture is, whatever its own shape.
const TILE_HEIGHT: Rems = Rems(5.25);

/// The room around a picture and its name, half the gap to the next.
const TILE_PAD: Rems = space::PART;

/// What a row and its action share, which shows as the pointer is on it.
const ROW_GROUP: &str = "shared-row";

/// More than fit the widest screen.
const COLUMNS_MOST: usize = 64;

/// How many pictures stand side by side in a tab `width` wide.
pub(super) fn columns(width: Pixels, cx: &App) -> usize {
    let rem = cx.theme().font_size;
    let gap = space::SIBLING.to_pixels(rem);
    let room = width - INSET.to_pixels(rem) * 2. + gap;
    let tile = TILE_LEAST.to_pixels(rem) + gap;
    (1..=COLUMNS_MOST)
        .take_while(|count| tile * *count <= room)
        .last()
        .unwrap_or(1)
}

impl Render for SharedSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.drawn.clear();
        self.note_place();
        self.sync(cx);
        self.follow_keyboard(window, cx);
        let body = if self.lines.is_empty() {
            let text = if !self.list.has_begun() {
                ""
            } else if self.query.is_empty() {
                self.kind.none()
            } else {
                "No matches"
            };
            let empty = div().id("shared-empty").test_support().size_full();
            empty.child(message(text, None)).into_any_element()
        } else {
            self.render_list(window, cx)
        };
        let surface = cx.weak_entity();
        let tab = v_flex()
            .size_full()
            .on_action(cx.listener(|this, _: &FindInTranscript, window, cx| this.find(window, cx)))
            // Before the list asks for its first line, also as it is resized.
            .on_prepaint(move |bounds, _, cx| {
                let _ = surface.update(cx, |this, cx| this.measure(bounds.size.width, cx));
            })
            .child(self.menu.clone())
            .child(self.render_controls(window, cx))
            .child(div().flex_1().min_h_0().child(body));
        div().id("shared").test_support().size_full().child(tab)
    }
}

impl SharedSurface {
    fn render_controls(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Div {
        let field = Input::new(&self.search(window, cx))
            .with_size(FIELD)
            .aria_label("Filter shared items")
            .prefix(Icon::new(Lucide::Search).small())
            .cleanable(true);
        let field = div().id("shared-filter").test_support().child(field);
        v_flex()
            .flex_shrink_0()
            .gap(space::SIBLING)
            .px(INSET)
            .pt(space::GROUP)
            .child(row_keys::listen(field, Self::row_key, cx))
            .child(self.render_kinds(window, cx))
    }

    /// The kinds side by side, or where they don't fit, in a menu.
    fn render_kinds(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let room = self.width - INSET.to_pixels(window.rem_size()) * 2.;
        let labels = Kind::ALL.map(Kind::label);
        let current = self.kind;
        // Until its width is known the tab takes no click either.
        if self.width > Pixels::ZERO && !segmented::fits(labels, room, window, cx) {
            let surface = cx.weak_entity();
            let menu = Button::new("shared-kinds")
                .outline()
                .with_size(CHROME)
                .label(current.label())
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    Kind::ALL.into_iter().fold(menu, |menu, kind| {
                        let surface = surface.clone();
                        let choice = menus::choice(kind.label()).checked(kind == current);
                        menu.item(choice.on_click(move |_, _, cx| {
                            let _ = surface.update(cx, |this, cx| this.choose(kind, cx));
                        }))
                    })
                });
            return h_flex().child(menu).into_any_element();
        }
        let items: Vec<_> = Kind::ALL
            .into_iter()
            .map(|kind| {
                let pick = cx.listener(move |this, _, _, cx| this.choose(kind, cx));
                let id = format!("shared-kind-{}", kind.id());
                segmented::item(id, kind.label(), (kind, current), Some(pick), window, cx)
                    // Grown from its content, as `segmented::fits` measures.
                    .flex_grow(1.)
            })
            .collect();
        segmented::group("shared-kinds", "Show", items)
            .w_full()
            .into_any_element()
    }

    fn render_list(&self, window: &Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let render =
            cx.processor(|this: &mut Self, at: usize, _: &mut Window, cx| this.render_line(at, cx));
        let page = div()
            .id("shared-list")
            .test_support()
            .aria_label("Shared")
            .relative()
            .size_full()
            .on_key_down(cx.listener(Self::list_key))
            .child(list(self.scroll.clone(), render).size_full());
        self.cursor
            .list(page, Self::row_key, window, cx)
            .vertical_scrollbar(&self.scroll)
            .into_any_element()
    }

    fn render_line(&mut self, at: usize, cx: &mut Context<'_, Self>) -> AnyElement {
        let Some(line) = self.lines.get(at).cloned() else {
            return div().into_any_element();
        };
        let drawn = match line {
            Line::Day(above, day) => day_heading(above, day, cx),
            Line::Tiles(above, items) => self.render_tiles(above, &items, cx),
            Line::Row(above, item) => div()
                .pt(room(above))
                .px(space::SIBLING)
                .child(self.render_row(&item, cx)),
            Line::More(day, fold) => div()
                .px(space::SIBLING)
                .child(self.render_more(day, fold, cx)),
            Line::Older => self.render_older(cx),
        };
        let is_last = at + 1 == self.lines.len();
        drawn
            .when(is_last, |line| line.pb(INSET))
            .into_any_element()
    }

    /// Pictures side by side, each as wide as one of a full line.
    fn render_tiles(&mut self, above: Above, items: &[Item], cx: &mut Context<'_, Self>) -> Div {
        let columns = columns(self.width, cx);
        let tiles: Vec<_> = items
            .iter()
            .map(|item| self.render_tile(item, cx))
            .collect();
        let blank = columns.saturating_sub(tiles.len());
        h_flex()
            .w_full()
            .items_start()
            // Each has half the gap around it, where its highlight goes.
            .px(Rems(INSET.0 - TILE_PAD.0))
            // To those over it, twice as far as to those beside it, as the
            // names are between.
            .pt(if above == Above::Same {
                space::SIBLING
            } else {
                room(above)
            })
            .children(tiles)
            .children((0..blank).map(|_| div().flex_1().min_w_0()))
    }

    fn render_tile(&mut self, item: &Item, cx: &mut Context<'_, Self>) -> AnyElement {
        let name = SharedString::from(item.name());
        let muted = cx.theme().muted_foreground;
        self.drawn.insert(item.key.clone());
        let load = self.picture(item, cx);
        let is_read = matches!(load, Some(Load::Read(_)));
        let (shown, why) = match (load, &item.shared.what) {
            (Some(Load::Read(preview)), what) => {
                let shape = Shape {
                    fit: ObjectFit::Cover,
                    radius: cx.theme().radius,
                };
                let image = if let Shared::Picture { src: path } | Shared::Video { path } = what {
                    self.slot(path).image(&preview, shape).into_any_element()
                } else {
                    let image = preview.image();
                    decoded::near(move |_, _| {
                        decoded::playing(&image, shape, decoded::broken).into_any_element()
                    })
                    .size_full()
                    .into_any_element()
                };
                (Some(image), None)
            }
            // It may play all the same, or the click says why not.
            (Some(Load::Failed(_) | Load::Unread(_)), Shared::Video { .. }) => {
                (Some(glyph(Lucide::Film)), None)
            }
            (Some(Load::Failed(why)), _) => (Some(glyph(Lucide::ImageOff)), Some(why)),
            (Some(Load::Unread(why)), _) => {
                let why = format!("{why} Click to retry.");
                (Some(glyph(Lucide::ImageOff)), Some(why.into()))
            }
            (Some(Load::Reading | Load::Held(_)) | None, _) => (None, None),
        };
        let plays = matches!(item.shared.what, Shared::Video { .. }) && is_read;
        let reach = Reach::new(ROW_GROUP);
        let action = div()
            .absolute()
            .top(space::PART)
            .right(space::PART)
            .child(self.render_action(item, &reach, cx));
        // A white screenshot has no edge of its own on a white page.
        let edge = div()
            .absolute()
            .inset_0()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border);
        let picture = div()
            .relative()
            .w_full()
            .h(TILE_HEIGHT)
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .bg(cx.theme().secondary)
            .text_color(muted)
            .children(shown)
            .children(plays.then(|| play_mark(cx)))
            .child(action)
            .child(edge);
        let id = item.id();
        // Kit has no grid of pictures that the keyboard walks: each is one
        // of the list's rows.
        let tile = v_flex()
            .id(id)
            .test_support()
            .aria_label(name.clone())
            .flex_1()
            .min_w_0()
            .p(TILE_PAD)
            .gap(rems(0.375))
            .text_xs()
            .line_height(rems(1.))
            .cursor_pointer()
            .rounded(cx.theme().radius)
            .when_some(why, |tile, why| {
                tile.tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx))
            })
            .on_click({
                let item = item.clone();
                cx.listener(move |this, event, window, cx| this.open(&item, event, window, cx))
            })
            .child(picture)
            .child(div().w_full().child(name));
        self.finish(tile, reach, item, cx)
    }

    fn render_row(&self, item: &Item, cx: &Context<'_, Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let name = SharedString::from(item.name());
        let around = item.shared.around.clone();
        let (icon, place) = match &item.shared.what {
            Shared::Page { url } => {
                let icon = link_icon(url).unwrap_or_else(|| Icon::new(Lucide::Globe));
                // An address as the name begins with its host.
                let host = item.shared.title.as_ref().map(|_| host_of(url));
                (icon.text_color(muted), host)
            }
            Shared::PullRequest { id, .. } => {
                let number = format!("{} #{}", id.name, id.number);
                if let Some(pr) = &item.pull_request {
                    let (word, icon, color) = state_shown(pr.state, cx.theme());
                    let icon = Icon::new(icon).text_color(color);
                    (icon, Some(format!("{number} · {word}")))
                } else {
                    let place = (name != id.to_string()).then_some(number);
                    (Icon::new(Lucide::GitPullRequest).text_color(muted), place)
                }
            }
            Shared::File { url, name } => {
                let path = FileUrl::parse(url).map(|file| file.path);
                let folder = path.as_deref().and_then(|path| {
                    let (folder, _) = path.rsplit_once(['/', '\\'])?;
                    (!folder.is_empty()).then(|| folder.to_owned())
                });
                (Icon::new(file_icon(name)).text_color(muted), folder)
            }
            Shared::Picture { .. } | Shared::Pasted(_) | Shared::Video { .. } => {
                (Icon::new(Lucide::Image).text_color(muted), None)
            }
        };
        // Its pull request's state says more than the sentence.
        let around = item.pull_request.is_none().then_some(around);
        let under: Vec<String> = [place, around]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect();
        let under = SharedString::from(under.join(" · "));
        let id = item.id();
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .gap(rems(0.125))
            .child(div().w_full().child(name.clone()))
            .when(!under.is_empty(), |text| {
                let under = div().w_full().text_xs().text_color(muted).child(under);
                text.child(under.line_height(rems(1.)).line_clamp(2))
            });
        let reach = Reach::new(ROW_GROUP);
        let shows = self.shows_action(item);
        let clock = item.shared.at.map(|at| {
            let clock = div().text_xs().text_color(muted).line_height(rems(1.25));
            clock
                .map(|clock| {
                    if shows {
                        clock.opacity(0.)
                    } else {
                        clock.group_hover(ROW_GROUP, |clock| clock.opacity(0.))
                    }
                })
                .child(time::clock(at))
        });
        // In the clock's place, and taller than its line.
        let action = div()
            .absolute()
            .right_0()
            .top(rems(-0.125))
            .child(self.render_action(item, &reach, cx));
        let end = div()
            .relative()
            .flex_shrink_0()
            .min_w(rems(1.5))
            .children(clock)
            .child(action);
        let open = item.clone();
        let row = ListItem::new(id)
            .w_full()
            .min_w_0()
            .p(space::SIBLING)
            .py(rems(0.375))
            .text_sm()
            .rounded(cx.theme().radius)
            .accessibility_label(name)
            .on_click(cx.listener(move |this, event, window, cx| {
                this.open(&open, event, window, cx);
            }))
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(space::SIBLING)
                    .line_height(rems(1.25))
                    .child(icon.small().flex_shrink_0().mt_0p5())
                    .child(text)
                    .child(end),
            );
        self.finish(row, reach, item, cx)
    }

    /// `row`, of `item`, with its menu and the keyboard's highlight, as it
    /// comes in.
    fn finish<E>(&self, row: E, reach: Reach, item: &Item, cx: &Context<'_, Self>) -> AnyElement
    where
        E: gpui_kit::StatefulInteractiveElement + gpui_kit::ParentElement + gpui_kit::Styled,
        E: IntoElement + 'static,
    {
        let row = self.cursor.mark(row, &RowId::Item(item.key.clone()), cx);
        let (surface, of) = (cx.weak_entity(), item.clone());
        let row = row.held_menu(&self.menu, move |menu, window, cx| {
            let mut menu = Some(menu);
            let filled = surface.update(cx, |this, cx| {
                menu.take()
                    .map(|menu| this.fill_menu(&of, menu, window, cx))
            });
            filled.ok().flatten().or(menu).expect("a menu")
        });
        let entering = self.is_entering(&item.key, cx) && self.is_at_start;
        let id = item.id();
        let row = reach.row(id.clone(), div().w_full().child(row));
        let row = div().flex_1().min_w_0().child(row);
        if entering {
            motion::enter(SharedString::from(format!("{id}-enter")), row, cx).into_any_element()
        } else {
            row.into_any_element()
        }
    }

    /// Whether `item`'s action shows without the pointer: the keyboard is at
    /// it, or the chat is on its way there.
    fn shows_action(&self, item: &Item) -> bool {
        let at = self.cursor.at().filter(|_| self.cursor.has_keyboard());
        self.goes_to(&item.key) || at == Some(&RowId::Item(item.key.clone()))
    }

    /// Goes to `item` in the chat, or while it is on its way, stops that.
    fn render_action(&self, item: &Item, reach: &Reach, cx: &Context<'_, Self>) -> OnReach {
        let id = item.id();
        let button = Button::new(SharedString::from(format!("{id}-show")))
            .ghost()
            .with_size(TOOL)
            .tab_stop(false);
        let button = if self.goes_to(&item.key) {
            button
                .icon(Spinner::new())
                .accessibility_label("Stop")
                .tooltip("Stop")
        } else {
            button
                .icon(Icon::new(Lucide::MessageSquare))
                .accessibility_label("Show in chat")
                .tooltip("Show in chat")
        };
        let item_shown = item.clone();
        let button = button.on_click(cx.listener(move |this, _, window, cx| {
            // Not the row's own click.
            cx.stop_propagation();
            this.show_in_chat(&item_shown, window, cx);
        }));
        let on_picture = Kind::of(&item.shared.what) == Kind::Media;
        let button = div()
            .rounded(cx.theme().radius)
            .when(on_picture, |it| it.bg(cx.theme().background.opacity(0.8)))
            .child(button);
        let action = OnReach::new(format!("{id}-action"), reach, button);
        action.when(self.shows_action(item), OnReach::newest)
    }

    fn render_more(&self, day: NaiveDate, fold: Disclosure, cx: &Context<'_, Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let chevron = if fold.is_open() {
            Lucide::ChevronDown
        } else {
            Lucide::ChevronRight
        };
        let row = ListItem::new(SharedString::from(format!("shared-more-{day}")))
            .w_full()
            .p(space::SIBLING)
            .py(rems(0.375))
            .rounded(cx.theme().radius)
            .accessibility_label("More pull requests")
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(day, cx)))
            .child(
                h_flex()
                    .gap(space::SIBLING)
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(chevron).small())
                    .child("More pull requests"),
            );
        let row = self.cursor.mark(row, &RowId::More(day), cx);
        row.into_any_element()
    }

    /// The end of what is read, which reads on as it shows.
    fn render_older(&mut self, cx: &mut Context<'_, Self>) -> Div {
        self.read_older(cx);
        let line = h_flex()
            .w_full()
            .justify_center()
            .gap(space::SIBLING)
            .px(INSET)
            .pt(rems(1.5))
            .text_xs()
            .text_color(cx.theme().muted_foreground);
        if matches!(self.older, Older::Failed) {
            let retry = Button::new("shared-retry")
                .ghost()
                .with_size(TOOL)
                .label("Retry")
                .on_click(cx.listener(|this, _, _, cx| this.retry_older(cx)));
            line.child("Couldn't load older items").child(retry)
        } else {
            line.child("Loading older items…")
        }
    }
}

fn room(above: Above) -> Rems {
    match above {
        Above::Nothing => Rems(1.25),
        Above::Day => Rems(2.),
        Above::Heading | Above::Same => Rems(0.),
        Above::Kind => space::GROUP,
    }
}

fn glyph(icon: Lucide) -> AnyElement {
    h_flex()
        .size_full()
        .justify_center()
        .child(Icon::new(icon).large())
        .into_any_element()
}

/// Says that the picture is a video's: on any picture, so in its own colors.
fn play_mark(cx: &App) -> AnyElement {
    let mark = h_flex()
        .id("shared-plays")
        .test_support()
        .size(rems(1.75))
        .justify_center()
        .rounded_full()
        .bg(cx.theme().background.opacity(0.8))
        .text_color(cx.theme().foreground)
        .child(Icon::new(Lucide::Play).small());
    h_flex()
        .absolute()
        .inset_0()
        .justify_center()
        .child(mark)
        .into_any_element()
}

fn day_heading(above: Above, day: NaiveDate, cx: &App) -> Div {
    div()
        .px(INSET)
        .pt(room(above))
        .pb(space::SIBLING)
        .text_xs()
        .line_height(rems(1.))
        .font_semibold()
        .text_color(cx.theme().muted_foreground)
        .child(time::day_name(day, Local::now().date_naive()))
}
