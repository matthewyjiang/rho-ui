//! The pages that open inside a page of Settings.

use gpui_kit::SharedString;

use super::{bot, extensions, runtimes, Tab};

/// A page inside a page, opened from one of its rows: its title has a way
/// back.
pub(super) enum Detail {
    Runtime(runtimes::Detail),
    Extension(extensions::Detail),
    Channel(bot::ChannelPage),
}

impl Detail {
    pub(super) fn tab(&self) -> Tab {
        match self {
            Self::Runtime(_) => Tab::Runtimes,
            Self::Extension(_) => Tab::Extensions,
            Self::Channel(_) => Tab::Bots,
        }
    }

    pub(super) fn title(&self) -> SharedString {
        match self {
            Self::Runtime(detail) => detail.runtime.name().into(),
            Self::Extension(detail) => detail.name.clone(),
            Self::Channel(page) => page.name.clone(),
        }
    }

    /// Where it is, beside its title.
    pub(super) fn subtitle(&self) -> Option<SharedString> {
        match self {
            Self::Runtime(_) | Self::Extension(_) => None,
            Self::Channel(page) => Some(page.server.clone()),
        }
    }

    /// Whether it shows the machine picked, and not one of its own.
    pub(super) fn by_machine(&self) -> bool {
        !matches!(self, Self::Channel(_))
    }
}
