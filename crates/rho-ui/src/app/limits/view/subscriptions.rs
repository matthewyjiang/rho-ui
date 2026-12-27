use super::super::subscriptions::{
    Group, Kind, Original, Provider as Service, Remaining, Row, Summary,
};
use super::{detail, leading, percent, Layout, Line, Member, HAS_RESET};
use crate::{logos, time, words::counted};
use chrono::{DateTime, Local};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex, ActiveTheme as _, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, Div, FontWeight, InteractiveElement as _, ParentElement as _, SharedString,
    Styled as _, Window,
};
use rho_ui_core::{LimitsWindow, Mark};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Disclosure {
    Open,
    Closed,
}

impl Summary {
    pub(super) fn render(
        &self,
        member: &Member<'_>,
        windows: &[LimitsWindow],
        layout: Layout,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let id = member.id();
        let mut list = v_flex().gap_2();
        for &i in &self.ungrouped {
            list = list.child(Line::of(format!("{id}-{i}"), &windows[i]).render(layout, cx));
        }
        for group in &self.groups {
            let (name, mark) = match group.provider {
                Service::Claude => ("Claude", Mark::Claude),
                Service::Codex => ("Codex", Mark::Codex),
                Service::Mistral => ("Mistral", Mark::Mistral),
            };
            let only = group.only_account(windows);
            let accounts = only.map_or_else(|| counted(group.accounts, "account"), str::to_owned);
            let title = h_flex()
                .gap_2()
                .child(logos::provider_icon(Some(mark)).small())
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                .child(detail(accounts.clone(), cx));
            // Opened, it tells what each account has of a kind.
            let compares = |row: &Row| matches!(row, Row::Comparable { .. });
            if group.accounts == 1 || !group.rows.iter().any(compares) {
                let section = v_flex().gap_1().child(title.pl_6().text_sm());
                let closed = Disclosure::Closed;
                list = list.child(group.rows(section, &id, windows, closed, layout, cx));
                continue;
            }
            let key = SharedString::from(format!("subscription-{}-{name}", member.source.instance));
            let expanded = window.use_keyed_state(key.clone(), cx, |_, _| Disclosure::Closed);
            let disclosure = *expanded.read(cx);
            let open = disclosure == Disclosure::Open;
            let chevron = if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            };
            let toggle = Button::new(SharedString::from(format!("{id}-{name}")))
                .small()
                .ghost()
                .ml_neg_2()
                .accessibility_label(format!("{name}, {accounts}"))
                .aria_expanded(open)
                .child(h_flex().gap_2().child(leading(chevron, cx)).child(title))
                .on_click(move |_, _, cx| {
                    expanded.update(cx, |value, cx| {
                        *value = match *value {
                            Disclosure::Closed => Disclosure::Open,
                            Disclosure::Open => Disclosure::Closed,
                        };
                        cx.notify();
                    });
                });
            let section = v_flex().gap_1().child(h_flex().id(key).child(toggle));
            list = list.child(group.rows(section, &id, windows, disclosure, layout, cx));
        }
        list
    }
}

/// The account of a monitor's window, "Codex 3" of "Codex 3 / Weekly".
fn account(window: &LimitsWindow) -> Option<&str> {
    Some(window.label.split_once(" / ")?.0)
}

impl Group {
    /// The name of its account, if it is of one: the rows then go without.
    fn only_account<'a>(&self, windows: &'a [LimitsWindow]) -> Option<&'a str> {
        let first = match self.rows.first()? {
            Row::Individual(index) => *index,
            Row::Comparable { originals, .. } => originals.first()?.index,
        };
        (self.accounts == 1).then(|| account(&windows[first]))?
    }

    fn rows(
        &self,
        mut section: Div,
        id: &str,
        windows: &[LimitsWindow],
        disclosure: Disclosure,
        layout: Layout,
        cx: &App,
    ) -> Div {
        let mut details = v_flex()
            .gap_1()
            .ml_6()
            .border_l_1()
            .border_color(cx.theme().border);
        let mut has_details = false;
        for row in &self.rows {
            match row {
                Row::Individual(index) => {
                    let window = &windows[*index];
                    let mut line = Line::of(format!("{id}-single-{index}"), window);
                    if let Some((_, name)) = (self.accounts == 1)
                        .then(|| window.label.split_once(" / "))
                        .flatten()
                    {
                        name.clone_into(&mut line.name);
                    }
                    section = section.child(line.render(layout, cx));
                }
                Row::Comparable {
                    kind,
                    originals,
                    reporting,
                    remaining,
                } => {
                    let name = match kind {
                        Kind::Weekly => "Weekly",
                        Kind::FiveHour => "5-hour",
                        Kind::WeeklyFable => "Weekly Fable",
                    };
                    let (left, amount) = match remaining {
                        Remaining::Unknown => (None, "Unknown".to_owned()),
                        Remaining::Direct(left) => (Some(*left), percent(*left)),
                        Remaining::WeightUnavailable => {
                            (None, "Plan weight unavailable".to_owned())
                        }
                        Remaining::AccountAverage(left) | Remaining::Estimate(left) => {
                            (Some(*left), about(*left))
                        }
                    };
                    let is_part = *reporting > 0 && *reporting < self.accounts;
                    let lacks =
                        is_part.then(|| format!("{reporting} of {} accounts", self.accounts));
                    let id_of_sum = format!("{id}-summary-{}", originals[0].index);
                    let line = match &originals[..] {
                        [only] => Line {
                            name: name.to_owned(),
                            lacks,
                            ..Line::of(id_of_sum, &windows[only.index])
                        },
                        _ => Line {
                            id: id_of_sum,
                            name: name.to_owned(),
                            lacks,
                            notes: resets(originals, windows),
                            left,
                            amount,
                        },
                    };
                    section = section.child(line.render(layout, cx));
                    if disclosure == Disclosure::Open {
                        has_details = true;
                        for original in originals {
                            let window = &windows[original.index];
                            let id = format!("{id}-original-{}", original.index);
                            let mut line = Line::of(id, window);
                            // The sum above has the bar.
                            line.left = None;
                            let weight = original.weight.map(|n| format!("{n}×"));
                            let unknown = matches!(remaining, Remaining::WeightUnavailable)
                                .then(|| "Weight unavailable".to_owned());
                            line.notes.splice(0..0, weight.or(unknown));
                            details = details.child(line.render(layout, cx));
                        }
                    }
                }
            }
        }
        section.when(has_details, |g| g.child(details))
    }
}

/// `left`, worked out from several accounts.
fn about(left: f64) -> String {
    let left = percent(left);
    if left.starts_with('<') {
        left
    } else {
        format!("~{left}")
    }
}

/// Whether some of `originals` have reset since they were read, and the day
/// the first of the others does.
fn resets(originals: &[Original], windows: &[LimitsWindow]) -> Vec<String> {
    let now = time::now_unix();
    let resets = originals
        .iter()
        .filter_map(|original| windows[original.index].resets_at_unix);
    let (past, next): (Vec<_>, Vec<_>) = resets.partition(|at| *at <= now);
    let next = next.into_iter().min();
    let past = (!past.is_empty()).then(|| match next {
        Some(_) => "Partly reset since".to_owned(),
        None => HAS_RESET.to_owned(),
    });
    let next = next.and_then(|at| {
        let day = time::day(DateTime::from_timestamp(at, 0)?, Local::now());
        Some(format!("Next reset {day}"))
    });
    past.into_iter().chain(next).collect()
}
