//! What was shared in a chat: the links, pull requests, pictures, videos
//! and files of the messages the person wrote or was sent, newest first.
//!
//! A session shows its newest part, which [`SharedList`] reads as it
//! changes. What came before that comes in pages of messages alone
//! ([`crate::Daemon::shared_page`]), read by the same code.
//!
//! Nothing here asks a server for anything: a link is known by its own text
//! and what was said around it.

pub mod lines;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use markdown::mdast::Node;
use rho_protocol::EntryId;

use crate::text_links::{pull_request_at, web_url, FileUrl, PrPart, TextPicture};
use crate::{
    chat::parse_markdown, text_links, video_path, Attachment, Earlier, Entry, Image, Location,
    PullRequestId, RunState, Session, ToolStatus,
};

/// One thing a message shared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedItem {
    /// What it is.
    pub what: Shared,
    /// What the message calls it, if not by its address.
    pub title: Option<String>,
    /// What the message says around it, without its own words. Empty if that
    /// tells nothing.
    pub around: String,
    /// The paragraph it is in, for a search.
    pub paragraph: Arc<str>,
    /// When the message came.
    pub at: Option<DateTime<Utc>>,
    /// The message.
    pub message: Location,
}

/// What was shared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shared {
    /// A web page.
    Page {
        /// Its address.
        url: String,
    },
    /// A pull request, by the address of it or of a part of it.
    PullRequest {
        /// Which one.
        id: PullRequestId,
        /// Its address, or that of its part.
        url: String,
    },
    /// A picture in a file, by its address as written.
    Picture {
        /// As a file link writes it.
        src: String,
    },
    /// A picture the person put into their message.
    Pasted(Pasted),
    /// A clip, by its path from the session's folder.
    Video {
        /// Under that folder.
        path: String,
    },
    /// Any other file, by its address as written.
    File {
        /// As a file link writes it.
        url: String,
        /// Its last name.
        name: String,
    },
}

/// A picture the person put into a message, which no file has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pasted {
    /// The message, and which of its pictures this is.
    pub(crate) message: String,
    pub(crate) nth: usize,
    source: PastedSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PastedSource {
    Loaded(Image),
    /// The saved entry that has it ([`crate::Daemon::shared_picture`]).
    Saved(EntryId),
}

impl Pasted {
    /// The picture, if the session has loaded its message.
    pub fn image(&self) -> Option<&Image> {
        match &self.source {
            PastedSource::Loaded(image) => Some(image),
            PastedSource::Saved(_) => None,
        }
    }

    /// The saved entry to read it from otherwise.
    pub(crate) fn entry(&self) -> Option<&EntryId> {
        match &self.source {
            PastedSource::Loaded(_) => None,
            PastedSource::Saved(entry) => Some(entry),
        }
    }
}

/// What makes two items the same one, whatever part of it or which text a
/// message named it by.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SharedKey {
    /// By its address.
    Page(String),
    /// By its host, repository and number.
    PullRequest(String),
    /// By its address.
    Picture(String),
    /// By its message, and its place in it.
    Pasted(String, usize),
    /// By its path.
    Video(String),
    /// By its address.
    File(String),
}

impl Shared {
    /// What makes another the same. A page keeps its query and fragment,
    /// which may name another page.
    pub fn key(&self) -> SharedKey {
        match self {
            Self::Page { url } => SharedKey::Page(url.trim_end_matches('/').to_owned()),
            Self::PullRequest { id, .. } => {
                SharedKey::PullRequest(format!("{}/{id}", id.host).to_ascii_lowercase())
            }
            Self::Picture { src } => SharedKey::Picture(src.clone()),
            Self::Pasted(pasted) => SharedKey::Pasted(pasted.message.clone(), pasted.nth),
            Self::Video { path } => SharedKey::Video(path.clone()),
            Self::File { url, .. } => SharedKey::File(url.clone()),
        }
    }
}

/// Who speaks for the agent in a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voice {
    /// Its replies.
    Replies,
    /// Only what it posts, as in a bot's chat: its replies are its own notes
    /// there.
    Posts,
}

/// A page of older messages' items.
#[derive(Clone, Debug)]
pub struct SharedPage {
    through: Earlier,
    /// Newest first.
    items: Vec<SharedItem>,
    earlier: Option<Earlier>,
}

