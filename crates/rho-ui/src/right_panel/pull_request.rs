//! A session's PR list, with the PRs of every session under it
//! ([`tree`]), and the selected PR's detail, or that of one a link led to,
//! which the list leaves out. Only the detail watches a PR.
//! Over two tabs it says what the PR is and what stops it ([`header`]).
//! Overview has what to do next ([`actions`]), its checks ([`checks`]), its
//! description and its artifacts ([`artifacts`]); Conversation has its threads on the code and what was
//! said, with a box to comment in ([`conversation`]). Changes, where the
//! machine can read them, has its files and their diff ([`changes`]). The
//! images in its
//! text show as a message's do ([`pictures`]), fetched from the web on the
//! session's machine. It asks the daemon to keep reading the PR only while
//! it shows; the session's turn ending reads it again, and so does Refresh.
//! What it shows is [`PullRequests::reading`]'s to say; the surface draws
//! it. The first two scroll under Kit's scrollbar, with a way back to its top
//! ([`scroll`]).

mod actions;
mod artifacts;
mod changes;
mod checks;
mod conversation;
mod diagrams;
mod header;
mod link;
mod list;
mod parts;
mod rows;
mod scroll;
mod tree;

#[cfg(test)]
pub(crate) use self::changes::SeenChanges;
pub(crate) use self::scroll::bind_pull_request_keys;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::TextareaState,
    skeleton::Skeleton,
    spinner::Spinner,
    text::{TextViewState, TextViewStyle},
    v_flex, ActiveTheme as _, ElementExt as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, relative, rems, AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rems, Render, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription, Task, Window,
};
use rho_ui_core::{BranchPullRequest, PrKey, PullRequestDetail, PullRequestId, PullRequestTrouble};

use self::{
    actions::Acting,
    changes::{About, Changes, CodePlace},
    conversation::Posting,
    diagrams::DiagramState,
    link::{link_button, LinkForm, Unlinking},
    parts::{line, prose, quiet, section},
    scroll::{Extent, PageScroll},
};
use super::{links::TabLinks, message_with_action, PanelLayout, Visibility};
use crate::design::{space, PROSE_WIDTH, TOOL};
use crate::failure;
use crate::typed::{waits_while, Waits};
use crate::{
    design::IconLine,
    machines::{MachineId, SessionKey},
    pictures::{self, LinkHandler, PictureRead, Pictures},
    pull_requests::{
        self, every_post, site_name, OffersChanges, PrLink, PrPart, PullRequests, Reading, Seen,
        Selection, SessionDeleted, Shown, Which,
    },
    settings_view::AddForge,
    time,
    updates::UpdateRho,
    web_link,
    workspaces::Workspaces,
};

/// The Pull request surface of [`super::RightPanel`]: one PR of the
/// session its tab belongs to, of one under it, or one a link led to.
pub(super) struct PullRequestSurface {
    prs: Entity<PullRequests>,
    /// Its session.
    session: SessionKey,
    links: TabLinks,
    sidebar: Entity<super::SidebarView>,
    pr_list: Option<list::ListPage>,
    selected: Option<Picked>,
    /// Whether it is on screen: the tab shown in a panel that shows.
    visibility: Visibility,
    /// The Markdown of the PR on screen, parsed once per text it has: its
    /// description under [`DESCRIPTION`], and each artifact and post under
    /// its URL.
    texts: HashMap<SharedString, (SharedString, Entity<TextViewState>)>,
    /// The diagrams in those texts.
    diagrams: DiagramState,
    /// The images in those texts, of the PR on screen alone: the one
    /// named here.
    pictures: Entity<Pictures>,
    pictures_of: Option<(MachineId, PullRequestId)>,
    /// What the user has under way on each PR opened here, so nothing
    /// meant for one lands on another, and going back keeps it.
    under_way: HashMap<PrKey, PrState>,
    /// The form to link a PR by hand, while it is open.
    link_form: Option<LinkForm>,
    /// The scroll of the tab on screen.
    page: PageScroll,
    /// Whether it is narrower than [`ROOMY`].
    is_narrow: bool,
    /// For the comments not posted.
    waits: Waits,
    _subscriptions: [Subscription; 5],
}

/// The PR the surface shows.
#[derive(Clone, PartialEq, Eq)]
struct Picked {
    /// Whose it is: the panel's session, or one under it; the panel's for
    /// one that is nobody's. It is read and acted on through this one's
    /// machine.
    session: SessionKey,
    /// Pin the identity even for a branch, which can change under us.
    pr: Selection,
}

