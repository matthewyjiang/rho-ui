//! The list of a session with others under it: the pull requests of
//! its whole tree, as rho-ui-core orders and folds them
//! ([`rho_ui_core::session_list::PrTree`]). Those that ask for something
//! come first, each naming its workstream on a lead and its session
//! elsewhere. The rest folds into lines: the quiet drafts, and the merged
//! and closed ones, a line for each of a lead's workstreams and one for
//! those that only a folder has. A last line says what of the tree isn't
//! there.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    Icon,
};
use rho_ui_core::{
    session_list::{
        EndedOf, EndedPrs, FoldEnded, Listing, Naming, PrList, PrTree, TreePr, Urgency,
    },
    Kind, PullRequestState,
};

use super::{
    header::Linker,
    list::{
        board, card, look, row_inset, Filters, Found, ListFold, ListPage, Listed, Nothing, PrRow,
        Shape, StatusGroup, Work,
    },
    *,
};
use crate::pull_requests::Serving;

/// What a fold's lines and a tree's rows are drawn from.
struct Drawn<'a> {
    tree: &'a PrTree,
    pr_list: &'a ListPage,
    /// Whether the search or a filter is on, which opens every fold.
    finding: bool,
    naming: Naming,
    /// Whether the panel's session is a lead, whose rows name their
    /// workstream rather than their session.
    lead: bool,
}

impl Drawn<'_> {
    fn is_open(&self, fold: &ListFold) -> bool {
        self.finding || self.pr_list.is_open(fold)
    }

    fn chevron(&self, fold: &ListFold) -> Icon {
        let icon = if self.is_open(fold) {
            Lucide::ChevronDown
        } else {
            Lucide::ChevronRight
        };
        Icon::new(icon).xsmall()
    }

    /// Whose `pr` is, for its row; `None` for the panel's own session's.
    fn whose(&self, pr: &TreePr<'_>) -> Option<SharedString> {
        let member = &self.tree.members[pr.owner];
        let named = match (member.stream, self.lead) {
            (None, _) => return None,
            (Some(stream), true) => &self.tree.members[stream],
            (Some(_), false) => member,
        };
        Some(named.title.to_string().into())
    }
}

impl PullRequestSurface {
    /// The panel's session and those under it.
    pub(super) fn tree(&self, cx: &App) -> PrTree {
        self.sidebar.read(cx).list().pr_tree(&self.session)
    }

