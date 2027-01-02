//! Sessions in no project: a lead, and one in the folder made for it in the
//! rho home's `scratch` ([`rho_ui_core::folders::Root`]). Neither folder is
//! a project: the sidebar, the title bar and Settings name none for them,
//! and a new session never starts in one.

use rho_ui_core::Kind;

use crate::workspaces::Workspace;

/// Whether a session of `kind` whose own directory is `own` is in no
/// project: a lead, which works in the projects it was given, or a session
/// in its machine's scratch root ([`Workspace::is_scratch`]). Its own
/// directory is named as no project, and a new session doesn't start there.
pub(crate) fn in_no_project(kind: Kind, own: &Workspace) -> bool {
    kind == Kind::Lead || own.is_scratch()
}
