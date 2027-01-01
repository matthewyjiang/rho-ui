//! The top of the Pull request surface, over its tabs: the toolbar, whose
//! menu has what is needed rarely, and what the PR is: its title, whose it
//! is, its state with what stops it, and its size.

use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::PopupMenuItem,
    tab::{Tab, TabBar},
    v_flex, ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, Anchor, AnyElement, App, ClickEvent, ClipboardItem, Context, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    session_list::{Check, Note, PrTree, Standing},
    ForgePullRequestAction, PullRequestDetail, PullRequestId, PullRequestMergeable,
    PullRequestReview, PullRequestState, PullRequestSummary,
};

use super::{
    actions::OtherStep, changes::grouped, link::Unlinking, quiet, scroll::TABS_CONTEXT, PrTab,
    PullRequestSurface,
};
use crate::design::{space, CONTENT_WIDTH};
use crate::{
    design::{IconLine, OnIconLine, TOOL},
    machines::SessionKey,
    menus::DropdownMenu as _,
    pr_mark::{note_shown, state_shown},
    pull_requests::{every_post, site_name, Reading, Seen, Which},
};

/// A session that links the PR on screen, which Unlink can unlink it from.
pub(super) struct Linker {
    pub(super) session: SessionKey,
    /// Its title; `None` for the panel's own session.
    pub(super) title: Option<Arc<str>>,
    /// Whether its agent watches the PR, which unlinking ends.
    pub(super) watched: bool,
}

/// What unlinks the PR from each of `linkers` is called. It says when that
/// ends an agent's watch too.
fn unlink_labels(linkers: Vec<Linker>) -> Vec<(SessionKey, SharedString)> {
    let is_lone = linkers.len() == 1;
    let label = |linker: Linker| {
        let from = match &linker.title {
            Some(title) => format!(" from “{title}”"),
            None if is_lone => String::new(),
            None => " from this session".to_owned(),
        };
        let watch = if linker.watched {
            " and end the agent's watch"
        } else {
            ""
        };
        (linker.session, format!("Unlink{from}{watch}").into())
    };
    linkers.into_iter().map(label).collect()
}

