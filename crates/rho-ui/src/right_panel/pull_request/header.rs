//! The top of the Pull request surface: the toolbar over the PR, and what
//! the PR is: its title, state, author, branches, size and review.

use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::PopupMenuItem,
    tag::Tag,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, Anchor, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};
use rho_ui_core::{PullRequestDetail, PullRequestId, PullRequestReview, PullRequestSummary};

use super::{link::Unlinking, PullRequestSurface};
use crate::design::space;
use crate::{
    design::{pill, IconLine, OnIconLine, Pill as _, TOOL},
    machines::SessionKey,
    menus::DropdownMenu as _,
    pictures::Pictures,
    pr_mark::state_look,
    pull_requests::{site_name, PullRequests, Reading, Seen, Which},
};

/// A session that links the PR on screen, which Unlink can unlink it from.
pub(super) struct Linker {
    pub(super) session: SessionKey,
    /// Its title; `None` for the panel's own session.
    pub(super) title: Option<Arc<str>>,
    /// Whether its agent watches the PR, which unlinking ends.
    pub(super) watched: bool,
}

/// Unlinks the PR from the one session that links it, or asks from which
/// of several, off while the last it asked of doesn't answer (`unlinking`).
/// It says when that ends an agent's watch too.
pub(super) fn unlink_button(
    linkers: &[Linker],
    unlinking: Option<&Unlinking>,
    cx: &Context<'_, PullRequestSurface>,
) -> Option<AnyElement> {
    let button = |label: SharedString| {
        Button::new("pull-request-unlink")
            .ghost()
            .with_size(TOOL)
            .icon(Lucide::Unlink)
            .accessibility_label(label.clone())
            .tooltip(label)
    };
    let watch = |linker: &Linker| {
        if linker.watched {
            " and end the agent's watch"
        } else {
            ""
        }
    };
    match linkers {
        [] => None,
        [one] => {
            let from = one
                .title
                .as_ref()
                .map_or_else(String::new, |title| format!(" from “{title}”"));
            let session = one.session.clone();
            let unlink = button(format!("Unlink{from}{}", watch(one)).into());
            let unlink = unlink.on_click(cx.listener(move |this, _, window, cx| {
                this.unlink(session.clone(), window, cx);
            }));
            Some(unlink.into_any_element())
        }
        several => {
            let view = cx.weak_entity();
            let items: Vec<(SessionKey, SharedString)> = several
                .iter()
                .map(|linker| {
                    let title = linker.title.as_deref().unwrap_or("This session");
                    let label = format!("{title}{}", watch(linker));
                    (linker.session.clone(), label.into())
                })
                .collect();
            let asking = matches!(unlinking, Some(Unlinking::Asking));
            let button = button("Unlink from…".into()).disabled(asking);
            let menu = button.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let menu = menu.label("Unlink from");
                items.iter().fold(menu, |menu, (session, label)| {
                    let (view, session) = (view.clone(), session.clone());
                    menu.item(
                        PopupMenuItem::new(label.clone()).on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.unlink(session.clone(), window, cx);
                            });
                        }),
                    )
                })
            });
            Some(menu.into_any_element())
        }
    }
}

/// Links another PR to the panel's session.
pub(super) fn link_another(cx: &Context<'_, PullRequestSurface>) -> Button {
    Button::new("pull-request-link")
        .ghost()
        .with_size(TOOL)
        .icon(Lucide::Link)
        .accessibility_label("Link another pull request")
        .tooltip("Link another pull request")
        .on_click(cx.listener(|this, _, window, cx| this.start_linking(window, cx)))
}

/// Back to the session's PRs, the current identity and its actions:
/// `link_another`, if it has one, and `unlink`, if something can.
pub(super) fn toolbar(
    reading: &Reading<'_>,
    which: &Which,
    link_another: Option<Button>,
    unlink: Option<AnyElement>,
    line: IconLine,
    cx: &Context<'_, PullRequestSurface>,
) -> impl IntoElement {
    let theme = cx.theme();
    let pr = match reading.seen {
        Seen::Pr(pr) => Some(pr),
        Seen::Disconnected(_) | Seen::Unserved(_) | Seen::Looking | Seen::Nothing(_) => None,
    };
    let url = pr.and_then(|pr| web_url(&pr.url));
    let linked = match which {
        Which::Branch => None,
        Which::Linked(id) => Some(id),
    };
    // A linked PR is named before it is found; a branch's once it is.
    let id: Option<&PullRequestId> = pr.map(|pr| &pr.id).or(linked);
    let watched = reading.link.is_some_and(|link| link.watched);
    let asks = reading.seen.asks();
    let name = id.map(|id| pr_name(id, line, cx));
    let tools = h_flex()
        .flex_shrink_0()
        .gap(space::PART)
        .when_some(pr.zip(url), |this, (pr, url)| {
            let open = SharedString::from(format!("Open on {}", site_name(&pr.id.host)));
            this.child(
                Button::new("pull-request-open")
                    .ghost()
                    .with_size(TOOL)
                    .icon(IconName::ExternalLink)
                    .accessibility_label(open.clone())
                    .tooltip(open)
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            )
        })
        .when(asks, |this| this.children(link_another))
        .when(asks, |this| this.children(unlink))
        .when(asks, |this| this.child(refresh_button(cx)));
    h_flex()
        .flex_shrink_0()
        .h_8()
        .gap(space::SIBLING)
        .pl_2()
        .child(
            Button::new("pr-back")
                .ghost()
                .with_size(TOOL)
                .icon(Lucide::ArrowLeft)
                .accessibility_label("Back to pull requests")
                .tooltip("Back to pull requests")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.back(cx);
                    this.overview
                        .get_or_insert_with(|| super::overview::Overview::new(window, cx))
                        .focus(window, cx);
                })),
        )
        .pr_3()
        .border_b_1()
        .border_color(theme.border)
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(space::PART)
                .children(name)
                .when(watched || linked.is_some(), |this| {
                    this.child(div().flex_shrink_0().on_icon_line(line).child(if watched {
                        "· watched"
                    } else {
                        "· linked"
                    }))
                }),
        )
        .child(tools)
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

