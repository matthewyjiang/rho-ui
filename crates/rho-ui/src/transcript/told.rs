//! Design trial, not for merging: what the rail showed, as lines in the
//! middle. Messages from other sessions are one line, the rest another.

use std::{ops::Range, rc::Rc, sync::LazyLock};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{PopupMenu, PopupMenuItem},
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, Context, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Window,
};
use rho_ui_core::{
    Entry, NotificationOutcome as Outcome, NotificationSubject as Subject, Origin, Row as Drawn,
    SessionId, Urgency,
};

use super::{
    child_card,
    messaged::{aside, mark, SMALL},
    Transcript,
};
use crate::{
    design::{self, space},
    menus::DropdownMenu as _,
    rail::{Link, OpenHandler},
};

/// How many parts a line shows before it counts the rest.
const PARTS: usize = 3;

/// Whether this runs as the trial, rather than with the rail.
pub(crate) fn is_trial() -> bool {
    static TRIAL: LazyLock<bool> = LazyLock::new(|| std::env::var_os("NO_RAIL_TRIAL").is_some());
    *TRIAL
}

/// What a click on a part shows.
#[derive(Clone)]
enum Behind {
    Link(Link),
    Nothing,
}

/// One thing a line tells of: an icon and a name.
#[derive(Clone)]
struct Part {
    /// What it is about: a later one about the same replaces it.
    about: String,
    icon: Lucide,
    session: Option<SessionId>,
    name: SharedString,
    /// What happened, in a word, where the icon doesn't say.
    word: &'static str,
    /// All of it, for the tooltip, the list and a screen reader.
    whole: SharedString,
    urgent: bool,
    behind: Behind,
}

/// What an entry that sat on the rail is now.
enum Told {
    From(SessionId, SharedString),
    News(Vec<Part>),
    Says(SharedString),
    Hidden,
}

fn word(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Merged => "merged",
        Outcome::Closed => "closed",
        Outcome::ChecksPassed => "passed",
        Outcome::ChecksFailed | Outcome::Failed => "failed",
        Outcome::ChecksFinished => "checked",
        Outcome::NewCommits => "pushed",
        Outcome::NewComments => "commented",
        Outcome::MergeConflict => "conflicts",
        Outcome::WatchStopped => "unwatched",
        Outcome::Unreadable => "unreadable",
        Outcome::TimedOut => "timed out",
        Outcome::Interrupted => "interrupted",
        _ => "",
    }
}

fn last_part(text: &str) -> SharedString {
    let said = text.split_once(" · ").map_or(text, |(_, said)| said);
    said.to_owned().into()
}

impl Transcript {
    fn told(&self, ix: usize, entries: &[Entry]) -> Option<Told> {
        if !is_trial() {
            return None;
        }
        let part = |icon, name: SharedString| Part {
            about: format!("entry-{ix}"),
            icon,
            session: None,
            whole: name.clone(),
            name,
            word: "",
            urgent: false,
            behind: Behind::Nothing,
        };
        let entry = &entries[ix];
        Some(match entry {
            Entry::Wake(wake) if wake.returned() > 0 => Told::News(
                wake.children(entries)
                    .map(|call| part(Lucide::Bot, child_card::title(call, self.linked(call))))
                    .collect(),
            ),
            Entry::Wake(_) => Told::Hidden,
            Entry::User(message) => match message.origin()? {
                Origin::Session { id, title, .. } => Told::From(
                    id.clone(),
                    title.clone().unwrap_or_else(|| "a session".into()).into(),
                ),
                Origin::Rho(_) => Told::Hidden,
                _ => return None,
            },
            Entry::Notice(notice) if notice.ends_bot_approval() => return None,
            Entry::Notice(notice) if !notice.is_card() => {
                Told::Says(notice.title().to_owned().into())
            }
            Entry::Notice(notice) if notice.items().is_empty() => {
                let mut part = part(Lucide::Bell, notice.title().to_owned().into());
                part.behind = Behind::Link(Link::News(ix));
                Told::News(vec![part])
            }
            Entry::Notice(notice) => {
                let urgent = |item: &_| notice.item_urgency(item) == Urgency::NeedsYou;
                let mut parts = Vec::new();
                for item in notice.items() {
                    let whole = SharedString::from(item.text.clone());
                    let mut part = match &item.subject {
                        Subject::PullRequest { id, url } => {
                            let icon = match item.outcome {
                                Outcome::Merged => Lucide::GitMerge,
                                Outcome::Closed => Lucide::GitPullRequestClosed,
                                _ => Lucide::GitPullRequest,
                            };
                            let mut part = part(icon, format!("#{}", id.number).into());
                            part.about = url.clone();
                            part.whole = format!("{}#{}: {whole}", id.name, id.number).into();
                            part.behind = Behind::Link(Link::PullRequest {
                                id: id.clone(),
                                url: url.clone(),
                            });
                            part
                        }
                        Subject::Session { id } => {
                            let fails = matches!(
                                item.outcome,
                                Outcome::Failed | Outcome::TimedOut | Outcome::Interrupted
                            );
                            let session = SessionId::from(id.clone());
                            if !fails {
                                return Some(Told::From(session, last_part(&item.text)));
                            }
                            let mut part = part(Lucide::MessageSquare, last_part(&item.text));
                            part.whole = whole;
                            part.about = id.to_string();
                            part.behind = Behind::Link(Link::Messages(session.clone(), ix));
                            part.session = Some(session);
                            part
                        }
                        subject => {
                            let (icon, name) = match subject {
                                Subject::Trigger { name } => (Lucide::Zap, name.clone().into()),
                                Subject::Process { .. } => {
                                    (Lucide::SquareTerminal, last_part(&item.text))
                                }
                                Subject::Workflow { .. } => {
                                    (Lucide::Workflow, last_part(&item.text))
                                }
                                Subject::Subagent { .. } => (Lucide::Bot, last_part(&item.text)),
                                _ => (Lucide::Bell, whole.clone()),
                            };
                            let mut part = part(icon, name);
                            part.whole = whole;
                            part.behind = Behind::Link(Link::News(ix));
                            part
                        }
                    };
                    part.word = word(item.outcome);
                    part.urgent = urgent(item);
                    parts.push(part);
                }
                Told::News(parts)
            }
            _ => return None,
        })
    }

