//! The desktop's Save As: a picker, then a file that appears whole.

use gpui_kit::{AppContext as _, Context, Task, Window};
use rho_ui_core::{
    platform,
    transcript_file::{Download, NewFile, SaveError, Verified},
};

use super::{Export, Phase};

impl Export {
    pub(super) fn save_as(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(home) = platform::home_dir() else {
            self.phase = Phase::Ready(Some(
                "Couldn't open the save dialog. Check your home folder.".into(),
            ));
            cx.notify();
            return;
        };
        let format = self.format;
        let name = format.suggested_name();
        let prompt = cx.prompt_for_new_path(&home, Some(name));
        let picked = async move { prompt.await.ok().and_then(Result::ok) };
        #[cfg(test)]
        let picked = crate::ui_tests::export::intercept(name, picked, cx);
        let task = cx.spawn_in(window, async move |this, cx| {
            let path = match picked.await {
                Some(Some(path)) => path,
                other => {
                    let error = other
                        .is_none()
                        .then(|| "Couldn’t open the save dialog. Try again.".into());
                    let _ = this.update(cx, |form, cx| form.done(error, cx));
                    return;
                }
            };
            let stage = cx
                .background_spawn(async move { Download::prepare(path, format) })
                .await;
            let stage = match stage {
                Ok(stage) => stage,
                Err(err) => {
                    let _ = this.update(cx, |form, cx| form.done(Some(err.to_string()), cx));
                    return;
                }
            };
            let Ok(Some(download)) = this.update(cx, |form, cx| form.begin(stage, cx)) else {
                return;
            };
            let result = download.await;
            let _ = this.update_in(cx, |form, window, cx| form.finish(result, window, cx));
        });
        self.phase = Phase::Saving { _task: task };
        cx.notify();
    }

    fn begin(
        &mut self,
        file: Download<NewFile>,
        cx: &mut Context<'_, Self>,
    ) -> Option<Task<Result<Verified<NewFile>, SaveError>>> {
        self.pending(cx)
            .then(|| cx.background_spawn(self.export(file)))
    }

    fn finish(
        &mut self,
        result: Result<Verified<NewFile>, SaveError>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(file) = self.received(result, cx) else {
            return;
        };
        // Irrevocable after the last binding check. Never block the window
        // on the filesystem or cancel an already dispatched rename.
        self.phase = Phase::Publishing;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_spawn(async move { file.publish() }).await;
            let _ = this.update_in(cx, |form, window, cx| {
                if !matches!(form.phase, Phase::Publishing) {
                    return;
                }
                match result {
                    Ok(()) => form.saved(window, cx),
                    Err(err) => {
                        form.phase = Phase::Ready(Some(err.to_string()));
                        form.invalidate(cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}
