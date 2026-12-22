//! Notices of settings that didn't save, wherever the user is: rho-ui's
//! own, and Rho's whose machine went before it answered. One that Rho
//! refused says so beside the setting instead.

use gpui_kit::component::{notification::NotificationType, WindowExt as _};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Window};

use super::RhoApp;
use crate::{
    failure,
    rho_settings::{ChangesLost, RhoSettings},
    settings::Settings,
    words::listed,
};

/// Names the notice that rho-ui's own settings aren't saved.
struct SettingsUnsaved;

impl RhoApp {
    /// Rho's settings on each machine, whose lost changes it says.
    pub(super) fn follow_rho_settings(
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> (Entity<RhoSettings>, Subscription) {
        let settings = cx.new(|_| RhoSettings::default());
        let lost = cx.subscribe_in(&settings, window, |this, _, lost, window, cx| {
            this.tell_lost(lost, window, cx);
        });
        (settings, lost)
    }

    /// Says why rho-ui's settings aren't saved ([`Settings::unsaved`]):
    /// once for each reason, however many changes it stops. The notice
    /// stays until the user closes it or a save lands.
    pub(super) fn tell_unsaved(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let unsaved = cx.global::<Settings>().unsaved.clone();
        if self.told_unsaved == unsaved {
            return;
        }
        self.told_unsaved.clone_from(&unsaved);
        let Some(why) = unsaved else {
            window.remove_notification::<SettingsUnsaved>(cx);
            return;
        };
        let why = format!("Rho UI {why}. Changes last only until it closes.");
        let title = "Settings aren't being saved";
        let notice =
            failure::closed_by_tap(NotificationType::Error, title, Some(why.into()), |_, _| {
                None
            })
            .id::<SettingsUnsaved>()
            .autohide(false);
        window.push_notification(notice, cx);
    }

    /// Says which of Rho's settings `lost` names went without an answer: one
    /// may have saved, which its setting shows once the machine is back.
    fn tell_lost(&self, lost: &ChangesLost, window: &mut Window, cx: &mut Context<'_, Self>) {
        let machine = self.machines.read(cx).label(&lost.machine);
        let title = format!("{} may not have saved", listed(&lost.labels));
        let why = format!("The connection to {machine} dropped first.");
        failure::tell(title, why, window, cx);
    }
}