/// Messages whose text is yet to be read, apart from their session: a long one
/// takes too long to be read between two frames.
#[derive(Debug)]
pub struct UnreadMessages {
    replay: u64,
    voice: Voice,
    entries: Vec<Entry>,
}

/// The items of [`UnreadMessages`].
#[derive(Debug)]
pub struct ReadMessages {
    replay: u64,
    voice: Voice,
    /// As [`SharedList::read`].
    items: Vec<(String, (usize, Vec<SharedItem>))>,
}

impl UnreadMessages {
    /// Reads them, which takes about 0.14 s for 1 MB of text.
    pub fn read(self) -> ReadMessages {
        let said = self.entries.iter();
        let said = said.filter_map(|entry| Said::of(entry, self.voice));
        ReadMessages {
            replay: self.replay,
            voice: self.voice,
            items: said
                .map(|said| (said.id.to_owned(), (said.text.len(), said.items(None))))
                .collect(),
        }
    }
}

/// What [`SharedList::sync`] found.
#[derive(Debug)]
pub enum Synced {
    /// The items are as they were.
    Same,
    /// The items are others now.
    Changed,
    /// The list stays as it is until [`SharedList::take`] has what these say.
    Unread(UnreadMessages),
}

/// Everything shared in one session, as far back as was read.
#[derive(Debug)]
pub struct SharedList {
    voice: Voice,
    /// The items of each message the session shows, by its ID, with how
    /// long its text was: a message that grows is read again.
    read: HashMap<String, (usize, Vec<SharedItem>)>,
    /// Those of the session's messages, newest first.
    loaded: Vec<SharedItem>,
    /// Those of the pages before.
    older: Vec<SharedItem>,
    /// The entry to go on from, `None` at the chat's beginning.
    earlier: Option<Earlier>,
    /// Which replay of the session this follows: a later one, as after a
    /// rewind, may show another conversation.
    replay: Option<u64>,
    made: Made,
}

/// What [`SharedList::loaded`] is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Made {
    /// Nothing yet.
    Never,
    /// What was read before.
    Before,
    /// What was read by now.
    Now,
}

impl SharedList {
    /// A list of what `voice` and the person share, of no session yet.
    pub fn new(voice: Voice) -> Self {
        Self {
            voice,
            read: HashMap::new(),
            loaded: Vec::new(),
            older: Vec::new(),
            earlier: None,
            replay: None,
            made: Made::Never,
        }
    }

    /// Whose messages it reads.
    pub fn voice(&self) -> Voice {
        self.voice
    }

    /// Whether it has read a session: until then it has nothing for another
    /// reason than that nothing was shared.
    pub fn has_begun(&self) -> bool {
        self.made != Made::Never
    }

    /// Notes that something else was read since `loaded` was made.
    fn outdate(&mut self) {
        if self.made == Made::Now {
            self.made = Made::Before;
        }
    }

    /// Takes what `session` shows now, and says whether the items changed, or
    /// which messages are to be read first. Starts over when the session
    /// replayed anew, as its older part may be another then.
    pub fn sync(&mut self, session: &Session) -> Synced {
        if session.is_replaying() {
            return Synced::Same;
        }
        if self.replay != Some(session.replays()) {
            self.replay = Some(session.replays());
            self.read.clear();
            self.older.clear();
            self.earlier = session.earlier().cloned();
            self.outdate();
        }
        let running = matches!(session.state(), RunState::Running);
        let last = session.entries().len().checked_sub(1);
        let (mut shown, mut unread) = (Vec::new(), Vec::new());
        for (ix, entry) in session.entries().iter().enumerate() {
            // A reply's last link may be half written.
            if running && Some(ix) == last && matches!(entry, Entry::Agent(_)) {
                continue;
            }
            let Some(said) = Said::of(entry, self.voice) else {
                continue;
            };
            let read = self.read.get(said.id);
            if read.is_none_or(|(length, _)| *length != said.text.len()) {
                unread.push(entry.clone());
            }
            shown.push(said.id);
        }
        if !unread.is_empty() {
            return Synced::Unread(UnreadMessages {
                replay: session.replays(),
                voice: self.voice,
                entries: unread,
            });
        }
        if shown.len() < self.read.len() {
            let kept: HashSet<&str> = shown.iter().copied().collect();
            self.read.retain(|id, _| kept.contains(id.as_str()));
            self.outdate();
        }
        if self.made == Made::Now {
            return Synced::Same;
        }
        let items = shown.iter().rev().filter_map(|id| self.read.get(*id));
        self.loaded = items.flat_map(|(_, items)| items).cloned().collect();
        self.made = Made::Now;
        Synced::Changed
    }

