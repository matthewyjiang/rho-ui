//! A session's PR overview, with the PRs of every session under it
//! ([`tree`]), and the selected PR's detail. Only the latter watches a PR.
//! It shows what the PR is ([`header`]), its checks ([`checks`]), its
//! description, and its threads on the code and conversation, with a box
//! to comment in ([`conversation`]); the images in its text show as a
//! message's do ([`pictures`]), fetched from the web on the session's
//! machine. It asks the daemon to keep reading the PR only while it shows;
//! the session's turn ending reads it again, and so does Refresh. What it
//! shows is [`PullRequests::reading`]'s to say; the surface draws it. It
//! scrolls under Kit's scrollbar, with a way back to its top ([`scroll`]).

mod actions;
mod checks;
mod conversation;
mod diagrams;
mod header;
mod link;
mod overview;
mod rows;
mod scroll;
mod tree;

pub(crate) use self::scroll::bind_pull_request_keys;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use gpui_kit::base::{ObservedElement, TestSupportExt as _};
use gpui_kit::component::{
    alert::Alert,
    button::Button,
    h_flex,
    input::TextareaState,
    skeleton::Skeleton,
    spinner::Spinner,
    text::{TextViewState, TextViewStyle},
    v_flex, ActiveTheme as _, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, relative, rems, AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription, Task, Window,
};
use rho_ui_core::{
    PrKey, PullRequestDetail, PullRequestId, PullRequestSummary, PullRequestTrouble,
};

use self::{
    actions::Acting,
    checks::{check_counts, checks},
    conversation::{open_threads, Posting},
    diagrams::DiagramState,
    header::{identity, link_another, toolbar, unlink_button},
    link::{link_button, LinkForm, Unlinking},
    scroll::PageScroll,
};
use super::{links::TabLinks, message_with_action, Visibility};
use crate::design::space;
use crate::failure;
use crate::typed::{waits_while, Waits};
use crate::{
    design::IconLine,
    machines::{MachineId, SessionKey},
    pictures::{self, LinkHandler, PictureRead, Pictures},
    pull_requests::{
        self, every_post, PullRequests, Seen, Selection, SessionDeleted, Shown, Which,
    },
    settings_view::AddForge,
    time,
    updates::UpdateRho,
    web_link,
    workspaces::Workspaces,
};

/// The Pull request surface of [`super::RightPanel`]: one PR of the
/// session its tab belongs to, or of one under it.
pub(super) struct PullRequestSurface {
    prs: Entity<PullRequests>,
    /// Its session.
    session: SessionKey,
    links: TabLinks,
    sidebar: Entity<super::SidebarView>,
    overview: Option<overview::Overview>,
    selected: Option<Picked>,
    /// Whether it is on screen: the tab shown in a panel that shows.
    visibility: Visibility,
    /// The Markdown of the PR on screen, parsed once per text it has: its
    /// description under [`DESCRIPTION`], and each post under its URL.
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
    page: PageScroll,
    /// For the comments not posted.
    waits: Waits,
    _subscriptions: [Subscription; 5],
}

/// The PR the surface shows.
#[derive(Clone, PartialEq, Eq)]
struct Picked {
    /// Whose it is: the panel's session, or one under it. It is read and
    /// acted on through this one's machine.
    session: SessionKey,
    /// Pin the identity even for a branch, which can change under us.
    pr: Selection,
}

