//! The PR's conversation on the Pull request surface: its comments and
//! reviews in one timeline, its threads on the code, and the box to
//! comment in.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    avatar::Avatar,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{InputEvent, TextareaState},
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Autocapitalize, Context, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};

use rho_ui_core::{
    PullRequestActionKind, PullRequestDetail, PullRequestPost, PullRequestThread,
    PullRequestThreadState, PullRequestVerdict,
};

use super::{header::web_url, quiet, row, PullRequestSurface};
use crate::design::{space, TOOL};
use crate::keys::mac_keys;
use crate::typed::{textarea, OnRestart};
use rho_ui_core::{ForgeActParams, ForgePullRequestAction};

use crate::{
    pull_requests::{self, site_name},
    time,
};

/// Where the comment being written stands.
#[derive(Default)]
pub(super) enum Posting {
    #[default]
    Idle,
    Sending,
    /// It wasn't posted, and why; the box still holds it.
    Failed(SharedString),
}

/// How tall the comment box grows, in lines, before it scrolls.
const COMMENT_ROWS: usize = 8;

impl PullRequestSurface {
    /// Whether a comment is typed and not posted, on any PR opened here.
    pub(super) fn has_comment(&self, cx: &App) -> bool {
        let mut boxes = (self.under_way.values()).filter_map(|pr| pr.comment_box.as_ref());
        boxes.any(|(input, _)| !input.read(cx).value().trim().is_empty())
    }