    /// Takes the items of messages [`Self::sync`] said are to be read, unless
    /// the list started over since.
    pub fn take(&mut self, read: ReadMessages) {
        if (self.replay, self.voice) != (Some(read.replay), read.voice) {
            return;
        }
        for (id, now) in read.items {
            let shares = !now.1.is_empty();
            let was = self.read.insert(id, now);
            if shares || was.is_some() {
                self.outdate();
            }
        }
    }

    /// Where the next page goes on ([`crate::Daemon::shared_page`]); `None`
    /// once the chat's beginning is read.
    pub fn earlier(&self) -> Option<&Earlier> {
        self.earlier.as_ref()
    }

    /// Adds `page`, unless the list started over since it was asked for.
    pub fn add(&mut self, page: SharedPage) {
        if self.earlier.as_ref() == Some(&page.through) {
            self.older.extend(page.items);
            self.earlier = page.earlier;
        }
    }

    /// The items, newest first, each once: at the latest message that has it.
    pub fn items(&self) -> Vec<&SharedItem> {
        let mut seen = HashSet::new();
        let items = self.loaded.iter().chain(&self.older);
        items.filter(|item| seen.insert(item.what.key())).collect()
    }
}

impl SharedPage {
    /// The items of `entries`, a page of messages oldest first, each saved in
    /// the entry `saved` says by the message's ID.
    pub(crate) fn of(
        through: Earlier,
        entries: &[Entry],
        saved: &HashMap<String, Saved>,
        voice: Voice,
        earlier: Option<Earlier>,
    ) -> Self {
        let said = entries
            .iter()
            .rev()
            .filter_map(|entry| Said::of(entry, voice));
        let items = said.flat_map(|said| {
            let saved = saved.get(said.id);
            said.items(saved)
        });
        Self {
            through,
            items: items.collect(),
            earlier,
        }
    }
}

/// Where a page's message is saved, and how many pictures it left out.
#[derive(Clone, Debug)]
pub(crate) struct Saved {
    pub(crate) entry: EntryId,
    pub(crate) pictures: usize,
}

/// A message the person wrote or was sent.
struct Said<'a> {
    id: &'a str,
    message: Location,
    text: &'a str,
    attachments: &'a [Attachment],
    at: Option<DateTime<Utc>>,
}

impl<'a> Said<'a> {
    fn of(entry: &'a Entry, voice: Voice) -> Option<Self> {
        match entry {
            // What another session or Rho wrote is no person's.
            Entry::User(message) if message.origin().is_none() || message.asked().is_some() => {
                Some(Self {
                    id: message.id(),
                    message: Location::Message(message.id().to_owned()),
                    text: message.words(),
                    attachments: message.attachments(),
                    at: message.arrived(),
                })
            }
            Entry::Agent(message) if voice == Voice::Replies => Some(Self {
                id: message.id(),
                message: Location::Message(message.id().to_owned()),
                text: message.text(),
                attachments: &[],
                at: message.arrived(),
            }),
            Entry::Tool(call) => {
                let post = call.post().filter(|post| post.destination.is_none())?;
                (call.status() == ToolStatus::Done).then(|| Self {
                    id: call.id(),
                    message: Location::ToolCall(call.id().to_owned()),
                    text: &post.text,
                    attachments: &[],
                    at: call.updated(),
                })
            }
            _ => None,
        }
    }

