//! The PR's conversation on the Pull request surface: its comments and
//! reviews in one timeline, its threads on the code, and the box to
//! comment in.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    avatar::Avatar,
    button::{Button, ButtonVariants as _},
    diff::DiffSide,
    h_flex,
    input::{InputEvent, TextareaState},
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Autocapitalize, Context, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
};

use rho_ui_core::{
    PullRequestActionKind, PullRequestDetail, PullRequestPost, PullRequestThread,
    PullRequestThreadSide, PullRequestThreadState, PullRequestVerdict,
};

use super::{
    changes::CodePlace, header::web_url, line, prose, quiet, section, Fold, PullRequestSurface,
};
use crate::design::{space, PROSE_WIDTH, TOOL};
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
        } else if empty {
            // Who posts it matters once there is something to post.
            (SharedString::default(), theme.muted_foreground)
        } else {
            let machine = &self.at().machine;
            let from = pull_requests::on(machine);
            let host = &detail.summary.id.host;
            let note = match self.prs.read(cx).forges().read(cx).login(machine, host) {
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
        let posts: Vec<_> = detail.posts.iter().filter(|post| says(post)).collect();
        v_flex()
            .gap_6()
            .when(posts.is_empty() && detail.older_posts == 0, |this| {
                this.child(quiet("No comments yet", cx))
            })
            .when(detail.older_posts > 0, |this| {
                this.child(quiet(format!("{} older on {site}", detail.older_posts), cx))
            })
            .children(posts.into_iter().map(|post| self.post(post, site, now, cx)))
            .children(self.comment_form(detail, cx))
            .into_any_element()
    }

    /// Who said it, when, and what a review decided, over what they said.
    fn post(
        &self,
        post: &PullRequestPost,
        site: &str,
        now: i64,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let verdict = post.verdict.and_then(|verdict| match verdict {
            PullRequestVerdict::Approved => Some(("approved", theme.success)),
            PullRequestVerdict::ChangesRequested => Some(("requested changes", theme.danger)),
            PullRequestVerdict::Commented => Some(("reviewed", theme.muted_foreground)),
            PullRequestVerdict::Dismissed => Some(("review dismissed", theme.muted_foreground)),
            // A verdict a newer rho sends goes unsaid.
            _ => None,
        });
        let url = web_url(&post.url);
        let open = SharedString::from(format!("Open on {site}"));
        let muted = theme.muted_foreground;
        let foreground = theme.foreground;
        // Not by its place, which a newer post or a deleted one changes, and
        // the keyboard would move to another.
        let id = fragment(&post.url).unwrap_or_else(|| post.url.clone());
        let said = v_flex()
            .id(SharedString::from(format!("pull-request-post-{id}")))
            .test_support()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .child(self.author(&post.author, post.avatar_url.as_deref(), cx))
                    .children(verdict.map(|(verdict, color)| {
                        div().flex_shrink_0().text_color(color).child(verdict)
                    }))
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
            .children(self.post_text(post, cx));
        self.page.part(said, &post.url)
    }

    /// Who wrote something: their picture, once it is fetched from `picture`,
    /// or their initials, and their name.
    pub(super) fn author(
        &self,
        name: &str,
        picture: Option<&str>,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement {
        let picture = picture.and_then(|at| self.prs.read(cx).avatar(at));
        // Kit's own sizes don't grow with the UI scale, but the initials do.
        let avatar = Avatar::new()
            .name(name.to_owned())
            .xsmall()
            .size_6()
            .when_some(picture, |avatar, picture| {
                avatar.src(crate::decoded::source(&picture))
            });
        h_flex().min_w_0().gap_2().child(avatar).child(
            div()
                .min_w_0()
                .truncate()
                .text_sm()
                .font_semibold()
                .text_color(cx.theme().foreground)
                .child(name.to_owned()),
        )
    }

    /// What `post` says: its first words if it is long, as those of bots are,
    /// until all of it is asked for.
    fn post_text(&self, post: &PullRequestPost, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let (_, state) = self.texts.get(post.url.as_str())?;
        let rendered = state.read(cx).rendered_text();
        let words = rendered.as_str();
        // One too long to be parsed at once has no words yet.
        if !state.read(cx).is_parsing() && words.chars().count() <= LONG {
            return self.text(&post.url).map(prose);
        }
        let fold = Fold::Post(post.url.clone());
        let is_open = self.is_open(&fold);
        let text = if is_open {
            prose(self.text(&post.url)?)
        } else {
            div()
                .w_full()
                .max_w(PROSE_WIDTH)
                .text_sm()
                .line_clamp(2)
                .text_ellipsis()
                .child(first_words(words))
                .into_any_element()
        };
        let more = Button::new(SharedString::from(format!("show-all-{}", post.url)))
            .text()
            .xsmall()
            .label(if is_open { "Show less" } else { "Show all" })
            .aria_expanded(is_open)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&fold, cx)));
        Some(
            v_flex()
                .gap(space::SIBLING)
                .child(text)
                // A row of its own, so the column doesn't stretch it.
                .child(h_flex().child(more))
                .into_any_element(),
        )
    }

    /// The comment threads on the code: those open, a line each, over one
    /// line for the resolved ones. `None` if there are none.
    pub(super) fn threads(
        &self,
        detail: &PullRequestDetail,
        now: i64,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        if detail.threads.is_empty() && detail.older_threads == 0 {
            return None;
        }
        let site = site_name(&detail.summary.id.host);
        let shows_resolved = self.is_open(&Fold::Resolved);
        // One resolved while the user reads it stays among the open ones.
        let is_read = |thread: &PullRequestThread| self.is_open(&Fold::Thread(thread.id.clone()));
        let (listed, resolved): (Vec<_>, Vec<_>) = detail
            .threads
            .iter()
            .partition(|thread| is_open(thread) || (!shows_resolved && is_read(thread)));
        let count = listed.iter().filter(|thread| is_open(thread)).count();
        let folds: Vec<Fold> = (resolved.iter())
            .map(|thread| Fold::Thread(thread.id.clone()))
            .collect();
        let rows = |threads: Vec<&PullRequestThread>| {
            let rows = threads.into_iter();
            v_flex().children(rows.map(|thread| self.thread(thread, detail, site, now, cx)))
        };
        let resolved_line = (!resolved.is_empty()).then(|| {
            line(
                "pull-request-resolved",
                Lucide::CircleCheck,
                format!("{} resolved", resolved.len()),
                cx.theme().muted_foreground,
                self.chevron(&Fold::Resolved),
                cx,
            )
            .aria_expanded(shows_resolved)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle(&Fold::Resolved, cx);
                if !this.is_open(&Fold::Resolved) {
                    // They close with it, or they would count as being read.
                    if let Some(pr) = this.shown_mut() {
                        pr.opened.retain(|fold| !folds.contains(fold));
                    }
                }
            }))
        });
        let body = v_flex()
            .when(detail.older_threads > 0, |this| {
                this.child(quiet(
                    format!("{} older on {site}", detail.older_threads),
                    cx,
                ))
            })
            .child(rows(listed))
            .children(resolved_line)
            .when(shows_resolved, |this| this.child(rows(resolved)));
        let aside = (count > 0).then(|| quiet(format!("{count} open"), cx));
        Some(section("On the code", aside, body.into_any_element(), cx).into_any_element())
    }

    /// The place `at` which `thread` is, which leads to it in the changes
    /// where they can show here.
    fn code_link(
        &self,
        thread: &PullRequestThread,
        detail: &PullRequestDetail,
        at: String,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        if !self.shows_changes(cx) {
            return div().child(at).into_any_element();
        }
        let code = CodePlace {
            path: thread.path.clone().into(),
            line: side(thread).zip(thread.line),
            head_oid: detail.summary.head_oid.clone(),
            is_outdated: thread.state == PullRequestThreadState::Outdated,
        };
        Button::new(SharedString::from(format!(
            "pull-request-code-{}",
            thread.id
        )))
        .text()
        .xsmall()
        .label(at)
        .on_click(cx.listener(move |this, _, window, cx| {
            // Not a click on the thread around it.
            cx.stop_propagation();
            this.show_code(code.clone(), window, cx);
        }))
        .into_any_element()
    }

    /// A thread: what it is about over the place it is on, which opens to its
    /// comments.
    fn thread(
        &self,
        thread: &PullRequestThread,
        detail: &PullRequestDetail,
        site: &str,
        now: i64,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let fold = Fold::Thread(thread.id.clone());
        let is_open = self.is_open(&fold);
        let chevron = self.chevron(&fold);
        let first = thread.comments.first();
        let about: SharedString = first
            .and_then(|post| self.texts.get(post.url.as_str()))
            .and_then(|(_, text)| {
                let text = text.read(cx).rendered_text();
                let first = lines(text.as_str()).next().map(str::to_owned);
                first
            })
            .unwrap_or_else(|| "A comment".to_owned())
            .into();
        let at = at(thread);
        let place = place(thread);
        let label = format!("{about} · {at} · {}", place.join(" · "));
        let at = self.code_link(thread, detail, at, cx);
        let head = Button::new(SharedString::from(format!(
            "pull-request-thread-{}",
            thread.id
        )))
        .ghost()
        .h_auto()
        .mx_neg_2()
        .px_2()
        .py_1p5()
        .rounded(theme.radius)
        .accessibility_label(label)
        .aria_expanded(is_open)
        .on_click(cx.listener(move |this, _, _, cx| this.toggle(&fold, cx)))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(space::SIBLING)
                .child(
                    // As wide as the icons of the lines, and beside the
                    // first line.
                    div()
                        .flex_shrink_0()
                        .w_3p5()
                        .h_5()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(chevron)
                                .xsmall()
                                .text_color(theme.muted_foreground),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .text_left()
                        .child(
                            div()
                                .w_full()
                                .text_sm()
                                .whitespace_normal()
                                .line_clamp(2)
                                .text_ellipsis()
                                .child(about),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_x_2()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(at)
                                .children(place),
                        ),
                ),
        );
        v_flex().child(head).when(is_open, |this| {
            this.child(
                v_flex()
                    // Under what it is about.
                    .pl(rems(1.375))
                    .pt_2()
                    .pb_4()
                    .gap_4()
                    .children((thread.comments.iter()).map(|post| self.post(post, site, now, cx)))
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

/// The side of the diff that `thread`'s line counts in. A rho before 3.35
/// doesn't say, and gives a comment on a whole file a line 1.
fn side(thread: &PullRequestThread) -> Option<DiffSide> {
    match thread.side? {
        PullRequestThreadSide::Old => Some(DiffSide::Original),
        PullRequestThreadSide::New => Some(DiffSide::Modified),
        _ => None,
    }
}

/// The file and the line `thread` is on.
fn at(thread: &PullRequestThread) -> String {
    let file = thread.path.rsplit('/').next().unwrap_or(&thread.path);
    match thread.line {
        Some(line) => format!("{file}:{line}"),
        None => file.to_owned(),
    }
}

/// Who started `thread`, and what else to know of it.
fn place(thread: &PullRequestThread) -> Vec<String> {
    let first = thread.comments.first();
    let mut place: Vec<String> = first.map(|post| post.author.clone()).into_iter().collect();
    let count = u32::try_from(thread.comments.len())
        .unwrap_or(u32::MAX)
        .saturating_add(thread.more_comments);
    if count > 1 {
        place.push(format!("{count} comments"));
    }
    match thread.state {
        PullRequestThreadState::Outdated => place.push("Outdated".to_owned()),
        PullRequestThreadState::Resolved => place.push("Resolved".to_owned()),
        _ => {}
    }
    place
}

/// How many characters a post says whole.
const LONG: usize = 600;

/// Whether `post` shows: an approval says something without any text; a
/// review that only holds comments on the code doesn't.
fn says(post: &PullRequestPost) -> bool {
    !post.body.trim().is_empty()
        || matches!(
            post.verdict,
            Some(PullRequestVerdict::Approved | PullRequestVerdict::ChangesRequested)
        )
}

/// Whether `thread` waits for something: one in a state a newer rho sends
/// may.
pub(super) fn is_open(thread: &PullRequestThread) -> bool {
    thread.state != PullRequestThreadState::Resolved
}

/// The part of the address `url` that names a post on its page.
pub(super) fn fragment(url: &str) -> Option<String> {
    url.split_once('#').map(|(_, fragment)| fragment.to_owned())
}

/// The address of `detail`'s post that `sought` names on its page, and what
/// hides it.
pub(super) fn post_at(
    detail: &PullRequestDetail,
    sought: &str,
) -> Option<(SharedString, Vec<Fold>)> {
    let is_it = |post: &&PullRequestPost| fragment(&post.url).as_deref() == Some(sought);
    let found = |post: &PullRequestPost, mut folds: Vec<Fold>| {
        folds.push(Fold::Post(post.url.clone()));
        (post.url.clone().into(), folds)
    };
    if let Some(post) = detail.posts.iter().filter(|post| says(post)).find(is_it) {
        return Some(found(post, Vec::new()));
    }
    detail.threads.iter().find_map(|thread| {
        let post = thread.comments.iter().find(is_it)?;
        let mut folds = vec![Fold::Thread(thread.id.clone())];
        if !is_open(thread) {
            folds.push(Fold::Resolved);
        }
        Some(found(post, folds))
    })
}

/// The lines of a post that say something, without the badges bots start
/// theirs with.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("[!"))
}

/// The first words of a long post, its headings and lists in one line.
fn first_words(text: &str) -> String {
    let mut words = String::new();
    for line in lines(text) {
        if words.len() >= LONG {
            break;
        }
        words.push_str(line);
        words.push_str(if line.ends_with(['.', ':', '!', '?', ',']) {
            " "
        } else {
            " · "
        });
    }
    words
}