/// What an item of the PR's menu does.
type Act = Box<dyn Fn(&mut PullRequestSurface, &mut Window, &mut Context<'_, PullRequestSurface>)>;

impl PullRequestSurface {
    /// Back to the session's PRs, the current identity, its page and its
    /// menu.
    pub(super) fn toolbar(
        &self,
        reading: &Reading<'_>,
        which: &Which,
        tree: &PrTree,
        line: IconLine,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement {
        let pr = match reading.seen {
            Seen::Pr(pr) => Some(pr),
            Seen::Disconnected(_) | Seen::Unserved(_) | Seen::Looking | Seen::Nothing(_) => None,
        };
        let linked = match which {
            Which::Branch | Which::Repo(_) => None,
            Which::Linked(id) | Which::Unlinked(id) => Some(id),
        };
        // One named by itself shows its name before it is found; a branch's
        // once it is.
        let id: Option<&PullRequestId> = pr.map(|pr| &pr.id).or(linked);
        let page = pr.and_then(|pr| Some((site_name(&pr.id.host), web_url(&pr.url)?)));
        let open = page.map(|(site, url)| {
            let open = SharedString::from(format!("Open on {site}"));
            Button::new("pull-request-open")
                .ghost()
                .with_size(TOOL)
                .icon(IconName::ExternalLink)
                .accessibility_label(open.clone())
                .tooltip(open)
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        h_flex()
            .flex_shrink_0()
            .h_10()
            // An icon starts 5 px into its button.
            .px(rems(self.inset(cx).0 - 0.3125))
            .gap(space::SIBLING)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(
                Button::new("pr-back")
                    .ghost()
                    .with_size(TOOL)
                    .icon(Lucide::ArrowLeft)
                    .accessibility_label("Back to pull requests")
                    .tooltip("Back to pull requests")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let Some(shown) = &this.selected else {
                            return;
                        };
                        let pr = shown.pr.id().clone();
                        this.back(cx);
                        this.pr_list
                            .get_or_insert_with(|| super::list::ListPage::new(window, cx))
                            .return_from(&pr);
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .children(id.map(|id| pr_name(id, line, cx))),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(space::PART)
                    .children(open)
                    .when(reading.seen.asks(), |this| {
                        this.child(self.menu(pr, tree, cx))
                    }),
            )
    }

    /// The menu of what is done to the PR rarely, or not yet: of `pr`, once
    /// it is found.
    fn menu(
        &self,
        pr: Option<&PullRequestSummary>,
        tree: &PrTree,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement {
        let view = cx.weak_entity();
        let machine = &self.at().machine;
        let detail = pr.and_then(|pr| self.prs.read(cx).detail(machine, &pr.id));
        let head = detail
            .map(|detail| detail.head.clone())
            .filter(|head| !head.is_empty());
        let steps = detail.map_or_default(|detail| self.other_steps(detail, cx));
        let is_acting = self.is_acting();
        let is_drafting =
            self.pr().and_then(|pr| pr.acting.running()) == Some(&ForgePullRequestAction::Draft);
        let is_unlinking = matches!(self.pr().map(|pr| &pr.unlinking), Some(Unlinking::Asking));
        let unlinks = unlink_labels(self.linkers(tree, cx));
        // A PR is linked by hand to the panel's own session alone.
        let links = *self.at() == self.session;
        Button::new("pull-request-more")
            .ghost()
            .with_size(TOOL)
            .icon(Lucide::Ellipsis)
            .accessibility_label("More")
            .tooltip("More")
            .loading(is_drafting)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let item = |label: SharedString, icon: Lucide, act: Act| {
                    let view = view.clone();
                    PopupMenuItem::new(label)
                        .icon(icon)
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| act(this, window, cx));
                        })
                };
                let mut menu = menu.item(item(
                    "Refresh".into(),
                    Lucide::RefreshCw,
                    Box::new(|this, _, cx| this.refresh(cx)),
                ));
                if let Some(head) = head.clone() {
                    let label = format!("Copy branch {head}");
                    menu = menu.item(PopupMenuItem::new(label).icon(Lucide::Copy).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(head.clone()));
                        },
                    ));
                }
                if !steps.is_empty() {
                    menu = menu.separator();
                }
                for step in steps.clone() {
                    let step = match step {
                        OtherStep::Merge(method, label) => item(
                            label.into(),
                            Lucide::GitMerge,
                            Box::new(move |this, _, cx| this.confirm_merge(method, cx)),
                        ),
                        OtherStep::Draft(draft) => item(
                            "Convert to draft".into(),
                            Lucide::GitPullRequestDraft,
                            Box::new(move |this, window, cx| this.act(draft.clone(), window, cx)),
                        ),
                    };
                    menu = menu.item(step.disabled(is_acting));
                }
                if links || !unlinks.is_empty() {
                    menu = menu.separator();
                }
                if links {
                    menu = menu.item(item(
                        "Link another pull request".into(),
                        Lucide::Link,
                        Box::new(PullRequestSurface::start_linking),
                    ));
                }
                for (session, label) in &unlinks {
                    let session = session.clone();
                    let unlink = item(
                        label.clone(),
                        Lucide::Unlink,
                        Box::new(move |this, window, cx| {
                            this.unlink(session.clone(), window, cx);
                        }),
                    );
                    menu = menu.item(unlink.disabled(is_unlinking));
                }
                menu
            })
    }

    /// What the PR is.
    pub(super) fn identity(
        &self,
        summary: &PullRequestSummary,
        detail: Option<&PullRequestDetail>,
        tree: &PrTree,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        // The forge names no author it doesn't know, nor who asks.
        let author = detail
            .filter(|detail| !detail.author.is_empty())
            .filter(|detail| detail.viewer.as_ref() != Some(&detail.author))
            .map(|detail| {
                // The forge gives a picture only with what its person posts.
                let picture = every_post(detail)
                    .filter(|post| post.author == detail.author)
                    .find_map(|post| post.avatar_url.as_deref());
                div()
                    .id("pull-request-author")
                    .test_support()
                    .child(self.author(&detail.author, picture, cx))
            });
        let identity = v_flex()
            .gap_2()
            .max_w(CONTENT_WIDTH)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .id("pull-request-title")
                            .test_support()
                            .aria_label(summary.title.clone())
                            .text_base()
                            .font_semibold()
                            .child(summary.title.clone()),
                    )
                    .children(author)
                    .children(self.owner_line(tree, cx)),
            )
            .child(
                // The size goes under the state where they don't fit.
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x_4()
                    .gap_y_1()
                    .child(status(summary, detail, cx))
                    .children(detail.and_then(|detail| self.size(detail, cx))),
            )
            .children(other_repositories_lines(summary, cx));
        div()
            .flex_shrink_0()
            .pt_2()
            .pb_4()
            .px(self.inset(cx))
            .child(identity)
            .into_any_element()
    }

    /// The PR's tabs. That of its changes isn't there if they can't be read,
    /// which Rho may only have found out on it.
    pub(super) fn tabs(&self, cx: &Context<'_, Self>) -> AnyElement {
        let theme = cx.theme();
        let tab = self.pr().map_or_default(|pr| pr.tab);
        let has_changes = tab == PrTab::Changes || self.shows_changes(cx);
        let tabs = TabBar::new("pull-request-tabs")
            .underline()
            .selected_index(match tab {
                PrTab::Overview => 0,
                PrTab::Conversation => 1,
                PrTab::Changes => 2,
            })
            .child(Tab::new().label("Overview"))
            .child(Tab::new().label("Conversation"))
            .when(has_changes, |this| {
                this.child(
                    Tab::new()
                        .label("Changes")
                        .aria_label("Pull request changes"),
                )
            })
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.turn_to(
                    match ix {
                        0 => PrTab::Overview,
                        1 => PrTab::Conversation,
                        _ => PrTab::Changes,
                    },
                    cx,
                );
            }));
        div()
            .flex_shrink_0()
            .border_b_1()
            .border_color(theme.border)
            .px(self.inset(cx))
            .key_context(TABS_CONTEXT)
            .child(tabs)
            .into_any_element()
    }

    /// "32 files +2905 −717", which opens the changes: here, or on GitHub if
    /// they can't be read or the click asks for the browser. Without the
    /// counts where the forge left any out: those read 0.
    fn size(&self, detail: &PullRequestDetail, cx: &Context<'_, Self>) -> Option<AnyElement> {
        if detail.counts_incomplete {
            return None;
        }
        let theme = cx.theme();
        let files = match detail.changed_files {
            1 => "1 file".to_owned(),
            count => format!("{} files", grouped(count.into())),
        };
        let (added, deleted) = (detail.additions, detail.deletions);
        let label = format!("{files}, {added} lines added, {deleted} deleted");
        let count = |sign: char, count: u32, color: Hsla| {
            div()
                .font_medium()
                .text_color(color)
                .child(format!("{sign}{count}"))
        };
        let counts = h_flex()
            .gap(space::SIBLING)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(files)
            .child(count('+', added, theme.green))
            .child(count('−', deleted, theme.red));
        let machine = &self.at().machine;
        let page = self.prs.read(cx).changes_page(machine, &detail.summary, cx);
        let page = page.map(SharedString::from);
        let shows_here = self.shows_changes(cx);
        if page.is_none() && !shows_here {
            return Some(
                div()
                    .id("pull-request-size")
                    .test_support()
                    .aria_label(label)
                    .child(counts)
                    .into_any_element(),
            );
        }
        let site = site_name(&detail.summary.id.host);
        let open = Button::new("pull-request-size")
            .text()
            .xsmall()
            .accessibility_label(label)
            .when(!shows_here, |this| {
                this.tooltip(format!("Open the changes on {site}"))
            })
            .on_click(
                cx.listener(move |this, event: &ClickEvent, window, cx| match &page {
                    Some(page) if !shows_here || event.modifiers().modified() => {
                        crate::web_link::open(page, event, window, cx);
                    }
                    _ => this.turn_to(PrTab::Changes, cx),
                }),
            )
            .child(counts);
        Some(open.into_any_element())
    }
}

