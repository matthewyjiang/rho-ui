//! An agent's definition file as text, in a [`FileDialog`]: one of the
//! user's own to edit, written whole through its machine's rho
//! (`rho/agents/file/set`), which checks it as a session would load it;
//! any other file, read-only.

use std::rc::Rc;

use gpui_kit::{App, Window};

use super::row::Row;
use crate::settings_view::file_dialog::{FileDialog, FileText, Save};
use crate::settings_view::settle::DISCONNECTED;

/// What Edit… or View… opens on.
#[derive(Clone)]
pub(super) struct Opens {
    /// The file's path, `~` for its home.
    pub(super) title: String,
    /// Whether the user may change it.
    pub(super) editable: bool,
    pub(super) row: Row,
}

impl Opens {
    pub(super) fn open(&self, window: &mut Window, cx: &mut App) {
        let row = self.row.clone();
        let read = Rc::new(move |cx: &mut App| {
            let read = row.configured.update(cx, |configured, cx| {
                configured.read_agent_file(&row.agent.machine, &row.agent.key, cx)
            })?;
            Some(cx.spawn(async move |_| match read.await {
                Ok(read) => Ok(FileText {
                    text: Some(read.text),
                    revision: read.revision,
                }),
                Err(error) => Err(error.to_string().into()),
            }))
        });
        let save = self.editable.then(|| {
            let row = self.row.clone();
            let save: Save = Rc::new(move |read: &FileText, text: String, cx: &mut App| {
                let saved = row.configured.update(cx, |configured, cx| {
                    configured.save_agent_file(
                        &row.agent.machine,
                        &row.agent.key,
                        read.revision.clone(),
                        text,
                        cx,
                    )
                });
                saved.ok_or_else(|| DISCONNECTED.into())
            });
            (self.row.configured.clone(), save)
        });
        FileDialog {
            ids: "agent-def-file",
            title: self.title.clone(),
            read,
            save,
            beside: None,
        }
        .open(window, cx);
    }
}
