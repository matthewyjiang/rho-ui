//! What was shared in a chat: its links, pull requests, pictures, videos and
//! files, by day, newest first ([`rho_ui_core::shared`]).
//!
//! The list reads the messages the session shows, and as it is scrolled to
//! its end, those before them. Only the tab on screen reads anything: it
//! follows the session as it draws.

mod draw;
mod lines;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use chrono::{DateTime, NaiveDate, Utc};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    input::{InputEvent, InputState},
    menu::PopupMenu,
    ActiveTheme as _,
};
use gpui_kit::{
    AppContext as _, ClickEvent, Context, Entity, Focusable as _, KeyDownEvent, KeyboardClickEvent,
    ListAlignment, ListOffset, ListState, Pixels, SharedString, Subscription, Task, WeakEntity,
    Window,
};
use rho_ui_core::shared::lines::{lines, Item, Kind, Line, Shown};
use rho_ui_core::shared::{Pasted, Shared, SharedKey, SharedList, Synced, UnreadMessages, Voice};
use web_time::Instant;

use self::lines::{RowId, Way};
use super::{PanelLayout, RightPanel, Surface, Tab, TabKey, TabLinks};
use crate::{
    attachments::Preview,
    copy_image::CopyImage,
    held_menu::HeldMenu,
    lightbox::{self, Picture},
    machines::{Place, SessionKey},
    menus, motion,
    pictures::{Load, Pictures, Slot},
    pull_requests::PullRequests,
    row_keys::{RowCursor, RowKey},
    scroll_keys,
    session_view::SessionView,
    workspaces::Workspaces,
};

/// How many bytes of pictures' files it holds before it lets go of those out
/// of view: one week of a bot's chat shared 73 MiB.
const PICTURES_HELD: usize = 128 << 20;

/// How the messages before those read are.
enum Older {
    /// To be read once the list's end shows.
    Waiting,
    Reading(#[expect(dead_code, reason = "ends the read as it drops")] Task<()>),
    Failed,
}

pub(super) struct SharedSurface {
    view: WeakEntity<SessionView>,
    links: TabLinks,
    list: SharedList,
    older: Older,
    /// What reads the messages new to the list.
    reading: Option<Task<()>>,
    /// The pictures in files, and those of messages.
    pictures: Entity<Pictures>,
    pasted: HashMap<SharedKey, Load>,
    /// Those drawn last.
    drawn: HashSet<SharedKey>,
    /// What came while the tab showed, and when: it fades in.
    came: HashMap<SharedKey, Instant>,
    newest: Option<DateTime<Utc>>,
    /// Whether the list is at its start, as it was last drawn: a row can't
    /// ask the list while that draws it.
    is_at_start: bool,

    kind: Kind,
    /// The filter, made as the tab first draws.
    search: Option<(Entity<InputState>, Subscription)>,
    /// In lowercase.
    query: String,
    /// The days whose pull requests are all shown.
    open: HashSet<NaiveDate>,
    /// The room for the list, once drawn.
    width: Pixels,
    lines: Vec<Line>,
    /// What the keyboard walks.
    walked: Vec<RowId>,
    /// Whether the lines are of an older state than the list's.
    is_stale: bool,
    scroll: ListState,
    cursor: RowCursor<RowId>,
    /// What the chat is on its way to, as older messages have to come first.
    going: Option<Item>,
    menu: Entity<HeldMenu>,
    /// Draws the tab again as the session changes.
    watch: Option<Subscription>,
    _events: [Subscription; 2],
}

impl RightPanel {
    /// A bot's chat starts with Shared too, after its other tabs.
    pub(super) fn offer_shared(&mut self, session: &SessionKey, cx: &mut Context<'_, Self>) {
        let offered = self.sets.get(session).filter(|set| {
            let shared = TabKey::of(Surface::Shared);
            set.tab(shared).is_none()
        });
        let Some(place) = offered.map(|set| set.place.clone()) else {
            return;
        };
        let shared = self.shared_tab(session, place, cx);
        if let Some(set) = self.sets.get_mut(session) {
            set.push(shared);
        }
    }

