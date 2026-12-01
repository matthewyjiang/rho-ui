//! Import…: a dialog that takes a theme file dropped on it or chosen, or
//! its text pasted, shows the theme it holds or why it doesn't read, in
//! plain words, and adds it to the custom themes folder as a new file.

mod view;

use std::{path::PathBuf, rc::Rc};

use gpui_kit::component::{
    input::{InputEvent, TextareaState},
    ThemeConfig, WindowExt as _,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, ParentElement as _, PathPromptOptions, Subscription,
    Task, Window,
};

use crate::themes::{custom::Problem, folder, CustomText, Themes};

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
    /// The file dropped or chosen, which the paste field gives way to.
    file: Option<CustomText>,
    /// Whether the paste field shows.
    pasting: bool,
    paste: Entity<TextareaState>,
    check: Check,
    /// What went wrong outside the text, such as the file chooser or the
    /// write, until the next file or edit.
    trouble: Option<String>,
    /// The file being read; a newer one, or pasting, drops it.
    reading: Option<Task<()>>,
    _edits: Subscription,
}

/// Opens the dialog.
pub(crate) fn open(window: &mut Window, cx: &mut App) {
    let paste = cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(ROWS.0, ROWS.1)
            .placeholder("Paste a GPUI Kit theme file")
    });
    let view = cx.new(|cx| {
        // On a change of text only: the field notifies on each blink too.
        let edits = cx.subscribe(&paste, |this: &mut Import, _, event, cx| {
            if let InputEvent::Change = event {
                this.recheck(cx);
            }
        });
        Import {
            file: None,
            pasting: false,
            paste,
            check: Check::Empty,
            trouble: None,
            reading: None,
            _edits: edits,
        }
    });
    window.open_dialog(cx, move |dialog, window, _| {
        let content = view.clone();
        dialog
            .entrance(gpui_kit::component::dialog::DialogEntrance::Fade)
            .max_w(window.viewport_size().width * 0.92)
            .title("Import a theme")
            .content(move |body, _, _| body.child(content.clone()))
    });
}

impl Import {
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
            Some(text) => match cx
                .global::<Themes>()
                .check(text.as_deref().map_err(Clone::clone))
            {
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

    /// Reads the file at `path`, off the UI thread, as the one to add.
    fn pick(&mut self, path: PathBuf, cx: &mut Context<'_, Self>) {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let read = cx
            .background_executor()
            .spawn(async move { std::fs::read_to_string(&path) });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let text = read.await.map_err(|error| error.to_string());
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                this.file = Some(CustomText { name, text });
                this.recheck(cx);
            });
        }));
    }

    /// Asks the desktop's file chooser for the file.
    fn choose(cx: &mut Context<'_, Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.pick(path, cx);
                    }
                }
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

    /// Writes the text to a new file named after its first theme, and
    /// closes; or says why it couldn't.
    fn add(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let (Check::Reads { first, .. }, Some(Ok(text))) = (&self.check, self.text(cx)) else {
            return;
        };
        match folder::add(&first.name, &text, cx) {
            Ok(_) => window.close_dialog(cx),
            Err(error) => {
                self.trouble = Some(format!("Couldn't add it: {error}."));
                cx.notify();
            }
        }
    }
}
