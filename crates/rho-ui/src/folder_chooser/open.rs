//! Opens the folder chooser in its dialog.

use std::path::PathBuf;

use gpui_kit::component::{dialog::DialogEntrance, ActiveTheme as _, WindowExt as _};
use gpui_kit::{App, AppContext as _, Entity, ParentElement as _, Pixels, Window};

use super::{FolderChooser, WIDTH_REMS};
use crate::{
    failure,
    machines::{self, MachineId, Machines, Place},
    projects::Projects,
    workspaces::Workspaces,
};

/// What the chooser is opened for.
pub(crate) struct Browse {
    /// The machine whose folders it shows.
    pub(crate) machine: MachineId,
    /// The folder it opens in, else the one its most recently used project
    /// is in, else its home folder.
    pub(crate) start: Option<PathBuf>,
    /// The title before the machine's name, such as "Add a project on".
    pub(crate) title: &'static str,
}

/// Opens the chooser to hand the folder chosen to `on_chosen`. The places
/// list the folders the machine's `projects` are in and the most recently
/// used few, and the folders they are show as added. Does nothing while
/// another dialog is open.
pub(crate) fn open(
    browse: Browse,
    projects: &Entity<Projects>,
    workspaces: &Entity<Workspaces>,
    machines: &Entity<Machines>,
    on_chosen: impl Fn(Place, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    if window.has_active_dialog(cx) {
        return;
    }
    let Browse {
        machine,
        start,
        title,
    } = browse;
    let spaces = workspaces.read(cx);
    let mut order: Vec<usize> = projects
        .read(cx)
        .roots()
        .filter(|root| root.machine == machine)
        .filter_map(|root| spaces.find(&[root]))
        .collect();
    spaces.sort_by_use(&mut order);
    let projects: Vec<PathBuf> = order
        .into_iter()
        .map(|ix| spaces.get(ix).cwd().to_path_buf())
        .collect();
    let start = start
        .or_else(|| {
            projects
                .first()
                .and_then(|project| spaces.path_style(&machine).parent(project))
        })
        .or_else(|| spaces.home(&machine))
        .or_else(|| projects.first().cloned());
    let Some(start) = start else {
        let why = machines::unreachable_note(machines.read(cx), &machine)
            .unwrap_or_else(|| "The machine didn't report its home folder.".to_owned());
        failure::tell("Couldn't browse folders", why, window, cx);
        return;
    };
    let view = cx.new(|cx| {
        FolderChooser::new(
            (title, Place::new(machine, start)),
            projects,
            workspaces,
            machines,
            Box::new(on_chosen),
            window,
            cx,
        )
    });
    let first = std::cell::Cell::new(true);
    crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
        if first.replace(false) {
            let path = view.read(cx).path.clone();
            path.update(cx, |path, cx| path.focus(window, cx));
        }
        let view = view.clone();
        // The chooser draws its own close button, on its title's center
        // line: Kit's sits at a fixed offset from the corner.
        dialog
            .entrance(DialogEntrance::Fade)
            .w(dialog_width(window, cx))
            .close_button(false)
            .child(view)
    });
}

/// The dialog's width, as Kit's dialog lays it out: no wider than the
/// window's frame less the dialog's margin on each side.
pub(super) fn dialog_width(window: &Window, cx: &App) -> Pixels {
    let frame = gpui_kit::component::window_paddings(window);
    let room = window.viewport_size().width
        - frame.left
        - frame.right
        - cx.theme().spacing_tokens().lg * 2.;
    (window.rem_size() * WIDTH_REMS).min(room.max(Pixels::ZERO))
}
