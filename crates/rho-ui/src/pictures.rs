//! Images a text shows on their own: a paragraph of only `![alt](plot.png)`
//! images or `<img>` tags, or a block of `<img>` tags, each drawn as a
//! picture in the text's measure, at its own size (an `<img>`'s `width`,
//! when it says) or scaled down to fit. Clicking one opens it in the
//! [`lightbox`](crate::lightbox).
//!
//! A session's messages show pictures from files ([`Pictures::files`]): a
//! path is read on the session's machine, from the session's folder when
//! relative, through its daemon. A surface's images from files are read the
//! same way, and drawn by the surface ([`Slot`]). The
//! Pull request surface shows them from the web ([`Pictures::web`]),
//! fetched on the machine that reads the PR (see
//! [`forge::picture`](crate::forge::picture)). A picture that can't be
//! shown says so in its place, with its address and why; one that
//! couldn't be read, as a file not written yet, is read again when a turn
//! ends or it is clicked. A message's `data:` images are left to its text
//! ([`decoded::text_view`]); a PR's aren't shown, as anyone may write them.
//! The PR also shows Markdown images inside a line of text, including in
//! table cells.

mod comparison;

pub(crate) use comparison::Comparison;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::text::{
    markdown_ast as mdast, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
};
use gpui_kit::component::{
    h_flex, link::Link, spinner::Spinner, v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, BackgroundExecutor, ClickEvent, Context, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};

use rho_ui_core::{ForgeFetchError, Host, HostFile};

use crate::decoded::Shape;
use crate::design::{space, HOVER_OPACITY};
use crate::{
    attachments::{ImagePreview, IN_PAGE},
    decoded,
    folders::{self, NoHost, ReadError},
    lightbox,
    machines::{MachineId, Place},
    workspaces::Workspaces,
};

/// The largest image file read, in bytes: what rho's own `read_file`
/// previews (rho's `docs/tools-workspace/documents-and-images.md`).
pub(crate) const FILE_LIMIT: usize = 32 << 20;

/// The most different pictures one view fetches from the web: a PR's
/// text, which anyone who can comment on it writes. Of rho's and rho-ui's
/// 200 newest PRs, 105 show images, at most 14 different ones (a review
/// bot's icons, mostly). Those past it say so in their place.
const WEB_LIMIT: usize = 32;

/// The most bytes one view's web pictures may take decoded, as GPUI keeps
/// every frame of an animated GIF: ten demo GIFs in cli/cli's,
/// Zed's and VS Code's PRs took 10 to 841 MiB each, so the largest fits
/// with the stills around it, and a crafted one of thousands of large
/// frames doesn't take the machine's memory.
const WEB_DECODED: u64 = 1 << 30;

/// The longest side of an image shown, in pixels: what rho's own
/// `read_file` decodes (the same doc). A larger one can take hundreds of
/// MiB decoded, and pass the GPU's largest texture, which draws nothing.
/// Attached and tool-result images keep to it too; see
/// [`crate::attachments::Preview::of_image`].
pub(crate) const MAX_SIDE: u32 = 4096;

/// The tallest a picture shows in a message, in rems: 384 px at 100%, so a
/// tall screenshot leaves the text around it in view.
const MAX_HEIGHT_REMS: f32 = 24.;

/// One text's picture: the text's entry, and its address as written.
/// Each message reads its own, so a file rewritten between replies shows
/// as it was when each reply named it; the Pull request surface's texts
/// are all entry 0, so a PR fetches an image once.
type Key = (usize, String);

/// The pictures one view's texts show, read once each.
pub(crate) struct Pictures {
    source: Source,
    workspaces: Entity<Workspaces>,
    loads: HashMap<Key, Load>,
    /// Reads waiting their turn, with the path or address each reads. One
    /// runs at a time, so a PR's images load in order and a view's reads
    /// keep to one daemon call at once, beside the Files surface's and
    /// git's.
    queue: VecDeque<(Key, String)>,
    /// How many entries older history put before the first, so far: a
    /// read finds its picture where its entry moved.
    prepended: usize,
    reading: bool,
    /// How large pictures shown before were, by address, so one read again
    /// keeps their room meanwhile ([`Self::expect`]).
    expected: HashMap<String, (u32, u32)>,
    /// Bumped by [`Self::clear`], so a read started before it lands
    /// nowhere.
    epoch: u64,
    /// Bumped by [`Self::retry`], so a read started before it that couldn't
    /// be done runs again: the file may have been written since.
    retries: u64,
}

/// How [`Pictures::read_next`] reads the next picture.
enum Job {
    /// From a file, from this folder when relative.
    File(PathBuf),
    /// From the web, for this forge, decoded up to this many bytes.
    Web(Site, u64),
}

/// Where a view's pictures come from.
enum Source {
    /// Files in a session's folder, on its machine.
    Files(Place),
    /// The web, fetched on its machine.
    Web(Web),
}

/// What a view of web pictures keeps besides its pictures.
struct Web {
    /// Its PR's forge, once [`Pictures::set_site`] says: until then none
    /// is fetched, nor counted.
    site: Option<Site>,
    /// The pictures let through to be fetched, up to [`WEB_LIMIT`]: one
    /// read again stays let through.
    admitted: HashSet<Key>,
    /// The bytes those read take decoded, up to [`WEB_DECODED`].
    decoded: u64,
}

/// The forge whose PR's pictures a view fetches: its host, and how its
/// machine's `gh` signs in there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Site {
    /// The machine that fetches them.
    pub(crate) machine: MachineId,
    pub(crate) host: String,
    pub(crate) signing: Signing,
}

