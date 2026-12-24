//! Import…: a dialog that takes a theme file dropped on it or chosen, or
//! its text pasted, shows the theme it holds or why it doesn't read, in
//! plain words, and adds it to the custom themes folder as a new file. A
//! page adds it on the server's machine.

mod thumbnail;
mod view;

use std::{future::Future, path::PathBuf, rc::Rc};

use gpui_kit::component::{
    dialog::{DialogEntrance, DialogId},
    input::{InputEvent, TextareaState},
    ThemeConfig, WindowExt as _,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, ParentElement as _, Subscription, Task, Window,
};

use crate::themes::{self, custom::Problem, CustomText};
use crate::typed::{waits_while, Waits};

/// The paste field's height in lines while it grows.
const ROWS: (usize, usize) = (8, 16);

/// What the text to add makes.
enum Check {
    /// No file, and nothing pasted.
    Empty,
    /// It reads: its first theme, and how many more it holds.
    Reads { first: Rc<ThemeConfig>, more: usize },
    /// Why it doesn't read.
    Fails(Problem),
}

pub(super) struct Import {
    /// Its own dialog, to close.
    dialog: Option<DialogId>,
    /// The file dropped or chosen, which the paste field gives way to.
    file: Option<CustomText>,
    /// Whether the paste field shows.
    pasting: bool,
    paste: Entity<TextareaState>,
    check: Check,
    /// What went wrong outside the text, such as the file chooser or the
    /// write, until the next file or edit.
    trouble: Option<String>,
    /// The theme on its way to the folder.
    adding: Option<Task<()>>,
    /// The file being read; a newer one, or pasting, drops it.
    reading: Option<Task<()>>,
    waits: Waits,
    _edits: Subscription,
}

/// Opens the dialog.
pub(crate) fn open(window: &mut Window, cx: &mut App) {
    let paste = cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(ROWS.0, ROWS.1)
            .placeholder("Paste theme JSON")
    });
    let view = cx.new(|cx| {
        // On a change of text only: the field notifies on each blink too.
        let edits = cx.subscribe(&paste, |this: &mut Import, _, event, cx| {
            if let InputEvent::Change = event {
                this.recheck(cx);
            }
        });
        Import {
            dialog: None,
            file: None,
            pasting: false,
            paste,
            check: Check::Empty,
            trouble: None,
            adding: None,
            reading: None,
            waits: waits_while(cx, Import::has_pasted),
            _edits: edits,
        }
    });
    let importer = view.clone();
    let dialog = crate::confirm::open_dialog(window, cx, move |dialog, _, _| {
        let content = view.clone();
        dialog
            .entrance(DialogEntrance::Fade)
            .title("Import a theme")
            .content(move |body, _, _| body.child(content.clone()))
    });
    importer.update(cx, |this, _| this.dialog = Some(dialog));
}

impl Import {
    /// Whether the paste field holds text, folded away or not.
    fn has_pasted(&self, cx: &App) -> bool {
        !self.paste.read(cx).value().trim().is_empty()
    }

    /// The text to add: the file's, else what's pasted.
    fn text(&self, cx: &App) -> Option<Result<String, String>> {
        match &self.file {
            Some(file) => Some(file.text.clone()),
            None if self.pasting => {
                let text = self.paste.read(cx).value().to_string();
                (!text.trim().is_empty()).then_some(Ok(text))
            }
            None => None,
        }
    }

    fn recheck(&mut self, cx: &mut Context<'_, Self>) {
        self.trouble = None;
        self.check = match self.text(cx) {
            None => Check::Empty,
            Some(text) => match themes::check_to_add(text.as_deref().map_err(Clone::clone), cx) {
                Ok(parsed) => {
                    let mut themes = parsed.themes.into_iter();
                    let first = themes
                        .next()
                        .expect("a file that reads has a theme: `Problem::Empty` otherwise");
                    Check::Reads {
                        first,
                        more: themes.count(),
                    }
                }
                Err(problem) => Check::Fails(problem),
            },
        };
        cx.notify();
    }

