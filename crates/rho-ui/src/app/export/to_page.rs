//! A page's export: collected in the browser, then saved by it once checked.

use gpui_kit::{Context, Window};
use rho_ui_core::transcript_file::{Download, Output, SaveError};

use super::{Export, Phase};
use crate::download::{safe_name, NoRoom, Parts, LIMIT};

impl Output for Parts {
    fn write(&mut self, bytes: &[u8]) -> Result<(), SaveError> {
        self.push(bytes).map_err(|NoRoom| SaveError::NoRoom)
    }
}

impl Export {
    pub(super) fn save_in_page(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let name = safe_name(self.format.suggested_name());
        let export = self.export(Download::new(Parts::default(), self.format, LIMIT));
        let file = async move {
            let file = export.await.map_err(|why| match why {
                // How large it is isn't known: Rho says so at the end.
                SaveError::TooLarge { .. } => format!(
                    "This export is over the {} MiB the browser can save. Include less content.",
                    LIMIT >> 20
                ),
                why => why.to_string(),
            })?;
            let sealed = file.into_output().sealed().await;
            sealed.map_err(|NoRoom| SaveError::NoRoom.to_string())
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = file.await;
            let _ = this.update_in(cx, |form, window, cx| {
                let Some(file) = form.received(result, cx) else {
                    return;
                };
                match file.save(&name, cx) {
                    Ok(()) => form.saved(window, cx),
                    Err(why) => form.done(Some(why), cx),
                }
            });
        });
        self.phase = Phase::Saving { _task: task };
        let form = cx.weak_entity();
        let _ = (self.binding.app).update(cx, |app, _| app.export = Some(form));
        cx.notify();
    }
}
