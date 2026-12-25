//! What a restart of rho-ui waits for: a machine being added, and a key
//! being replaced or ended.

use std::rc::Rc;

use gpui_kit::{App, Global};

/// The changes under way, one clone each.
#[derive(Default)]
struct Works(Rc<()>);
impl Global for Works {}

/// A change to a machine, for as long as this is kept.
pub(crate) struct MachineWork {
    _counted: Rc<()>,
}

impl MachineWork {
    pub(crate) fn begin(cx: &mut App) -> Self {
        Self {
            _counted: Rc::clone(&cx.default_global::<Works>().0),
        }
    }

    pub(crate) fn is_under_way(cx: &App) -> bool {
        cx.try_global::<Works>()
            .is_some_and(|works| Rc::strong_count(&works.0) > 1)
    }
}