    /// The PRs of `tree` that `query` and the filters show.
    pub(super) fn tree_list(
        &self,
        pr_list: &ListPage,
        tree: &PrTree,
        query: &str,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> Found {
        let prs = self.prs.read(cx);
        let list = self.sidebar.read(cx).list();
        let gone: HashSet<&SessionKey> = tree
            .members
            .iter()
            .filter(|member| member.listed != Listing::Row && prs.is_gone(&member.id))
            .map(|member| &member.id)
            .collect();
        let mut found = prs.of_tree(tree);
        let mut sets = tree.members.iter().filter_map(|member| prs.of(&member.id));
        let naming = match Naming::of(&found) {
            // Which of a folder's repositories it is of, a number doesn't say.
            Naming::Number if sets.any(|set| !set.repos.is_empty()) => Naming::Repository,
            naming => naming,
        };
        let drawn = Drawn {
            tree,
            pr_list,
            finding: !query.is_empty() || pr_list.filters != Filters::default(),
            naming,
            lead: list
                .row(&self.session)
                .is_some_and(|row| row.kind == Kind::Lead),
        };
        let all = found.clone();
        found.retain(|pr| {
            let work = || {
                let row = list.row(&tree.members[pr.owner].id);
                // One without a row does nothing any more.
                Some(row.map_or(Work::Finished, Work::of))
            };
            // One on its way isn't known not to match.
            pr.standing.urgency == Urgency::Loading || pr_list.shows(pr, query, work)
        });
        let missing = if drawn.finding {
            None
        } else {
            self.missing(tree, &gone, cx)
        };
        if found.is_empty() {
            return Found::new(&all, Listed::Nothing(Nothing::of(all.len()), missing));
        }
        let rows = if pr_list.board {
            self.tree_board(&found, &drawn, cx)
        } else {
            self.tree_rows(found, &drawn, window, cx)
        };
        let content = v_flex().child(rows).children(missing);
        Found::new(&all, Listed::Rows(content.into_any_element()))
    }

    /// `pr` as a card of the board.
    fn tree_card(&self, pr: &TreePr<'_>, drawn: &Drawn<'_>, cx: &Context<'_, Self>) -> Div {
        let row = PrRow {
            pr: *pr,
            session: &drawn.tree.members[pr.owner].id,
            naming: drawn.naming,
            whose: drawn.whose(pr),
            shape: Shape::Card,
            focus: drawn.pr_list.keys.of(PrKey::of(pr.id), cx),
        };
        card(&row, &self.under_way, cx)
    }

    /// `prs` as rows, each with `whose` it is.
    fn pr_rows(
        &self,
        prs: &[TreePr<'_>],
        whose: impl Fn(&TreePr<'_>) -> Option<SharedString>,
        drawn: &Drawn<'_>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let rows = prs.iter().map(|pr| PrRow {
            pr: *pr,
            session: &drawn.tree.members[pr.owner].id,
            naming: drawn.naming,
            whose: whose(pr),
            shape: Shape::Row,
            focus: drawn.pr_list.keys.of(PrKey::of(pr.id), cx),
        });
        self.rows(rows.collect(), drawn.pr_list, window, cx)
    }

    fn tree_rows(
        &self,
        found: Vec<TreePr<'_>>,
        drawn: &Drawn<'_>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let ended = if drawn.lead {
            FoldEnded::ByStream
        } else {
            FoldEnded::Together
        };
        let list = PrList::of(found, drawn.tree, ended);
        let fold = |fold: ListFold, words: SharedString, prs: &[TreePr<'_>]| {
            let open = drawn.is_open(&fold);
            v_flex()
                .when(!drawn.finding, |this| {
                    this.child(fold_line(&fold, words, drawn, cx))
                })
                .when(open, |this| {
                    this.child(self.pr_rows(prs, |pr| drawn.whose(pr), drawn, window, cx))
                })
        };
        let drafts = (!list.drafts.is_empty()).then(|| {
            let words = match list.drafts.len() {
                _ if list.loading => "Drafts".into(),
                1 => "1 draft".into(),
                count => format!("{count} drafts").into(),
            };
            fold(ListFold::Drafts, words, &list.drafts)
        });
        let unread = (!list.unread.is_empty()).then(|| {
            let words = format!("{} couldn't be read", list.unread.len());
            fold(ListFold::Unread, words.into(), &list.unread)
        });
        let above = !list.open.is_empty() || drafts.is_some() || unread.is_some();
        let ended = list.ended.iter().map(|ended| {
            let key = match ended.of {
                EndedOf::Tree | EndedOf::Own => ListFold::Ended(self.session.clone()),
                EndedOf::Stream(ix) => ListFold::Ended(drawn.tree.members[ix].id.clone()),
                EndedOf::Folder => ListFold::EndedInFolder,
            };
            if !drawn.lead {
                return fold(key, words_of(ended, cx), &ended.prs);
            }
            let open = drawn.is_open(&key);
            v_flex()
                .child(stream_line(&key, ended, drawn, cx))
                // Its line says whose they are for all.
                .when(open, |this| {
                    this.child(self.pr_rows(&ended.prs, |_| None, drawn, window, cx))
                })
        });
        v_flex()
            .px(row_inset(self.inset(cx)))
            .pb_3()
            .when(!list.open.is_empty(), |this| {
                this.child(self.pr_rows(&list.open, |pr| drawn.whose(pr), drawn, window, cx))
            })
            .children(drafts)
            .children(unread)
            .when(drawn.lead && above && !list.ended.is_empty(), |this| {
                this.child(div().h_3())
            })
            .children(ended)
            .when(list.loading, |this| this.child(loading(cx)))
            .into_any_element()
    }