    /// What it shares, in order. Its pictures are in the message, or in the
    /// entry `saved` says.
    fn items(&self, saved: Option<&Saved>) -> Vec<SharedItem> {
        let mut found = Vec::new();
        if let Some(root) = parse_markdown(self.text) {
            let mut reader = Reader {
                text: self.text,
                definitions: definitions(&root),
                found: &mut found,
            };
            reader.block(&root);
        }
        let pasted = |nth, source| Found {
            what: Shared::Pasted(Pasted {
                message: self.id.to_owned(),
                nth,
                source,
            }),
            title: None,
            around: String::new(),
            paragraph: Arc::default(),
        };
        let mut pictures = 0;
        for attachment in self.attachments {
            found.push(match attachment {
                Attachment::Image(image) => {
                    pictures += 1;
                    pasted(pictures - 1, PastedSource::Loaded(image.clone()))
                }
                Attachment::File(file) => Found {
                    what: Shared::File {
                        url: file.uri().to_owned(),
                        name: file.name().to_owned(),
                    },
                    title: None,
                    around: String::new(),
                    paragraph: Arc::default(),
                },
            });
        }
        if let Some(saved) = saved {
            let entry = || PastedSource::Saved(saved.entry.clone());
            found.extend((0..saved.pictures).map(|nth| pasted(nth, entry())));
        }
        let found = found.into_iter();
        found
            .map(|found| SharedItem {
                what: found.what,
                title: found.title,
                around: found.around,
                paragraph: found.paragraph,
                at: self.at,
                message: self.message.clone(),
            })
            .collect()
    }
}

struct Found {
    what: Shared,
    title: Option<String>,
    around: String,
    paragraph: Arc<str>,
}

/// Reads a message's Markdown for what it shares. Code is not read: what it
/// names is an example or a mention, and nothing the message sends.
struct Reader<'a> {
    text: &'a str,
    /// The address each `[name]: address` line gives.
    definitions: HashMap<String, String>,
    found: &'a mut Vec<Found>,
}

/// The words of one paragraph, and where its links are in them.
#[derive(Default)]
struct Words {
    text: String,
    links: Vec<(Range<usize>, String)>,
    /// The chat shows only the names of these, as they stand among words.
    pictures: Vec<TextPicture>,
}

impl Reader<'_> {
    fn block(&mut self, node: &Node) {
        if let Some(pictures) = text_links::pictures_of(node) {
            self.found.extend(pictures.iter().filter_map(picture));
            return;
        }
        match node {
            Node::Code(code) if code.lang.as_deref() == Some("video") => {
                let source = code.position.as_ref();
                let source = source.filter(|position| position.start.column == 1);
                let source = source
                    .and_then(|position| self.text.get(position.start.offset..position.end.offset));
                if let Some(path) = source.and_then(video_path) {
                    self.found.push(Found {
                        what: Shared::Video {
                            path: path.to_owned(),
                        },
                        title: None,
                        around: String::new(),
                        paragraph: Arc::default(),
                    });
                }
            }
            Node::Paragraph(_) | Node::Heading(_) | Node::TableCell(_) => {
                let mut words = Words::default();
                self.inline(node, &mut words);
                let paragraph = words.text.into();
                for (range, url) in &words.links {
                    self.found.extend(link(url, &paragraph, range));
                }
                // Those from the web are badges.
                let files = words.pictures.iter().filter_map(picture);
                let files = files.filter(|found| matches!(found.what, Shared::Picture { .. }));
                self.found.extend(files);
            }
            _ => {
                for child in node.children().into_iter().flatten() {
                    self.block(child);
                }
            }
        }
    }

    fn inline(&self, node: &Node, words: &mut Words) {
        let start = words.text.len();
        match node {
            Node::Text(text) => words.text.push_str(&text.value),
            Node::InlineCode(code) => words.text.push_str(&code.value),
            Node::InlineMath(math) => words.text.push_str(&math.value),
            Node::Image(image) => {
                words.text.push_str(&image.alt);
                words.pictures.push(image.into());
            }
            Node::Break(_) => words.text.push('\n'),
            _ => {
                for child in node.children().into_iter().flatten() {
                    self.inline(child, words);
                }
            }
        }
        let url = match node {
            Node::Link(link) => Some(&link.url),
            Node::LinkReference(link) => self.definitions.get(&link.identifier),
            _ => None,
        };
        if let Some(url) = url {
            words.links.push((start..words.text.len(), url.clone()));
        }
    }
}

/// The address of each of the text's `[name]: address` lines.
fn definitions(root: &Node) -> HashMap<String, String> {
    let mut found = HashMap::new();
    let mut nodes = vec![root];
    while let Some(node) = nodes.pop() {
        if let Node::Definition(definition) = node {
            // The first of a name counts.
            let name = definition.identifier.clone();
            found.entry(name).or_insert_with(|| definition.url.clone());
        }
        nodes.extend(node.children().into_iter().flatten().rev());
    }
    found
}

