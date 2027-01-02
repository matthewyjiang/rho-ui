//! The mode new work from a channel runs in, its default mode. Rho decides
//! where a stricter one holds: Bypass is only for the bot's owner, on the
//! bot's machine.

use super::*;

use crate::session_settings::BYPASS_ALLOWS;
use rho_ui_core::PermissionMode;

/// The modes to choose from, from least to most permissive. Not Plan: Rho
/// starts no work from a channel in it.
const MODES: [PermissionMode; 4] = [
    PermissionMode::Supervised,
    PermissionMode::AllowEdits,
    PermissionMode::Auto,
    PermissionMode::Bypass,
];

impl ChannelSettings {
    /// Whether Rho has default modes.
    pub(super) fn has_mode(&self) -> bool {
        self.key.id.is_some() && self.channel.default_mode.is_some()
    }

    /// The mode, with what changes it: the one asked for until its answer
    /// comes, then the one it has.
    pub(super) fn default_mode(&self, window: &Window, cx: &App) -> Div {
        let saved = self
            .channel
            .default_mode
            .and_then(PermissionMode::from_wire);
        let asked = self.bots.read(cx).asked_mode(&self.key, &self.channel.id);
        let mode = asked.or(saved);
        // One a newer Rho sends has no name here.
        let shown = mode.map_or("Choose a mode", PermissionMode::label);
        let row = self.clone();
        let button = Button::new(self.id("mode"))
            .outline()
            .with_size(FIELD)
            .w_full()
            .justify_between()
            .child(shown)
            .accessibility_label(format!("{DEFAULT_MODE} in {}: {shown}", self.name))
            .dropdown_caret(true)
            .disabled(asked.is_some())
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, _| {
                let menu = as_wide(menu, VALUE_WIDTH, window);
                MODES.into_iter().fold(menu, |menu, choice| {
                    let current = mode == Some(choice);
                    let label = if choice == PermissionMode::Bypass && !current {
                        format!("{}…", choice.label())
                    } else {
                        choice.label().to_owned()
                    };
                    let row = row.clone();
                    menu.item(crate::menus::choice(label).checked(current).on_click(
                        move |_, window, cx| {
                            if !current {
                                row.choose_mode(choice, window, cx);
                            }
                        },
                    ))
                })
            });
        setting(DEFAULT_MODE, button, None::<Div>, window)
    }

    /// Asks for `mode`, for Bypass once the person confirms it.
    fn choose_mode(&self, mode: PermissionMode, window: &mut Window, cx: &mut App) {
        let submit = self.changes(
            BotChannelChange::DefaultMode(mode),
            format!("Couldn't change the default mode of {}", self.name),
        );
        if mode != PermissionMode::Bypass {
            submit(window, cx);
            return;
        }
        Confirmation {
            icon: Lucide::ShieldOff,
            stakes: Stakes::Loss,
            title: format!("Use Bypass for work from {}?", self.name).into(),
            consequence: format!(
                "{BYPASS_ALLOWS} Someone who takes over your Discord account, or text in the \
                 channel that misleads the bot, could run commands on the bot's machine. \
                 Bypass applies only to work you ask for on the bot's machine; linked machines \
                 keep their own limits."
            )
            .into(),
            confirm: "Use Bypass".into(),
        }
        .ask(window, cx, submit);
    }
}
