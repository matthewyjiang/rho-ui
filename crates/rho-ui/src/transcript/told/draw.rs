//! The lines of what the session was told, as [`super`] says them.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{PopupMenu, PopupMenuItem},
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Context, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window,
};
use rho_ui_core::{Entry, Urgency};

use super::{
    super::{
        find::{CardPart, Field},
        messaged::{aside, mark, SMALL},
        Transcript,
    },
    Block, Contact, News, Posts, NAMED,
};
use crate::{
    design::{self, space},
    link::{Link, OpenHandler},
    menus::DropdownMenu as _,
};

impl News {
    fn icon(&self, id: String, transcript: &Transcript, cx: &App) -> AnyElement {
        match &self.session {
            Some(session) => mark(id, session, SMALL, &transcript.links, cx),
            None => (Icon::new(self.icon).xsmall())
                .flex_shrink_0()
                .into_any_element(),
        }
    }
}

impl Transcript {
    /// The lines of the block at `row`, of entry `ix`, or a plain notice's.
    pub(in crate::transcript) fn render_told(
        &self,
        row: usize,
        ix: usize,
        entries: &[Entry],
        open: &OpenHandler,
        cx: &App,
    ) -> Option<AnyElement> {
        if let Some(block) = self.block(row, entries) {
            let line = |n, verb, whom: &[Contact]| {
                (!whom.is_empty())
                    .then(|| self.exchange_line((ix, n), verb, whom, entries, open, cx))
            };
            return Some(
                v_flex()
                    .w_full()
                    .children(line(0, "Messaged".into(), &block.to))
                    .children(line(1, block.verb(), &block.from))
                    .when(!block.news.is_empty(), |lines| {
                        lines.child(self.news_line(ix, &block, open, cx))
                    })
                    .children(
                        (block.posts.as_ref()).map(|posts| self.posts_line(ix, posts, open, cx)),
                    )
                    .into_any_element(),
            );
        }
        let Entry::Notice(notice) = &entries[ix] else {
            return None;
        };
        let id = format!("told-{}", self.ix(ix));
        let said = SharedString::from(notice.title().to_owned());
        let marks = (self.find).marks(self.ix(ix), Field::Card(0, CardPart::Text), cx);
        let text = div().min_w_0().text_center();
        let urgent = notice.urgency() == Urgency::NeedsYou;
        if notice.description().is_none() {
            let line = aside(id, &said, cx).py(space::PART);
            return Some(
                line.child(text.child(marks.text(said, cx)))
                    .into_any_element(),
            );
        }
        let open = Rc::clone(open);
        let button = Button::new(SharedString::from(id))
            .custom(design::quiet(cx))
            .small()
            .max_w_full()
            .accessibility_label(said.clone())
            .child(
                (text.truncate().text_xs())
                    .when(urgent, |text| text.text_color(cx.theme().danger))
                    .child(marks.label(said, cx)),
            )
            .on_click(move |_, window, cx| open(&Link::News(ix, 0), window, cx));
        Some(centered(button))
    }

    fn posts_line(&self, ix: usize, posts: &Posts, open: &OpenHandler, cx: &App) -> AnyElement {
        let (verb, name) = (super::post_verb(posts), self.channel(&posts.channel));
        let label = format!("{verb} {name}");
        let field = Field::Card(0, CardPart::Text);
        let name = self.find.marks(self.ix(ix), field, cx).label(name, cx);
        let open = Rc::clone(open);
        let button = Button::new(SharedString::from(format!("posted-{}", self.ix(ix))))
            .custom(design::quiet(cx))
            .small()
            .max_w_full()
            .accessibility_label(label)
            .child(
                h_flex()
                    .min_w_0()
                    .text_xs()
                    .when(posts.failed, |line| line.text_color(cx.theme().danger))
                    .child(
                        Icon::new(Lucide::Send)
                            .xsmall()
                            .flex_shrink_0()
                            .mr(space::SIBLING),
                    )
                    .child(format!("{verb} "))
                    .child(div().min_w_0().truncate().child(name)),
            )
            .on_click(move |_, window, cx| open(&Link::Posts(ix), window, cx));
        centered(button)
    }

    fn news_line(&self, ix: usize, block: &Block, open: &OpenHandler, cx: &App) -> AnyElement {
        let id = format!("news-{}", self.ix(ix));
        let danger = cx.theme().danger;
        let shown = block.listed().enumerate().map(|(n, (news, name))| {
            let field = Field::Card(n + 2, CardPart::Text);
            let name = self.find.marks(self.ix(ix), field, cx).label(name, cx);
            h_flex()
                .min_w_0()
                .max_w(rems(16.))
                .gap(space::PART)
                .when(news.urgent, |news| news.text_color(danger))
                .child(news.icon(format!("{id}-mark-{n}"), self, cx))
                .child(div().min_w_0().truncate().child(name))
        });
        let more = block.news.len().saturating_sub(NAMED);
        let more = (more > 0).then(|| div().flex_shrink_0().child(format!("+{more}")));
        let whole: Vec<&str> = block.news.iter().map(|news| news.whole.as_ref()).collect();
        let button = Button::new(SharedString::from(id.clone()))
            .custom(design::quiet(cx))
            .small()
            .max_w_full()
            .accessibility_label(whole.join(", "))
            .child(
                h_flex()
                    .min_w_0()
                    .gap(space::GROUP)
                    .text_xs()
                    .children(shown)
                    .children(more),
            );
        let line = if let [news] = &*block.news {
            let (open, link) = (Rc::clone(open), news.link.clone());
            button
                .tooltip(news.whole.clone())
                .when_some(link, |button, link| {
                    button.on_click(move |_, window, cx| open(&link, window, cx))
                })
                .into_any_element()
        } else {
            let news: Rc<[News]> = block.news.as_slice().into();
            let (open, links) = (Rc::clone(open), self.links.clone());
            let list = move |mut menu: PopupMenu, _: &mut Window, _: &mut Context<'_, _>| {
                for (n, news) in news.iter().cloned().enumerate() {
                    let (open, links) = (Rc::clone(&open), links.clone());
                    let (whole, link) = (news.whole.clone(), news.link.clone());
                    let item = PopupMenuItem::element(move |_, cx| {
                        let icon = match &news.session {
                            Some(session) => {
                                mark(format!("news-mark-{n}"), session, SMALL, &links, cx)
                            }
                            None => Icon::new(news.icon).small().into_any_element(),
                        };
                        h_flex()
                            .max_w(rems(20.))
                            .gap(space::SIBLING)
                            .text_sm()
                            .when(news.urgent, |row| row.text_color(cx.theme().danger))
                            .child(icon)
                            .child(div().min_w_0().truncate().child(news.whole.clone()))
                    });
                    let item = item.accessibility_label(whole);
                    menu = menu.item(item.on_click(move |_, window, cx| {
                        let Some(link) = link.clone() else {
                            return;
                        };
                        // Once the list gave the keyboard back to the line.
                        let open = Rc::clone(&open);
                        window.defer(cx, move |window, cx| open(&link, window, cx));
                    }));
                }
                menu
            };
            button
                .dropdown_menu_with_anchor(Anchor::BottomCenter, list)
                .into_any_element()
        };
        centered(line)
    }
}

/// `line` in the middle.
fn centered(line: impl IntoElement) -> AnyElement {
    h_flex()
        .w_full()
        .justify_center()
        .child(line)
        .into_any_element()
}