/// A picture the chat shows from a file. One from the web it doesn't show,
/// but links.
fn picture(picture: &TextPicture) -> Option<Found> {
    let title = (!picture.alt.is_empty()).then(|| picture.alt.clone());
    let what = match address(&picture.src)? {
        Shared::File { url, .. } => Shared::Picture { src: url },
        page => page,
    };
    Some(Found {
        what,
        title,
        around: String::new(),
        paragraph: Arc::default(),
    })
}

/// The link to `url` that the words of `text` in `range` are.
fn link(url: &str, paragraph: &Arc<str>, range: &Range<usize>) -> Option<Found> {
    let what = address(url)?;
    let text: &str = paragraph;
    let label = one_line(&text[range.clone()]);
    let bare = label.is_empty() || is_address(&label, url);
    Some(Found {
        what,
        title: (!bare).then_some(label),
        around: around(text, range),
        paragraph: Arc::clone(paragraph),
    })
}

/// Whether `label` is `url` itself, perhaps without its scheme or cut short.
fn is_address(label: &str, url: &str) -> bool {
    let place = |text: &str| {
        let text = text.split_once("://").map_or(text, |(_, place)| place);
        text.trim_end_matches('/').to_owned()
    };
    match label.strip_suffix('…') {
        Some(start) => place(url).starts_with(&place(start)),
        None => place(url) == place(label),
    }
}

/// What `url` is the address of, if a click in the chat opens it.
fn address(url: &str) -> Option<Shared> {
    if web_url(url).is_some() {
        let (page, _) = PrPart::split(url);
        let url = url.to_owned();
        return Some(match pull_request_at(page) {
            Some(id) => Shared::PullRequest { id, url },
            None => Shared::Page { url },
        });
    }
    let file = FileUrl::parse(url)?;
    let name = file.path.trim_end_matches(['/', '\\']);
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    Some(Shared::File {
        url: url.to_owned(),
        name: name.to_owned(),
    })
}

/// Fewer words than this only lead to a link, as "See also:" does.
const WORDS_THAT_TELL: usize = 4;

/// What `text` says around its link in `range`, without the link's own words,
/// which the row has as its name. Its sentence counts up to the last `:`,
/// `;`, dash or bracket before the link, as what is left of it otherwise
/// reads broken; if that is nothing, the sentence before counts instead. The
/// sentence after follows. Empty if all that is too short to tell anything.
fn around(text: &str, range: &Range<usize>) -> String {
    let before = &text[..range.start];
    let own = sentence_ends(before).last().copied().unwrap_or(0);
    let lead = before[own..]
        .rmatch_indices([':', ';', '(', '–', '—'])
        // One inside a word, as in 12:30, parts nothing.
        .find(|(at, mark)| {
            let rest = &before[own + at + mark.len()..];
            *mark == "(" || rest.is_empty() || rest.starts_with(char::is_whitespace)
        })
        .map(|(at, _)| before[own..own + at].trim_end())
        .filter(|lead| !lead.is_empty());
    let first = lead.map_or_else(
        || {
            let earlier = before[..own].trim_end();
            let start = sentence_ends(earlier).last().copied().unwrap_or(0);
            earlier[start..].to_owned()
        },
        |lead| format!("{lead}."),
    );
    let after = &text[range.end..];
    let next = sentence_ends(after).first().copied();
    let after = next.map_or("", |end| after[end..].trim_start());
    let end = sentence_ends(after).first().copied();
    let after = &after[..end.unwrap_or(after.len())];
    let said = one_line(&format!("{first} {after}"));
    let words = said
        .split(' ')
        .filter(|word| word.contains(char::is_alphanumeric));
    if words.count() < WORDS_THAT_TELL {
        String::new()
    } else {
        said
    }
}

/// Where each sentence of `text` but the last ends: at a line's end, or at
/// its mark and a space.
fn sentence_ends(text: &str) -> Vec<usize> {
    let ends = text.char_indices().filter_map(|(at, mark)| {
        let after = at + mark.len_utf8();
        let ends = mark == '\n'
            || matches!(mark, '.' | '!' | '?') && text[after..].starts_with(char::is_whitespace);
        ends.then_some(after)
    });
    ends.collect()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
#[path = "shared_tests.rs"]
mod tests;