/// Whether a forge's pictures are fetched signed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Signing {
    /// The machine hasn't said yet, which takes up to a minute while one of
    /// its forges hangs: fetched without, and again once it did if that
    /// failed, as for a private repository.
    Checking,
    /// With this `gh`'s token for the host.
    With(PathBuf),
    /// Without: only pictures anyone may see load.
    Without,
}

/// Where one picture is.
#[derive(Clone)]
pub(crate) enum Load {
    Reading,
    Read(ImagePreview),
    /// It can't be shown, and why: the file isn't an image rho-ui shows, its
    /// address is of another kind, rho refuses it, or the machine's rho is
    /// too old to read it.
    Failed(SharedString),
    /// It couldn't be read, and why: it isn't there yet, the machine or
    /// the web didn't answer, or the web answered with no image rho-ui
    /// shows. Read again when a turn ends, or when clicked.
    Unread(SharedString),
    /// It didn't load without a sign-in, and why, while the machine may
    /// have one. It still shows as loading, as a private repository's loads
    /// once signed.
    Held(SharedString),
}

/// A read of a picture of text `entry` ended or starts over, which
/// changes the text's height.
pub(crate) struct PictureRead {
    pub(crate) entry: usize,
}

impl EventEmitter<PictureRead> for Pictures {}

impl Pictures {
    /// Pictures from files in `place`, a session's folder.
    pub(crate) fn files(place: Place, workspaces: Entity<Workspaces>) -> Self {
        Self::new(Source::Files(place), workspaces)
    }

    /// Pictures from the web. They wait for [`Self::set_site`].
    pub(crate) fn web(workspaces: Entity<Workspaces>) -> Self {
        let web = Web {
            site: None,
            admitted: HashSet::new(),
            decoded: 0,
        };
        Self::new(Source::Web(web), workspaces)
    }

    fn new(source: Source, workspaces: Entity<Workspaces>) -> Self {
        Self {
            source,
            workspaces,
            loads: HashMap::new(),
            queue: VecDeque::new(),
            prepended: 0,
            reading: false,
            expected: HashMap::new(),
            epoch: 0,
            retries: 0,
        }
    }

    /// Fetches web pictures for the forge `site` names, from the next
    /// fetch on.
    pub(crate) fn set_site(&mut self, site: Site, cx: &mut Context<'_, Self>) {
        let Source::Web(web) = &mut self.source else {
            return;
        };
        if web.site.as_ref() != Some(&site) {
            if web.site.is_none() {
                // Its texts ask for their pictures again.
                cx.emit(PictureRead { entry: 0 });
            }
            web.site = Some(site);
            self.settle_held(cx);
            self.read_next(cx);
        }
    }

    /// Once the forge's sign-in is known, has the pictures that failed
    /// without it read again, or says why they did if there is none.
    fn settle_held(&mut self, cx: &mut Context<'_, Self>) {
        let Source::Web(Web {
            site: Some(site), ..
        }) = &self.source
        else {
            return;
        };
        let signs = match site.signing {
            Signing::Checking => return,
            Signing::With(_) => true,
            Signing::Without => false,
        };
        let mut settled = false;
        self.loads.retain(|_, load| {
            let Load::Held(why) = load else {
                return true;
            };
            settled = true;
            // Its text asks for it again.
            if signs {
                return false;
            }
            *load = Load::Unread(why.clone());
            true
        });
        if settled {
            // Every web text is entry 0.
            cx.emit(PictureRead { entry: 0 });
        }
    }

    /// Where the picture at `src` in text `entry` is, queueing a read of
    /// it the first time. [`PictureRead`] says when the read ends.
    fn load(&mut self, entry: usize, src: &str, cx: &mut Context<'_, Self>) -> Load {
        let key = (entry, src.to_owned());
        if let Some(load) = self.loads.get(&key) {
            return load.clone();
        }
        let located = match &mut self.source {
            Source::Files(_) => file_path(src),
            // Asked for again once it is.
            Source::Web(Web { site: None, .. }) => return Load::Reading,
            Source::Web(web) => web.admit(&key, src),
        };
        let load = match located {
            Ok(at) => {
                self.queue.push_back((key.clone(), at));
                Load::Reading
            }
            Err(why) => Load::Failed(why.into()),
        };
        self.loads.insert(key, load.clone());
        self.read_next(cx);
        load
    }

    /// How large each picture read is, by address.
    pub(crate) fn sizes(&self) -> HashMap<String, (u32, u32)> {
        let read = self.loads.iter().filter_map(|((_, src), load)| match load {
            Load::Read(preview) => Some((src.clone(), preview.pixels())),
            Load::Reading | Load::Held(_) | Load::Failed(_) | Load::Unread(_) => None,
        });
        // Those not read again yet stay as they were.
        self.expected.clone().into_iter().chain(read).collect()
    }

    /// Leaves the room `sizes` say to the pictures there while they are
    /// read, as when the view that showed them is made again.
    pub(crate) fn expect(&mut self, sizes: HashMap<String, (u32, u32)>) {
        self.expected = sizes;
    }

    /// Reads again every picture that couldn't be read, as a turn that
    /// may have written them has ended.
    pub(crate) fn retry(&mut self, cx: &mut Context<'_, Self>) {
        self.retries += 1;
        let unread: Vec<Key> = self
            .loads
            .iter()
            .filter(|(_, load)| matches!(load, Load::Unread(_)))
            .map(|(key, _)| key.clone())
            .collect();
        for key in unread {
            self.loads.remove(&key);
            cx.emit(PictureRead { entry: key.0 });
        }
    }