/// What the user has under way on one PR.
#[derive(Default)]
struct PrState {
    tab: PrTab,
    /// How far down the user left each tab.
    overview_at: Pixels,
    conversation_at: Pixels,
    /// What it changes, from the first time that shows.
    changes: Option<Entity<Changes>>,
    /// The post a link leads to, until it is read.
    sought: Option<Sought>,
    /// What the user opened.
    opened: HashSet<Fold>,
    /// The box to write a comment in, and its events. It is made on the
    /// first render, which has the window it needs.
    comment_box: Option<(Entity<TextareaState>, Subscription)>,
    posting: Posting,
    unlinking: Unlinking,
    acting: Acting,
    /// Whether Retry in the list reads its summary again.
    retrying: bool,
}

/// A post to go to, by its address's fragment.
#[derive(Clone, Debug)]
struct Sought {
    fragment: String,
    /// Whether the PR was read afresh for it: it may be newer than what
    /// shows.
    asked: bool,
}

/// The parts a PR shows in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PrTab {
    #[default]
    Overview,
    Conversation,
    Changes,
}

/// What of a PR shows as a line, or its first words, until it is opened.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Fold {
    /// The checks that run or wait to.
    Running,
    /// Those that ended and have no row of their own.
    Ended,
    /// The resolved threads on the code.
    Resolved,
    /// A thread's comments, by its id.
    Thread(String),
    /// What a long post says, by its address.
    Post(String),
}

impl PrState {
    /// How far down the user left `tab`; `None` for the changes, which keep
    /// their place themselves.
    fn at(&mut self, tab: PrTab) -> Option<&mut Pixels> {
        match tab {
            PrTab::Overview => Some(&mut self.overview_at),
            PrTab::Conversation => Some(&mut self.conversation_at),
            PrTab::Changes => None,
        }
    }
}

/// The narrowest panel whose parts keep 24 px at their sides. With them the
/// longest name of rho's checks needs 325 px, and from 336 px on titles wrap
/// no more than they do with 16.
const ROOMY: Rems = rems(21.);

/// The window height under which what the PR is scrolls with its page. Over
/// the page, with the panel's tabs, it takes about 16 rem: all there is on a
/// phone on its side, and all its keyboard leaves of a small one.
const SHORT: Rems = rems(30.);

impl PullRequestSurface {
    pub(super) fn new(
        prs: Entity<PullRequests>,
        workspaces: Entity<Workspaces>,
        sidebar: Entity<super::SidebarView>,
        session: SessionKey,
        links: TabLinks,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let pictures = cx.new(|_| Pictures::web(workspaces));
        let subscriptions = [
            cx.observe(&sidebar, |_, _, cx| cx.notify()),
            cx.observe(&prs, |this, _, cx| {
                this.sync_which(cx);
                this.sync_texts(cx);
                this.sync_pictures(cx);
                this.forget_stale_refusal(cx);
                cx.notify();
            }),
            cx.subscribe(&prs, |this, _, SessionDeleted(session), cx| {
                // Its comments can't be reached, so they hold no restart.
                if this.session == *session {
                    this.under_way.clear();
                }
                if this
                    .selected
                    .as_ref()
                    .is_some_and(|pr| pr.session == *session)
                {
                    this.back(cx);
                }
            }),
            cx.subscribe(&pictures, |_, _, _: &PictureRead, cx| cx.notify()),
            // What GPUI decoded of its images goes with it.
            cx.on_release(|this: &mut Self, cx| {
                this.pictures.update(cx, |pictures, cx| pictures.clear(cx));
            }),
        ];
        // Closing the tab stops the daemon reading it for this surface.
        let surface = cx.entity_id();
        cx.on_release(move |this, cx| {
            this.prs.update(cx, |prs, cx| prs.hide(surface, cx));
        })
        .detach();
        Self {
            prs,
            session,
            links,
            sidebar,
            pr_list: None,
            selected: None,
            visibility: Visibility::Hidden,
            texts: HashMap::new(),
            diagrams: DiagramState::new(),
            pictures,
            pictures_of: None,
            under_way: HashMap::new(),
            link_form: None,
            page: PageScroll::new(cx.entity_id(), cx),
            is_narrow: false,
            waits: waits_while(cx, Self::has_comment),
            _subscriptions: subscriptions,
        }
    }

    /// Reads the PR again as the session's turn ended, if it shows.
    pub(super) fn turn_ended(&mut self, cx: &mut Context<'_, Self>) {
        if self.visibility == Visibility::Shown && self.selected.is_some() {
            self.prs.update(cx, PullRequests::show_fresh);
        }
    }

    /// Shows the surface or hides it: only the one on screen is read.
    pub(super) fn set_visibility(&mut self, visibility: Visibility, cx: &mut Context<'_, Self>) {
        if self.visibility != visibility {
            self.visibility = visibility;
            self.watch(cx);
        }
    }

