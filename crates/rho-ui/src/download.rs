//! Download, in a page of `rho-ui serve`: a session's file, or a picture
//! on screen, saved on the computer the page shows on, which can't reach
//! the session's folder. The file is read through its machine's daemon, on
//! the connection the page has, up to [`LIMIT`]; one that takes a while
//! says how far along it is, with Cancel, as a copy does
//! ([`crate::link_menu::copy`]).

use futures::channel::mpsc;
use gpui_kit::{App, SharedString, Window};
use rho_ui_core::{mebibytes, Host, HostError};

use crate::{
    attachments::ImagePreview, failure, folders::NoHost, link_menu::copy, machines::MachineId,
};

#[cfg(not(target_family = "wasm"))]
pub(crate) use self::kept::{Parts, Sealed};
#[cfg(target_family = "wasm")]
pub(crate) use crate::web::save::{Parts, Sealed};

/// The largest file a page saves, a download or an export, in bytes: the
/// browser holds all of it until it is saved. Chromium 149 held 490 MiB of
/// blobs and not 500, for the whole browser, and one just saved stays for 40 s
/// (`web/save.rs`): this leaves room for the next.
pub(crate) const LIMIT: u64 = 240 << 20;

/// The browser has no room for a file.
#[derive(Debug)]
pub(crate) struct NoRoom;

/// What the page says of [`NoRoom`].
const NO_ROOM: &str = "The browser has no room for it.";

/// What a download read.
enum Fetched {
    File(Sealed),
    /// It holds more than [`LIMIT`]: this many bytes, or at least.
    TooLarge(u64),
    Gone,
    NoRoom,
}

/// Downloads the file at `path` on `machine`, absolute with `/` between
/// its names, read through `host`; a failure says why in a notice. A file
/// already on its way isn't started again.
pub(crate) fn file(
    host: Result<Host, NoHost>,
    machine: &MachineId,
    path: String,
    window: &mut Window,
    cx: &mut App,
) {
    let name = SharedString::from(safe_name(&path));
    let host = match host {
        Ok(host) => host,
        Err(why) => return fail(&name, why.to_string(), window, cx),
    };
    let key = SharedString::from(format!("download {}:{path}", machine.as_str()));
    if !copy::begin(&key, cx) {
        return;
    }
    let (progress, told) = mpsc::unbounded();
    let read = cx.spawn(async move |_| read(&host, &path, progress).await);
    let title = format!("Downloading {name}").into();
    let done = move |read: Result<Fetched, HostError>, window: &mut Window, cx: &mut App| {
        let why = match read {
            Ok(Fetched::File(file)) => match file.save(&name, cx) {
                Ok(()) => return,
                Err(why) => why,
            },
            Ok(Fetched::TooLarge(size)) => format!(
                "It's {}, over the {} MiB the browser can download.",
                // Rounded up, so one just over the limit reads as over it.
                mebibytes(size.saturating_add((1 << 20) / 10)),
                LIMIT >> 20
            ),
            Ok(Fetched::Gone) => "It no longer exists.".to_owned(),
            Ok(Fetched::NoRoom) => NO_ROOM.to_owned(),
            Err(why) => why.to_string(),
        };
        fail(&name, why, window, cx);
    };
    copy::track(title, key, told, read, done, window, cx);
}

/// Downloads `picture`, whose bytes the page has already.
pub(crate) fn picture(picture: &ImagePreview, window: &mut Window, cx: &mut App) {
    let name = safe_name(&picture.file_name());
    let mut parts = Parts::default();
    let pushed = parts.push(picture.image().bytes());
    window
        .spawn(cx, async move |cx| {
            let sealed = match pushed {
                Ok(()) => parts.sealed().await,
                Err(why) => Err(why),
            };
            let _ = cx.update(|window, cx| {
                let saved = match sealed {
                    Ok(file) => file.save(&name, cx),
                    Err(NoRoom) => Err(NO_ROOM.to_owned()),
                };
                if let Err(why) = saved {
                    fail(&name, why, window, cx);
                }
            });
        })
        .detach();
}

fn fail(name: &str, why: String, window: &mut Window, cx: &mut App) {
    failure::tell(format!("Couldn't download {name}"), why, window, cx);
}