/// The PR's state, and all that stands between it and a merge, in the
/// words the list has for them. Checks that passed go unsaid.
fn status(
    summary: &PullRequestSummary,
    detail: Option<&PullRequestDetail>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let is_live = matches!(
        summary.state,
        PullRequestState::Open | PullRequestState::Draft
    );
    let (state, icon, color) = state_shown(summary.state, theme);
    let mut said = vec![(SharedString::from(state), Some(icon), color)];
    let first = Standing::of(Some(summary), None).note;
    let mergeable = detail.map(|detail| detail.mergeable).or(summary.mergeable);
    // The list has room for one note, so failing checks hide a conflict.
    let conflicts = (is_live && mergeable == Some(PullRequestMergeable::Conflicting))
        .then_some(Note::Conflicts)
        .filter(|note| first != Some(*note));
    let notes = first
        .filter(|note| *note != Note::Checks(Check::Passed))
        .into_iter()
        .chain(conflicts);
    said.extend(notes.map(|note| {
        let (words, icon, color) = note_shown(note, cx.theme());
        let base = detail.map_or("", |detail| detail.base.as_str());
        let words = match note {
            Note::Conflicts if !base.is_empty() => format!("{words} with {base}").into(),
            _ => words.into(),
        };
        // Only what asks for something has an icon of its own.
        let asks = matches!(note, Note::Conflicts | Note::Checks(Check::Failing));
        (words, asks.then_some(icon), color)
    }));
    let review = detail.map(|detail| detail.review).or(summary.review);
    match review.filter(|_| is_live) {
        Some(PullRequestReview::Required) => said.push((
            "Review required".into(),
            Some(Lucide::CircleAlert),
            theme.warning,
        )),
        Some(PullRequestReview::ChangesRequested) => said.push((
            "Changes requested".into(),
            Some(Lucide::CircleX),
            theme.danger,
        )),
        _ => {}
    }
    let label: Vec<&str> = said.iter().map(|(words, ..)| words.as_ref()).collect();
    h_flex()
        .id("pull-request-status")
        .test_support()
        .aria_label(label.join(" · "))
        .flex_wrap()
        .items_center()
        .gap_x_4()
        .gap_y_1()
        .text_sm()
        .children(said.into_iter().map(|(words, icon, color)| {
            h_flex()
                .gap_1p5()
                .text_color(color)
                .children(icon.map(|icon| Icon::new(icon).small().flex_shrink_0()))
                .child(words)
        }))
}