/// The title, then its state, author and branches, then its size and
/// review, without the author or branches the forge left out.
pub(super) fn identity(
    summary: &PullRequestSummary,
    detail: Option<&PullRequestDetail>,
    cx: &Context<'_, PullRequestSurface>,
) -> impl IntoElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let (label, icon, color) = state_look(summary.state);
    let byline = h_flex()
        .flex_wrap()
        .items_center()
        .gap_x_2()
        .gap_y_1()
        .text_xs()
        .text_color(muted)
        .child(
            Tag::color(color)
                .pill(theme)
                .child(Icon::new(icon).with_size(pill::ICON))
                .child(label),
        )
        .children(
            detail
                .filter(|detail| !detail.author.is_empty())
                .map(|detail| {
                    div()
                        .id("pull-request-author")
                        .test_support()
                        .text_color(theme.foreground)
                        .child(format!("@{}", detail.author))
                }),
        )
        .children(
            detail
                .filter(|detail| !detail.head.is_empty() && !detail.base.is_empty())
                .map(|detail| {
                    h_flex()
                        .id("pull-request-branches")
                        .test_support()
                        .min_w_0()
                        .gap_1()
                        .child(Icon::new(Lucide::GitBranch).xsmall())
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(format!("{} → {}", detail.head, detail.base)),
                        )
                }),
        );
    v_flex()
        .gap_2()
        .child(
            div()
                .id("pull-request-title")
                .test_support()
                .aria_label(summary.title.clone())
                .text_base()
                .font_semibold()
                .child(summary.title.clone()),
        )
        .child(byline)
        .when_some(detail, |this, detail| {
            this.child(size_and_review(detail, cx))
        })
}

/// "+10 −2 3 files · Approved", without the counts where the forge left
/// any out: those read 0.
pub(super) fn size_and_review(
    detail: &PullRequestDetail,
    cx: &Context<'_, PullRequestSurface>,
) -> impl IntoElement {
    let theme = cx.theme();
    let review = match detail.review {
        PullRequestReview::Required => {
            Some(("Review required", Lucide::CircleAlert, theme.warning))
        }
        PullRequestReview::ChangesRequested => {
            Some(("Changes requested", Lucide::CircleX, theme.danger))
        }
        PullRequestReview::Approved => Some(("Approved", Lucide::CircleCheck, theme.success)),
        PullRequestReview::None => None,
        // The forge couldn't tell, or a review a newer rho sends.
        _ => Some((
            "Review unknown",
            Lucide::CircleQuestionMark,
            theme.muted_foreground,
        )),
    };
    let files = match detail.changed_files {
        1 => "1 file".to_owned(),
        count => format!("{count} files"),
    };
    let counts = (!detail.counts_incomplete).then(|| {
        h_flex()
            .id("pull-request-size")
            .test_support()
            .gap_2()
            .child(
                div()
                    .text_color(theme.green)
                    .child(format!("+{}", detail.additions)),
            )
            .child(
                div()
                    .text_color(theme.red)
                    .child(format!("−{}", detail.deletions)),
            )
            .child(files)
    });
    let both = counts.is_some() && review.is_some();
    h_flex()
        .flex_wrap()
        .items_center()
        .gap_x_2()
        .gap_y_1()
        .text_xs()
        .text_color(theme.muted_foreground)
        .children(counts)
        .when(both, |this| this.child("·"))
        .when_some(review, |this, (review, icon, color)| {
            this.child(
                h_flex()
                    .gap(space::PART)
                    .text_color(color)
                    .child(Icon::new(icon).xsmall().flex_shrink_0())
                    .child(review),
            )
        })
}

/// Has the daemon read the PR again, its detail too.
pub(super) fn refresh_button(cx: &Context<'_, PullRequestSurface>) -> Button {
    Button::new("pull-request-refresh")
        .ghost()
        .with_size(TOOL)
        .icon(IconName::RotateCw)
        .accessibility_label("Refresh")
        .tooltip("Refresh")
        .on_click(cx.listener(|this, _, _, cx| {
            this.prs.update(cx, PullRequests::refresh);
            // Before the retry, so it asks with the sign-in now being
            // checked rather than the last answer.
            this.sync_pictures(cx);
            this.pictures.update(cx, Pictures::retry);
        }))
}

/// `url` if it is a web page: check apps set their own links, and only
/// those open ([`crate::web_link`]).
pub(super) fn web_url(url: &str) -> Option<String> {
    crate::web_link::web_url(url).map(str::to_owned)
}