    /// Makes the comment box of the PR on screen, once.
    pub(super) fn ensure_comment_box(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(id) = self.selected.as_ref().map(|shown| shown.pr.id().clone()) else {
            return;
        };
        if self.pr_mut(&id).comment_box.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, COMMENT_ROWS)
                .placeholder("Leave a comment")
                .autocorrect(true)
                .autocapitalize(Autocapitalize::Sentences)
        });
        let events =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => this.send_comment(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            );
        self.pr_mut(&id).comment_box = Some((input, events));
    }

    /// Posts what the comment box holds on the PR on screen, and empties
    /// the box once it is posted.
    fn send_comment(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        let Some(pr) = self.pr() else {
            return;
        };
        let Some((input, _)) = &pr.comment_box else {
            return;
        };
        let body = input.read(cx).value().trim().to_owned();
        if body.is_empty() || matches!(pr.posting, Posting::Sending) {
            return;
        }
        let Some(id) = self.shown_pr(cx) else {
            return;
        };
        let input = input.clone();
        self.pr_mut(&id).posting = Posting::Sending;
        let comment = ForgeActParams::new(id, ForgePullRequestAction::Comment { body });
        self.act_on(comment, window, cx, move |pr, result, window, cx| {
            pr.posting = match result {
                Ok(()) => {
                    input.update(cx, |input, cx| input.set_value("", window, cx));
                    Posting::Idle
                }
                Err(why) => Posting::Failed(why),
            };
        });
    }

    /// The comment box, with who it posts as and the button that posts it,
    /// if the forge takes comments.
    fn comment_form(
        &self,
        detail: &PullRequestDetail,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        if !detail.actions.contains(&PullRequestActionKind::Comment) {
            return None;
        }
        let pr = self.pr()?;
        let (input, _) = pr.comment_box.as_ref()?;
        let theme = cx.theme();
        let sending = matches!(pr.posting, Posting::Sending);
        let empty = input.read(cx).value().trim().is_empty();
        let (note, color) = if let Posting::Failed(why) = &pr.posting {
            (why.clone(), theme.danger)
        } else {
            let machine = &self.at().machine;
            let from = pull_requests::on(machine);
            let host = &detail.summary.id.host;
            let note = match self.prs.read(cx).login(machine, host, cx) {
                Some(login) => format!("As @{login} from {from}"),
                None => format!("From {from}"),
            };
            (note.into(), theme.muted_foreground)
        };
        let shortcut = if mac_keys(cx) {
            "Comment (⌘Enter)"
        } else {
            "Comment (Ctrl+Enter)"
        };
        let form = v_flex()
            .gap(space::SIBLING)
            .pt_2()
            .child(
                div()
                    .id("pull-request-comment-box")
                    .test_support()
                    .child(textarea(input, OnRestart::Waits(&self.waits)).disabled(sending)),
            )
            .child(
                h_flex()
                    .gap(space::SIBLING)
                    .child(
                        div()
                            .id("pull-request-comment-note")
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(color)
                            .child(note),
                    )
                    .child(
                        Button::new("pull-request-comment")
                            .primary()
                            .with_size(TOOL)
                            .label("Comment")
                            .tooltip(shortcut)
                            .loading(sending)
                            .disabled(empty || sending)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send_comment(window, cx);
                            })),
                    ),
            );
        Some(form.into_any_element())
    }

    /// The comments and reviews, oldest first.
    pub(super) fn conversation(
        &self,
        detail: &PullRequestDetail,
        now: i64,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let site = site_name(&detail.summary.id.host);
        v_flex()
            .gap_4()
            .when(detail.posts.is_empty() && detail.older_posts == 0, |this| {
                this.child(quiet("No comments yet.", cx))
            })
            .when(detail.older_posts > 0, |this| {
                this.child(quiet(format!("{} older on {site}", detail.older_posts), cx))
            })
            .children(detail.posts.iter().enumerate().map(|(ix, post)| {
                self.post(
                    format!("pull-request-post-{ix}").into(),
                    post,
                    site,
                    now,
                    cx,
                )
            }))
            .children(self.comment_form(detail, cx))
            .into_any_element()
    }

    /// Who said it, when, and what a review decided, over what they said.
    fn post(
        &self,
        id: SharedString,
        post: &PullRequestPost,
        site: &str,
        now: i64,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let verdict = post.verdict.and_then(|verdict| match verdict {
            PullRequestVerdict::Approved => Some(("approved", Lucide::CircleCheck, theme.success)),
            PullRequestVerdict::ChangesRequested => {
                Some(("requested changes", Lucide::CircleX, theme.danger))
            }
            PullRequestVerdict::Commented => {
                Some(("reviewed", Lucide::Eye, theme.muted_foreground))
            }
            PullRequestVerdict::Dismissed => Some((
                "review dismissed",
                Lucide::CircleSlash,
                theme.muted_foreground,
            )),
            // A verdict a newer rho sends goes unsaid.
            _ => None,
        });
        let url = web_url(&post.url);
        let open = SharedString::from(format!("Open on {site}"));
        let muted = theme.muted_foreground;
        let foreground = theme.foreground;
        // The author's picture once it is fetched, their initials until
        // then.
        let mut avatar = Avatar::new().name(post.author.clone()).small();
        let picture = post.avatar_url.as_ref();
        if let Some(picture) = picture.and_then(|at| self.prs.read(cx).avatar(at)) {
            avatar = avatar.src(crate::decoded::source(&picture));
        }
        v_flex()
            .id(id)
            .test_support()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .child(avatar)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_medium()
                            .text_color(foreground)
                            .child(post.author.clone()),
                    )
                    .when_some(verdict, |this, (verdict, icon, color)| {
                        this.child(
                            h_flex()
                                .flex_shrink_0()
                                .gap_1()
                                .text_color(color)
                                .child(Icon::new(icon).xsmall())
                                .child(verdict),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("age")
                            .flex_shrink_0()
                            .text_color(muted)
                            .child(time::relative_age(now - post.at))
                            .when_some(url, |this, url| {
                                this.cursor_pointer()
                                    .hover(move |style| style.text_color(foreground))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(open.clone()).build(window, cx)
                                    })
                                    .on_click(move |_, _, cx| cx.open_url(&url))
                            }),
                    ),
            )
            // Under the name, past the avatar.
            .when_some(self.text(&post.url), |this, text| {
                this.child(div().pl_8().child(text))
            })
    }

    /// The comment threads on the code, each under the place it is on.
    /// See [`open_threads`] for the heading's count.
    pub(super) fn threads(
        &self,
        detail: &PullRequestDetail,
        now: i64,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let site = site_name(&detail.summary.id.host);
        v_flex()
            .gap_1()
            .when(detail.older_threads > 0, |this| {
                this.child(quiet(
                    format!("{} older on {site}", detail.older_threads),
                    cx,
                ))
            })
            .children(
                detail
                    .threads
                    .iter()
                    .enumerate()
                    .map(|(ix, thread)| self.thread(ix, thread, site, now, cx)),
            )
            .into_any_element()
    }

    /// Whether the user opened or closed `thread` of the PR on screen.
    fn is_flipped(&self, thread: &str) -> bool {
        self.pr().is_some_and(|pr| pr.flipped.contains(thread))
    }

    /// Opens or closes `thread` of the PR on screen.
    fn flip(&mut self, thread: &str) {
        let Some(id) = self.selected.as_ref().map(|shown| shown.pr.id().clone()) else {
            return;
        };
        let flipped = &mut self.pr_mut(&id).flipped;
        if !flipped.remove(thread) {
            flipped.insert(thread.to_owned());
        }
    }

    /// A thread: a row naming its file and line, which opens and closes
    /// it, over its comments. One in a state a newer rho sends draws as
    /// open.
    fn thread(
        &self,
        ix: usize,
        thread: &PullRequestThread,
        site: &str,
        now: i64,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let resolved = thread.state == PullRequestThreadState::Resolved;
        let open = resolved == self.is_flipped(&thread.id);
        let (dir, file) = match thread.path.rsplit_once('/') {
            Some((dir, file)) => (Some(dir.to_owned()), file.to_owned()),
            None => (None, thread.path.clone()),
        };
        let place = match thread.line {
            Some(line) => format!("{file}:{line}"),
            None => file,
        };
        let state = match thread.state {
            PullRequestThreadState::Outdated => Some("Outdated"),
            PullRequestThreadState::Resolved => Some("Resolved"),
            // Open, or a state a newer rho sends.
            _ => None,
        };
        let count = u32::try_from(thread.comments.len())
            .unwrap_or(u32::MAX)
            .saturating_add(thread.more_comments);
        let id = thread.id.clone();
        let muted = theme.muted_foreground;
        v_flex()
            .child(
                row(format!("pull-request-thread-{ix}"), cx)
                    .text_xs()
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.flip(&id);
                        cx.notify();
                    }))
                    .child(
                        Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .xsmall()
                        .flex_shrink_0()
                        .text_color(muted),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(if resolved { muted } else { theme.foreground })
                            .child(place),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(muted)
                            .children(dir),
                    )
                    .children(
                        state.map(|state| div().flex_shrink_0().text_color(muted).child(state)),
                    )
                    // Closed, how many comments it hides.
                    .when(!open, |this| {
                        this.child(
                            h_flex()
                                .flex_shrink_0()
                                .gap(space::PART)
                                .text_color(muted)
                                .child(Icon::new(Lucide::MessageSquare).xsmall().flex_shrink_0())
                                .child(count.to_string()),
                        )
                    }),
            )
            .when(open, |this| {
                this.child(
                    v_flex()
                        .pl_5()
                        .pt_2()
                        .pb_3()
                        .gap_3()
                        .children(thread.comments.iter().enumerate().map(|(jx, post)| {
                            self.post(
                                format!("pull-request-thread-{ix}-{jx}").into(),
                                post,
                                site,
                                now,
                                cx,
                            )
                        }))
                        .when(thread.more_comments > 0, |this| {
                            this.child(quiet(
                                format!("{} more on {site}", thread.more_comments),
                                cx,
                            ))
                        }),
                )
            })
    }
}

/// How many of the PR's threads are open: "2 open", or "All resolved".
pub(super) fn open_threads(detail: &PullRequestDetail) -> String {
    let open = detail
        .threads
        .iter()
        .filter(|thread| thread.state != PullRequestThreadState::Resolved)
        .count();
    match open {
        0 => "All resolved".to_owned(),
        open => format!("{open} open"),
    }
}
