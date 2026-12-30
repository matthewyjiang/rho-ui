//! What the person answered, on a surface or to a question the session asked
//! without waiting: a card on their side with each question and its answer,
//! where they gave it. All of it is there, so nothing opens. An answer that
//! another session gave is news (`told`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, relative, rems, AnyElement, App, Div, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{AnswerText, Notice};

use super::{
    find::{CardPart, Field},
    more, own_row, small_text, CopyText, Transcript, MESSAGE_GROUP,
};
use crate::{design::space, on_reach::Reach, window_fit::Room};

/// Each question, if there was one, with its answer, as the card of `notice`
/// draws them. An answer in Markdown is left out: it is one of the entry's
/// Markdown parts.
pub(super) fn texts(notice: &Notice) -> Vec<(Option<&str>, Option<&str>)> {
    match notice.answered() {
        Some(AnswerText::Each(answers)) => (answers.iter())
            .map(|answer| (answer.question.as_deref(), Some(&*answer.reply)))
            .collect(),
        Some(AnswerText::Whole(_)) => vec![(None, None)],
        None => Vec::new(),
    }
}

/// What the Copy of `notice`'s card takes.
pub(super) fn copied(notice: &Notice) -> Option<String> {
    Some(match notice.answered()? {
        AnswerText::Each(answers) => {
            let answers = answers.iter().map(|answer| match &answer.question {
                Some(question) => format!("{question}\n{}", answer.reply),
                None => answer.reply.clone(),
            });
            answers.collect::<Vec<_>>().join("\n\n")
        }
        AnswerText::Whole(text) => text.to_owned(),
    })
}

impl Transcript {
    /// The card of entry `ix`, if `notice` says what was answered.
    pub(super) fn render_answered(
        &self,
        ix: usize,
        notice: &Notice,
        copy_text: &CopyText,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let label = SharedString::from(copied(notice)?);
        let theme = cx.theme();
        let (at, room) = (self.ix(ix), Room::of(window));
        let marked = |n, part, text: &str| {
            let marks = self.find.marks(at, Field::Card(n, part), cx);
            div().min_w_0().child(marks.text(text.to_owned(), cx))
        };
        let answers = texts(notice).into_iter().enumerate();
        let answers = answers.map(|(n, (question, reply))| {
            let question = question.map(|question| {
                marked(n, CardPart::Chip, question).text_color(theme.muted_foreground)
            });
            let answer = match reply {
                Some(reply) => h_flex()
                    .min_w_0()
                    .items_start()
                    .gap(space::SIBLING)
                    .child(check(cx))
                    .child(marked(n, CardPart::Text, reply)),
                None => self.written(ix, cx).min_w_0(),
            };
            v_flex()
                .min_w_0()
                .px(space::GROUP)
                .py(space::SIBLING)
                .gap(space::PART)
                .when(n > 0, |row| row.border_t_1().border_color(theme.border))
                .children(question)
                .child(answer)
        });
        let id = SharedString::from(format!("answered-{at}"));
        let card = v_flex()
            .id(id.clone())
            .test_support()
            .aria_label(label)
            .min_w_0()
            // As wide as a message's bubble may be.
            .max_w(relative(0.8))
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .text_size(small_text(cx))
            .children(answers);
        let reach = Reach::new(MESSAGE_GROUP);
        let more = more(
            ("answered", None),
            at,
            &reach,
            copy_text,
            None,
            notice.arrived(),
            cx,
        );
        // On a page the card is in a row of its own: in a column its height
        // can be set before it shrinks to its longest line.
        let card = match room {
            Room::Sides => card.into_any_element(),
            Room::Page => (h_flex().w_full().justify_end())
                .child(card)
                .into_any_element(),
        };
        Some(own_row(
            id,
            reach,
            (card, None),
            more,
            room,
            self.button_gap(),
        ))
    }
}

/// The mark of an answer, on the first line of its text.
fn check(cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size_4()
        .mt(rems(0.2))
        .rounded_full()
        .bg(theme.primary)
        .text_color(theme.primary_foreground)
        .child(Icon::new(Lucide::Check).size_3())
}
