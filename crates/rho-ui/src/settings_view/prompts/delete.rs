//! Deleting one of the Prompts page's files, once the user confirms.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{App, Entity, Window};
use rho_ui_core::agent_settings::ConfigRevision;

use crate::{
    configured::{Configured, GlobalFile},
    confirm::{Confirmation, Stakes},
    machines::MachineId,
    settings_view::controls::Open,
};

/// Deleting one of the user's global files, as the page showed it.
#[derive(Clone)]
pub(super) struct Deletion {
    /// What the confirmation asks, and says it does.
    pub(super) title: String,
    pub(super) effect: String,
    pub(super) machine: MachineId,
    pub(super) file: GlobalFile,
    pub(super) revision: ConfigRevision,
    pub(super) configured: Entity<Configured>,
}

impl Deletion {
    /// Asks first, and deletes only once the user confirms.
    pub(super) fn asks(self) -> Open {
        Rc::new(move |window, cx| self.confirm(window, cx))
    }

    fn confirm(&self, window: &mut Window, cx: &mut App) {
        let Self {
            title,
            effect,
            machine,
            file,
            revision,
            configured,
        } = self.clone();
        Confirmation {
            icon: Lucide::Trash,
            stakes: Stakes::Loss,
            title: title.into(),
            consequence: effect.into(),
            confirm: "Delete".into(),
        }
        .ask(window, cx, move |_, cx| {
            configured.update(cx, |configured, cx| {
                configured.delete_global_file(&machine, file, revision, cx);
            });
        });
    }
}