    /// Shows PR `link`, as its row in the list does if it has one, at the
    /// part it leads to.
    pub(super) fn pick(&mut self, link: &PrLink, cx: &mut Context<'_, Self>) {
        let tree = self.tree(cx);
        let owner = self.prs.read(cx).owner(&tree, &link.id);
        let listed = owner.and_then(|owner| self.target(owner, &link.id, cx));
        let target = listed.or_else(|| {
            Some(Picked {
                session: self.session.clone(),
                pr: Selection::Unlinked(link.id.clone(), link.page.clone()?),
            })
        });
        let sought = match &link.part {
            Some(PrPart::Post(fragment)) => Some(Sought {
                fragment: fragment.clone(),
                asked: false,
            }),
            Some(PrPart::Checks | PrPart::Changes | PrPart::Artifacts) | None => None,
        };
        self.open(target, sought, cx);
        match link.part {
            Some(PrPart::Checks) => self.turn_to_top(PrTab::Overview, cx),
            Some(PrPart::Changes) => self.turn_to(PrTab::Changes, cx),
            Some(PrPart::Artifacts) => self.turn_to(PrTab::Overview, cx),
            Some(PrPart::Post(_)) | None => {}
        }
    }

    /// Shows `target` as the user asked for it, to go to `sought` once that
    /// is read. What an earlier link to the PR sought is forgotten.
    fn open(&mut self, target: Option<Picked>, sought: Option<Sought>, cx: &mut Context<'_, Self>) {
        self.select(target, cx);
        if let Some(pr) = self.shown_mut() {
            pr.sought = sought;
        }
        cx.notify();
    }

    /// What is under way on the PR on screen, to change it.
    fn shown_mut(&mut self) -> Option<&mut PrState> {
        let id = self.selected.as_ref()?.pr.id().clone();
        Some(self.pr_mut(&id))
    }

    /// Notes how far down the tab on screen is, for when it shows again.
    fn keep_place(&mut self) {
        let offset = self.page.offset();
        if let Some(pr) = self.shown_mut() {
            if let Some(at) = pr.at(pr.tab) {
                *at = offset;
            }
        }
    }

    /// Shows `tab` of the PR on screen where the user left it, and no longer
    /// goes where a link leads.
    fn turn_to(&mut self, tab: PrTab, cx: &mut Context<'_, Self>) {
        self.keep_place();
        let Some(pr) = self.shown_mut() else {
            return;
        };
        pr.tab = tab;
        pr.sought = None;
        let offset = pr.at(tab).map_or_default(|at| *at);
        self.page = PageScroll::at(offset, cx.entity_id(), cx);
        cx.notify();
    }

    /// Shows `tab` of the PR on screen from its top.
    fn turn_to_top(&mut self, tab: PrTab, cx: &mut Context<'_, Self>) {
        self.turn_to(tab, cx);
        self.page = PageScroll::new(cx.entity_id(), cx);
    }

    /// Whether `fold` of the PR on screen is open.
    fn is_open(&self, fold: &Fold) -> bool {
        self.pr().is_some_and(|pr| pr.opened.contains(fold))
    }

    /// Points down while `fold` of the PR on screen is open.
    fn chevron(&self, fold: &Fold) -> Lucide {
        if self.is_open(fold) {
            Lucide::ChevronDown
        } else {
            Lucide::ChevronRight
        }
    }

    /// Opens or closes `fold` of the PR on screen.
    fn toggle(&mut self, fold: &Fold, cx: &mut Context<'_, Self>) {
        let Some(pr) = self.shown_mut() else {
            return;
        };
        if !pr.opened.remove(fold) {
            pr.opened.insert(fold.clone());
        }
        cx.notify();
    }

    /// Turns to the post a link leads to, and opens what holds it, once the
    /// PR is read with it. One that a fresh read doesn't have either is
    /// forgotten, which leaves the page as it is.
    fn find_sought(&mut self, cx: &mut Context<'_, Self>) {
        let Some(sought) = self.pr().and_then(|pr| pr.sought.clone()) else {
            return;
        };
        let Some(detail) = self.shown_detail(cx) else {
            return;
        };
        if let Some((url, folds)) = conversation::post_at(detail, &sought.fragment) {
            self.turn_to(PrTab::Conversation, cx);
            if let Some(pr) = self.shown_mut() {
                pr.opened.extend(folds);
            }
            self.page.seek(url);
            return;
        }
        if self.prs.read(cx).is_showing() {
            return;
        }
        if let Some(pr) = self.shown_mut() {
            pr.sought = (!sought.asked).then_some(Sought {
                asked: true,
                ..sought
            });
        }
        if !sought.asked {
            self.prs.update(cx, PullRequests::show_fresh);
        }
    }

    /// Whether all the PR on screen shows is as tall as it will be: its
    /// detail is read, and its text parsed.
    fn extent(&self, cx: &App) -> Extent {
        let mut texts = self.texts.values();
        if self.shown_detail(cx).is_some() && !texts.any(|(_, text)| text.read(cx).is_parsing()) {
            Extent::Whole
        } else {
            Extent::Partial
        }
    }