    /// The icon and name of the news of entry `ix`, and what opens the
    /// whole of it.
    pub(crate) fn news_of(
        &self,
        ix: usize,
        entries: &[Entry],
    ) -> Option<(Lucide, SharedString, Option<Link>)> {
        let Some(Told::News(parts)) = self.told(ix, entries) else {
            return None;
        };
        let Entry::Notice(notice) = &entries[ix] else {
            return None;
        };
        let whole = match &notice.items().first()?.subject {
            Subject::Process { id } => Some(Link::Output(id.clone())),
            _ => None,
        };
        let part = parts.into_iter().next()?;
        Some((part.icon, part.name, whole))
    }

    fn told_at(&self, row: usize, entries: &[Entry]) -> Option<Told> {
        match self.timeline.rows().get(row)? {
            Drawn::Message(ix) => self.told(*ix, entries),
            Drawn::Work(_) => None,
        }
    }

    /// The rows that came together with `row`, with what lies between them
    /// that a bot's chat leaves out.
    fn told_with(&self, row: usize, entries: &[Entry]) -> Range<usize> {
        let joins = |row: &usize| {
            !matches!(self.told_at(*row, entries), None | Some(Told::Says(_)))
                || self.is_chat_detail(*row, entries)
        };
        let above = (0..row).rev().take_while(joins).count();
        let below = (row..self.timeline.rows().len()).take_while(joins).count();
        row - above..(row + below).max(row + 1)
    }

    /// The news of the run `rows`: one part for each thing it is about, as
    /// it last stood, what needs the person first.
    fn news(&self, rows: Range<usize>, entries: &[Entry]) -> Vec<Part> {
        let mut parts: Vec<Part> = Vec::new();
        for row in rows {
            let Some(Told::News(news)) = self.told_at(row, entries) else {
                continue;
            };
            let from = parts.len();
            for new in news {
                let known = parts.iter().position(|part| part.about == new.about);
                match known {
                    // Of one card, the part that needs the person.
                    Some(at) if at >= from && parts[at].urgent => {}
                    Some(at) if at >= from => parts[at] = new,
                    Some(at) => {
                        parts.remove(at);
                        parts.push(new);
                    }
                    None => parts.push(new),
                }
            }
        }
        parts.sort_by_key(|part| !part.urgent);
        parts
    }

    /// Whether `row` draws nothing: what only Rho needs, or what the lines
    /// of the first of its run have.
    pub(super) fn is_untold(&self, row: usize, entries: &[Entry]) -> bool {
        let tells = |row| {
            matches!(
                self.told_at(row, entries),
                Some(Told::From(..) | Told::News(_))
            )
        };
        match self.told_at(row, entries) {
            None | Some(Told::Says(_)) => false,
            Some(Told::Hidden) => true,
            Some(_) => (self.told_with(row, entries).start..row).any(tells),
        }
    }

    pub(super) fn is_told(&self, row: usize, entries: &[Entry]) -> bool {
        self.told_at(row, entries).is_some()
    }

    /// Whether `row` stays when its turn's work folds: what began the turn,
    /// messages, and news that needs the person.
    pub(super) fn stays_told(&self, row: usize, entries: &[Entry]) -> bool {
        match self.told_at(row, entries) {
            None => false,
            Some(Told::Says(_)) => true,
            Some(_) => {
                let run = self.told_with(row, entries);
                let opener = self.timeline.turn_of(row);
                opener.is_some_and(|turn| run.contains(&self.timeline.turns()[turn]))
                    || run
                        .clone()
                        .any(|row| matches!(self.told_at(row, entries), Some(Told::From(..))))
                    || self
                        .news(run, entries)
                        .first()
                        .is_some_and(|part| part.urgent)
            }
        }
    }