    /// Reads the picture at `src` in text `entry` again.
    fn retry_one(&mut self, entry: usize, src: &str, cx: &mut Context<'_, Self>) {
        if self.loads.remove(&(entry, src.to_owned())).is_some() {
            cx.emit(PictureRead { entry });
        }
    }

    /// The picture at `src` in text `entry` was read, but doesn't decode. One
    /// from the web may load whole the next time.
    fn refuse(&mut self, entry: usize, src: &str, cx: &mut Context<'_, Self>) {
        let Some(load) = self.loads.get_mut(&(entry, src.to_owned())) else {
            return;
        };
        let Load::Read(preview) = load else {
            return;
        };
        let why = "Its image data doesn't decode.".into();
        *load = match &mut self.source {
            Source::Files(_) => Load::Failed(why),
            Source::Web(web) => {
                // What `fetch` counted: a still, as a GIF with no frame
                // that decodes was never read.
                let (width, height) = preview.pixels();
                web.decoded -= u64::from(width) * u64::from(height) * 4;
                Load::Unread(why)
            }
        };
        cx.emit(PictureRead { entry });
    }

    /// Moves the pictures along by `added` entries, put before the first
    /// as older history loads.
    pub(crate) fn prepend(&mut self, added: usize) {
        let moved = |(entry, src): Key| (entry + added, src);
        self.loads = std::mem::take(&mut self.loads)
            .into_iter()
            .map(|(key, load)| (moved(key), load))
            .collect();
        for (key, _) in &mut self.queue {
            key.0 += added;
        }
        if let Source::Web(web) = &mut self.source {
            web.admitted = std::mem::take(&mut web.admitted)
                .into_iter()
                .map(moved)
                .collect();
        }
        self.prepended += added;
    }

    /// Forgets the pictures of texts from `entry` on, which went or
    /// moved.
    pub(crate) fn forget_from(&mut self, entry: usize) {
        self.loads.retain(|(at, _), _| *at < entry);
        self.queue.retain(|((at, _), _)| *at < entry);
    }

    /// Forgets the pictures at any address but `srcs`, and frees what GPUI
    /// decoded of them.
    pub(crate) fn keep(&mut self, srcs: &HashSet<&str>, cx: &mut App) {
        self.loads.retain(|(_, src), load| {
            let kept = srcs.contains(src.as_str());
            if let (false, Load::Read(preview)) = (kept, load) {
                decoded::release(&preview.image(), cx);
            }
            kept
        });
        self.queue
            .retain(|((_, src), _)| srcs.contains(src.as_str()));
    }

    /// Forgets every picture, as the texts that showed them went, and the
    /// read under way with them: the next starts at once. Frees what GPUI
    /// decoded of them.
    pub(crate) fn clear(&mut self, cx: &mut App) {
        for load in self.loads.values() {
            if let Load::Read(preview) = load {
                decoded::release(&preview.image(), cx);
            }
        }
        self.loads.clear();
        self.queue.clear();
        if let Source::Web(web) = &mut self.source {
            web.admitted.clear();
            web.decoded = 0;
        }
        self.reading = false;
        self.epoch += 1;
    }

    /// Starts the next queued read, unless one runs or web pictures wait
    /// for their forge.
    fn read_next(&mut self, cx: &mut Context<'_, Self>) {
        if self.reading {
            return;
        }
        let (machine, job) = match &self.source {
            Source::Files(place) => (&place.machine, Job::File(place.path.clone())),
            Source::Web(web) => match &web.site {
                Some(site) => (
                    &site.machine,
                    Job::Web(site.clone(), WEB_DECODED - web.decoded),
                ),
                None => return,
            },
        };
        let unsigned = matches!(
            &job,
            Job::Web(site, _) if !matches!(site.signing, Signing::With(_))
        );
        let host = self.workspaces.read(cx).host(machine);
        let Some((key, at)) = self.queue.pop_front() else {
            return;
        };
        self.reading = true;
        let (epoch, retries) = (self.epoch, self.retries);
        let prepended = self.prepended;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let load = match job {
                Job::File(folder) => (read_file(host, &folder, &at, &executor).await, Some(0)),
                Job::Web(site, most) => fetch(host, &at, &site, most, &executor).await,
            };
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.reading = false;
                let key = (key.0 + this.prepended - prepended, key.1);
                // A picture forgotten while it was read: its text went.
                let again = matches!(load.0, Load::Unread(_)) && this.retries != retries;
                if again && this.loads.contains_key(&key) {
                    this.queue.push_front((key, at));
                } else if let Some(slot) = this.loads.get_mut(&key) {
                    let (load, decoded) = load;
                    if let Source::Web(web) = &mut this.source {
                        match decoded {
                            Some(decoded) => web.decoded += decoded,
                            // Refused: it leaves its place in [`WEB_LIMIT`].
                            None => _ = web.admitted.remove(&key),
                        }
                    }
                    *slot = match load {
                        // Settled below if the sign-in is known by now.
                        Load::Unread(why) if unsigned => Load::Held(why),
                        load => load,
                    };
                    cx.emit(PictureRead { entry: key.0 });
                }
                this.settle_held(cx);
                this.read_next(cx);
            });
        })
        .detach();
    }
}