    /// The board over a tree. Its lanes that ask for nothing fold under
    /// their names.
    fn tree_board(
        &self,
        found: &[TreePr<'_>],
        drawn: &Drawn<'_>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let mut read = found.to_vec();
        read.retain(|pr| pr.standing.urgency != Urgency::Loading);
        let header = |status: StatusGroup, count: usize, line: Div| {
            let asks = matches!(
                status,
                Some(PullRequestState::Open | PullRequestState::Draft)
            );
            if drawn.finding || asks {
                return (line.px_1().into_any_element(), true);
            }
            let fold = ListFold::Lane(status);
            let button = fold_button(&fold, drawn, cx)
                .h_6()
                .px_1()
                .accessibility_label(format!("{} · {count}", look(status, cx).0))
                .child(line.child(div().flex_1()).child(drawn.chevron(&fold)));
            (button.into_any_element(), drawn.is_open(&fold))
        };
        v_flex()
            .child(board(
                &read,
                |pr| self.tree_card(pr, drawn, cx),
                header,
                self.inset(cx),
                cx,
            ))
            .when(read.len() < found.len(), |this| this.child(loading(cx)))
            .into_any_element()
    }

    /// How many repositories the daemons follow no branch of, in the folders
    /// of `tree`'s sessions: once for those that work in the same one.
    fn repos_left_out(&self, tree: &PrTree, cx: &App) -> u32 {
        let prs = self.prs.read(cx);
        let mut known = HashSet::new();
        let mut count = 0;
        for member in &tree.members {
            let Some(set) = prs.of(&member.id) else {
                continue;
            };
            let machine = &member.id.machine;
            let folders = set.repos.iter().map(|repo| (machine, &repo.folder));
            if !folders.clone().any(|folder| known.contains(&folder)) {
                count += set.repos_left_out;
            }
            known.extend(folders);
        }
        count
    }

    /// A line that says what of `tree` isn't listed, `gone` being its
    /// deleted sessions, over a way to update each Rho too old to list its
    /// own.
    fn missing(
        &self,
        tree: &PrTree,
        gone: &HashSet<&SessionKey>,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let prs = self.prs.read(cx);
        // The machines whose sessions aren't listed, and how many.
        let mut away: Vec<(SharedString, &'static str, usize)> = Vec::new();
        let mut outdated: Vec<&MachineId> = Vec::new();
        for member in tree.members.iter().skip(1) {
            let machine = &member.id.machine;
            let why = match prs.serving(machine) {
                None => "not connected",
                Some(Serving::Unserved) => {
                    if !outdated.contains(&machine) {
                        outdated.push(machine);
                    }
                    "its Rho is too old"
                }
                Some(Serving::Asking | Serving::Served) => continue,
            };
            let name: SharedString = match &member.listed {
                Listing::Heard(name) => name.to_string().into(),
                Listing::Row | Listing::Job => pull_requests::on(machine).into(),
            };
            match away.iter_mut().find(|(known, ..)| *known == name) {
                Some((.., count)) => *count += 1,
                None => away.push((name, why, 1)),
            }
        }
        let sessions = |count: usize| if count == 1 { "session" } else { "sessions" };
        let mut parts: Vec<String> = away
            .iter()
            .map(|(name, why, count)| format!("{count} {} on {name} ({why})", sessions(*count)))
            .collect();
        if !gone.is_empty() {
            parts.push(format!("{} deleted {}", gone.len(), sessions(gone.len())));
        }
        parts.extend(tree.leads.iter().map(|title| format!("the lead “{title}”")));
        match self.repos_left_out(tree, cx) {
            0 => {}
            1 => parts.push("1 more repository".to_owned()),
            count => parts.push(format!("{count} more repositories")),
        }
        let last = parts.pop()?;
        let all = if parts.is_empty() {
            last
        } else {
            format!("{} and {last}", parts.join(", "))
        };
        let text = SharedString::from(format!("Not listed: {all}."));
        let line = div()
            .id("pr-missing")
            .test_support()
            .aria_label(text.clone())
            .child(quiet(text, cx));
        let updates = outdated.into_iter().map(|machine| {
            let key = format!("pr-missing-{machine}");
            h_flex().child(UpdateRho::new(&key, machine))
        });
        Some(
            v_flex()
                .px(self.inset(cx))
                .pb_3()
                .gap(space::SIBLING)
                .child(line)
                .children(updates)
                .into_any_element(),
        )
    }

    /// The sessions of the tree that link the PR on screen, but as their
    /// branch's, which nothing unlinks: the one it shows as first.
    pub(super) fn linkers(&self, tree: &PrTree, cx: &App) -> Vec<Linker> {
        let Some(shown) = &self.selected else {
            return Vec::new();
        };
        let prs = self.prs.read(cx);
        let mut linkers: Vec<Linker> = tree
            .members
            .iter()
            .filter_map(|member| {
                let target = prs.target(&member.id, shown.pr.id())?;
                let Selection::Linked(id) = target else {
                    return None;
                };
                let link = prs.of(&member.id)?.link(&id)?;
                Some(Linker {
                    title: (member.depth > 0).then(|| Arc::clone(&member.title)),
                    session: member.id.clone(),
                    watched: link.watched,
                })
            })
            .collect();
        linkers.sort_by_key(|linker| linker.session != shown.session);
        linkers
    }

    /// Whose the PR on screen is, as a link to that session, unless it is
    /// the panel's own.
    pub(super) fn owner_line(&self, tree: &PrTree, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let shown = self.selected.as_ref()?;
        if shown.session == self.session {
            return None;
        }
        let member = tree
            .members
            .iter()
            .find(|member| member.id == shown.session)?;
        let theme = cx.theme();
        let title = SharedString::from(member.title.to_string());
        let how = match shown.pr {
            Selection::Branch(_) => "On the branch of",
            Selection::Linked(_) => "Linked by",
            Selection::Unlinked(..) => return None,
            Selection::Repo(..) => "In the folder of",
        };
        let name = if member.listed == Listing::Row {
            let session = member.id.clone();
            Button::new("pull-request-owner")
                .text()
                .xsmall()
                .min_w_0()
                .flex_shrink(1.)
                .accessibility_label(title.clone())
                .child(div().min_w_0().truncate().child(title))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sidebar.update(cx, |sidebar, cx| {
                        sidebar.open(&session, cx);
                    });
                }))
                .into_any_element()
        } else {
            // Nothing can open it any more.
            div()
                .id("pull-request-owner")
                .test_support()
                .aria_label(title.clone())
                .min_w_0()
                .truncate()
                .child(title)
                .into_any_element()
        };
        Some(
            h_flex()
                .min_w_0()
                .gap_1()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(div().flex_shrink_0().child(how))
                .child(name)
                .into_any_element(),
        )
    }
}