/// Reads `path` whole on `host`'s machine, unless it is over [`LIMIT`],
/// telling `progress` how much of how much it has.
async fn read(
    host: &Host,
    path: &str,
    progress: mpsc::UnboundedSender<(u64, u64)>,
) -> Result<Fetched, HostError> {
    let Some(mut file) = host.read_whole(path).await? else {
        return Ok(Fetched::Gone);
    };
    let size = file.size();
    if size > LIMIT {
        return Ok(Fetched::TooLarge(size));
    }
    let mut parts = Parts::default();
    let mut read = 0;
    while let Some(piece) = file.next().await? {
        read += u64::try_from(piece.len()).unwrap_or(u64::MAX);
        // It grew since it opened.
        if read > LIMIT {
            return Ok(Fetched::TooLarge(read));
        }
        if parts.push(&piece).is_err() {
            return Ok(Fetched::NoRoom);
        }
        let _ = progress.unbounded_send((read, size.max(read)));
    }
    Ok(parts.sealed().await.map_or(Fetched::NoRoom, Fetched::File))
}

/// The name to save the file at `path` under: its last part, with nothing
/// in it that hides what kind of file it is, as an agent chose it. What
/// turns the order of the letters around, and any other control, becomes
/// `_`; blanks become one space, which can't push the end out of view; and
/// the dots and spaces at the end go, as Windows drops them. The browser
/// itself replaces what its system takes in no name.
pub(crate) fn safe_name(path: &str) -> String {
    let last = path.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut name = String::with_capacity(last.len());
    for c in last.chars() {
        let c = match c {
            // Letters and marks that draw nothing.
            '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}' => ' ',
            c if c.is_whitespace() => ' ',
            // Marks that say which way text runs, and invisible ones. The
            // joiners (U+200C and U+200D) stay: Persian names and emoji
            // are written with them.
            '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}' => '_',
            c if c.is_control() => '_',
            c => c,
        };
        if c != ' ' || !name.ends_with(' ') {
            name.push(c);
        }
    }
    let name = name.trim_start().trim_end_matches(['.', ' ']);
    if name.is_empty() {
        "file".to_owned()
    } else {
        name.to_owned()
    }
}

/// Where a build that is no page puts a download: nowhere, but for a UI
/// test that plays a page.
#[cfg(not(target_family = "wasm"))]
pub(crate) mod kept {
    use gpui_kit::App;

    use super::NoRoom;

    /// The files a UI test's page saved, by name.
    #[cfg(test)]
    #[derive(Clone, Default)]
    pub(crate) struct Kept(pub(crate) std::rc::Rc<std::cell::RefCell<Files>>);

    #[cfg(test)]
    type Files = Vec<(String, Vec<u8>)>;

    #[cfg(test)]
    impl gpui_kit::Global for Kept {}

    /// As the page's own (`web/save.rs`).
    #[derive(Default)]
    pub(crate) struct Parts(Vec<u8>);

    impl Parts {
        #[expect(clippy::unnecessary_wraps, reason = "a browser's may have no room")]
        pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<(), NoRoom> {
            self.0.extend_from_slice(bytes);
            Ok(())
        }

        pub(crate) fn sealed(self) -> std::future::Ready<Result<Sealed, NoRoom>> {
            std::future::ready(Ok(Sealed(self.0)))
        }
    }

    pub(crate) struct Sealed(Vec<u8>);

    impl Sealed {
        pub(crate) fn save(self, name: &str, cx: &App) -> Result<(), String> {
            let Self(bytes) = self;
            #[cfg(test)]
            if let Some(kept) = cx.try_global::<Kept>() {
                kept.0.borrow_mut().push((name.to_owned(), bytes));
                return Ok(());
            }
            #[cfg(not(test))]
            let _ = (bytes, cx);
            Err(format!("Only a page downloads {name}."))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::safe_name;

    /// A name keeps what the file is called, in any script, but no folder
    /// and nothing that makes its end, and so its type, read as another.
    #[test]
    fn a_downloads_name_shows_what_it_is() {
        let cases = [
            ("/w/docs/report.pdf", "report.pdf"),
            (
                "/w/it's \"a\" 日本語 file.txt",
                "it's \"a\" 日本語 file.txt",
            ),
            ("/w/.bashrc", ".bashrc"),
            ("/w/👩\u{200d}💻.md", "👩\u{200d}💻.md"),
            ("..\\..\\evil.exe", "evil.exe"),
            ("/w/photo\u{202e}gnp.exe", "photo_gnp.exe"),
            ("/w/a\u{200b}\r\n\0.html", "a_ _.html"),
            (
                "/w/report.pdf \u{a0}\u{3000}\u{3164}\t  .exe",
                "report.pdf .exe",
            ),
            ("/w/run.exe. .", "run.exe"),
            ("/w/..", "file"),
            ("/w/\u{2800}", "file"),
            ("", "file"),
        ];
        for (path, want) in cases {
            assert_eq!(safe_name(path), want, "{path:?}");
        }
    }
}