/// The picture in the file at `path`, from `folder` when relative, read
/// through `host`.
async fn read_file(
    host: Result<Host, NoHost>,
    folder: &Path,
    path: &str,
    executor: &BackgroundExecutor,
) -> Load {
    match folders::read_file(host, folder, path, FILE_LIMIT).await {
        Ok(HostFile::Bytes(bytes)) => preview(bytes, path, executor).await,
        Ok(HostFile::TooLarge) => {
            Load::Failed(format!("It's over {} MiB.", FILE_LIMIT >> 20).into())
        }
        Ok(HostFile::Gone) => Load::Unread("There's no file there.".into()),
        Err(why @ ReadError::NoHost(NoHost::Older { .. })) => Load::Failed(why.to_string().into()),
        Err(why) => Load::Unread(why.to_string().into()),
    }
}

/// The picture at web address `url`, fetched through `host` for `site`,
/// with the bytes it takes decoded: none when that is over `most`, and
/// `None` when the machine's rho refused to fetch it.
async fn fetch(
    host: Result<Host, NoHost>,
    url: &str,
    site: &Site,
    most: u64,
    executor: &BackgroundExecutor,
) -> (Load, Option<u64>) {
    let host = match host {
        Ok(host) => host,
        Err(why @ NoHost::Older { .. }) => return (Load::Failed(why.to_string().into()), Some(0)),
        Err(why @ NoHost::Unconnected) => return (Load::Unread(why.to_string().into()), Some(0)),
    };
    let gh = match &site.signing {
        Signing::With(gh) => Some(gh.as_path()),
        Signing::Checking | Signing::Without => None,
    };
    let fetched = host.fetch(url, &site.host, gh).await;
    let bytes = match fetched {
        Ok(bytes) => bytes,
        Err(ForgeFetchError::Refused(why)) => return (Load::Failed(why.into()), None),
        Err(ForgeFetchError::Failed(why)) => {
            return (
                Load::Unread(format!("Couldn't load it: {why}").into()),
                Some(0),
            )
        }
    };
    let webp = matches!(image::guess_format(&bytes), Ok(image::ImageFormat::WebP));
    let decoded = executor
        .spawn(async move {
            let preview = ImagePreview::from_forge(bytes)?;
            let (width, height) = preview.pixels();
            let frame = u64::from(width) * u64::from(height) * 4;
            let frames = frames(preview.image().bytes(), most / frame.max(1) + 1);
            Ok::<_, String>((preview, frame * frames))
        })
        .await;
    match decoded {
        Ok((preview, decoded)) if decoded <= most => {
            // Its address without the query, which holds no name.
            let address = url.split(['?', '#']).next();
            let name = address.and_then(percent_decoded).unwrap_or_default();
            (Load::Read(preview.named(&name)), Some(decoded))
        }
        Ok(_) => (
            Load::Failed(
                format!(
                    "Rho UI shows up to {} MiB of a pull request's images decoded, and this would pass it.",
                    WEB_DECODED >> 20
                )
                .into(),
            ),
            Some(0),
        ),
        Err(why) if webp => (Load::Failed(why.into()), Some(0)),
        // A forge may answer with a page to sign in on, even with a `gh`
        // here, as that may have no token for it.
        Err(why) => (Load::Unread(why.into()), Some(0)),
    }
}

/// How many frames the image `bytes` is decoded to, as GPUI keeps every
/// frame of a GIF or WebP, counted up to `most`. A page draws only the first
/// of a WebP.
pub(crate) fn frames(bytes: &[u8], most: u64) -> u64 {
    let most = usize::try_from(most).unwrap_or(usize::MAX);
    let count = decoded::attempt(|| count_frames(bytes, most)).unwrap_or(1);
    count.max(1).try_into().unwrap_or(u64::MAX)
}

fn count_frames(bytes: &[u8], most: usize) -> usize {
    if bytes.starts_with(b"GIF8") {
        decoded::gif_frames(bytes).take(most).count()
    } else if !IN_PAGE && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(bytes))
            .ok()
            .filter(image::codecs::webp::WebPDecoder::has_animation)
            .map(image::AnimationDecoder::into_frames)
            .map_or(1, |frames| frames.take(most).count())
    } else {
        1
    }
}

/// `bytes`, of the file at `path`, read as the image they are, off the UI
/// thread.
async fn preview(bytes: Vec<u8>, path: &str, executor: &BackgroundExecutor) -> Load {
    executor
        .spawn(async move { ImagePreview::from_file(bytes) })
        .await
        .map_or_else(
            |why| Load::Failed(why.into()),
            |preview| Load::Read(preview.named(path)),
        )
}

impl Web {
    /// The address to fetch picture `key`, at `src`, from, letting it
    /// through if it is under [`WEB_LIMIT`]. The machine's daemon refuses
    /// one on a host it doesn't fetch from.
    fn admit(&mut self, key: &Key, src: &str) -> Result<String, String> {
        let url = web_address(src)?;
        if self.admitted.contains(key)
            || self.admitted.len() < WEB_LIMIT && self.admitted.insert(key.clone())
        {
            Ok(url)
        } else {
            Err(format!(
                "Rho UI loads the first {WEB_LIMIT} different images of a pull request."
            ))
        }
    }
}

/// The web address a picture's `src` names: itself, if it is an http or
/// https URL. A path, which a forge reads against the repository's files
/// on one branch or another, isn't fetched.
///
/// # Errors
///
/// Says why when `src` is no web address.
fn web_address(src: &str) -> Result<String, String> {
    match scheme(src) {
        Some(scheme)
            if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") =>
        {
            Ok(src.to_owned())
        }
        Some(scheme) => Err(format!(
            "Rho UI shows images from web links here, not {scheme}: links."
        )),
        None => Err("Rho UI shows images from web links here, not from paths.".to_owned()),
    }
}