/// What the user has under way on one PR.
#[derive(Default)]
struct PrState {
    /// The comment threads on the code the user opened or closed, by id:
    /// those resolved start closed, the rest open.
    flipped: HashSet<String>,
    /// The box to write a comment in, and its events. It is made on the
    /// first render, which has the window it needs.
    comment_box: Option<(Entity<TextareaState>, Subscription)>,
    posting: Posting,
    unlinking: Unlinking,
    acting: Acting,
    /// Whether Retry in the overview reads its summary again.
    retrying: bool,
}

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
            overview: None,
            selected: None,
            visibility: Visibility::Hidden,
            texts: HashMap::new(),
            diagrams: DiagramState::new(),
            pictures,
            pictures_of: None,
            under_way: HashMap::new(),
            link_form: None,
            page: PageScroll::new(cx.entity_id(), cx),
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

    /// Shows PR `id` of the session or one under it, as its row in the list
    /// does.
    pub(super) fn pick(&mut self, id: &PullRequestId, cx: &mut Context<'_, Self>) {
        let tree = self.tree(cx);
        let owner = self.prs.read(cx).owner(&tree, id);
        self.select(owner.and_then(|owner| self.target(owner, id, cx)), cx);
    }

    /// Shows PR `id` of `session`, the panel's or one under it.
    fn pick_of(&mut self, session: &SessionKey, id: &PullRequestId, cx: &mut Context<'_, Self>) {
        self.select(self.target(session, id, cx), cx);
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
        if matches!(selected.pr, Selection::Branch(_))
            && set
                .branch
                .as_ref()
                .is_none_or(|branch| matches!(branch.lookup, rho_ui_core::BranchLookup::Looking))
        {
            return;
        }
        self.select(self.target(&selected.session, selected.pr.id(), cx), cx);
    }

    fn select(&mut self, target: Option<Picked>, cx: &mut Context<'_, Self>) {
        if target == self.selected {
            return;
        }
        if !matches!((&self.selected, &target), (Some(old), Some(new)) if old.pr.same_pr(&new.pr)) {
            self.link_form = None;
            self.page = PageScroll::new(cx.entity_id(), cx);
        }
        self.selected = target;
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
    /// PR's state; a failure that isn't on screen there is a notification
    /// too, titled `failed`.
    fn follow(
        id: PullRequestId,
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
                std::iter::once(description)
                    .chain(posts)
                    .filter(|(_, text)| !text.trim().is_empty())
                    .collect()
            });
        let mut parsed = std::mem::take(&mut self.texts);
        let mut changed = false;
        let order = wanted.iter().map(|(_, text)| text.clone()).collect();
        for (key, text) in wanted {
            let state = match parsed.remove(&key) {
                Some((shown, state)) if shown == text => state,
                Some((_, state)) => {
                    changed = true;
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
        match self.visibility {
            Visibility::Hidden => self.diagrams.stop(),
            Visibility::Shown if changed || self.diagrams.stopped() => {
                self.draw_diagrams(order, cx);
            }
            Visibility::Shown => {}
        }
    }

    /// Opens a link in the PR's text as one in the session's messages does,
    /// but one to the PR on screen, as to a comment of it, in the browser:
    /// the panel shows that PR already.
    fn on_link(&self) -> LinkHandler {
        let links = self.links.clone();
        let prs = self.prs.clone();
        let sidebar = self.sidebar.clone();
        let session = self.session.clone();
        let shown = self.selected.as_ref().map(|shown| shown.pr.id().clone());
        Arc::new(
            move |url: &SharedString, event: &ClickEvent, window: &mut Window, cx: &mut App| {
                let tree = sidebar.read(cx).list().pr_tree(&session);
                let linked = prs.read(cx).at_url(&tree, url);
                let on_screen = linked
                    .zip(shown.as_ref())
                    .is_some_and(|(linked, shown)| rho_ui_core::same_pr(&linked, shown));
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

    /// The PR: what it is and whose, then once its detail is read, its
    /// checks and description, each under a rule. With `trouble` shown
    /// above, no detail is on its way.
    fn render_pr(
        &self,
        summary: &PullRequestSummary,
        detail: Option<&PullRequestDetail>,
        owner: Option<AnyElement>,
        trouble: Option<&SharedString>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let content = v_flex().gap_4().child(
            v_flex()
                .gap_2()
                .child(identity(summary, detail, cx))
                .children(owner),
        );
        let Some(detail) = detail else {
            if trouble.is_some() {
                return content.into_any_element();
            }
            // Where the checks and description go, while they are read.
            return content
                .child(
                    v_flex()
                        .gap(space::SIBLING)
                        .child(Skeleton::new().h_4().w(relative(0.35)))
                        .child(Skeleton::new().h_4().w(relative(0.8)))
                        .child(Skeleton::new().h_4().w(relative(0.6))),
                )
                .into_any_element();
        };
        let description = self
            .text(DESCRIPTION)
            .unwrap_or_else(|| quiet("No description.", cx));
        let now = time::now_unix();
        content
            .child(section(
                "Checks",
                (!detail.checks.is_empty()).then(|| check_counts(&detail.checks, cx)),
                checks(detail, cx),
                cx,
            ))
            .children(self.actions(detail, cx))
            .child(section("Description", None, description, cx))
            .when(!detail.threads.is_empty(), |this| {
                this.child(section(
                    "On the code",
                    Some(quiet(open_threads(detail), cx)),
                    self.threads(detail, now, cx),
                    cx,
                ))
            })
            // Last, as it ends in the box to comment in.
            .child(section(
                "Conversation",
                None,
                self.conversation(detail, now, cx),
                cx,
            ))
            .into_any_element()
    }
}

/// The key of a PR's description in [`PullRequestSurface::texts`].
const DESCRIPTION: &str = "description";

/// A row in a list that a click acts on: its fill on hover reaches past
/// the list's edges, so what it starts with lines up with the heading.
fn row(id: impl Into<SharedString>, cx: &App) -> ObservedElement<Stateful<Div>> {
    let theme = cx.theme();
    h_flex()
        .id(id.into())
        .test_support()
        .h_7()
        .mx_neg_2()
        .px_2()
        .gap(space::SIBLING)
        .rounded(theme.radius)
}

/// Small muted text, for what isn't there and for counts.
fn quiet(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
        .into_any_element()
}

/// Opens Settings to add a forge for `host`, which nothing on `machine`
/// serves.
fn add_forge_button(machine: &MachineId, host: &str) -> impl IntoElement {
    let add = AddForge {
        machine: machine.clone(),
        host: host.to_owned(),
    };
    // A row of its own, so the column doesn't stretch the button.
    h_flex().child(
        Button::new("pull-request-add-forge")
            .outline()
            .small()
            .label("Add forge…")
            .on_click(move |_, window, cx| window.dispatch_action(Box::new(add.clone()), cx)),
    )
}

/// A part of the PR: its heading, with `aside` to the right, over `body`.
fn section(
    title: &'static str,
    aside: Option<AnyElement>,
    body: AnyElement,
    cx: &Context<'_, PullRequestSurface>,
) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .gap(space::SIBLING)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap(space::SIBLING)
                .text_xs()
                .child(
                    div()
                        .font_semibold()
                        .text_color(theme.muted_foreground)
                        .child(title),
                )
                .children(aside),
        )
        .child(body)
}

impl Render for PullRequestSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let Some(shown) = self.shown() else {
            return self.overview(window, cx);
        };
        self.ensure_comment_box(window, cx);
        let back_to_top = self.page.back_to_top(window, cx);
        let cx = &*cx;
        // A PR is linked by hand to the panel's own session alone.
        let own = shown.session == self.session;
        let tree = self.tree(cx);
        let linkers = self.linkers(&tree, cx);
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
        let unserved = match reading.link.and_then(|link| link.trouble.as_ref()) {
            Some(PullRequestTrouble::NoForge { host }) => Some(host),
            _ => None,
        };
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
                let owner = self.owner_line(&tree, cx);
                Some(self.render_pr(summary, detail, owner, reading.trouble.as_ref(), cx))
            }
        };
        v_flex()
            .id("pull-request")
            .test_support()
            .size_full()
            .child(toolbar(
                &reading,
                &shown.which,
                own.then(|| link_another(cx)),
                unlink_button(&linkers, self.pr().map(|pr| &pr.unlinking), cx),
                IconLine::of(rems(0.75), window, cx),
                cx,
            ))
            .children(self.link_form(cx))
            .child(
                v_flex()
                    .id("pull-request-body")
                    .test_support()
                    .gap_4()
                    .px_4()
                    .py_3()
                    .when_some(trouble, |this, why| {
                        this.child(
                            v_flex()
                                .id("pull-request-trouble")
                                .test_support()
                                .gap(space::SIBLING)
                                .child(Alert::warning("trouble", why).small())
                                .children(
                                    unserved.map(|host| add_forge_button(&self.at().machine, host)),
                                ),
                        )
                    })
                    .children(content)
                    .map(|body| self.page.page(body, back_to_top)),
            )
            .into_any_element()
    }
}