    pub(super) fn render_told(
        &self,
        row: usize,
        ix: usize,
        entries: &[Entry],
        open: &OpenHandler,
        cx: &App,
    ) -> Option<AnyElement> {
        let run = self.told_with(row, entries);
        Some(match self.told_at(row, entries)? {
            Told::Hidden => return None,
            Told::Says(said) => aside(format!("told-{}", self.ix(ix)), &said, cx)
                .py(space::PART)
                .child(div().min_w_0().text_center().child(said.clone()))
                .into_any_element(),
            Told::From(..) | Told::News(_) => {
                let mut from: Vec<(SessionId, SharedString)> = Vec::new();
                let mut count = 0;
                for row in run.clone() {
                    if let Some(Told::From(session, name)) = self.told_at(row, entries) {
                        count += 1;
                        if from.iter().all(|(id, _)| id.bare() != session.bare()) {
                            from.push((session, name));
                        }
                    }
                }
                let verb = match (count, from.len()) {
                    (1, _) => "Message from".into(),
                    (n, 1) => format!("{n} messages from").into(),
                    _ => "Messages from".into(),
                };
                let id = format!("from-{}", self.ix(ix));
                let messages =
                    (!from.is_empty()).then(|| self.exchange_line(id, verb, ix, &from, open, cx));
                let news = self.news(run, entries);
                let news = (!news.is_empty()).then(|| self.render_news(ix, news, open, cx));
                v_flex()
                    .w_full()
                    .children(messages)
                    .children(news)
                    .into_any_element()
            }
        })
    }

    fn render_news(&self, ix: usize, parts: Vec<Part>, open: &OpenHandler, cx: &App) -> AnyElement {
        let id = format!("news-{}", self.ix(ix));
        let alone = parts.len() == 1;
        let danger = cx.theme().danger;
        let shown = parts.iter().take(PARTS).enumerate().map(|(n, part)| {
            let icon = match &part.session {
                Some(session) => mark(format!("{id}-mark-{n}"), session, SMALL, &self.links, cx),
                None => Icon::new(part.icon)
                    .xsmall()
                    .flex_shrink_0()
                    .into_any_element(),
            };
            let name = if part.word.is_empty() || !alone && !part.urgent {
                part.name.clone()
            } else {
                format!("{} {}", part.name, part.word).into()
            };
            let shown = h_flex()
                .min_w_0()
                .max_w(rems(16.))
                .gap(space::PART)
                .child(icon)
                .child(div().min_w_0().truncate().child(name));
            if part.urgent {
                shown.text_color(danger)
            } else {
                shown
            }
        });
        let more = parts.len().saturating_sub(PARTS);
        let more = (more > 0).then(|| div().flex_shrink_0().child(format!("+{more}")));
        let whole: Vec<&str> = parts.iter().map(|part| part.whole.as_ref()).collect();
        let button = Button::new(SharedString::from(id.clone()))
            .custom(design::quiet(cx))
            .small()
            .max_w_full()
            .accessibility_label(whole.join(", "))
            .tooltip(whole.join("\n"))
            .child(
                h_flex()
                    .min_w_0()
                    .gap(space::GROUP)
                    .text_xs()
                    .children(shown)
                    .children(more),
            );
        let go = |behind: Behind| {
            let open = Rc::clone(open);
            move |window: &mut Window, cx: &mut App| match &behind {
                Behind::Link(link) => open(link, window, cx),
                Behind::Nothing => {}
            }
        };
        let line = if let [part] = parts.as_slice() {
            let go = go(part.behind.clone());
            button
                .on_click(move |_, window, cx| go(window, cx))
                .into_any_element()
        } else {
            let items: Rc<[_]> = parts
                .iter()
                .map(|part| (part.clone(), Rc::new(go(part.behind.clone()))))
                .collect();
            let links = self.links.clone();
            let list = move |mut menu: PopupMenu, _: &mut Window, _: &mut Context<'_, _>| {
                for (n, (part, go)) in items.iter().cloned().enumerate() {
                    let (whole, links) = (part.whole.clone(), links.clone());
                    let item = PopupMenuItem::element(move |_, cx| {
                        let icon = match &part.session {
                            Some(session) => {
                                mark(format!("part-mark-{n}"), session, SMALL, &links, cx)
                            }
                            None => Icon::new(part.icon).small().into_any_element(),
                        };
                        let row = h_flex()
                            .max_w(rems(20.))
                            .gap(space::SIBLING)
                            .text_sm()
                            .child(icon)
                            .child(div().min_w_0().truncate().child(part.whole.clone()));
                        if part.urgent {
                            row.text_color(cx.theme().danger)
                        } else {
                            row
                        }
                    });
                    menu = menu.item(item.accessibility_label(whole).on_click(
                        move |_, window, cx| {
                            let go = Rc::clone(&go);
                            window.defer(cx, move |window, cx| go(window, cx));
                        },
                    ));
                }
                menu
            };
            button
                .dropdown_menu_with_anchor(Anchor::BottomCenter, list)
                .into_any_element()
        };
        h_flex()
            .w_full()
            .justify_center()
            .child(line)
            .into_any_element()
    }
}