/// The path of the file a link or a picture's `src` names: itself, or a `file://`
/// URL's path, with `%` escapes decoded. It is on the session's machine: one
/// that names another computer, as `//host/share` does with either slash, is
/// refused whatever this platform, as the session's may be Windows.
///
/// # Errors
///
/// Says why when `src` is a link of another kind or names another computer.
pub(crate) fn file_path(src: &str) -> Result<String, String> {
    let elsewhere =
        || "Rho UI shows images from the session's machine, not another computer.".to_owned();
    let path = match src.strip_prefix("file://") {
        // `file://localhost/x` is `/x` on this host, as `file:///x` is,
        // and `file:///C:/x` is Windows' `C:/x`.
        Some(path) => {
            let path = path
                .strip_prefix("localhost")
                .filter(|path| path.starts_with(['/', '\\']))
                .unwrap_or(path);
            match path.as_bytes() {
                [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &path[1..],
                [] | [b'/' | b'\\', ..] => path,
                [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic() => path,
                // Its host.
                _ => return Err(elsewhere()),
            }
        }
        None => match scheme(src) {
            Some(scheme) => {
                return Err(format!(
                    "Rho UI shows images from files, not {scheme}: links."
                ))
            }
            None => src,
        },
    };
    let path = percent_decoded(path).ok_or_else(|| "Its path isn't text.".to_owned())?;
    if path.is_empty() {
        return Err("It names no file.".to_owned());
    }
    // Windows reads `\??\UNC\host` as it does `\\?\UNC\host`.
    if matches!(
        path.as_bytes(),
        [b'/' | b'\\', b'/' | b'\\', ..] | [b'/' | b'\\', b'?', b'?', b'/' | b'\\', ..]
    ) {
        return Err(elsewhere());
    }
    Ok(path)
}

/// The scheme `src` starts with, as in `https:`, if it is a URL.
fn scheme(src: &str) -> Option<&str> {
    let (scheme, _) = src.split_once(':')?;
    let mut chars = scheme.chars();
    let starts = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    let rest = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    // One letter is a Windows drive, as in `C:\plot.png`.
    (starts && rest && scheme.len() > 1).then_some(scheme)
}

/// `path` with each `%XX` escape decoded; `None` if that isn't UTF-8.
pub(crate) fn percent_decoded(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let escaped = (byte == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        let (byte, read) = escaped.map_or((byte, 1), |escaped| (escaped, 3));
        decoded.push(byte);
        at += read;
    }
    String::from_utf8(decoded).ok()
}

/// A picture's width and height in pixels, to lay it out by.
pub(crate) fn sides((width, height): (u32, u32)) -> (f32, f32) {
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "a side of at most MAX_SIDE px is exact in f32"
    )]
    (width as f32, height as f32)
}

/// One picture a text shows.
#[derive(Debug, PartialEq)]
struct Wanted {
    src: String,
    alt: SharedString,
    /// The widest it shows, in pixels, as an `<img>`'s `width` says: an
    /// image GitHub's site uploads has its width over the screen's scale,
    /// so a screenshot from a 2x screen shows at the size it was on it.
    width: Option<f32>,
}

impl Wanted {
    fn markdown(image: &mdast::Image) -> Self {
        Self {
            src: image.url.clone(),
            alt: image.alt.clone().into(),
            width: None,
        }
    }

    /// The widest it shows when it is `pixels` large, and its width over
    /// its height.
    #[expect(
        clippy::disallowed_methods,
        reason = "a picture is sized from its own pixels"
    )]
    fn room(&self, pixels: (u32, u32), window: &Window) -> (Pixels, f32) {
        let (width, height) = sides(pixels);
        let aspect = width / height;
        let tallest = f32::from(window.rem_size()) * MAX_HEIGHT_REMS;
        let widest = self.width.map_or(width, |most| width.min(most));
        (px(widest.min(tallest * aspect)), aspect)
    }

    /// What names it: its alt text, or its address without one.
    fn name(&self) -> SharedString {
        if self.alt.is_empty() {
            self.src.clone().into()
        } else {
            self.alt.clone()
        }
    }
}

/// The pictures `html` holds when it is nothing but `<img>` tags, as
/// GitHub writes an upload (`<img width="1262" alt="image" src="…" />`),
/// each with a `src`.
fn img_tags(html: &str) -> Option<Vec<Wanted>> {
    let mut rest = html.trim_start();
    let mut wanted = Vec::new();
    while !rest.is_empty() {
        let tag = rest.strip_prefix('<')?;
        let name = tag
            .get(..3)
            .filter(|name| name.eq_ignore_ascii_case("img"))?;
        let (attributes, after) = attributes(&tag[name.len()..])?;
        let attribute = |key: &str| {
            attributes
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, value)| value.as_str())
        };
        let src = attribute("src").filter(|src| !src.is_empty())?;
        wanted.push(Wanted {
            src: src.to_owned(),
            alt: attribute("alt").unwrap_or_default().to_owned().into(),
            width: attribute("width")
                .map(|width| width.strip_suffix("px").unwrap_or(width))
                .and_then(|width| width.parse::<f32>().ok())
                .filter(|width| width.is_finite() && *width > 0.),
        });
        rest = after.trim_start();
    }
    (!wanted.is_empty()).then_some(wanted)
}

