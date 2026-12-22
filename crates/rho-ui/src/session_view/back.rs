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

/// The session's way back, as last found.
#[derive(Default)]
pub(super) struct BackRoute {
    /// The session on screen when the user opened this one, if any.
    opened_from: Option<SessionKey>,
    /// Where Back goes, by the sidebar's list.
    back: Option<Back>,
}

impl Back {
    /// The way back from `session`, opened from `from`, by what `list`
    /// holds: none from the top of a family, nor to a starter that no
    /// daemon rho-ui reaches has.
    fn from_list(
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
        self.listed.route.back.clone().or_else(|| {
            let parent = self.parent()?;
            let parent = parent.read(cx);
            Some(Back {
                to: parent.key(),
                title: parent.title().into(),
            })
        })
    }

    /// Notes that the user opened the session from `from`, the one on
    /// screen then, if any.
    pub(crate) fn set_opened_from(&mut self, from: Option<SessionKey>, cx: &mut Context<'_, Self>) {
        self.listed.route.opened_from = from;
        self.sync_back(cx);
    }

    /// Finds the way back again, redrawing only when it changed, as
    /// [`Self::sync_children`] does.
    pub(super) fn sync_back(&mut self, cx: &mut Context<'_, Self>) {
        let Some((sidebar, _)) = &self.session_list else {
            return;
        };
        let list = sidebar.read(cx).list();
        let back = Back::from_list(list, &self.key(), self.listed.route.opened_from.as_ref());
        if back != self.listed.route.back {
            self.listed.route.back = back;
            cx.notify();
        }
    }
}