    /// The space at the sides of all it shows: that of the transcript where
    /// the panel is narrow or lies over the page.
    fn inset(&self, cx: &App) -> Rems {
        if self.is_narrow || PanelLayout::is_over(cx) {
            rems(1.)
        } else {
            rems(1.5)
        }
    }

    /// `this`, as wide as the panel, whose width [`Self::inset`] goes by.
    fn measured(&self, this: Div, cx: &Context<'_, Self>) -> Div {
        let view = cx.weak_entity();
        let was_narrow = self.is_narrow;
        this.on_prepaint(move |bounds, window, _| {
            let is_narrow = bounds.size.width < ROOMY.to_pixels(window.rem_size());
            if is_narrow != was_narrow {
                window.on_next_frame(move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.is_narrow = is_narrow;
                        cx.notify();
                    });
                });
            }
        })
    }

    /// Shows PR `id` of `session`, the panel's or one under it.
    fn pick_of(&mut self, session: &SessionKey, id: &PullRequestId, cx: &mut Context<'_, Self>) {
        self.open(self.target(session, id, cx), None, cx);
    }

    fn target(&self, session: &SessionKey, id: &PullRequestId, cx: &App) -> Option<Picked> {
        let pr = self.prs.read(cx).target(session, id)?;
        let session = session.clone();
        Some(Picked { session, pr })
    }

    /// The session whose PR shows, the panel's own while none does.
    fn at(&self) -> &SessionKey {
        self.selected
            .as_ref()
            .map_or(&self.session, |picked| &picked.session)
    }

    pub(super) fn back(&mut self, cx: &mut Context<'_, Self>) {
        self.select(None, cx);
    }

    fn sync_which(&mut self, cx: &mut Context<'_, Self>) {
        let Some(selected) = &self.selected else {
            return;
        };
        let Some(set) = self.prs.read(cx).of(&selected.session) else {
            return;
        };
        let is_looked_up = |branch: &BranchPullRequest| {
            matches!(branch.lookup, rho_ui_core::BranchLookup::Looking)
        };
        let target = self.target(&selected.session, selected.pr.id(), cx);
        let which = selected.pr.which();
        if matches!(which, Which::Unlinked(_)) {
            // Its session may have linked it since.
            if target.is_some() {
                self.select(target, cx);
            }
            return;
        }
        if !matches!(which, Which::Linked(_))
            && (set.branch.as_ref().is_none_or(is_looked_up)
                || which.branch(set).is_some_and(is_looked_up))
        {
            return;
        }
        self.select(target, cx);
    }

    fn select(&mut self, target: Option<Picked>, cx: &mut Context<'_, Self>) {
        if target == self.selected {
            return;
        }
        if matches!((&self.selected, &target), (Some(old), Some(new)) if old.pr.same_pr(&new.pr)) {
            self.selected = target;
        } else {
            self.link_form = None;
            self.keep_place();
            self.selected = target;
            let offset = self
                .shown_mut()
                .map_or_default(|pr| pr.at(pr.tab).map_or_default(|at| *at));
            self.page = PageScroll::at(offset, cx.entity_id(), cx);
        }
        self.watch(cx);
    }

    /// What is under way on the PR on screen.
    fn pr(&self) -> Option<&PrState> {
        let id = self.selected.as_ref()?.pr.id();
        self.under_way.get(&PrKey::of(id))
    }

    /// What is under way on PR `id`, on screen or not.
    fn pr_mut(&mut self, id: &PullRequestId) -> &mut PrState {
        self.under_way.entry(PrKey::of(id)).or_default()
    }

    /// Follows what was asked of PR `id` until it is `done`, even once the
    /// user left the PR or closed the tab. `land` puts the result in the
    /// PR's state; a failure that isn't on screen there, in `tab` if only
    /// that one shows it, is a notification too, titled `failed`.
    fn follow(
        id: PullRequestId,
        tab: Option<PrTab>,
        failed: String,
        done: Task<Result<(), SharedString>>,
        land: impl FnOnce(&mut Self, Result<(), SharedString>, &mut Window, &mut Context<'_, Self>)
            + 'static,
        window: &Window,
        cx: &Context<'_, Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let result = done.await;
            let why = result.as_ref().err().cloned();
            let seen = this.update_in(cx, |this, window, cx| {
                land(this, result, window, cx);
                cx.notify();
                // Not while its machine is away, which hides the PR.
                this.visibility == Visibility::Shown
                    && tab.is_none_or(|tab| this.pr().is_some_and(|pr| pr.tab == tab))
                    && this
                        .shown_pr(cx)
                        .is_some_and(|shown| rho_ui_core::same_pr(&shown, &id))
            });
            if let Some(why) = why.filter(|_| !seen.unwrap_or(false)) {
                let _ = cx.update(|window, cx| {
                    failure::tell(failed, why, window, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn label(&self) -> SharedString {
        self.selected.as_ref().map_or_else(
            || "Pull requests".into(),
            |selection| format!("#{}", selection.pr.id().number).into(),
        )
    }

    fn shown(&self) -> Option<Shown> {
        let picked = self.selected.as_ref()?;
        Some(Shown {
            session: picked.session.clone(),
            which: picked.pr.which(),
        })
    }

    /// Tells [`PullRequests`] whether this surface is on screen, so the
    /// daemon reads what it shows.
    fn watch(&mut self, cx: &mut Context<'_, Self>) {
        let surface = cx.entity_id();
        let shown = self.shown();
        let visibility = self.visibility;
        self.prs.update(cx, |prs, cx| match (visibility, shown) {
            (Visibility::Shown, Some(shown)) => prs.show(surface, shown, cx),
            _ => prs.hide(surface, cx),
        });
        self.sync_texts(cx);
        self.sync_pictures(cx);
        cx.notify();
    }

    /// Drops the images of a PR no longer on screen, as when a new one on
    /// the branch replaces it, and fetches those of the one on screen
    /// from its forge, signed in as its machine can.
    fn sync_pictures(&mut self, cx: &mut Context<'_, Self>) {
        let shown = self.shown_pr(cx).map(|id| (self.at().machine.clone(), id));
        if shown != self.pictures_of {
            self.pictures_of = shown;
            self.pictures.update(cx, |pictures, cx| pictures.clear(cx));
        }
        let Some(target) = self.shown() else { return };
        let Some(site) = self.prs.read(cx).picture_site(&target, cx) else {
            return;
        };
        self.pictures
            .update(cx, |pictures, cx| pictures.set_site(site, cx));
    }

    /// The PR on screen, if one is.
    fn shown_pr(&self, cx: &App) -> Option<PullRequestId> {
        let prs = self.prs.read(cx);
        Some(prs.summary(&self.shown()?)?.id.clone())
    }

    /// The whole PR on screen, once the daemon read it.
    fn shown_detail<'a>(&self, cx: &'a App) -> Option<&'a PullRequestDetail> {
        let prs = self.prs.read(cx);
        let summary = prs.summary(&self.shown()?)?;
        prs.detail(&self.at().machine, &summary.id)
    }

    /// Parses the Markdown of the PR on screen that changed, and drops
    /// what it no longer has. Its diagrams are drawn while it shows: again
    /// when any changed, and not while hidden, as a hidden tab's backlog
    /// would hold up the diagrams of the PR on screen.
    fn sync_texts(&mut self, cx: &mut Context<'_, Self>) {
        let wanted: Vec<(SharedString, SharedString)> =
            self.shown_detail(cx).map_or_default(|detail| {
                let posts = every_post(detail).map(|post| {
                    (
                        SharedString::from(post.url.clone()),
                        SharedString::from(post.body.clone()),
                    )
                });
                let description = (
                    SharedString::from(DESCRIPTION),
                    SharedString::from(detail.body.clone()),
                );
                let artifacts = self.shown_artifacts(detail, cx).iter();
                let artifacts = artifacts.filter_map(|artifact| {
                    let body = SharedString::from(artifact.body.clone()?);
                    Some((SharedString::from(artifact.url.clone()), body))
                });
                std::iter::once(description)
                    .chain(artifacts)
                    .chain(posts)
                    .filter(|(_, text)| !text.trim().is_empty())
                    .collect()
            });
        let mut parsed = std::mem::take(&mut self.texts);
        let mut changed = false;
        let mut edited = Vec::new();
        let order = wanted.iter().map(|(_, text)| text.clone()).collect();
        for (key, text) in wanted {
            let state = match parsed.remove(&key) {
                Some((shown, state)) if shown == text => state,
                Some((_, state)) => {
                    changed = true;
                    edited.push(key.clone());
                    state.update(cx, |state, cx| state.set_text(&text, cx));
                    state
                }
                None => {
                    changed = true;
                    cx.new(|cx| TextViewState::markdown(&text, cx))
                }
            };
            self.texts.insert(key, (text, state));
        }
        // A report published again after each push has new pictures each
        // time: its old ones would use up what a PR may load.
        let republished = self.shown_detail(cx).is_some_and(|detail| {
            let artifacts = self.shown_artifacts(detail, cx);
            edited
                .iter()
                .any(|key| artifacts.iter().any(|shown| *key == shown.url))
        });
        if republished {
            self.pictures.update(cx, |pictures, cx| pictures.clear(cx));
        }
        match self.visibility {
            Visibility::Hidden => self.diagrams.stop(),
            Visibility::Shown if changed || self.diagrams.stopped() => {
                self.draw_diagrams(order, cx);
            }
            Visibility::Shown => {}
        }
    }

    /// Opens a link in the PR's text as one in the session's messages does,
    /// but one to the PR on screen that leads to no part of it that shows
    /// here in the browser: the panel shows that PR already.
    fn on_link(&self) -> LinkHandler {
        let links = self.links.clone();
        let prs = self.prs.clone();
        let sidebar = self.sidebar.clone();
        let session = self.session.clone();
        let shown = self.selected.as_ref().map(|shown| shown.pr.id().clone());
        let machine = self.at().machine.clone();
        Arc::new(
            move |url: &SharedString, event: &ClickEvent, window: &mut Window, cx: &mut App| {
                let tree = sidebar.read(cx).list().pr_tree(&session);
                let linked = prs.read(cx).at_url(&tree, url, cx);
                let has = |part: &PrPart| match part {
                    PrPart::Checks | PrPart::Changes => true,
                    // Its name in Overview leads to its own page.
                    PrPart::Artifacts => false,
                    PrPart::Post(fragment) => shown
                        .as_ref()
                        .and_then(|shown| prs.read(cx).detail(&machine, shown))
                        .is_some_and(|pr| conversation::post_at(pr, fragment).is_some()),
                };
                let on_screen = linked.zip(shown.as_ref()).is_some_and(|(linked, shown)| {
                    rho_ui_core::same_pr(&linked.id, shown)
                        && !linked.part.as_ref().is_some_and(has)
                });
                if on_screen && web_link::opens(event) {
                    web_link::open(url, event, window, cx);
                } else {
                    links.open_untrusted(url, event, window, cx);
                }
            },
        )
    }

    /// `key`'s Markdown, as [`Self::texts`] holds it, with its diagrams,
    /// formulas and images drawn.
    fn text(&self, key: &str) -> Option<AnyElement> {
        let (_, state) = self.texts.get(key)?;
        // Every text is entry 0: an image shown twice is fetched once.
        let on_link = self.on_link();
        let pictures = || pictures::Plugin {
            pictures: self.pictures.clone(),
            entry: 0,
            on_link: Arc::clone(&on_link),
            data: pictures::DataImages::Refused,
        };
        let mut table = StyleRefinement::default();
        table.overflow.x = Some(gpui_kit::Overflow::Scroll);
        let view = crate::decoded::text_view(state)
            // Those that no plugin draws, inside other HTML.
            .image_source(crate::decoded::none_in_text)
            .style(TextViewStyle {
                table,
                // Kit paints px_3 but measures a fixed 12 px per side unless set.
                table_cell: StyleRefinement::default().px_3(),
                ..TextViewStyle::default()
            })
            .markdown_extensions(
                self.diagrams
                    .extensions()
                    .plugin(pictures::Comparison(pictures()))
                    .plugin(pictures())
                    .plugin(pictures::Inline(pictures())),
            )
            .on_link_click({
                let on_link = Arc::clone(&on_link);
                move |url, event, window, cx| on_link(url, event, window, cx)
            });
        Some(div().text_sm().child(view).into_any_element())
    }

    /// What the tab on screen shows of the PR. With `trouble` shown above, no
    /// detail is on its way.
    fn content(
        &self,
        detail: Option<&PullRequestDetail>,
        trouble: Option<&SharedString>,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let Some(detail) = detail else {
            return trouble.is_none().then(|| {
                v_flex()
                    .gap(space::SIBLING)
                    .child(Skeleton::new().h_4().w(relative(0.35)))
                    .child(Skeleton::new().h_4().w(relative(0.8)))
                    .child(Skeleton::new().h_4().w(relative(0.6)))
                    .into_any_element()
            });
        };
        let content = v_flex().gap_8();
        Some(match self.pr()?.tab {
            PrTab::Changes => return None,
            PrTab::Overview => {
                let description = self
                    .text(DESCRIPTION)
                    .map_or_else(|| quiet("No description", cx), prose);
                let now = v_flex()
                    .gap_4()
                    .children(self.next_step(detail, cx))
                    .children(self.facts(detail, cx));
                content
                    .child(now)
                    .child(section("Description", None, description, cx))
                    // Last, as they come after the rest.
                    .children(self.artifacts(detail, cx))
                    .into_any_element()
            }
            PrTab::Conversation => {
                let now = time::now_unix();
                content
                    .children(self.threads(detail, now, cx))
                    // Last, as it ends in the box to comment in.
                    .child(section(
                        "Conversation",
                        None,
                        self.conversation(detail, now, cx),
                        cx,
                    ))
                    .into_any_element()
            }
        })
    }

    /// Why what shows may be out of date, over what may help.
    fn trouble(
        &self,
        reading: &Reading<'_>,
        which: &Which,
        why: SharedString,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let said = match which {
            Which::Branch | Which::Repo(_) => {
                let set = self.prs.read(cx).of(self.at());
                set.and_then(|set| which.branch(set)?.trouble.as_ref())
            }
            Which::Linked(_) => reading.link.and_then(|link| link.trouble.as_ref()),
            Which::Unlinked(_) => None,
        };
        let host = match said {
            Some(PullRequestTrouble::NoForge { host }) => Some(host),
            _ => None,
        };
        // A refused unlink is asked again from the menu.
        let was_read = reading.trouble.as_ref() == Some(&why);
        let retry = (was_read && said.is_none_or(list::retry_helps)).then(|| {
            Button::new("pull-request-retry")
                .outline()
                .with_size(TOOL)
                .label("Retry")
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
        });
        // Once it is read, the toolbar opens it.
        let open = match (&reading.seen, self.selected.as_ref().map(|shown| &shown.pr)) {
            (Seen::Looking, Some(Selection::Unlinked(id, page))) => Some((id, page.clone())),
            _ => None,
        };
        let open = open.map(|(id, page)| {
            Button::new("pull-request-open-page")
                .outline()
                .with_size(TOOL)
                .label(format!("Open on {}", site_name(&id.host)))
                .on_click(move |event, window, cx| web_link::open(&page, event, window, cx))
        });
        let can_help = retry.is_some() || host.is_some() || open.is_some();
        v_flex()
            .id("pull-request-trouble")
            .test_support()
            .gap(space::SIBLING)
            .child(Alert::warning("trouble", why).small())
            .when(can_help, |this| {
                this.child(
                    h_flex()
                        .gap(space::SIBLING)
                        .children(retry)
                        .children(host.map(|host| add_forge_button(&self.at().machine, host)))
                        .children(open),
                )
            })
            .into_any_element()
    }

    /// Has the daemon read the PR again, its detail too.
    fn refresh(&mut self, cx: &mut Context<'_, Self>) {
        self.prs.update(cx, PullRequests::refresh);
        // Before the retry, so it asks with the sign-in now being checked
        // rather than the last answer.
        self.sync_pictures(cx);
        self.pictures.update(cx, Pictures::retry);
        let changes = self.pr().filter(|pr| pr.tab == PrTab::Changes);
        if let Some(changes) = changes.and_then(|pr| pr.changes.clone()) {
            changes.update(cx, Changes::read);
        }
    }

    /// Whether the machine of the PR on screen reads what it changes; `None`
    /// while it isn't connected.
    fn offers_changes(&self, cx: &App) -> Option<OffersChanges> {
        let id = self.selected.as_ref()?.pr.id();
        let prs = self.prs.read(cx);
        prs.offers_changes(&self.at().machine, &id.host)
    }

    /// Whether the changes of the PR on screen can show here.
    fn shows_changes(&self, cx: &App) -> bool {
        self.offers_changes(cx) == Some(OffersChanges::Yes)
    }

    /// The Changes tab, if it is the one to show.
    fn changes_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Entity<Changes>> {
        let is_gone = self.offers_changes(cx) == Some(OffersChanges::No);
        let pr = self.shown_mut().filter(|pr| pr.tab == PrTab::Changes)?;
        if is_gone {
            // Its machine came back with an older rho.
            pr.tab = PrTab::default();
            return None;
        }
        self.changes(window, cx)
    }

    /// The Changes tab of the PR on screen, made and read the first time,
    /// once the PR is found.
    fn changes(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Entity<Changes>> {
        let shown = self.shown()?;
        let inset = self.inset(cx);
        let machine = &shown.session.machine;
        let prs = self.prs.read(cx);
        let reading = prs.reading(&shown);
        let Seen::Pr(summary) = reading.seen else {
            return None;
        };
        let page = prs.changes_page(machine, summary, cx);
        let about = About {
            machine: machine.clone(),
            is_stale: reading.trouble.is_some(),
            head_oid: summary.head_oid.clone(),
            page: page
                .or_else(|| header::web_url(&summary.url))
                .map(Into::into),
            others: header::other_repositories(summary),
            inset,
            links: self.links.clone(),
        };
        let id = summary.id.clone();
        if let Some(changes) = &self.pr_mut(&id).changes {
            changes.update(cx, |changes, cx| changes.set_about(about, cx));
            return Some(changes.clone());
        }
        let prs = self.prs.clone();
        let of = id.clone();
        let changes = cx.new(|cx| Changes::new(prs, of, about, window, cx));
        self.pr_mut(&id).changes = Some(changes.clone());
        Some(changes)
    }

    /// What the Changes tab of the PR on screen shows, for UI tests.
    #[cfg(test)]
    pub(super) fn seen_changes(&self, cx: &App) -> Option<SeenChanges> {
        Some(self.pr()?.changes.as_ref()?.read(cx).seen(cx))
    }

    /// Shows `place` in the changes of the PR on screen.
    fn show_code(&mut self, place: CodePlace, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.turn_to(PrTab::Changes, cx);
        if let Some(changes) = self.changes(window, cx) {
            changes.update(cx, |changes, cx| changes.lead_to(place, cx));
        }
    }
}

/// The key of a PR's description in [`PullRequestSurface::texts`].
const DESCRIPTION: &str = "description";

/// Opens Settings to add a forge for `host`, which nothing on `machine`
/// serves.
fn add_forge_button(machine: &MachineId, host: &str) -> impl IntoElement {
    let add = AddForge {
        machine: machine.clone(),
        host: host.to_owned(),
    };
    Button::new("pull-request-add-forge")
        .outline()
        .with_size(TOOL)
        .label("Add forge…")
        .on_click(move |_, window, cx| window.dispatch_action(Box::new(add.clone()), cx))
}

impl Render for PullRequestSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let Some(shown) = self.shown() else {
            return self.list_page(window, cx);
        };
        self.ensure_comment_box(window, cx);
        self.find_sought(cx);
        let changes = self.changes_tab(window, cx);
        self.page.follow(self.extent(cx));
        let back_to_top = self.page.back_to_top(window, cx);
        let line = IconLine::of(rems(0.75), window, cx);
        let cx = &*cx;
        // A PR is linked by hand to the panel's own session alone.
        let own = shown.session == self.session;
        let tree = self.tree(cx);
        let prs = self.prs.read(cx);
        let reading = prs.reading(&shown);
        // Why what shows may be stale: what this surface was just refused
        // first, then what the reading says.
        let trouble = match &reading.seen {
            Seen::Disconnected(_) | Seen::Unserved(_) => None,
            Seen::Looking | Seen::Nothing(_) | Seen::Pr(_) => self
                .pr()
                .and_then(|pr| pr.unlinking.refusal())
                .cloned()
                .or_else(|| reading.trouble.clone()),
        };
        let mut head = None;
        let content = match &reading.seen {
            Seen::Disconnected(text) => Some(message_with_action(text.clone(), None, None)),
            Seen::Unserved(text) => Some(
                div()
                    .id("pull-request-unserved")
                    .test_support()
                    .aria_label(text.clone())
                    .h_full()
                    .child(message_with_action(
                        text.clone(),
                        None,
                        Some(UpdateRho::new("pull-request", &self.at().machine).into_any_element()),
                    ))
                    .into_any_element(),
            ),
            // The trouble says why there is nothing yet.
            Seen::Looking if trouble.is_some() => None,
            Seen::Looking => Some(message_with_action(
                "Looking for a pull request…",
                Some(Spinner::new().into_any_element()),
                None,
            )),
            Seen::Nothing(why) => Some(message_with_action(
                why.clone(),
                None,
                own.then(|| link_button(cx)),
            )),
            Seen::Pr(summary) => {
                let detail = prs.detail(&self.at().machine, &summary.id);
                head = Some((self.identity(summary, detail, &tree, cx), self.tabs(cx)));
                self.content(detail, reading.trouble.as_ref(), cx)
            }
        };
        let trouble = trouble.map(|why| self.trouble(&reading, &shown.which, why, cx));
        let is_short = window.viewport_size().height < SHORT.to_pixels(window.rem_size());
        let root = self
            .measured(v_flex(), cx)
            .id("pull-request")
            .test_support()
            .size_full()
            .child(self.toolbar(&reading, &shown.which, &tree, line, cx))
            .children(self.link_form(cx));
        let inset = self.inset(cx);
        if let Some(changes) = changes.filter(|_| head.is_some()) {
            let (identity, tabs) = head.unzip();
            return root
                // The diff scrolls by itself, and this can't scroll with it.
                .children(identity.filter(|_| !is_short))
                .children(tabs)
                .children(
                    trouble.map(|trouble| div().flex_shrink_0().px(inset).pt_4().child(trouble)),
                )
                .child(div().flex_1().min_h_0().child(changes))
                .into_any_element();
        }
        let head =
            head.map(|(identity, tabs)| v_flex().flex_shrink_0().child(identity).child(tabs));
        let (scrolled, pinned) = if is_short { (head, None) } else { (None, head) };
        root.children(pinned)
            .child(
                v_flex()
                    .id("pull-request-body")
                    .test_support()
                    .children(scrolled)
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_4()
                            .px(inset)
                            .pt_4()
                            .pb_6()
                            .children(trouble)
                            .children(content),
                    )
                    .map(|body| self.page.page(body, back_to_top)),
            )
            .into_any_element()
    }
}