    /// A Shared tab of `session`, which is on `place`.
    pub(super) fn shared_tab(
        &self,
        session: &SessionKey,
        place: Place,
        cx: &mut Context<'_, Self>,
    ) -> Tab {
        // A tab opens only in a session's set; past one, it shows nothing.
        let view = self
            .sets
            .get(session)
            .map_or_else(WeakEntity::new_invalid, |set| set.view.clone());
        let (workspaces, prs) = (self.workspaces.clone(), &self.prs);
        let links = TabLinks::new(cx.weak_entity(), session.clone());
        Tab::Shared(cx.new(|cx| SharedSurface::new(&view, place, workspaces, prs, links, cx)))
    }

    /// The names the Shared surface lists, for UI tests.
    #[cfg(test)]
    pub(crate) fn shared_names(&self, cx: &gpui_kit::App) -> Option<Vec<String>> {
        self.set()?.tabs.iter().find_map(|tab| match tab {
            Tab::Shared(shared) => Some(shared.read(cx).names()),
            _ => None,
        })
    }
}

impl SharedSurface {
    pub(super) fn new(
        view: &WeakEntity<SessionView>,
        place: Place,
        workspaces: Entity<Workspaces>,
        prs: &Entity<PullRequests>,
        links: TabLinks,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let pictures = cx.new(|_| Pictures::shared(place, workspaces));
        let events = [
            cx.subscribe(
                &pictures,
                |this, _, _: &crate::pictures::PictureRead, cx| {
                    this.let_pictures_go(cx);
                    cx.notify();
                },
            ),
            cx.observe(prs, |this, _, cx| {
                this.is_stale = true;
                cx.notify();
            }),
        ];
        Self {
            view: view.clone(),
            links,
            list: SharedList::new(Voice::Replies),
            older: Older::Waiting,
            reading: None,
            pictures,
            pasted: HashMap::new(),
            drawn: HashSet::new(),
            came: HashMap::new(),
            newest: None,
            is_at_start: true,
            kind: Kind::All,
            search: None,
            query: String::new(),
            open: HashSet::new(),
            width: Pixels::ZERO,
            lines: Vec::new(),
            walked: Vec::new(),
            is_stale: true,
            // A row of two lines measured 52 px at the default scale.
            scroll: ListState::new(0, ListAlignment::Top, Pixels::ZERO)
                .with_uniform_item_height(cx.theme().font_size * 3.25),
            cursor: RowCursor::new(cx),
            going: None,
            menu: cx.new(|_| HeldMenu::default()),
            watch: Self::watch(view, cx),
            _events: events,
        }
    }

    fn watch(view: &WeakEntity<SessionView>, cx: &mut Context<'_, Self>) -> Option<Subscription> {
        let view = view.upgrade()?;
        Some(cx.observe(&view, |this, _, cx| {
            this.arrive(cx);
            cx.notify();
        }))
    }

    /// Follows `view`, the session's view now: one made again for the
    /// session takes the last one's place. Reads again the pictures that
    /// weren't there, as the turn that ended may have written them.
    pub(super) fn follow(&mut self, view: &WeakEntity<SessionView>, cx: &mut Context<'_, Self>) {
        if self.view.entity_id() != view.entity_id() {
            self.view = view.clone();
            self.watch = Self::watch(view, cx);
            self.list = SharedList::new(Voice::Replies);
            self.older = Older::Waiting;
            self.is_stale = true;
            self.going = None;
            cx.notify();
        }
        self.pictures.update(cx, Pictures::retry);
    }

    fn note_place(&mut self) {
        let top = self.scroll.logical_scroll_top();
        self.is_at_start = top.item_ix == 0 && top.offset_in_item <= Pixels::ZERO;
    }