/// The other repositories the PR changes, as one of some forges can.
pub(super) fn other_repositories(summary: &PullRequestSummary) -> Vec<String> {
    let id = &summary.id;
    let is_own = |owner: &str, name: &str| {
        owner.eq_ignore_ascii_case(&id.owner) && name.eq_ignore_ascii_case(&id.name)
    };
    let others = summary.repos.iter();
    others
        .filter(|repo| !is_own(&repo.owner, &repo.name))
        .map(|repo| format!("{}/{}", repo.owner, repo.name))
        .collect()
}

/// A line for each of them.
fn other_repositories_lines(summary: &PullRequestSummary, cx: &App) -> Option<AnyElement> {
    let others = other_repositories(summary).into_iter();
    let others: Vec<String> = others
        .map(|other| format!("Also changes {other}"))
        .collect();
    (!others.is_empty()).then(|| {
        v_flex()
            .id("pull-request-repositories")
            .test_support()
            .aria_label(others.join(" · "))
            .gap_1()
            .children(others.into_iter().map(|other| quiet(other, cx)))
            .into_any_element()
    })
}

/// The PR `id` names on one line, with its host unless that is github.com.
pub(super) fn full_name(id: &PullRequestId) -> String {
    if id.host.eq_ignore_ascii_case("github.com") {
        id.to_string()
    } else {
        format!("{}/{id}", id.host)
    }
}

/// The PR `id` names: its repository, then its number.
fn pr_name(id: &PullRequestId, line: IconLine, cx: &Context<'_, PullRequestSurface>) -> AnyElement {
    h_flex()
        .min_w_0()
        .gap_1()
        .on_icon_line(line)
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(if id.host.eq_ignore_ascii_case("github.com") {
                    format!("{}/{}", id.owner, id.name)
                } else {
                    format!("{}/{}/{}", id.host, id.owner, id.name)
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_color(cx.theme().foreground)
                .child(format!("#{}", id.number)),
        )
        .into_any_element()
}

/// `url` if it is a web page: check apps set their own links, and only
/// those open ([`crate::web_link`]).
pub(super) fn web_url(url: &str) -> Option<String> {
    crate::web_link::web_url(url).map(str::to_owned)
}