/// The attributes of the tag `tag` starts inside of, after its name, with
/// what follows its `>`: `None` if it isn't a whole tag. A value's
/// character references are decoded.
fn attributes(tag: &str) -> Option<(Vec<(&str, String)>, &str)> {
    // The name ends here: `<imgx` is another tag.
    if !tag.starts_with(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>') {
        return None;
    }
    let mut attributes = Vec::new();
    let mut rest = tag;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if let Some(after) = rest.strip_prefix('>') {
            return Some((attributes, after));
        }
        let end = rest.find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/'))?;
        let (name, after) = rest.split_at(end);
        if name.is_empty() {
            return None;
        }
        rest = after.trim_start();
        let value = if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let quote = after.chars().next()?;
            let (value, after) = if quote == '"' || quote == '\'' {
                let close = after[1..].find(quote)? + 1;
                (&after[1..close], &after[close + 1..])
            } else {
                let end = after
                    .find(|c: char| c.is_ascii_whitespace() || c == '>')
                    .unwrap_or(after.len());
                after.split_at(end)
            };
            rest = after;
            decoded(value)
        } else {
            String::new()
        };
        attributes.push((name, value));
    }
}

/// `value` with the character references a URL or alt text is likely to
/// hold decoded: `&amp;` between a query's parameters, and quotes. Other
/// numeric references stay as written.
fn decoded(value: &str) -> String {
    const REFERENCES: [(&str, &str); 6] = [
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        // Last, so `&amp;lt;` is `&lt;`.
        ("&amp;", "&"),
    ];
    REFERENCES
        .into_iter()
        .fold(value.to_owned(), |value, (reference, character)| {
            value.replace(reference, character)
        })
}

/// The place of the picture at `src` in text `entry`: how it stands, and
/// what is the same wherever it shows.
pub(crate) struct Slot {
    pub(crate) pictures: Entity<Pictures>,
    pub(crate) entry: usize,
    pub(crate) src: String,
}

impl Slot {
    /// How the picture stands, queueing a read of it the first time.
    pub(crate) fn load(&self, cx: &mut App) -> Load {
        self.pictures
            .update(cx, |pictures, cx| pictures.load(self.entry, &self.src, cx))
    }

    /// The picture, read as `preview`, over the room its parent gives, in
    /// `shape`. If it doesn't decode, it fails.
    pub(crate) fn image(self, preview: &ImagePreview, shape: Shape) -> impl IntoElement {
        let image = preview.image();
        decoded::near(move |window, cx| {
            if decoded::fails(&image, window, cx) {
                // Once this frame is drawn, as its place changes.
                cx.defer(move |cx| {
                    self.pictures
                        .update(cx, |it, cx| it.refuse(self.entry, &self.src, cx));
                });
            }
            decoded::playing(&image, shape, decoded::broken).into_any_element()
        })
        .size_full()
    }

    /// What `failed` draws for a picture that couldn't be read, as `why`
    /// says, which a click has read again.
    pub(crate) fn retries<E: IntoElement>(
        self,
        why: &str,
        failed: impl FnOnce(SharedString) -> E,
    ) -> impl IntoElement {
        div()
            .id("picture-retry")
            .test_support()
            .w_full()
            .cursor_pointer()
            .hover(|style| style.opacity(HOVER_OPACITY))
            .on_click(move |_, _, cx| {
                // Retry without also following an enclosing Markdown link.
                cx.stop_propagation();
                self.pictures.update(cx, |pictures, cx| {
                    pictures.retry_one(self.entry, &self.src, cx);
                });
            })
            .child(failed(format!("{why} Click to retry.").into()))
    }
}

/// What a text does with a click on a link to a URL.
pub(crate) type LinkHandler =
    Arc<dyn Fn(&SharedString, &ClickEvent, &mut Window, &mut App) + Send + Sync>;

/// The Markdown plugin that draws a text's pictures, of text `entry`,
/// read by `pictures`.
pub(crate) struct Plugin {
    pub(crate) pictures: Entity<Pictures>,
    pub(crate) entry: usize,
    /// What the text does with its links, for the address of a picture that
    /// can't be shown.
    pub(crate) on_link: LinkHandler,
    pub(crate) data: DataImages,
}

/// What a text does with its `data:` images.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DataImages {
    /// Leaves them to its [`decoded::text_view`].
    Drawn,
    /// Says in their place that they aren't shown.
    Refused,
}

impl DataImages {
    /// `wanted`, if the plugin draws it: one refused is named by the start
    /// of its URL, which may be megabytes.
    fn take(self, wanted: Wanted) -> Option<Wanted> {
        if !scheme(&wanted.src).is_some_and(|scheme| scheme.eq_ignore_ascii_case("data")) {
            return Some(wanted);
        }
        (self == Self::Refused).then(|| {
            let kind = wanted.src.split(',').next().unwrap_or_default();
            let kind: String = kind.chars().take(DATA_NAME).collect();
            Wanted {
                src: format!("{kind},…"),
                ..wanted
            }
        })
    }
}

/// The most characters shown of a `data:` URL before its data: over
/// `data:image/svg+xml;charset=utf-8;base64`.
const DATA_NAME: usize = 48;

