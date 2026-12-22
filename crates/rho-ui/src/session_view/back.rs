//! The way back up from a session another one started, which the title bar
//! offers: to the session above it that the user opened it from, else to
//! its starter.

use std::iter;

use gpui_kit::{App, Context, SharedString};

use super::SessionView;
use crate::{
    machines::SessionKey,
    session_list::{Family, Row, SessionList},
};

/// Where Back goes: a session above this one, and its title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Back {
    pub(crate) to: SessionKey,
    pub(crate) title: SharedString,
}

impl Back {
    /// The way back from `session`, opened from `from`, by what `list`
    /// holds: none from the top of a family, nor to a starter that no
    /// daemon rho-ui reaches has.
    pub(super) fn from_list(
        list: &SessionList,
        session: &SessionKey,
        from: Option<&SessionKey>,
    ) -> Option<Self> {
        let row = above(list, session)
            .find(|row| Some(&row.id) == from)
            .or_else(|| above(list, session).next())
            .filter(|row| !row.only_heard())?;
        Some(Self {
            to: row.id.clone(),
            title: row.display_title().into(),
        })
    }
}

/// The sessions above `session` in its family, its starter first. The list
/// makes each session of a loop a top of its own, so this ends.
fn above<'a>(list: &'a SessionList, session: &SessionKey) -> impl Iterator<Item = &'a Row> {
    iter::successors(list.row(session), |row| match row.family {
        Family::Started { .. } => list.row(row.parent_id()?),
        Family::Top(_) | Family::Hidden => None,
    })
    .skip(1)
}

impl SessionView {
    /// Where Back goes from here, if anywhere. A subagent the list doesn't
    /// hold goes to its parent.
    pub(crate) fn back(&self, cx: &App) -> Option<Back> {
        self.listed.back.clone().or_else(|| {
            let parent = self.parent()?;
            let parent = parent.read(cx);
            Some(Back {
                to: parent.key(),
                title: parent.title().into(),
            })
        })
    }

    /// The session on screen when the user opened this one, if any.
    pub(crate) fn opened_from(&self) -> Option<&SessionKey> {
        self.opened_from.as_ref()
    }

    /// Notes that the user opened the session from `from`, the one on
    /// screen then, if any.
    pub(crate) fn set_opened_from(&mut self, from: Option<SessionKey>, cx: &mut Context<'_, Self>) {
        self.opened_from = from;
        self.sync_listed(cx);
    }
}