/// How many of `ended` are in each state they are in, and its icon.
fn counts_of(ended: &EndedPrs<'_>, cx: &App) -> Vec<(usize, &'static str, Lucide)> {
    [
        (PullRequestState::Merged, "merged"),
        (PullRequestState::Closed, "closed"),
    ]
    .into_iter()
    .filter_map(|(state, word)| {
        let is = |pr: &&TreePr<'_>| pr.summary.is_some_and(|pr| pr.state == state);
        let count = ended.prs.iter().filter(is).count();
        (count > 0).then(|| (count, word, look(Some(state), cx).1))
    })
    .collect()
}

/// "27 merged, 1 closed".
fn words_of(ended: &EndedPrs<'_>, cx: &App) -> SharedString {
    if ended.loading {
        return "Merged and closed".into();
    }
    let words: Vec<String> = counts_of(ended, cx)
        .into_iter()
        .map(|(count, word, _)| format!("{count} {word}"))
        .collect();
    words.join(", ").into()
}

/// A line that says summaries are on their way.
fn loading(cx: &App) -> AnyElement {
    let text = "Loading pull requests…";
    h_flex()
        .id("pr-loading")
        .test_support()
        .aria_label(text)
        .px_2()
        .py_2()
        .child(quiet(text, cx))
        .into_any_element()
}

/// The button of a line that opens and closes `fold`.
fn fold_button(fold: &ListFold, drawn: &Drawn<'_>, cx: &Context<'_, PullRequestSurface>) -> Button {
    let id: SharedString = match fold {
        ListFold::Drafts => "pr-drafts".into(),
        ListFold::Unread => "pr-unread".into(),
        ListFold::Ended(session) => format!("pr-ended-{session}").into(),
        ListFold::EndedInFolder => "pr-ended-in-folder".into(),
        ListFold::Lane(status) => format!("pr-lane-{}", look(*status, cx).0).into(),
    };
    let fold = fold.clone();
    Button::new(id)
        .ghost()
        .w_full()
        .aria_expanded(drawn.is_open(&fold))
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(pr_list) = &mut this.pr_list {
                pr_list.toggle(&fold);
                cx.notify();
            }
        }))
}

/// "› 39 drafts".
fn fold_line(
    fold: &ListFold,
    words: SharedString,
    drawn: &Drawn<'_>,
    cx: &Context<'_, PullRequestSurface>,
) -> Button {
    fold_button(fold, drawn, cx)
        .h_7()
        .px_2()
        .accessibility_label(words.clone())
        .child(
            h_flex()
                .w_full()
                .gap_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(drawn.chevron(fold))
                .child(words),
        )
}

/// The line over a lead's merged and closed PRs of one kind: whose they
/// are, and how many there are.
fn stream_line(
    fold: &ListFold,
    ended: &EndedPrs<'_>,
    drawn: &Drawn<'_>,
    cx: &Context<'_, PullRequestSurface>,
) -> AnyElement {
    let name: SharedString = match ended.of {
        EndedOf::Tree | EndedOf::Own => "This lead".into(),
        EndedOf::Stream(ix) => drawn.tree.members[ix].title.to_string().into(),
        EndedOf::Folder => "This folder".into(),
    };
    let line = h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_left()
                .font_semibold()
                .child(name.clone()),
        );
    if drawn.finding {
        return line.h_7().px_2().into_any_element();
    }
    let counts = counts_of(ended, cx).into_iter().map(|(count, _, icon)| {
        h_flex()
            .gap_0p5()
            .child(Icon::new(icon).xsmall())
            .child(count.to_string())
    });
    let label = format!("{name} · {}", words_of(ended, cx));
    fold_button(fold, drawn, cx)
        .h_7()
        .px_2()
        .accessibility_label(label.clone())
        .tooltip(label)
        .child(
            line.child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .when(!ended.loading, |this| this.children(counts))
                    .child(drawn.chevron(fold)),
            ),
        )
        .into_any_element()
}