impl MarkdownPlugin for Plugin {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &'static str {
        "pictures"
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let wanted = match node {
            mdast::Node::Paragraph(paragraph) => {
                let mut wanted = Vec::new();
                for child in &paragraph.children {
                    match child {
                        mdast::Node::Image(image) => wanted.push(Wanted::markdown(image)),
                        // Each tag in a paragraph is a node of its own.
                        mdast::Node::Html(html) => wanted.extend(img_tags(&html.value)?),
                        mdast::Node::Text(text) if text.value.trim().is_empty() => {}
                        mdast::Node::Break(_) => {}
                        _ => return None,
                    }
                }
                wanted
            }
            mdast::Node::Html(html) => img_tags(&html.value)?,
            _ => return None,
        };
        let wanted: Vec<Wanted> = wanted
            .into_iter()
            .map(|wanted| self.data.take(wanted))
            .collect::<Option<_>>()?;
        if wanted.is_empty() {
            return None;
        }
        let alts: Vec<&str> = wanted.iter().map(|wanted| wanted.alt.as_ref()).collect();
        let alts = alts.join("\n");
        Some(
            MarkdownNode::new("pictures", wanted)
                .text(alts.clone())
                .markdown(cx.node_source(node)?.to_owned())
                .accessibility_label(alts),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(wanted) = node.data::<Vec<Wanted>>() else {
            return div().into_any_element();
        };
        let start = node.source_range().map_or(0, |range| range.start);
        let pictures: Vec<AnyElement> = wanted
            .iter()
            .enumerate()
            .map(|(n, wanted)| self.picture(start, n, wanted, window, cx))
            .collect();
        v_flex()
            .w_full()
            .my_2()
            .gap_2()
            .children(pictures)
            .into_any_element()
    }
}

/// Kit's minimum scrolling column width for wide content (gpui-base
/// `render_table`, `CELL_WRAP_MIN_PX`).
const COLUMN_FLOOR: f32 = 160.;

/// Kit parses table cells as inline content, not paragraph blocks. Use
/// the same picture (including failure and retry) as a standalone image.
pub(crate) struct Inline(pub(crate) Plugin);

impl MarkdownPlugin for Inline {
    fn name(&self) -> &'static str {
        "inline-picture"
    }

    fn parse(&self, node: &mdast::Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::Image(image) = node else {
            return None;
        };
        let wanted = self.0.data.take(Wanted::markdown(image))?;
        let name = wanted.name();
        Some(MarkdownNode::new(self.name(), wanted).text(name))
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(wanted) = node.data::<Wanted>() else {
            return div();
        };
        let start = node.source_range().map_or(0, |range| range.start);
        // Inline objects keep their intrinsic width. Leave room in Kit's
        // 160px scrolling column for px_3 on both sides and a divider.
        #[expect(
            clippy::disallowed_methods,
            reason = "Kit sets the column floor and divider in pixels"
        )]
        let width = px(COLUMN_FLOOR - 1.) - window.rem_size() * 1.5;
        div()
            .w(width)
            .child(self.0.picture(start, 0, wanted, window, cx))
    }
}

/// The card a picture that can't be shown shows in its place: `wanted`'s
/// name, its address (a link that `on_link` opens, when it's a web one, so
/// it can still be seen) and `why`.
fn failed(wanted: &Wanted, why: SharedString, on_link: &LinkHandler, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let opens = web_address(&wanted.src).is_ok();
    let said: SharedString = if opens {
        why
    } else {
        format!("{} · {why}", wanted.src).into()
    };
    let detail = || div().text_xs().text_color(theme.muted_foreground);
    h_flex()
        .id("picture-failed")
        .test_support()
        .w_full()
        .gap_3()
        .p_3()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .text_sm()
        .child(
            Icon::new(Lucide::ImageOff)
                .small()
                .text_color(theme.muted_foreground),
        )
        .child(
            v_flex()
                .min_w_0()
                .child(wanted.name())
                .when(opens, |this| {
                    let on_link = Arc::clone(on_link);
                    let address = SharedString::from(wanted.src.clone());
                    this.child(
                        div().id("picture-link").test_support().child(
                            Link::new("picture-address")
                                .on_click(move |event, window, cx| {
                                    // Not a click on the card, which
                                    // reads it again.
                                    cx.stop_propagation();
                                    on_link(&address, event, window, cx);
                                })
                                .text_xs()
                                .child(wanted.src.clone()),
                        ),
                    )
                })
                .child(detail().child(said)),
        )
}

