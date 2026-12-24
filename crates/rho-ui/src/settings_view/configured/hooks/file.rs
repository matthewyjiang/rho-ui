//! Edit file…: the user's hooks file as text, in a [`FileDialog`], written
//! whole through its machine's rho (`rho/hooks/file/*`). It's the way to
//! fix a file that doesn't parse, which the per-hook dialogs can't read.
//! rho checks the text as a session would load it before it writes it.

use std::rc::Rc;

use gpui_kit::{App, Entity};

use crate::{
    configured::Configured,
    machines::MachineId,
    settings_view::file_dialog::{FileDialog, FileText},
    settings_view::settle::DISCONNECTED,
};

/// The dialog of the user's hooks file on `machine`, titled `title`.
pub(super) fn dialog(
    machine: &MachineId,
    title: String,
    configured: &Entity<Configured>,
) -> FileDialog {
    let read = {
        let (machine, configured) = (machine.clone(), configured.clone());
        Rc::new(move |cx: &mut App| {
            let read = configured.update(cx, |configured, cx| {
                configured.read_hooks_file(&machine, cx)
            })?;
            Some(cx.spawn(async move |_| match read.await {
                Ok(Some(read)) => Ok(FileText {
                    text: read.text,
                    revision: read.revision,
                }),
                Ok(None) => Err("Rho there is too old to edit it.".into()),
                Err(error) => Err(error.to_string().into()),
            }))
        })
    };
    let save = {
        let (machine, configured) = (machine.clone(), configured.clone());
        Rc::new(move |read: &FileText, text: String, cx: &mut App| {
            let saved = configured.update(cx, |configured, cx| {
                configured.save_hooks_file(&machine, read.revision.clone(), text, cx)
            });
            saved.ok_or_else(|| {
                if configured.read(cx).hooks_busy(&machine) {
                    "A change to a hook is on its way; save once it lands.".into()
                } else {
                    DISCONNECTED.into()
                }
            })
        })
    };
    FileDialog {
        ids: "hooks-file",
        title,
        read,
        save: Some((configured.clone(), save)),
        beside: None,
    }
}
