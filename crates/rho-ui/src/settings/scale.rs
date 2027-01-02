//! The sizes of text and controls on offer.

/// How large text and controls are, in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UiScale(u16);

impl UiScale {
    /// The scales on offer.
    pub(crate) const CHOICES: [UiScale; 7] = [
        UiScale(80),
        UiScale(90),
        UiScale(100),
        UiScale(110),
        UiScale(125),
        UiScale(150),
        UiScale(175),
    ];

    /// One of [`Self::CHOICES`], if `percent` is.
    pub(crate) fn from_percent(percent: u16) -> Option<Self> {
        Self::CHOICES.into_iter().find(|scale| scale.0 == percent)
    }

    pub(crate) fn percent(self) -> u16 {
        self.0
    }

    pub(super) fn factor(self) -> f32 {
        f32::from(self.0) / 100.
    }
}

impl Default for UiScale {
    fn default() -> Self {
        UiScale(100)
    }
}