    /// Reads the file called `name` with `read`, as the one to add, unless
    /// one is being added: the dialog closes with that.
    fn pick(
        &mut self,
        name: String,
        read: impl Future<Output = Result<String, String>> + 'static,
        cx: &mut Context<'_, Self>,
    ) {
        if self.adding.is_some() {
            return;
        }
        self.reading = Some(cx.spawn(async move |this, cx| {
            let text = read.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                this.file = Some(CustomText { name, text });
                this.recheck(cx);
            });
        }));
    }

    /// Takes the file dropped or chosen, the first of `paths`, and reads it off the UI
    /// thread.
    #[cfg(not(target_family = "wasm"))]
    fn dropped(&mut self, paths: &[PathBuf], cx: &mut Context<'_, Self>) {
        let Some(path) = paths.first().cloned() else {
            return;
        };
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let read = cx.background_executor().spawn(async move {
            std::fs::read_to_string(&path).map_err(|error| error.to_string())
        });
        self.pick(name, read, cx);
    }

    /// Takes the file dropped on the page, which GPUI has no path for.
    #[cfg(target_family = "wasm")]
    fn dropped(&mut self, _: &[PathBuf], cx: &mut Context<'_, Self>) {
        self.take(crate::web::files::take_dropped(), cx);
    }

    /// Takes the first of `files`, given to the page.
    #[cfg(target_family = "wasm")]
    fn take(&mut self, files: Vec<rho_ui_core::SelectedFile>, cx: &mut Context<'_, Self>) {
        let Some(file) = files.into_iter().next() else {
            return;
        };
        let name = file.name().to_owned();
        let read = async move {
            match file.read().await {
                Ok(Some(bytes)) => String::from_utf8(bytes).map_err(|error| error.to_string()),
                Ok(None) => Err("it's far too large for a theme".to_owned()),
                Err(error) => Err(error.to_string()),
            }
        };
        self.pick(name, read, cx);
    }

    /// Asks the browser's file picker for the file.
    #[cfg(target_family = "wasm")]
    fn choose(cx: &mut Context<'_, Self>) {
        let this = cx.weak_entity();
        let take = move |files, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.take(files, cx));
        };
        crate::web::files::choose(take, cx);
    }

    /// Asks the desktop's file chooser for the file.
    #[cfg(not(target_family = "wasm"))]
    fn choose(cx: &mut Context<'_, Self>) {
        let chosen = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(paths))) => this.dropped(&paths, cx),
                // Cancelled, or the chooser went away.
                Ok(Ok(None)) | Err(_) => {}
                Ok(Err(error)) => {
                    this.trouble = Some(format!("Couldn't open a file chooser: {error}."));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Lets go of the file, for another or the paste field.
    fn clear(&mut self, cx: &mut Context<'_, Self>) {
        self.file = None;
        self.recheck(cx);
    }

    fn toggle_paste(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.pasting = !self.pasting;
        if self.pasting {
            self.reading = None;
            self.paste.update(cx, |paste, cx| paste.focus(window, cx));
        }
        self.recheck(cx);
    }

    /// Adds the text as a new file named after its first theme, and closes;
    /// or says why it couldn't.
    fn add(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (Check::Reads { first, .. }, Some(Ok(text)), None) =
            (&self.check, self.text(cx), &self.adding)
        else {
            return;
        };
        self.trouble = None;
        self.reading = None;
        let added = themes::add(&first.name, text, cx);
        self.adding = Some(cx.spawn_in(window, async move |this, cx| {
            let added = added.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.adding = None;
                match added {
                    Ok(()) => {
                        if let Some(dialog) = this.dialog {
                            window.close_dialog_by_id(dialog, cx);
                        }
                    }
                    Err(why) => this.trouble = Some(format!("Couldn't add it: {why}.")),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