    /// Takes what the session shows now.
    fn sync(&mut self, cx: &mut Context<'_, Self>) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let view = view.read(cx);
        let voice = if view.bot_session().is_some() {
            Voice::Posts
        } else {
            Voice::Replies
        };
        if self.list.voice() != voice {
            self.list = SharedList::new(voice);
            self.older = Older::Waiting;
        }
        let had = self.list.has_begun();
        let changed = match self.list.sync(view.session()) {
            Synced::Same => false,
            Synced::Changed => true,
            Synced::Unread(messages) => {
                self.read(messages, cx);
                false
            }
        };
        if changed || std::mem::take(&mut self.is_stale) {
            self.rebuild(cx);
            if had && changed {
                self.note_new();
            }
            self.newest = self.list.items().iter().find_map(|item| item.at);
        }
    }

    /// Reads `messages`, unless it is at some: then the next draw asks again.
    fn read(&mut self, messages: UnreadMessages, cx: &Context<'_, Self>) {
        if self.reading.is_some() {
            return;
        }
        let read = cx.background_spawn(async move { messages.read() });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.list.take(read);
                this.reading = None;
                cx.notify();
            });
        }));
    }

    /// Notes what came since the last look.
    fn note_new(&mut self) {
        let now = Instant::now();
        self.came
            .retain(|_, came| now.duration_since(*came) < Duration::from_secs(2));
        if let Some(newest) = self.newest {
            let items = self.list.items().into_iter();
            let new = items.take_while(|item| item.at > Some(newest));
            self.came.extend(new.map(|item| (item.what.key(), now)));
        }
    }

    /// Makes the lines again, keeping what is at the top of the list there.
    fn rebuild(&mut self, cx: &Context<'_, Self>) {
        let known = self.view.upgrade();
        let known = known.map(|view| view.read(cx).known_pull_requests(cx));
        let known: HashMap<SharedKey, _> = known
            .into_iter()
            .flatten()
            .map(|pr| {
                let id = pr.id.clone();
                let url = String::new();
                (Shared::PullRequest { id, url }.key(), Arc::new(pr))
            })
            .collect();
        let items: Vec<Item> = self
            .list
            .items()
            .into_iter()
            .map(|item| {
                let key = item.what.key();
                Item {
                    pull_request: known.get(&key).cloned(),
                    key,
                    shared: Arc::new(item.clone()),
                }
            })
            .collect();
        let shown = Shown {
            kind: self.kind,
            query: &self.query,
            columns: draw::columns(self.width, cx),
            open: &self.open,
        };
        let mut lines = lines(&items, &shown);
        if self.list.earlier().is_some() {
            lines.push(Line::Older);
        }
        let same = |(a, b): &(&Line, &Line)| a == b;
        let head = self.lines.iter().zip(&lines).take_while(same).count();
        let (was, now) = (&self.lines[head..], &lines[head..]);
        let tail = was.iter().rev().zip(now.iter().rev());
        let tail = tail.take_while(same).count();
        let changed = head..self.lines.len() - tail;
        let count = lines.len() - tail - head;
        // At its start the list stays there, and shows what came.
        self.note_place();
        self.scroll.splice(changed, count);
        if self.is_at_start {
            self.scroll.scroll_to(ListOffset::default());
        }
        self.lines = lines;
        self.walked = self.lines.iter().flat_map(lines::rows).collect();
        self.cursor.follow(&self.walked);
    }

    /// Lays the lines out for a tab `width` wide.
    fn measure(&mut self, width: Pixels, cx: &mut Context<'_, Self>) {
        if self.width != width {
            self.width = width;
            self.rebuild(cx);
            // The kinds may fit otherwise now.
            cx.notify();
        }
    }

    /// Shows other items from the newest on, as the person chose others.
    fn start_over(&mut self, cx: &mut Context<'_, Self>) {
        self.cursor.clear();
        self.scroll.scroll_to(ListOffset::default());
        self.is_stale = true;
        cx.notify();
    }

    fn choose(&mut self, kind: Kind, cx: &mut Context<'_, Self>) {
        if self.kind != kind {
            self.kind = kind;
            self.start_over(cx);
        }
    }

    /// Reads the messages before those read, unless it is at it or failed.
    fn read_older(&mut self, cx: &mut Context<'_, Self>) {
        if !matches!(self.older, Older::Waiting) {
            return;
        }
        let Some(through) = self.list.earlier().cloned() else {
            return;
        };
        let Some((daemon, session)) = super::followed(&self.view, cx) else {
            return;
        };
        let voice = self.list.voice();
        // Reading a page's text takes too long for the UI thread.
        let page =
            cx.background_spawn(async move { daemon.shared_page(&session, &through, voice).await });
        self.older = Older::Reading(cx.spawn(async move |this, cx| {
            let page = page.await;
            let _ = this.update(cx, |this, cx| {
                this.older = match page {
                    Ok(page) => {
                        this.list.add(page);
                        this.is_stale = true;
                        Older::Waiting
                    }
                    Err(_) => Older::Failed,
                };
                cx.notify();
            });
        }));
    }

    fn retry_older(&mut self, cx: &mut Context<'_, Self>) {
        self.older = Older::Waiting;
        cx.notify();
    }

    /// The picture at `src`, in a file.
    fn slot(&self, src: &str) -> Slot {
        Slot {
            pictures: self.pictures.clone(),
            entry: 0,
            src: src.to_owned(),
        }
    }

    /// How the picture `pasted` stands, reading it the first time.
    fn pasted(&mut self, key: &SharedKey, pasted: &Pasted, cx: &mut Context<'_, Self>) -> Load {
        if let Some(load) = self.pasted.get(key) {
            return load.clone();
        }
        let load = if let Some(image) = pasted.image() {
            pasted_load(Some(image))
        } else {
            let Some((daemon, session)) = super::followed(&self.view, cx) else {
                return Load::Reading;
            };
            let (key, pasted) = (key.clone(), pasted.clone());
            cx.spawn(async move |this, cx| {
                let image = daemon.shared_picture(&session, &pasted).await;
                let load = match image {
                    Ok(image) => pasted_load(image.as_ref()),
                    Err(why) => Load::Unread(why.to_string().into()),
                };
                let _ = this.update(cx, |this, cx| {
                    this.pasted.insert(key, load);
                    this.let_pictures_go(cx);
                    cx.notify();
                });
            })
            .detach();
            Load::Reading
        };
        self.pasted.insert(key.clone(), load.clone());
        load
    }

    /// Forgets the pictures out of view once all take too much.
    fn let_pictures_go(&mut self, cx: &mut Context<'_, Self>) {
        let pasted = self.pasted.values().map(Load::held).sum::<usize>();
        if self.pictures.read(cx).held() + pasted <= PICTURES_HELD {
            return;
        }
        let drawn = &self.drawn;
        self.pasted.retain(|key, load| {
            let kept = drawn.contains(key);
            if !kept {
                load.release(cx);
            }
            kept
        });
        let files = drawn.iter().filter_map(|key| match key {
            SharedKey::Picture(path) | SharedKey::Video(path) => Some(path.as_str()),
            _ => None,
        });
        let files = files.collect();
        self.pictures
            .update(cx, |pictures, cx| pictures.keep(&files, cx));
    }

    /// How the picture `item` is, or a video's first one, stands; `None` for
    /// anything else.
    fn picture(&mut self, item: &Item, cx: &mut Context<'_, Self>) -> Option<Load> {
        match &item.shared.what {
            Shared::Picture { src: path } | Shared::Video { path } => {
                Some(self.slot(path).load(cx))
            }
            Shared::Pasted(pasted) => Some(self.pasted(&item.key, pasted, cx)),
            _ => None,
        }
    }

    /// Does what a click on `item` does: shows a picture, or reads it again
    /// if that failed, and opens anything else as its chat does.
    fn open(
        &mut self,
        item: &Item,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Shared::Video { path } = &item.shared.what {
            if let Some(view) = self.links.view(cx) {
                view.update(cx, |view, cx| view.show_video(path, window, cx));
            }
            return;
        }
        if let Some(load) = self.picture(item, cx) {
            match load {
                Load::Read(preview) => {
                    lightbox::open(Picture::Image(preview), item.name().into(), window, cx);
                }
                Load::Unread(_) => {
                    if let Shared::Picture { src } = &item.shared.what {
                        self.pictures
                            .update(cx, |pictures, cx| pictures.retry_one(0, src, cx));
                    } else {
                        self.pasted.remove(&item.key);
                    }
                    cx.notify();
                }
                Load::Reading | Load::Held(_) | Load::Failed(_) => {}
            }
            return;
        }
        match &item.shared.what {
            Shared::Page { url } | Shared::PullRequest { url, .. } | Shared::File { url, .. } => {
                let url = SharedString::from(url.clone());
                self.links.open(&url, event, window, cx);
            }
            Shared::Picture { .. } | Shared::Pasted(_) | Shared::Video { .. } => {}
        }
    }

    /// `menu` with what can be done with `item`.
    fn fill_menu(
        &mut self,
        item: &Item,
        menu: PopupMenu,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> PopupMenu {
        let mut menu = menu;
        let picture = match &item.shared.what {
            Shared::Video { .. } => None,
            _ => self.picture(item, cx),
        };
        if let Some(Load::Read(preview)) = picture {
            if let Some(copy) = CopyImage::new(&Picture::Image(preview), window, cx) {
                menu = menu.item(copy.item());
            }
        }
        let address = match &item.shared.what {
            Shared::Page { url } | Shared::PullRequest { url, .. } | Shared::File { url, .. } => {
                url
            }
            Shared::Picture { src: path } | Shared::Video { path } => path,
            Shared::Pasted(_) => "",
        };
        if let Some(view) = self.links.view(cx) {
            menu = view.update(cx, |view, cx| view.address_menu(address, menu, cx));
        }
        let (surface, item) = (cx.weak_entity(), item.clone());
        let show = menus::action("Show in chat", Lucide::MessageSquare);
        menu.separator().item(show.on_click(move |_, window, cx| {
            let _ = surface.update(cx, |this, cx| {
                if !this.goes_to(&item.key) {
                    this.show_in_chat(&item, window, cx);
                }
            });
        }))
    }

    /// Has the chat go to the message that shared `item` last, or calls that
    /// off while it is on its way there.
    fn show_in_chat(&mut self, item: &Item, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.goes_to(&item.key) {
            self.call_off(cx);
            return;
        }
        let Some(view) = self.links.view(cx) else {
            return;
        };
        self.going = Some(item.clone());
        let at = item.shared.message.clone();
        view.update(cx, |view, cx| view.show_message(at, window, cx));
        self.arrive(cx);
        cx.notify();
    }

    fn goes_to(&self, key: &SharedKey) -> bool {
        self.going.as_ref().is_some_and(|item| item.key == *key)
    }

    /// Has the chat stay where it is; whether it was on its way.
    fn call_off(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if self.going.take().is_none() {
            return false;
        }
        if let Some(view) = self.links.view(cx) {
            view.update(cx, |view, cx| view.stay(cx));
        }
        cx.notify();
        true
    }

    /// Once the chat is where it was sent, a panel that lies over it shuts.
    fn arrive(&mut self, cx: &mut Context<'_, Self>) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let view = view.read(cx);
        if view.is_on_its_way() {
            return;
        }
        // The user may have called it off in the chat, or the messages
        // didn't come.
        let arrived = self
            .going
            .take()
            .is_some_and(|item| view.session().entry_at(&item.shared.message).is_some());
        // Another tab may have been picked since.
        if arrived && PanelLayout::is_over(cx) && self.links.is_showing(Surface::Shared, cx) {
            PanelLayout::toggle(cx);
        }
    }

    fn toggle(&mut self, day: NaiveDate, cx: &mut Context<'_, Self>) {
        if !self.open.remove(&day) {
            self.open.insert(day);
        }
        self.is_stale = true;
        cx.notify();
    }

    /// The filter.
    fn search(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Entity<InputState> {
        let (search, _) = self.search.get_or_insert_with(|| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
            let events = cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.query = search.read(cx).value().trim().to_lowercase();
                    this.start_over(cx);
                }
            });
            (search, events)
        });
        search.clone()
    }

    /// Takes the keyboard to the filter.
    fn find(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let search = self.search(window, cx);
        search.update(cx, |input, cx| input.focus(window, cx));
    }

    fn item(&self, key: &SharedKey) -> Option<Item> {
        let items = self.lines.iter().flat_map(|line| match line {
            Line::Tiles(_, items) => items.as_slice(),
            Line::Row(_, item) => std::slice::from_ref(item),
            Line::Day(..) | Line::More(..) | Line::Older => &[],
        });
        items.into_iter().find(|item| item.key == *key).cloned()
    }

    fn follow_keyboard(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let search = self.search(window, cx).read(cx).focus_handle(cx);
        if self.cursor.follow_keyboard(Some(&search), window) {
            if self.cursor.at().is_none() && self.cursor.focus_handle().is_focused(window) {
                self.cursor.go_to(0, &self.walked);
            }
            self.reveal();
        }
    }

    /// Scrolls to the highlighted row.
    fn reveal(&self) {
        let Some(at) = self.cursor.at() else {
            return;
        };
        let line = self
            .lines
            .iter()
            .position(|line| lines::rows(line).contains(at));
        match line {
            // With the heading over it.
            Some(1) => self.scroll.scroll_to(ListOffset::default()),
            Some(line) => self.scroll.scroll_to_reveal_item(line),
            None => {}
        }
    }

    fn step(&mut self, way: Way, cx: &mut Context<'_, Self>) {
        let to = match self.cursor.at() {
            Some(at) => lines::step(&self.lines, at, way),
            None => self.walked.first().cloned(),
        };
        let ix = to.and_then(|to| self.walked.iter().position(|row| *row == to));
        if let Some(ix) = ix {
            self.cursor.go_to(ix, &self.walked);
            self.reveal();
            cx.notify();
        }
    }

    fn row_key(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<'_, Self>) {
        match key {
            RowKey::Previous => self.step(Way::Up, cx),
            RowKey::Next => self.step(Way::Down, cx),
            RowKey::Open => match self.cursor.at().cloned() {
                Some(RowId::Item(key)) => {
                    if let Some(item) = self.item(&key) {
                        let event = ClickEvent::Keyboard(KeyboardClickEvent::default());
                        self.open(&item, &event, window, cx);
                    }
                }
                Some(RowId::More(day)) => self.toggle(day, cx),
                None => {}
            },
            RowKey::Menu => {
                self.reveal();
                self.cursor.open_menu(window, cx);
            }
            RowKey::Leave if self.call_off(cx) => {}
            RowKey::Leave if self.query.is_empty() => cx.propagate(),
            RowKey::Leave => self.search(window, cx).update(cx, |input, cx| {
                input.clean(window, cx);
                input.focus(window, cx);
            }),
        }
    }

    /// The keys of the list alone: in the filter they move its cursor.
    fn list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "left" => self.step(Way::Left, cx),
            "right" => self.step(Way::Right, cx),
            key if scroll_keys::scroll_list(&self.scroll, key, window) => cx.notify(),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Whether `key` still fades in.
    fn is_entering(&self, key: &SharedKey, cx: &Context<'_, Self>) -> bool {
        let came = self.came.get(key);
        came.is_some_and(|came| motion::still_entering(came.elapsed(), cx))
    }

    /// The names shown, in order, for UI tests.
    #[cfg(test)]
    pub(super) fn names(&self) -> Vec<String> {
        let items = self.walked.iter().filter_map(|row| match row {
            RowId::Item(key) => self.item(key),
            RowId::More(_) => None,
        });
        items.map(|item| item.name()).collect()
    }
}

/// How `image`, from a message, stands; `None` if the message has it in no
/// form this app shows.
fn pasted_load(image: Option<&rho_ui_core::Image>) -> Load {
    let preview = image.and_then(Preview::of_image);
    match preview.as_ref().and_then(Preview::image) {
        Some(preview) => Load::Read(preview.clone()),
        None => Load::Failed("Can’t be previewed".into()),
    }
}