impl Plugin {
    /// Picture `wanted` in a row of the text's width, named by source
    /// offset and index. The picture in it is `picture`, or while it is read
    /// `picture-loading`, or `picture-failed` with why, and a web
    /// picture's address as `picture-link`; one that couldn't be read is
    /// in `picture-retry`, a click on which reads it again.
    fn picture(
        &self,
        start: usize,
        n: usize,
        wanted: &Wanted,
        window: &Window,
        cx: &mut App,
    ) -> AnyElement {
        let slot = Slot {
            pictures: self.pictures.clone(),
            entry: self.entry,
            src: wanted.src.clone(),
        };
        let load = slot.load(cx);
        let expected = self.pictures.read(cx).expected.get(&wanted.src).copied();
        let id = SharedString::from(format!("image-{start}-{n}"));
        let theme = cx.theme();
        // What is in the row takes its own width, up to the row's: a bubble is
        // only as wide as what it holds.
        let row = h_flex().id(id).test_support().w_full().justify_center();
        match load {
            Load::Read(preview) => {
                let (widest, aspect) = wanted.room(preview.pixels(), window);
                let shown = div()
                    .w(widest)
                    .max_w_full()
                    .aspect_ratio(aspect)
                    .rounded(theme.radius)
                    .overflow_hidden()
                    .child(slot.image(&preview, Shape::default()));
                row.child(div().w(widest).max_w_full().child(lightbox::opens(
                    "picture",
                    &preview,
                    wanted.name(),
                    shown,
                )))
                .into_any_element()
            }
            Load::Reading | Load::Held(_) => row
                .when_some(expected, |row, pixels| {
                    let (widest, aspect) = wanted.room(pixels, window);
                    row.child(
                        div()
                            .w(widest)
                            .max_w_full()
                            .aspect_ratio(aspect)
                            .rounded(theme.radius)
                            .bg(theme.muted),
                    )
                })
                .when(expected.is_none(), |row| {
                    row.child(
                        h_flex()
                            .id("picture-loading")
                            .test_support()
                            .w_full()
                            .gap(space::SIBLING)
                            .p_3()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(div().flex_shrink_0().child(Spinner::new().xsmall()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(wanted.src.clone())),
                            ),
                    )
                })
                .into_any_element(),
            Load::Failed(why) => row
                .child(failed(wanted, why, &self.on_link, cx))
                .into_any_element(),
            Load::Unread(why) => row
                .child(slot.retries(&why, |why| failed(wanted, why, &self.on_link, cx)))
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture names a file by its path or a `file://` URL, with `%`
    /// escapes, on the session's machine; an address on another computer or
    /// a link of another kind is refused with why.
    #[test]
    fn a_picture_names_a_file() {
        let elsewhere =
            Err("Rho UI shows images from the session's machine, not another computer.");
        let cases = [
            ("plot.png", Ok("plot.png")),
            ("out/my%20plot.png", Ok("out/my plot.png")),
            ("file:///tmp/a%25b.png", Ok("/tmp/a%b.png")),
            ("file://localhost/tmp/a.png", Ok("/tmp/a.png")),
            ("C:\\plots\\a.png", Ok("C:\\plots\\a.png")),
            ("file:///C:/plots/a.png", Ok("C:/plots/a.png")),
            ("100%.png", Ok("100%.png")),
            ("100%+5.png", Ok("100%+5.png")),
            (
                "https://example.com/a.png",
                Err("Rho UI shows images from files, not https: links."),
            ),
            ("file://", Err("It names no file.")),
            ("file://C:/plots/a.png", Ok("C:/plots/a.png")),
            (r"\plots\a.png", Ok(r"\plots\a.png")),
            ("//server/share/a.png", elsewhere),
            (r"\\server\share\a.png", elsewhere),
            (r"/\server\share\a.png", elsewhere),
            ("%5C%5Cserver/share/a.png", elsewhere),
            (r"\\?\UNC\server\share\a.png", elsewhere),
            (r"\??\UNC\server\share\a.png", elsewhere),
            ("file://server/share/a.png", elsewhere),
            ("file:////server/share/a.png", elsewhere),
            ("file:///%5Cserver/share/a.png", elsewhere),
            ("file://localhost//server/share/a.png", elsewhere),
            ("file://localhosts/share/a.png", elsewhere),
        ];
        for (src, want) in cases {
            let want = want.map(str::to_owned).map_err(str::to_owned);
            assert_eq!(file_path(src), want, "{src}");
        }
    }

    /// GPUI keeps every frame of an animated GIF, so each counts, up to
    /// the most asked; a still image is one.
    #[test]
    fn every_frame_of_a_gif_counts() {
        let gif = crate::attachments::gif(5);
        let still = crate::attachments::png(4, 4, [0, 0, 0, 255]);
        assert_eq!(
            (frames(&gif, 100), frames(&gif, 3), frames(&still, 100)),
            (5, 3, 1)
        );
    }

    /// HTML of nothing but `<img>` tags, as GitHub's site writes an
    /// upload, names its pictures, their alt text and width; HTML of
    /// anything else names none.
    #[test]
    fn img_tags_name_pictures() {
        let picture = |src: &str, alt: &str, width: Option<f32>| Wanted {
            src: src.to_owned(),
            alt: alt.to_owned().into(),
            width,
        };
        let cases = [
            (
                r#"<img width="1262" height="636" alt="image" src="https://github.com/user-attachments/assets/a1" />"#,
                Some(vec![picture(
                    "https://github.com/user-attachments/assets/a1",
                    "image",
                    Some(1262.),
                )]),
            ),
            (
                "<IMG SRC='a.png?x=1&amp;y=2' width=50% alt=\"&quot;A&quot;\">\n<img src=b.png width=40px>",
                Some(vec![
                    picture("a.png?x=1&y=2", "\"A\"", None),
                    picture("b.png", "", Some(40.)),
                ]),
            ),
            ("<img alt=\"no source\">", None),
            ("<imgx src=\"a.png\">", None),
            ("<img src=\"a.png\"> and text", None),
            ("<p>text</p>", None),
            ("<img src=\"a.png", None),
        ];
        for (html, want) in cases {
            assert_eq!(img_tags(html), want, "{html}");
        }
    }

    /// A `data:` image, however its scheme is written, is left to its text,
    /// or refused with the start of its URL. Any other is the plugin's.
    #[test]
    fn data_images_are_left_or_refused() {
        let taken = |data: DataImages, src: &str| {
            let wanted = Wanted {
                src: src.to_owned(),
                alt: SharedString::default(),
                width: None,
            };
            data.take(wanted).map(|wanted| wanted.src)
        };
        let short = |src: &str| Some(src.to_owned());
        let (drawn, refused) = (DataImages::Drawn, DataImages::Refused);
        assert_eq!(taken(drawn, "a.png"), short("a.png"));
        assert_eq!(taken(refused, "a.png"), short("a.png"));
        assert_eq!(taken(drawn, "data:image/gif;base64,R0lG"), None);
        assert_eq!(
            taken(refused, "Data:image/gif;base64,R0lG"),
            short("Data:image/gif;base64,…")
        );
    }
}
