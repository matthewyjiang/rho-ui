//! The prompt box under the transcript. Enter sends, Shift+Enter or
//! Alt+Enter starts a new line; with [`SendKey::ModEnter`], Enter starts a
//! line too. While a turn runs, Alt+Enter sends for after it instead,
//! where the session's daemon keeps such messages. Cmd+Enter or Ctrl+Enter ([`main_modifier`]) sends either way.
//! During a turn the empty box offers Stop. With a message, Send steers
//! where it can; Alt queues instead, a separate button on touch.
//! Its footer holds the attach button and the session settings on the
//! left, then the context ring, the model, and the round Send button.
//!
//! What the user attaches shows above the text and goes with it, after it,
//! as one message, as rho's terminal UI sends one: an image pasted, or any
//! file chosen with the attach button, dropped on the box, or pasted as a
//! copied file. Each has a remove control on hover; Backspace in the empty
//! text box removes the last.
//!
//! What the user adds with **Add to prompt** ([`quotes`]) shows as chips above
//! the text, each with a remove control, and goes before the text as Markdown
//! block quotes.
//!
//! Typing a slash command at the start of the text, or a `$skill` anywhere
//! in it, opens a menu of the session's names that complete it, floating
//! above the box. Up and Down move the highlight, Tab completes, and Enter
//! completes unless the name is typed out already, or reads as an amount
//! such as `$20`: then it sends. Escape closes the menu.
//!
//! In an open session the same menu offers its MCP servers' resources for
//! an `@` word, and the values a server suggests for an argument of its
//! prompt's command ([`mcp`]). Enter takes a resource once something is
//! typed after the `@`, and a value only once the highlight moved. A
//! resource is read and attached, and a template, whose placeholders the
//! user fills in, is written out as text.
//!
//! While nothing is typed or attached, the box may show the session's
//! suggested next message ([`suggestion`]).

mod mcp;
mod quotes;
pub(crate) mod stop;
mod suggestion;
mod unsent;

pub(crate) use mcp::McpLink;
pub(crate) use quotes::{add_to_prompt, follow, offer_anew, render_bar, Quoted, Quotes};

use std::{
    cell::Cell,
    collections::{HashSet, VecDeque},
    ops::{Range, RangeInclusive},
    rc::Rc,
};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    attachment::AttachmentGroup,
    button::{Button, ButtonCustomVariant, ButtonRounded, ButtonVariant, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex,
    input::{Backspace, Enter, Escape, IndentInline, InputEvent, MoveDown, MoveUp, TextareaState},
    list::ListItem,
    v_flex, ActiveTheme as _, Disableable as _, ElementExt as _, Icon, IconName, Sizable as _,
    ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    container_query, deferred, div, px, relative, rems, Action, AnyElement, App, AppContext as _,
    Autocapitalize, Bounds, ClipboardEntry, ClipboardItem, Context, Div, Entity, ExternalPaths,
    FocusHandle, Focusable, InteractiveElement as _, IntoElement, KeyBinding, KeyDownEvent,
    Keystroke, ParentElement as _, Pixels, Rems, RenderOnce, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, TextInputAction, Window,
};
use rho_ui_core::{
    check_attachment_total, ArgumentValue, Attachment, CommandInfo, CommandKind, Completion,
    During, Kind, Mention, Prompt, SessionMcpResource,
};

use crate::design::ghost_on_secondary;
use crate::typed::{textarea, OnRestart};
use crate::{
    attachments::{self, Picked, Preview},
    design::{space, touch_size, Touch as _, CHROME, FINGER},
    keys::{by_touch, main_modifier},
    machines::MachineId,
    session_settings::SessionSettings,
    settings::{SendKey, Settings},
    updates::UpdateRho,
    usage::UsageRing,
    view_focus::secret_over,
    window_fit::{self, Room},
};

/// Grows from one line to this many before it scrolls: enough for a short
/// multi-paragraph prompt without pushing the transcript off a laptop screen.
const MAX_ROWS: usize = 8;

/// The share of a phone's page the box takes at most, so the reply and a
/// request keep some of what a keyboard leaves.
const PAGE_SHARE: f32 = 0.5;

/// The share it takes under an open request, whose answers would else push what
/// they are about out of sight.
const SHARE_UNDER_REQUEST: f32 = 1. / 3.;

/// What a phone's page has around the text beside the row of buttons: the
/// paddings of the box and the text, the gap and the border.
const AROUND_TEXT: Rems = Rems(2.25);

/// A line of the text, as Kit's text box draws it.
const LINE: Rems = Rems(1.25);

/// A row of attachments, with the room of its remove controls.
const LEAST_ADDED: Rems = Rems(4.75);

/// The fewest lines the text gets of a phone's page.
const LEAST_ROWS: usize = 2;

/// The completion menu's most height, where the window has it over the box.
const MENU_MOST: Rems = Rems(18.);

/// What is known of a message that was sent and came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Delivery {
    /// It may have run before its connection was lost.
    MaybeSent,
    /// Its receipt was lost.
    Uncertain,
    /// It arrived after it came back and was edited.
    Confirmed,
}

impl Delivery {
    fn warning(self) -> &'static str {
        match self {
            Self::MaybeSent => {
                "This may have been sent. Check the conversation before sending it again."
            }
            Self::Uncertain => "Delivery uncertain; check the conversation before sending again.",
            Self::Confirmed => "Delivery confirmed. Check the draft before sending again.",
        }
    }
}

/// What the user is writing: the text, and what is attached to it. Its
/// owner subscribes to [`Self::input`] for Enter, and observes this entity,
/// which notifies when the attachments change.
pub(crate) struct ComposerState {
    text_origin: Rc<Cell<gpui_kit::Point<Pixels>>>,
    pub(crate) sent: Option<crate::motion::Arrival>,
    input: Entity<TextareaState>,
    attachments: Vec<Item>,
    /// What is quoted, in the order added.
    quotes: Vec<quotes::Quote>,
    pub(crate) reply: Option<Box<rho_ui_core::chat::PromptAbout>>,
    pub(crate) bot_name: Option<SharedString>,
    /// What is selected, for the user to quote.
    offer: Option<quotes::Offer>,
    /// Names the next attachment or quote. Never reused, so a card keeps
    /// its identity as others come and go.
    next_id: u64,
    /// Why the last attachments, or the last send, were refused, one line
    /// each, until it is dismissed, or the next attachment or send.
    refusal: Option<SharedString>,
    /// Only dismissal or an explicit new send clears a lost receipt.
    delivery: Option<Delivery>,
    unsupported: bool,
    /// MCP resources being read to attach, in the order picked.
    reads: Vec<mcp::Read>,
    /// Serializes batches from successive drops, picks and pastes.
    files: VecDeque<(u64, Picked)>,
    /// The session's slash commands and skills, which the menu offers.
    commands: Vec<CommandInfo>,
    /// What the session's MCP servers offer, and the requests for it.
    mcp: mcp::Mcp,
    /// What is being typed at the cursor, as last seen.
    typing: Option<Typing>,
    /// What completes it, while the menu is open.
    menu: Option<Menu>,
    /// What Escape closed the menu on; typing on opens it again.
    dismissed: Option<Typing>,
    /// The text as last put back rather than typed. The menu stays shut
    /// over it, as it would take Escape and Enter; typing on opens it.
    put_back: Option<SharedString>,
    /// What the box shows while it is empty.
    shown: suggestion::Shown,
    _subscriptions: [Subscription; 3],
    /// The label of the machine the message goes to when its agent can't
    /// read a file by its path here, so one is uploaded.
    remote: Option<SharedString>,
    /// Why the session's runtime takes no attachments, as the daemon says:
    /// Attach stays off, and each file or image is refused with it.
    attach_refused: Option<SharedString>,
    /// How many lines of text show before it scrolls.
    rows: usize,
    /// Last drawn box, for the completion menu and the suggestion above it.
    bounds: Option<Bounds<Pixels>>,
}

/// What [`ComposerState::give_back`] put in the composer: not files picked
/// again later, nor text that was there already.
pub(crate) struct Given {
    /// The attachments' IDs.
    ids: RangeInclusive<u64>,
    /// The text box, before and after.
    before: SharedString,
    after: SharedString,
}

/// A message given back on connection loss, which may have gone.
pub(crate) struct Returned {
    given: Given,
    edited: Rc<std::cell::Cell<bool>>,
    _changes: Subscription,
}

/// An attachment in the composer.
struct Item {
    id: u64,
    /// Selection order, not completion order. Returned input goes first.
    order: u64,
    attachment: Attachment,
    preview: Preview,
}

/// What is being typed at the cursor that the menu can complete.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Typing {
    /// A command or skill name.
    Name(Completion),
    /// An MCP resource.
    Mention(Mention),
    /// The value of an MCP prompt's argument.
    Value(ArgumentValue),
}

/// What the open menu offers for what is being typed.
enum Choices {
    Names(Completion, Vec<CommandInfo>),
    Resources(Mention, Vec<SessionMcpResource>),
    Values(ArgumentValue, Vec<String>),
}

impl Choices {
    /// The choices for `typing`; `None` when there are none.
    fn of(typing: Typing, commands: &[CommandInfo], mcp: &mcp::Mcp) -> Option<Self> {
        let choices = match typing {
            Typing::Name(completion) => {
                let matches = completion.matches(commands).cloned().collect();
                Self::Names(completion, matches)
            }
            Typing::Mention(mention) => {
                let matches = mention.matches(mcp.resources()).cloned().collect();
                Self::Resources(mention, matches)
            }
            Typing::Value(value) => {
                // A value typed out already completes nothing, and one a
                // server suggests twice shows once.
                let typed = &value.ask().value;
                let mut seen = HashSet::new();
                let matches = mcp.values(value.ask());
                let matches = matches
                    .filter(|&suggested| suggested != typed && seen.insert(suggested))
                    .cloned()
                    .collect();
                Self::Values(value, matches)
            }
        };
        (choices.len() > 0).then_some(choices)
    }

    /// Choice `ix`'s element ID, which names it across menus: a resource
    /// by its server too, as two may offer one URI.
    fn id(&self, ix: usize) -> String {
        match self {
            Self::Names(_, matches) => format!("completion-{}", matches[ix].name()),
            Self::Resources(_, matches) => {
                format!("completion-@{}:{}", matches[ix].server, matches[ix].uri)
            }
            Self::Values(_, matches) => format!("completion-value-{}", matches[ix]),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Names(_, matches) => matches.len(),
            Self::Resources(_, matches) => matches.len(),
            Self::Values(_, matches) => matches.len(),
        }
    }

    /// What the menu is, for screen readers.
    fn label(&self) -> &'static str {
        match self {
            Self::Names(completion, _) => match completion.kind() {
                CommandKind::Slash => "Commands",
                CommandKind::Skill => "Skills",
            },
            Self::Resources(..) => "MCP resources",
            Self::Values(..) => "Suggested values",
        }
    }
}

/// The open menu of what completes the word at the cursor.
struct Menu {
    choices: Choices,
    /// The highlighted match.
    selected: usize,
    /// The user moved the highlight, so Enter takes it whatever is typed.
    picked: bool,
    /// Keeps the highlighted match in view.
    scroll: ScrollHandle,
}

impl Menu {
    /// Whether Enter takes the highlighted choice rather than sending: a
    /// name typed in part that reads as one, a resource once something
    /// follows the `@`, and a value, which may be what the user means
    /// already, only once the highlight moved.
    fn enter_takes(&self) -> bool {
        match &self.choices {
            Choices::Names(completion, matches) => {
                !completion.is_typed_out(&matches[self.selected])
                    && (self.picked || completion.reads_as_name())
            }
            Choices::Resources(mention, _) => self.picked || !mention.typed().is_empty(),
            Choices::Values(..) => self.picked,
        }
    }
}

/// A key the open menu takes from the text box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuKey {
    Up,
    Down,
    Tab,
    Enter,
    Escape,
}

impl ComposerState {
    /// An empty composer for a message to this machine, or with `remote`, to
    /// the machine of that label, which files upload to.
    pub(crate) fn new(
        remote: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, MAX_ROWS)
                .submit_on_enter(cx.global::<Settings>().send_key == SendKey::Enter)
                .placeholder(Kind::Session.placeholder())
                .autocorrect(true)
                .autocapitalize(Autocapitalize::Sentences)
                // A phone's return key. Kit takes no other once the box is made.
                .input_action(match cx.global::<Settings>().send_key {
                    SendKey::Enter => TextInputAction::Send,
                    SendKey::ModEnter => TextInputAction::Enter,
                })
        });
        // The text box notifies when its text or cursor moves.
        let typed = cx.observe(&input, |this, _, cx| this.update_menu(cx));
        let send_key = cx.observe_global::<Settings>(|this, cx| {
            let submit = cx.global::<Settings>().send_key == SendKey::Enter;
            this.input
                .update(cx, |input, cx| input.set_submit_on_enter(submit, cx));
        });
        // A Tab let go of elsewhere tells the box nothing.
        let left = cx.subscribe(&input, |this, _, event: &InputEvent, _| {
            if matches!(event, InputEvent::Blur) {
                this.tab_released();
            }
        });
        Self {
            input,
            text_origin: Rc::default(),
            sent: None,
            attachments: Vec::new(),
            quotes: Vec::new(),
            reply: None,
            bot_name: None,
            offer: None,
            next_id: 0,
            refusal: None,
            delivery: None,
            unsupported: false,
            reads: Vec::new(),
            files: VecDeque::new(),
            commands: Vec::new(),
            mcp: mcp::Mcp::default(),
            typing: None,
            menu: None,
            dismissed: None,
            put_back: None,
            shown: suggestion::Shown::new(Kind::Session.placeholder()),
            _subscriptions: [typed, send_key, left],
            remote,
            attach_refused: None,
            rows: MAX_ROWS,
            bounds: None,
        }
    }

    /// Has the text scroll past `rows` lines.
    fn set_rows(&mut self, rows: usize, cx: &mut Context<'_, Self>) {
        if self.rows != rows {
            self.rows = rows;
            self.input
                .update(cx, |input, cx| input.set_auto_grow(1, rows, cx));
        }
    }

    /// Takes where the box's `top` was drawn. If that moved under an open
    /// completion menu, draws the menu again to fit the room over it.
    fn drew_at(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<'_, Self>) {
        if self
            .bounds
            .replace(bounds)
            .is_some_and(|old| old.top() == bounds.top())
        {
            return;
        }
        if let Some(menu) = &self.menu {
            menu.scroll.scroll_to_item(menu.selected);
            // A notify while the window is drawn schedules no frame.
            let this = cx.entity_id();
            cx.defer(move |cx| cx.notify(this));
        }
    }

    /// Offers `commands`, the session's slash commands and skills, to
    /// complete.
    pub(crate) fn set_commands(&mut self, commands: &[CommandInfo], cx: &mut Context<'_, Self>) {
        if self.commands != commands {
            self.commands = commands.to_vec();
            self.refresh_menu(cx);
        }
    }

    /// Builds the menu again for what is typed, as what it offers changed.
    /// The highlight stays on its choice while the menu still offers it.
    fn refresh_menu(&mut self, cx: &mut Context<'_, Self>) {
        let kept = (self.menu.as_ref()).map(|menu| (menu.choices.id(menu.selected), menu.picked));
        self.typing = None;
        self.update_menu(cx);
        let (Some((id, picked)), Some(menu)) = (kept, &mut self.menu) else {
            return;
        };
        if let Some(ix) = (0..menu.choices.len()).find(|&ix| menu.choices.id(ix) == id) {
            menu.selected = ix;
            menu.picked = picked;
            menu.scroll.scroll_to_item(ix);
        }
    }

    /// Selects `range` of the text, or puts the cursor there, keeping the
    /// menu shut until the user types.
    fn select(&mut self, range: Range<usize>, cx: &mut Context<'_, Self>) {
        self.input
            .update(cx, |input, cx| input.set_selected_range(range, cx));
        self.put_back = Some(self.input.read(cx).value());
    }

    /// Opens, updates or closes the menu for what is typed at the cursor,
    /// and asks the session's MCP servers what it needs from them.
    fn update_menu(&mut self, cx: &mut Context<'_, Self>) {
        let input = self.input.read(cx);
        let (text, cursor) = (input.value(), input.cursor());
        let typing = Completion::at(&text, cursor)
            .map(Typing::Name)
            .or_else(|| Mention::at(&text, cursor).map(Typing::Mention))
            .or_else(|| ArgumentValue::at(&text, cursor, self.mcp.prompts()).map(Typing::Value));
        if self.put_back.as_ref() != Some(&text) {
            self.put_back = None;
        }
        // Asked on every change: a failed read asks again at the next key.
        self.ask_mcp(&text, typing.as_ref(), cx);
        if typing == self.typing {
            return;
        }
        if self.dismissed != typing {
            self.dismissed = None;
        }
        let menu = typing
            .clone()
            .filter(|_| self.dismissed.is_none() && self.put_back.is_none())
            .and_then(|typing| Choices::of(typing, &self.commands, &self.mcp))
            .map(|choices| Menu {
                choices,
                selected: 0,
                picked: false,
                scroll: ScrollHandle::new(),
            });
        self.typing = typing;
        if menu.is_some() || self.menu.is_some() {
            self.menu = menu;
            cx.notify();
        }
    }

    /// Closes the menu until the user types on.
    pub(crate) fn close_menu(&mut self, cx: &mut Context<'_, Self>) {
        self.menu = None;
        self.dismissed = self.typing.clone();
        cx.notify();
    }

    /// Takes `key` from the text box if the menu is open and has a use for
    /// it; says whether it did.
    fn menu_key(&mut self, key: MenuKey, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        self.update_menu(cx);
        let Some(menu) = &mut self.menu else {
            if matches!(key, MenuKey::Escape) && self.reply.take().is_some() {
                cx.notify();
                return true;
            }
            return false;
        };
        let last = menu.choices.len() - 1;
        let selected = menu.selected;
        match key {
            MenuKey::Up | MenuKey::Down => {
                menu.selected = match key {
                    MenuKey::Up if selected == 0 => last,
                    MenuKey::Up => selected - 1,
                    _ if selected == last => 0,
                    _ => selected + 1,
                };
                menu.picked = true;
                menu.scroll.scroll_to_item(menu.selected);
                cx.notify();
            }
            MenuKey::Escape => self.close_menu(cx),
            MenuKey::Tab => self.complete(selected, window, cx),
            MenuKey::Enter => {
                if !menu.enter_takes() {
                    return false;
                }
                self.complete(selected, window, cx);
            }
        }
        true
    }

    /// Completes what is typed at the cursor with the menu's match `ix`:
    /// a name or value written in, a resource read to attach, or a
    /// template's URI written in to fill in.
    fn complete(&mut self, ix: usize, window: &mut Window, cx: &mut Context<'_, Self>) {
        // `ix` comes from the menu as last drawn; the matches may have
        // changed since.
        let Some(menu) = self.menu.take_if(|menu| ix < menu.choices.len()) else {
            return;
        };
        let text = self.input.read(cx).value();
        let edit = match menu.choices {
            Choices::Names(completion, matches) => completion.edit(&text, &matches[ix]),
            Choices::Values(value, matches) => {
                self.mcp.forget_values();
                value.edit(&matches[ix])
            }
            Choices::Resources(mention, matches) if matches[ix].templated => {
                mention.edit(&text, &matches[ix].uri)
            }
            Choices::Resources(mention, matches) => {
                self.read_resource(&matches[ix], cx);
                mention.remove(&text)
            }
        };
        self.input.update(cx, |input, cx| {
            input.set_selected_range(edit.range, cx);
            input.replace(edit.text, window, cx);
            input.set_selected_range(edit.cursor..edit.cursor, cx);
        });
        cx.notify();
    }

    /// Says why the session's runtime takes no attachments, from its
    /// engine, keeping what it holds; `None` when it does.
    pub(crate) fn set_attach_refused(
        &mut self,
        refused: Option<SharedString>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.attach_refused == refused {
            return;
        }

        if let Some(why) = &refused {
            if !self.attachments.is_empty() {
                self.refusal = Some(why.clone());
            }
        }
        self.attach_refused = refused;
        cx.notify();
    }

    /// Says why the message didn't go, above the box, keeping it as typed.
    pub(crate) fn refuse(&mut self, why: String, cx: &mut Context<'_, Self>) {
        self.refusal = Some(why.into());
        cx.notify();
    }

    /// Warns that the message just put back may have run.
    pub(crate) fn warn_maybe_sent(&mut self, cx: &mut Context<'_, Self>) {
        self.delivery = Some(Delivery::MaybeSent);
        cx.notify();
    }

    fn uncertain(&mut self, cx: &mut Context<'_, Self>) {
        self.delivery = Some(Delivery::Uncertain);
        cx.notify();
    }

    pub(crate) fn restore_uncertain(
        &mut self,
        original: Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Returned {
        let given = self.give_back(original, window, cx);
        self.uncertain(cx);
        let edited = Rc::new(std::cell::Cell::new(false));
        let changed = Rc::clone(&edited);
        let restored = given.after.clone();
        let subscription = cx.observe(&self.input, move |_, input, cx| {
            if input.read(cx).value() != restored {
                changed.set(true);
            }
        });
        Returned {
            given,
            edited,
            _changes: subscription,
        }
    }

    pub(crate) fn confirmed(
        &mut self,
        returned: &Returned,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !returned.edited.get() && self.is_untouched(&returned.given, cx) {
            self.withdraw(&returned.given, window, cx);
            self.delivery = None;
        } else {
            (self.attachments).retain(|item| !returned.given.ids.contains(&item.id));
            self.delivery = Some(Delivery::Confirmed);
        }
        cx.notify();
    }

    pub(crate) fn reconnected(&mut self, cx: &mut Context<'_, Self>) {
        if std::mem::take(&mut self.unsupported) {
            cx.notify();
        }
    }

    pub(crate) fn set_remote(&mut self, remote: Option<SharedString>, cx: &mut Context<'_, Self>) {
        // Also asked as anything else about a machine changes: a notice of
        // that would take what the view says of this message for old news.
        if self.remote != remote {
            self.unsupported = false;
            self.remote = remote;
            cx.notify();
        }
    }

    pub(crate) fn remote(&self) -> Option<&SharedString> {
        self.remote.as_ref()
    }

    pub(crate) fn accepts(
        &mut self,
        prompt: &Prompt,
        daemon: &rho_ui_core::Daemon,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        self.unsupported = false;
        if self.remote.is_some()
            && paths(prompt).next().is_some()
            && !daemon.info().uploads_attachments()
        {
            self.unsupported = true;
            cx.notify();
            return false;
        }
        true
    }

    pub(crate) fn upload_failed(
        &mut self,
        original: &Prompt,
        error: &rho_ui_core::RemoteSendError,
        cx: &mut Context<'_, Self>,
    ) {
        use rho_ui_core::RemoteSendError;
        if matches!(error, RemoteSendError::Cancelled) {
            return;
        }
        self.delivery = None;
        self.unsupported = matches!(error, RemoteSendError::Unsupported);
        let target = self.remote.as_deref().unwrap_or("the other machine");
        self.refusal = match error {
            RemoteSendError::Unsupported | RemoteSendError::Cancelled => None,
            RemoteSendError::Uncertain => {
                self.uncertain(cx);
                None
            }
            RemoteSendError::Interrupted => {
                let mut files = paths(original);
                let what = match (files.next(), files.next()) {
                    (Some(file), None) => file,
                    _ => "these files",
                };
                Some(format!(
                    "Couldn’t upload {what} to {target}. Check the connection and send again."
                ))
            }
            RemoteSendError::Source { files } => {
                let failed: Vec<SharedString> = (0..)
                    .zip(paths(original))
                    .filter(|(at, _)| files.contains(at))
                    .map(|(_, name)| name.to_owned().into())
                    .collect();
                let one = failed.len() == 1;
                let failed = crate::words::listed(&failed);
                Some(if attachments::IN_PAGE {
                    let them = if one { "it" } else { "them" };
                    format!(
                        "Couldn’t read {failed}, changed or deleted since. Attach {them} again."
                    )
                } else {
                    let again = if one {
                        "the original file again, not a shortcut or link"
                    } else {
                        "the original files again, not shortcuts or links"
                    };
                    format!("Couldn’t upload {failed} to {target}. Attach {again}.")
                })
            }
            _ => Some(format!(
                "Couldn’t send to {target}: {error}. Check the session and send again."
            )),
        }
        .map(Into::into);
        cx.notify();
    }

    fn update_warning(&self) -> Option<SharedString> {
        if !self.unsupported {
            return None;
        }
        let mut files = self
            .attachments
            .iter()
            .filter_map(|item| path_name(&item.attachment));
        let first = files.next()?;
        let what = if files.next().is_some() {
            "the files that need uploading"
        } else {
            first
        };
        Some(update_required(self.remote.as_ref()?, what).into())
    }

    pub(crate) fn selection(&self) -> u64 {
        self.next_id
    }

    pub(crate) fn has_upload(&self) -> bool {
        !self.files.is_empty()
            || self
                .attachments
                .iter()
                .any(|item| by_path(&item.attachment))
    }

    pub(crate) fn restart(&mut self, remote: Option<SharedString>, cx: &mut Context<'_, Self>) {
        self.mcp = mcp::Mcp::default();
        self.commands.clear();
        self.attach_refused = None;
        self.unsupported = false;
        self.menu = None;
        self.set_remote(remote, cx);
        cx.notify();
    }

    /// The text box. Its `PressEnter` event is the send request when
    /// [`sends`] says so.
    pub(crate) fn input(&self) -> &Entity<TextareaState> {
        &self.input
    }

    /// Whether the user has typed, quoted or attached nothing, not even
    /// whitespace.
    pub(crate) fn is_empty(&self, cx: &App) -> bool {
        self.attachments.is_empty()
            && self.files.is_empty()
            && self.reads.is_empty()
            && self.quotes.is_empty()
            && self.input.read(cx).value().is_empty()
    }

    /// Whether a row of cards shows the attachments.
    fn has_cards(&self) -> bool {
        !self.attachments.is_empty() || !self.reads.is_empty()
    }

    /// How many quotes and attachments the message has, with those still read.
    fn added(&self) -> usize {
        self.quotes.len() + self.attachments.len() + self.reads.len()
    }

    /// Whether the text box has more lines than it shows.
    pub(crate) fn text_scrolls(&self, cx: &App) -> bool {
        self.input.read(cx).display_map().wrap_row_count() > self.rows
    }

    /// Whether there is a message to send: more than whitespace, a quote,
    /// or an attachment.
    pub(crate) fn has_message(&self, cx: &App) -> bool {
        !self.files.is_empty()
            || !self.attachments.is_empty()
            || !self.quotes.is_empty()
            || !self.input.read(cx).value().trim().is_empty()
    }

    #[cfg(test)]
    pub(crate) fn refusal(&self) -> Option<String> {
        let warning = self.delivery.map(Delivery::warning);
        let shown: Vec<&str> = (warning.into_iter())
            .chain(self.refusal.as_deref())
            .collect();
        (!shown.is_empty()).then(|| shown.join("\n"))
    }

    /// Whether an MCP resource is still being read to attach.
    #[cfg(test)]
    pub(crate) fn is_reading(&self) -> bool {
        !self.reads.is_empty()
    }

    /// Whether the session's MCP catalog is being asked for.
    #[cfg(test)]
    pub(crate) fn is_asking_catalog(&self) -> bool {
        self.mcp.is_asking_catalog()
    }

    /// Whether the message can go: there is one, and no MCP resource is
    /// still being read for it, which would go missing.
    pub(crate) fn can_send(&self, cx: &App) -> bool {
        self.sendable(cx).is_some()
    }

    pub(crate) fn sendable(&self, cx: &App) -> Option<Prompt> {
        (self.files.is_empty()
            && self.reads.is_empty()
            && (self.attachments.is_empty() || self.attach_refused.is_none()))
        .then(|| self.prompt(cx))
        .filter(|prompt| !prompt.is_empty())
    }

    /// The message as it stands: the quotes and the text, trimmed, and the
    /// attachments.
    pub(crate) fn prompt(&self, cx: &App) -> Prompt {
        let typed = self.input.read(cx).value();
        let quotes = self.quotes.iter().map(|quote| quote.quoted.text.as_str());
        let text = with_quotes(quotes, typed.trim());
        let attachments = self.attachments.iter().map(|item| item.attachment.clone());
        let prompt = Prompt::new(text, attachments.collect());
        match self.reply.as_deref() {
            Some(about) => prompt.with_about(about.clone()),
            None => prompt,
        }
    }

    /// Removes quote `id`.
    fn remove_quote(&mut self, id: u64, cx: &mut Context<'_, Self>) {
        self.quotes.retain(|quote| quote.id != id);
        cx.notify();
    }

    pub(crate) fn departure(&self, cx: &App) -> Option<crate::motion::Departure> {
        // Kit's multiline input keeps its padding without a frame. Align
        // the first line's center (Input and BubbleContent differ in height).
        let size = gpui_kit::component::Size::Medium;
        let line = LINE.to_pixels(cx.theme().font_size);
        let bubble = crate::transcript::bubble_line(cx);
        let inset = gpui_kit::point(size.input_px(), size.input_py() + (line - bubble) * 0.5);
        Some(crate::motion::Departure {
            at: crate::motion::Arrival::now(cx)?,
            origin: Some(self.text_origin.get() + inset),
        })
    }

    /// Takes the message out, leaving the composer empty.
    pub(crate) fn take(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Prompt {
        let prompt = self.prompt(cx);
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        // Their decoded images stay: the transcript shows the same ones.
        self.attachments.clear();
        self.quotes.clear();
        self.reply = None;
        self.delivery = None;
        self.unsupported = false;
        self.refusal = None;
        cx.notify();
        prompt
    }

    /// Puts `prompt` back, as a send that failed does: its text, quotes
    /// and all, a blank line above any typed since, its attachments before
    /// any added since. The cursor keeps its place in what was typed, or
    /// with nothing typed, follows the text. [`Self::withdraw`] takes
    /// what it returns back out.
    pub(crate) fn give_back(
        &mut self,
        prompt: Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Given {
        let before = self.input.read(cx).value();
        if self.reply.is_none() {
            self.reply = rho_ui_core::chat::quote(prompt.about())
                .cloned()
                .map(Box::new);
        }
        let (mut text, attachments) = prompt.into_parts();
        if !text.is_empty() {
            let selected = self.input.read(cx).selected_range();
            if !before.is_empty() {
                text.push_str("\n\n");
            }
            let above = text.len();
            text.push_str(&before);
            // Moves the cursor to the start.
            self.input
                .update(cx, |input, cx| input.set_value(text, window, cx));
            self.select(above + selected.start..above + selected.end, cx);
        }
        let first = self.next_id + 1;
        let returned: Vec<_> = attachments
            .into_iter()
            .map(|attachment| {
                self.next_id += 1;
                Item {
                    id: self.next_id,
                    order: 0,
                    // A message sent from elsewhere may hold an image that
                    // the composer would have refused.
                    preview: Preview::new(&attachment).unwrap_or_else(|| Preview::unreadable(None)),
                    attachment,
                }
            })
            .collect();
        self.attachments.splice(0..0, returned);
        cx.notify();
        Given {
            ids: first..=self.next_id,
            before,
            after: self.input.read(cx).value(),
        }
    }

    /// Whether the text box still reads as `given` left it.
    pub(crate) fn is_untouched(&self, given: &Given, cx: &App) -> bool {
        self.input.read(cx).value() == given.after
    }

    /// Takes `given` back out while the text box [is as it left
    /// it](Self::is_untouched): its attachments, and its text from above
    /// what was typed. What was attached since stays.
    pub(crate) fn withdraw(
        &mut self,
        given: &Given,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.is_untouched(given, cx) {
            return;
        }
        (self.attachments).retain(|item| !given.ids.contains(&item.id));
        // Moves the cursor to the start.
        self.input.update(cx, |input, cx| {
            input.set_value(given.before.clone(), window, cx);
        });
        let end = given.before.len();
        self.select(end..end, cx);
        cx.notify();
    }

    /// Moves the keyboard to the text box, with the cursor after its text.
    pub(crate) fn focus_end(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let end = self.input.read(cx).value().len();
        self.select(end..end, cx);
        window.focus(&self.input.focus_handle(cx), cx);
    }

    /// Asks the browser's file picker for files to attach. Call it as the
    /// person clicks: a browser opens none otherwise.
    #[cfg(target_family = "wasm")]
    fn choose_files(cx: &mut Context<'_, Self>) {
        let composer = cx.weak_entity();
        let attach = move |files, cx: &mut App| {
            let _ = composer.update(cx, |composer, cx| composer.attach_files(files, cx));
        };
        crate::web::files::choose(attach, cx);
    }

    /// Asks the desktop's file chooser for files to attach.
    #[cfg(not(target_family = "wasm"))]
    fn choose_files(cx: &mut Context<'_, Self>) {
        let chosen = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(paths))) => this.attach_files(paths, cx),
                // Cancelled, or the chooser went away.
                Ok(Ok(None)) | Err(_) => {}
                Ok(Err(error)) => {
                    this.refusal = Some(format!("Couldn't open a file chooser: {error}.").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Reads `picked` off the UI thread, then attaches each, in order.
    /// Those that can't go are refused, each saying why.
    pub(crate) fn attach_files(&mut self, picked: Vec<Picked>, cx: &mut Context<'_, Self>) {
        if let Some(why) = &self.attach_refused {
            self.refusal = Some(why.clone());
            cx.notify();
            return;
        }
        let started = self.files.is_empty();
        for file in picked {
            self.next_id += 1;
            self.files.push_back((self.next_id, file));
        }
        if !started {
            return;
        }
        let Some(mut selected) = self.files.front().cloned() else {
            return;
        };
        self.refusal = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut refused = Vec::new();
            loop {
                let (id, file) = selected;
                let name = attachments::picked_name(&file);
                let read = cx.background_spawn(async move {
                    #[cfg(not(target_family = "wasm"))]
                    let read = attachments::read(&file);
                    #[cfg(target_family = "wasm")]
                    let read = attachments::read(file).await;
                    read
                });
                let read = read.await;
                let next = this.update(cx, |this, cx| {
                    if let Err(why) = read.and_then(|read| {
                        this.insert(id, read.attachment, read.why_linked.as_deref())
                    }) {
                        refused.push(format!("Couldn't attach {name}: {why}."));
                    }
                    this.files.pop_front();
                    if !refused.is_empty() {
                        this.refusal = Some(refused.join("\n").into());
                    } else if let Some(why) = &this.attach_refused {
                        this.refusal = Some(why.clone());
                    }
                    cx.notify();
                    this.files.front().cloned()
                });
                let Ok(Some(next)) = next else {
                    break;
                };
                selected = next;
            }
        })
        .detach();
    }

    /// Takes what `item` holds, if anything to attach, and says whether it
    /// did: a paste of images or copied files inserts no text. One that
    /// can't go is refused, saying why.
    ///
    /// An item is one copy. GPUI's Windows clipboard returns each form it
    /// offers (text, image, copied files) as an entry, where macOS and Linux
    /// return at most one to attach, so a paste attaches one form: the files
    /// when there are any, as macOS prefers them, else the image.
    fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<'_, Self>) -> bool {
        let entries = item.entries();
        let files = entries.iter().find_map(|entry| match entry {
            ClipboardEntry::ExternalPaths(paths) => (!paths.paths().is_empty()).then_some(paths),
            ClipboardEntry::Image(_) | ClipboardEntry::String(_) => None,
        });
        if let Some(files) = files {
            self.attach_files(external(files), cx);
        } else if let Some(image) = entries.iter().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image),
            ClipboardEntry::ExternalPaths(_) | ClipboardEntry::String(_) => None,
        }) {
            self.next_id += 1;
            self.refusal = attachments::from_clipboard(image)
                .and_then(|image| self.add(self.next_id, Attachment::Image(image), None))
                .err()
                .map(|why| format!("Couldn't attach the image: {why}.").into());
        } else {
            return false;
        }
        cx.notify();
        true
    }

    /// Fill the slot reserved at selection, before any later reads that
    /// have already finished.
    fn add(
        &mut self,
        id: u64,
        attachment: Attachment,
        why_linked: Option<&str>,
    ) -> Result<(), String> {
        if let Some(why) = &self.attach_refused {
            return Err(why.trim_end_matches('.').to_owned());
        }
        self.insert(id, attachment, why_linked)
    }

    /// A file already admitted for classification stays in the draft
    /// even if the current runtime now prevents sending it.
    fn insert(
        &mut self,
        id: u64,
        attachment: Attachment,
        why_linked: Option<&str>,
    ) -> Result<(), String> {
        let held = self.attachments.iter().map(|item| &item.attachment);
        check_attachment_total(held.chain([&attachment])).map_err(|error| error.to_string())?;
        let mut item = Self::item(attachment, id, id)
            .ok_or("its data doesn't read as the image it starts as")?;
        if let Some(why) = why_linked {
            item.preview = item.preview.linked_because(why);
        }
        let at = self.attachments.partition_point(|item| item.order < id);
        self.attachments.insert(at, item);
        Ok(())
    }

    /// `attachment` as the composer holds it, under a new ID.
    fn item(attachment: Attachment, id: u64, order: u64) -> Option<Item> {
        let preview = Preview::new(&attachment)?;
        Some(Item {
            id,
            order,
            attachment,
            preview,
        })
    }

    /// Removes attachment `id`, and the decoded copy GPUI drew an image
    /// from. If the transcript shows the same image, it decodes it again.
    /// A resource being read stops being read.
    fn remove(&mut self, id: u64, cx: &mut Context<'_, Self>) {
        if let Some(at) = self.attachments.iter().position(|item| item.id == id) {
            self.attachments.remove(at).preview.release(cx);
        }
        self.reads.retain(|read| read.id != id);
        if self.unsupported
            && !self
                .attachments
                .iter()
                .any(|item| by_path(&item.attachment))
        {
            self.unsupported = false;
        }
        cx.notify();
    }

    /// Removes the last card, as Backspace in the empty text box does: a
    /// resource being read, which shows last, or else the last
    /// attachment. Says whether there was one to remove.
    fn remove_last(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if !self.input.read(cx).value().is_empty() {
            return false;
        }
        let last = self.reads.last().map(|read| read.id);
        let Some(id) = last.or_else(|| self.attachments.last().map(|item| item.id)) else {
            return false;
        };
        self.remove(id, cx);
        true
    }
}

/// The keyboard goes to the text box.
impl Focusable for ComposerState {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

gpui_kit::actions!(
    composer,
    [
        /// Send the message once the running turn ends.
        SendAfterTurn
    ]
);

/// The key context of a text box whose message can wait for the turn's end.
const TAKES_QUEUE: &str = "SendsAfterTurn";

/// Alt+Enter, over the new line it starts in any other text box.
pub(crate) fn bind_keys(cx: &mut App) {
    let context = format!("{TAKES_QUEUE} > Input");
    cx.bind_keys([KeyBinding::new("alt-enter", SendAfterTurn, Some(&context))]);
}

/// Whether the composer can send, or the turn it sent is still running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComposerMode {
    Send,
    /// The session is being created: the box is disabled and Send spins.
    Starting,
    Uploading,
    /// Send the draft during a turn or once a handoff finishes.
    During(During),
    /// A turn, prompt or handoff can be stopped.
    Stop,
    /// The user stopped the turn, which has yet to end: Stop spins.
    Stopping,
    /// The session's history is still loading: the box takes typing, and
    /// Send is off, saying why, until it is all in.
    Loading,
    /// No connection follows the session, nor will by itself: the box takes
    /// typing, and Send is off, for the reason it holds.
    Unconnected(&'static str),
    /// The session takes no more turns, for the reason it holds, as one
    /// whose runtime lost its conversation or that couldn't be opened: the
    /// box and Send are disabled, and Send says why.
    Closed(&'static str),
}

impl ComposerMode {
    /// Whether the box takes what the user types and attaches.
    pub(crate) fn takes_input(self) -> bool {
        !matches!(self, ComposerMode::Starting | ComposerMode::Closed(_))
    }

    /// Whether a turn runs, which Stop ends.
    fn stops(self) -> bool {
        matches!(self, ComposerMode::Stop | ComposerMode::Stopping)
    }

    /// Why Send is off, whatever the box holds.
    fn send_refusal(self) -> Option<&'static str> {
        match self {
            ComposerMode::Loading => Some("Loading session…"),
            ComposerMode::Unconnected(why) | ComposerMode::Closed(why) => Some(why),
            _ => None,
        }
    }
}

/// The footer's height, a [`CHROME`] button's.
const FOOTER_HEIGHT: Rems = Rems(2.);

/// How far Kit's focus ring reaches past a button (gpui-component 1.1.0's
/// `FOCUS_RING_WIDTH`), under the footer's closest gap.
#[expect(
    clippy::disallowed_methods,
    reason = "Kit draws keyboard focus as a 3 px ring"
)]
pub(crate) const FOCUS_RING: Pixels = px(3.);

/// The footer with full gaps between controls: 403px at the default scale.
/// Attach, "Supervised", Stop and the gaps take 227px of it, and leave
/// 176px for the MCP mark, the context ring and a few letters of the model
/// beside the reasoning level. The main pane at its narrowest
/// ([`crate::right_panel::MIN_PANE_REMS`]) leaves the footer 422px, a side
/// chat in the right panel at its default width 325px.
const LABELED_LEAST: Rems = Rems(403. / 16.);

/// What a long model name or a queued switch leaves the message in the row of
/// the controls: some ten letters.
const LEAST_TEXT: Rems = Rems(8.);

/// What the context ring and the model keep of a row without a text box
/// before they take one of their own: a finger's ring, the model's mark and
/// caret, and a few letters of its name.
const LEAST_SETTINGS: Rems = Rems(8.);

/// How quotes and attachments show.
#[derive(Clone, Copy, Debug)]
enum Added {
    Whole,
    /// They scroll past this height.
    Scrolls(Pixels),
    /// Attach counts them, so many.
    Hidden(usize),
}

/// The mode and model controls always keep their carets.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FooterFit {
    Labeled,
    Icon,
    /// A side chat too narrow for the provider logo.
    Compact,
}

impl FooterFit {
    /// A mode label keeps its space until it would crowd the model's first
    /// letters out. Measure with this window's font and the actual mode.
    fn for_row(
        width: Pixels,
        settings: &Entity<SessionSettings>,
        marks: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        use gpui_kit::{size, AvailableSpace::MaxContent};
        let edges = touch_size(FOOTER_HEIGHT, window) * 2.;
        let mark = touch_size(rems(1.5), window);
        let room = (0..marks).fold(width - edges, |left, _| left - mark);
        // Keep the same allowance for the model as the read-only footer,
        // less the context control already counted above.
        let model = LEAST_SETTINGS.to_pixels(window.rem_size()) - mark;
        let button = SessionSettings::render_mode(settings, Self::Labeled, window, cx);
        let mode =
            button
                .into_any_element()
                .layout_as_root(size(MaxContent, MaxContent), window, cx);
        if room >= mode.width + model {
            Self::Labeled
        } else if room < LEAST_SETTINGS.to_pixels(window.rem_size())
            && Room::of(window) == Room::Sides
        {
            Self::Compact
        } else {
            Self::Icon
        }
    }
}

#[derive(IntoElement)]
pub(crate) struct Composer {
    state: Entity<ComposerState>,
    mode: ComposerMode,
    settings: Option<Entity<SessionSettings>>,
    /// Marks of what needs the user's eye, before the context ring.
    status: Option<AnyElement>,
    /// Context use and cost, before the trailing settings.
    usage: Option<UsageRing>,
    /// Why the last send left the message here, while that holds.
    refused: Option<SharedString>,
    /// See [`Self::suggestion`].
    suggestion: Option<SharedString>,
    /// See [`Self::on_machine`].
    machine: Option<MachineId>,
    /// The share of a phone's page the box takes at most.
    page_share: f32,
    on_send: Handler,
    on_stop: Handler,
    stop_key: stop::Shortcut,
    on_queue: Option<Handler>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Composition {
    Editable,
    ReadOnly,
}

impl Composer {
    pub(crate) fn new(
        state: &Entity<ComposerState>,
        mode: ComposerMode,
        on_send: impl Fn(&mut Window, &mut App) + 'static,
        on_stop: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            state: state.clone(),
            mode,
            settings: None,
            status: None,
            usage: None,
            refused: None,
            suggestion: None,
            machine: None,
            page_share: PAGE_SHARE,
            on_send: Rc::new(on_send),
            on_stop: Rc::new(on_stop),
            stop_key: stop::Shortcut::Once,
            on_queue: None,
        }
    }

    /// Sends the message once the running turn ends, where it can wait.
    pub(crate) fn on_queue(
        mut self,
        on_queue: Option<impl Fn(&mut Window, &mut App) + 'static>,
    ) -> Self {
        self.on_queue = on_queue.map(|on_queue| -> Handler { Rc::new(on_queue) });
        self
    }

    pub(crate) fn settings(mut self, settings: Entity<SessionSettings>) -> Self {
        self.settings = Some(settings);
        self
    }

    pub(crate) fn status(mut self, status: Option<impl IntoElement>) -> Self {
        self.status = status.map(IntoElement::into_any_element);
        self
    }

    pub(crate) fn usage(mut self, usage: Option<UsageRing>) -> Self {
        self.usage = usage;
        self
    }

    /// The machine its message goes to, whose Rho may need an update to
    /// take it.
    pub(crate) fn on_machine(mut self, machine: &MachineId) -> Self {
        self.machine = Some(machine.clone());
        self
    }

    pub(crate) fn refused(mut self, why: Option<SharedString>) -> Self {
        self.refused = why;
        self
    }

    pub(crate) fn stop_key(mut self, key: stop::Shortcut) -> Self {
        self.stop_key = key;
        self
    }

    fn render_stop(&self, window: &Window, cx: &App) -> Button {
        let on_stop = Rc::clone(&self.on_stop);
        let stopping = self.mode == ComposerMode::Stopping;
        let (label, tooltip) = match &self.stop_key {
            _ if stopping => ("Stopping…", "Stopping…"),
            stop::Shortcut::Once => ("Stop", "Stop (Esc)"),
            stop::Shortcut::Twice => ("Stop", "Stop (Esc twice)"),
            stop::Shortcut::Armed(_) => (stop::AGAIN, "Stop (Esc twice)"),
        };
        Button::new("composer-stop")
            .danger()
            .with_size(CHROME)
            .map(|button| {
                let stop::Shortcut::Armed(anchor) = &self.stop_key else {
                    return button.rounded(ButtonRounded::Large).icon(IconName::Square);
                };
                let anchor = Rc::clone(anchor);
                button
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .foreground(cx.theme().danger_foreground)
                            .hover(cx.theme().danger_active)
                            .active(cx.theme().danger_active),
                    )
                    .bg(cx.theme().danger_active)
                    .rounded(stop::RADIUS.to_pixels(window.rem_size()))
                    .p_0()
                    .size(FOOTER_HEIGHT)
                    .child(
                        div()
                            .size_full()
                            .on_prepaint(move |bounds, _, _| anchor.set(bounds)),
                    )
            })
            .accessibility_label(label)
            .tooltip(tooltip)
            .loading(stopping)
            .on_click(move |click, window, cx| {
                // Stop may have just replaced Send under the pointer or finger.
                if click.click_count() <= 1 {
                    on_stop(window, cx);
                }
            })
    }

    /// The buttons and the width their row needs to show labels.
    fn footer_actions(&self, window: &Window, cx: &App) -> (Option<Button>, Button, Rems) {
        let (queue, action) = self.render_actions(window, cx);
        let action = action.touch_area(window);
        let queue = queue.map(|button| button.touch_area(window));
        let labeled = if queue.is_some() {
            LABELED_LEAST + FOOTER_HEIGHT + space::SIBLING
        } else {
            LABELED_LEAST
        };
        (queue, action, labeled)
    }

    /// On touch, put the alternative beside the main action instead of behind Alt.
    fn render_actions(&self, window: &Window, cx: &App) -> (Option<Button>, Button) {
        match self.mode {
            ComposerMode::Stop | ComposerMode::Stopping => {
                return (None, self.render_stop(window, cx))
            }
            ComposerMode::During(During::Wait) => {
                return (None, Self::render_queue(&self.on_send, cx))
            }
            ComposerMode::During(During::Steer) => {}
            _ => return (None, self.render_send(cx)),
        }
        if let Some(queue) = self.on_queue.as_ref().filter(|_| window.modifiers().alt) {
            return (None, Self::render_queue(queue, cx));
        }
        let extra = self
            .on_queue
            .as_ref()
            .filter(|_| by_touch(cx))
            .map(|queue| Self::render_queue(queue, cx));
        let on_send = Rc::clone(&self.on_send);
        let theme = cx.theme();
        let steer = Button::new("composer-send")
            .custom(
                ButtonCustomVariant::new(cx)
                    .foreground(theme.background)
                    .hover(theme.blue.opacity(0.9))
                    .active(theme.blue.opacity(0.8)),
            )
            .bg(theme.blue)
            .with_size(CHROME)
            .icon(Lucide::CornerDownRight)
            .rounded(ButtonRounded::Large)
            .accessibility_label("Send after this step")
            .tooltip("Send after this step")
            .on_click(move |_, window, cx| on_send(window, cx));
        (extra, steer)
    }

    fn render_queue(queue: &Handler, cx: &App) -> Button {
        let on_queue = Rc::clone(queue);
        let ink = cx.theme().foreground;
        Button::new("composer-queue")
            .custom(
                ButtonCustomVariant::new(cx)
                    .hover(ink.alpha(0.16))
                    .active(ink.alpha(0.2)),
            )
            .bg(ink.alpha(0.12))
            .with_size(CHROME)
            .icon(Lucide::ListEnd)
            .rounded(ButtonRounded::Large)
            .accessibility_label("Send when done")
            .tooltip("Send when done")
            .on_click(move |_, window, cx| on_queue(window, cx))
    }

    fn render_send(&self, cx: &App) -> Button {
        let on_send = Rc::clone(&self.on_send);
        let send_key = cx.global::<Settings>().send_key.label(cx);
        let send_tooltip = format!("Send ({send_key})");
        let refuses = self.mode != ComposerMode::Send || !self.state.read(cx).can_send(cx);
        // Kit fades a disabled button's own color, which turns the
        // primary's peach to brown on the composer: fade a neutral.
        let variant = if refuses {
            ButtonVariant::Custom(ghost_on_secondary(cx).color(cx.theme().foreground))
        } else {
            ButtonVariant::Primary
        };
        Button::new("composer-send")
            .with_variant(variant)
            .with_size(CHROME)
            .icon(IconName::ArrowUp)
            .rounded(ButtonRounded::Large)
            .accessibility_label("Send")
            .tooltip(
                self.mode
                    .send_refusal()
                    .map_or_else(|| send_tooltip.into(), SharedString::from),
            )
            .disabled(refuses)
            .loading(self.mode == ComposerMode::Starting)
            .on_click(move |_, window, cx| on_send(window, cx))
    }

    /// The session settings, and the parts of a returned message that still
    /// apply without a text box.
    pub(crate) fn read_only(
        mut self,
        actions: Div,
        request: crate::input_card::Shape,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let actions = actions.flex_shrink_0().when(self.mode.stops(), |row| {
            row.child(self.render_stop(window, cx))
        });
        if matches!(request, crate::input_card::Shape::Alone) {
            return actions.into_any_element();
        }
        // Clipped as in the footer, so what has no room never lies under Stop.
        let settings = h_flex()
            .flex_1()
            .min_w(LEAST_SETTINGS)
            .overflow_hidden()
            .p(FOCUS_RING)
            .m(-FOCUS_RING)
            .justify_end()
            .gap(space::PART)
            .children(self.usage.take())
            .children(self.settings.as_ref().and_then(|settings| {
                SessionSettings::render_panel_button(settings, FooterFit::Labeled, window, cx)
            }));
        let state = self.state.read(cx);
        let text = state.input.read(cx).value();
        let draft = SharedString::from(with_quotes(
            state.quotes.iter().map(|quote| quote.quoted.text.as_str()),
            &text,
        ));
        let most =
            window.viewport_size().height * self.page_share - touch_size(FOOTER_HEIGHT, window);
        let recovered = v_flex()
            .id("channel-recovery")
            .min_h_0()
            .max_h(most.max(Pixels::ZERO))
            .overflow_y_scroll()
            .gap(space::PART)
            .children(self.render_refusal(Composition::ReadOnly, cx))
            .when(!draft.is_empty(), |bar| {
                bar.child(
                    v_flex()
                        .id("channel-draft")
                        .test_support()
                        .aria_label(draft.clone())
                        .text_sm()
                        .flex_shrink_0()
                        .child(draft.clone()),
                )
            })
            .when_some(self.render_attachments(None, cx), |bar, files| {
                bar.child(
                    div()
                        .text_sm()
                        .child("Add these attachments separately in Discord."),
                )
                .child(files)
            });
        v_flex()
            .min_h_0()
            .child(recovered)
            .child(
                actions
                    .when(!state.quotes.is_empty(), |row| {
                        let composer = self.state.clone();
                        row.child(
                            Button::new("remove-channel-quotes")
                                .ghost()
                                .label("Remove quotes")
                                .on_click(move |_, _, cx| {
                                    composer.update(cx, |state, cx| {
                                        state.quotes.clear();
                                        cx.notify();
                                    });
                                }),
                        )
                    })
                    .when(!draft.is_empty(), |row| {
                        row.child(
                            Clipboard::new("copy-channel-draft")
                                .label("Copy text")
                                .value(draft),
                        )
                    })
                    .child(settings),
            )
            .into_any_element()
    }

    /// The attachments as cards of one height, each with its remove
    /// control.
    fn render_attachments(
        &self,
        remote: Option<&SharedString>,
        cx: &App,
    ) -> Option<AttachmentGroup> {
        let state = self.state.read(cx);
        if state.attachments.is_empty() && state.reads.is_empty() {
            return None;
        }
        let items = state.attachments.iter().map(|item| {
            (
                item.id,
                &item.preview,
                remote.filter(|_| by_path(&item.attachment)),
            )
        });
        let reads = state
            .reads
            .iter()
            .map(|read| (read.id, &read.preview, None));
        let cards = items.chain(reads).map(|(id, preview, target)| {
            let state = self.state.clone();
            // Wrapped so UI tests can find it: Kit's Attachment does not
            // register its ID with them.
            div()
                .id(SharedString::from(format!("composer-attachment-{id}")))
                .test_support()
                .aria_label(preview.label())
                .child(
                    // Large: a 4 rem square, enough to tell screenshots
                    // apart, with file chips as tall.
                    preview
                        .card_with_target(target)
                        .id(("composer-attachment-card", id))
                        .large()
                        .on_remove(move |_, _, cx| {
                            state.update(cx, |state, cx| state.remove(id, cx));
                        }),
                )
        });
        Some(
            AttachmentGroup::new("composer-attachments")
                .with_edge_fade(cx.theme().secondary)
                // With the room each card keeps for its remove control,
                // 0.75 rem between cards, as from the box's edge.
                .gap_1p5()
                .py_0()
                .children(cards),
        )
    }

    /// How many lines the text shows, and how quotes and attachments do. A phone
    /// on its side has no room for them even without a keyboard, so there the box
    /// gets taller for a row of them.
    fn fit(&self, window: &Window, cx: &App) -> (usize, Added) {
        if Room::of(window) != Room::Page {
            return (MAX_ROWS, Added::Whole);
        }
        let state = self.state.read(cx);
        let least = if state.has_cards() {
            LEAST_ADDED
        } else {
            quotes::CHIP
        };
        let [around, line, gap, least] = [AROUND_TEXT, LINE, space::SIBLING, least]
            .map(|size| size.to_pixels(window.rem_size()));
        let rows_in = |room: Pixels| {
            let fits = (LEAST_ROWS..=MAX_ROWS)
                .rev()
                .find(|&rows| rows * line <= room);
            fits.unwrap_or(LEAST_ROWS)
        };
        let most = window.viewport_size().height * self.page_share;
        let room = most - touch_size(FOOTER_HEIGHT, window) - around;
        let added = state.added();
        if added == 0 && !state.has_chips() {
            return (rows_in(room), Added::Whole);
        }
        let gives_way = window_fit::is_low(window) || self.page_share < PAGE_SHARE;
        if gives_way && room < LEAST_ROWS * line + gap + least {
            return (rows_in(room), Added::Hidden(added));
        }
        let scrolls = ((room - gap) / 2.).max(least);
        (rows_in(room - gap - scrolls), Added::Scrolls(scrolls))
    }

    /// The quotes and attachments over the text, each with a gap under it. It
    /// is there with none too, for the box to grow from as the first comes.
    fn render_added(&self, fit: Added, window: &Window, cx: &App) -> impl IntoElement {
        let room = match fit {
            Added::Whole | Added::Scrolls(_) => quotes::ForQuotes::Enough,
            Added::Hidden(_) => quotes::ForQuotes::None,
        };
        let cards = match fit {
            Added::Whole | Added::Scrolls(_) => {
                self.render_attachments(self.state.read(cx).remote.as_ref(), cx)
            }
            Added::Hidden(_) => None,
        };
        let added = v_flex()
            .id("composer-added")
            .test_support()
            .flex_shrink_0()
            .child(self.render_chips(room, window, cx))
            .children(cards.map(|cards| div().pb(space::SIBLING).child(cards)));
        match fit {
            Added::Scrolls(most) => added
                .max_h(most + space::SIBLING.to_pixels(window.rem_size()))
                .overflow_y_scroll()
                // What scrolls cuts off a focus ring at its edge.
                .p(FOCUS_RING)
                .m(-FOCUS_RING),
            Added::Whole | Added::Hidden(_) => added,
        }
    }

    /// Whether the text goes in its controls' row, for which the page must be as
    /// wide as `labeled`: in a strip, and on a short page that an open request
    /// needs the height of.
    fn takes_one_row(&self, labeled: Rems, window: &Window) -> bool {
        let under_request = self.page_share < PAGE_SHARE;
        let is_low =
            window_fit::is_strip(window) || (under_request && window_fit::is_short(window));
        is_low && window.viewport_size().width >= labeled.to_pixels(window.rem_size())
    }

    /// An open request is over the box, which leaves it more of a phone's page.
    pub(crate) fn under_request(mut self) -> Self {
        self.page_share = SHARE_UNDER_REQUEST;
        self
    }

    /// The button that opens the desktop's or browser's file chooser, off while the
    /// session is being created. It counts the quotes and attachments that are hidden.
    fn render_attach(&self, fit: Added, cx: &App) -> Button {
        let state = self.state.clone();
        let refused = state.read(cx).attach_refused.clone();
        let (count, label): (_, SharedString) = match fit {
            Added::Hidden(count) => (
                Some(count.to_string()),
                format!("Attach files… ({count} added)").into(),
            ),
            Added::Whole | Added::Scrolls(_) => (None, "Attach files…".into()),
        };
        Button::new("composer-attach")
            .custom(ghost_on_secondary(cx))
            .with_size(CHROME)
            .icon(Lucide::Paperclip)
            .when_some(count, Button::label)
            .accessibility_label(label.clone())
            .tooltip(refused.clone().unwrap_or(label))
            .disabled(!self.mode.takes_input() || refused.is_some())
            .on_click(move |_, _, cx| {
                state.update(cx, |_, cx| ComposerState::choose_files(cx));
            })
    }

    /// Why the last attachment or send was refused, with a button to
    /// dismiss it, unless it goes by itself.
    fn render_refusal(&self, composition: Composition, cx: &App) -> Option<impl IntoElement> {
        let editable = composition == Composition::Editable;
        let composer = self.state.read(cx);
        let alert = |why: SharedString| Alert::warning("composer-refusal-alert", why).small();
        let warning = composer.delivery.map(|known| known.warning().into());
        let outdated = if editable && warning.is_none() {
            composer.update_warning()
        } else {
            None
        };
        let update = (self.machine.as_ref())
            .filter(|_| outdated.is_some())
            .map(|machine| UpdateRho::new("composer", machine));
        let delivery: Option<SharedString> = warning.or(outdated);
        if let (None, Some(why)) = (&delivery, &self.refused) {
            let why = alert(why.clone());
            return Some(div().id("composer-refusal").test_support().child(why));
        }
        // Closing it leaves a refusal beside a warning up.
        let refusal = match composition {
            Composition::Editable => self.refused.clone().or_else(|| composer.refusal.clone()),
            Composition::ReadOnly => None,
        };
        let why = match (delivery, refusal) {
            (Some(warning), Some(refusal)) => format!("{warning}\n{refusal}").into(),
            (warning, refusal) => warning.or(refusal)?,
        };
        let state = self.state.clone();
        // Wrapped so UI tests can find it, as the session's alerts are.
        Some(
            v_flex()
                .gap(space::PART)
                .id("composer-refusal")
                .test_support()
                .child(alert(why).on_close(move |_, _, cx| {
                    state.update(cx, |state, cx| {
                        if state.delivery.take().is_none()
                            && !std::mem::take(&mut state.unsupported)
                        {
                            state.refusal = None;
                        }
                        cx.notify();
                    });
                }))
                .children(update.map(|update| h_flex().justify_end().child(update))),
        )
    }

    /// Whether attachments' cards are first in the box. Kit's remove control
    /// rides 6px, 0.375 rem at the default rem, above and right of each, in
    /// room the card keeps for it: that room is part of the box's 0.75 rem
    /// padding then.
    fn starts_with_cards(&self, fit: Added, cx: &App) -> bool {
        let state = self.state.read(cx);
        state.has_cards() && !state.has_chips() && !matches!(fit, Added::Hidden(_))
    }

    /// The text box, which shows up to `rows` lines, with what takes its
    /// suggestion, or adds what is selected.
    fn render_text(&self, rows: usize, window: &mut Window, cx: &mut App) -> Div {
        let suggestion = self.shown_suggestion(cx);
        let offer = self.render_offer(window, cx);
        // Its key would be under the offer.
        let key = (suggestion.clone()).filter(|_| !self.state.read(cx).has_offer());
        self.state.update(cx, |state, cx| {
            state.word(suggestion.as_ref(), window, cx);
            state.set_rows(rows, cx);
        });
        let state = self.state.read(cx);
        let origin = Rc::clone(&state.text_origin);
        let fade = state
            .sent
            .and_then(|at| at.sample(cx))
            .filter(|_| state.input.read(cx).value().is_empty());
        div()
            .relative()
            .on_prepaint(move |bounds, _, _| origin.set(bounds.origin))
            .when_some(fade, |field, progress| {
                window.request_animation_frame();
                field.opacity(progress.placeholder())
            })
            .child(self.render_text_box(suggestion.clone(), cx))
            .children(key.map(|text| self.render_take(text, window, cx)))
            .children(offer)
    }

    /// The text box. An open completion menu takes its keys before the box
    /// sees them, and the box passes Backspace on only when it has nothing
    /// to delete.
    fn render_text_box(&self, suggestion: Option<SharedString>, cx: &App) -> impl IntoElement {
        let input = self.state.read(cx).input.clone();
        let off = !self.mode.takes_input();
        let enter = self.state.clone();
        let backspace = self.state.clone();
        let paste_into = self.state.clone();
        let on_send = Rc::clone(&self.on_send);
        div()
            .when_some(self.on_queue.clone(), |text_box, on_queue| {
                text_box
                    .key_context(TAKES_QUEUE)
                    .on_action(move |_: &SendAfterTurn, window, cx| on_queue(window, cx))
            })
            .capture_any_mouse_down(|_, _, cx| secret_over(cx))
            .capture_action(menu_key::<MoveUp>(&self.state, MenuKey::Up))
            .capture_action(menu_key::<MoveDown>(&self.state, MenuKey::Down))
            .capture_action(menu_key::<IndentInline>(&self.state, MenuKey::Tab))
            .capture_action(suggestion::on_tab(&self.state, suggestion))
            .capture_key_up(suggestion::on_key_up(&self.state))
            .capture_action(menu_key::<Escape>(&self.state, MenuKey::Escape))
            .capture_action(move |action: &Enter, window, cx| {
                // A plain Enter goes to the menu first, whichever key sends.
                if !action.shift && !action.secondary {
                    offer_key(&enter, MenuKey::Enter, window, cx);
                }
            })
            .map(|text_box| {
                #[cfg(target_family = "wasm")]
                let text_box = text_box.on_action({
                    let state = self.state.clone();
                    move |pasted: &crate::web::Pasted, _, cx| {
                        if !off {
                            let files = pasted.0.clone();
                            state.update(cx, |state, cx| state.attach_files(files, cx));
                        }
                    }
                });
                text_box
            })
            .on_action(move |_: &Backspace, _, cx| {
                if !backspace.update(cx, ComposerState::remove_last) {
                    cx.propagate();
                }
            })
            // Kit's Enter passes Cmd+Enter and Ctrl+Enter on to here.
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if is_send_chord(&event.keystroke, cx) {
                    on_send(window, cx);
                    cx.stop_propagation();
                }
            })
            .child(
                textarea(&input, OnRestart::Keeps)
                    .appearance(false)
                    .disabled(off)
                    .aria_label("Prompt")
                    .on_paste(move |item, _, cx| {
                        paste_into.update(cx, |state, cx| state.paste(item, cx))
                    }),
            )
    }

    /// The names that complete the one at the cursor, floating above the
    /// box. Kit's completion menu belongs to its code editor, so this one is
    /// built from Kit's list rows on its popover surface.
    fn render_menu(&self, window: &Window, cx: &App) -> Option<impl IntoElement> {
        if !self.mode.takes_input() {
            return None;
        }
        let state = self.state.read(cx);
        let menu = state.menu.as_ref()?;
        let rem = window.rem_size();
        let most = MENU_MOST.to_pixels(rem);
        // A gap over the menu, as under it.
        let most = state.bounds.map_or(most, |bounds| {
            let room = bounds.top() - space::SIBLING.to_pixels(rem) * 2.;
            most.min(room).max(Pixels::ZERO)
        });
        let rows: Vec<Row> = match &menu.choices {
            Choices::Names(completion, matches) => matches
                .iter()
                .map(|command| Row {
                    name: format!("{}{}", completion.kind().sigil(), command.name()),
                    hint: command.input_hint().map(str::to_owned),
                    detail: command.description().to_owned(),
                })
                .collect(),
            Choices::Resources(_, matches) => matches
                .iter()
                .map(|resource| Row {
                    name: resource
                        .title
                        .clone()
                        .unwrap_or_else(|| resource.name.clone()),
                    hint: resource.templated.then(|| "template".to_owned()),
                    detail: resource.uri.clone(),
                })
                .collect(),
            Choices::Values(_, matches) => matches
                .iter()
                .map(|value| Row {
                    name: value.clone(),
                    hint: None,
                    detail: String::new(),
                })
                .collect(),
        };
        let muted = cx.theme().muted_foreground;
        let secondary = || div().min_w_0().truncate().text_color(muted);
        let rows = rows.into_iter().enumerate().map(|(ix, row)| {
            let state = self.state.clone();
            ListItem::new(SharedString::from(menu.choices.id(ix)))
                .selected(ix == menu.selected)
                .accessibility_label(row.name.clone())
                .px_2()
                .text_sm()
                .rounded(cx.theme().radius)
                .on_click(move |_, window, cx| {
                    state.update(cx, |state, cx| {
                        state.complete(ix, window, cx);
                        window.focus(&state.input.focus_handle(cx), cx);
                    });
                })
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_ellipsis_middle()
                                .child(row.name),
                        )
                        .children(
                            row.hint
                                .map(|hint| secondary().max_w(relative(0.5)).child(hint)),
                        )
                        .child(secondary().flex_1().child(row.detail)),
                )
        });
        let label = menu.choices.label();
        // Deferred, so it paints over the transcript rather than pushing it.
        Some(
            deferred(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_full()
                    .mb(space::SIBLING)
                    .child(
                        v_flex()
                            .id("completion-menu")
                            .test_support()
                            .aria_label(label)
                            .occlude()
                            .popover_style(cx)
                            .p_1()
                            .max_h(most)
                            .overflow_y_scroll()
                            .track_scroll(&menu.scroll)
                            .children(rows),
                    ),
            )
            .with_priority(1),
        )
    }
}

/// One row of the completion menu: a name, what to type after it, and a
/// muted line on it.
struct Row {
    name: String,
    hint: Option<String>,
    detail: String,
}

/// Offers the text box's `A` key to the completion menu first, as `key`;
/// the menu keeps it only while open.
fn menu_key<A: Action>(
    state: &Entity<ComposerState>,
    key: MenuKey,
) -> impl Fn(&A, &mut Window, &mut App) + 'static {
    let state = state.clone();
    move |_, window, cx| offer_key(&state, key, window, cx)
}

/// Whether `event` from [`ComposerState::input`] asks to send: a plain
/// Enter, while Enter sends. Cmd+Enter or Ctrl+Enter is [`Composer`]'s.
pub(crate) fn sends(event: &InputEvent, cx: &App) -> bool {
    matches!(
        event,
        InputEvent::PressEnter {
            shift: false,
            secondary: false
        }
    ) && cx.global::<Settings>().send_key == SendKey::Enter
}

/// Whether `keystroke` is Cmd+Enter or Ctrl+Enter, by the computer
/// ([`main_modifier`]), which sends whichever [`SendKey`] is chosen.
fn is_send_chord(keystroke: &Keystroke, cx: &App) -> bool {
    keystroke.key == "enter"
        && main_modifier(keystroke.modifiers, cx)
        && keystroke.modifiers.number_of_modifiers() == 1
}

fn offer_key(state: &Entity<ComposerState>, key: MenuKey, window: &mut Window, cx: &mut App) {
    if state.update(cx, |state, cx| state.menu_key(key, window, cx)) {
        cx.stop_propagation();
    }
}

impl Composer {
    fn reply_draft(&self, window: &Window, cx: &App) -> Option<gpui_kit::Div> {
        self.state.read(cx).reply.as_deref().map(|about| {
            let state = self.state.clone();
            let name = if about.author == rho_ui_core::chat::AboutAuthor::Person {
                "You".into()
            } else {
                state
                    .read(cx)
                    .bot_name
                    .clone()
                    .unwrap_or_else(|| "Bot".into())
            };
            h_flex()
                .gap_2()
                .mb_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(Icon::new(Lucide::Reply).small())
                .child(
                    div()
                        .flex_none()
                        .text_color(cx.theme().foreground)
                        .child(name),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(rho_ui_core::chat::quote_text(&about.text)),
                )
                .child(
                    Button::new("cancel-reply")
                        .ghost()
                        .xsmall()
                        .touch_area(window)
                        .icon(Lucide::X)
                        .accessibility_label("Cancel reply")
                        .on_click(move |_, _, cx| {
                            state.update(cx, |state, cx| {
                                state.reply = None;
                                cx.notify();
                            });
                        }),
                )
        })
    }
}

impl RenderOnce for Composer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let reply = self.reply_draft(window, cx);
        let (fits, fit) = self.fit(window, cx);
        let added = self.render_added(fit, window, cx);
        let refusal = self.render_refusal(Composition::Editable, cx);
        let menu = self.render_menu(window, cx);
        let takes_input = self.mode.takes_input();
        let actions @ (_, _, labeled) = self.footer_actions(window, cx);
        let one_row = self.takes_one_row(labeled, window);
        let drop_into = self.state.clone();
        let room = Room::of(window);
        let top = if self.starts_with_cards(fit, cx) {
            rems(0.375)
        } else if one_row {
            space::PART
        } else if room == Room::Page {
            space::SIBLING
        } else {
            rems(0.75)
        };
        let rows = if one_row { 1 } else { fits };
        let mut text_box = Some(self.render_text(rows, window, cx));
        let inline = text_box.take_if(|_| one_row);
        let state = self.state.clone();
        let footer = self.footer(fit, inline, actions, window, cx);
        let theme = cx.theme();
        let input_box = v_flex()
            .id("composer")
            .test_support()
            .w_full()
            .pt(top)
            .map(|composer| match room {
                Room::Sides => composer.px_2().pb_2(),
                Room::Page => composer.px_2().pb_1(),
            })
            .rounded(theme.radius_2xl())
            .border_1()
            .border_color(
                if takes_input && state.read(cx).focus_handle(cx).is_focused(window) {
                    theme.input
                } else {
                    theme.border
                },
            )
            .bg(theme.secondary)
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.border_color(cx.theme().ring))
            .on_drop(move |paths: &ExternalPaths, _, cx| {
                if takes_input {
                    let files = external(paths);
                    drop_into.update(cx, |composer, cx| composer.attach_files(files, cx));
                }
            })
            .relative()
            .on_prepaint({
                let state = state.downgrade();
                move |bounds, _, cx| {
                    let _ = state.update(cx, |state, cx| state.drew_at(bounds, cx));
                }
            })
            .children(menu)
            .children(reply)
            .child(added)
            .child(over_footer(text_box, footer, room));
        v_flex().w_full().gap_2().children(refusal).child(input_box)
    }
}

impl Composer {
    fn footer(
        self,
        fit: Added,
        inline: Option<Div>,
        (queue, action, labeled): (Option<Button>, Button, Rems),
        window: &Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let attach = self.render_attach(fit, cx).touch_area(window);
        let room = Room::of(window);
        let (settings, status, usage) = (self.settings, self.status, self.usage);
        container_query(move |size, window, cx| {
            let labeled = labeled.to_pixels(window.rem_size());
            let tight = room == Room::Page && queue.is_some() && size.width < FINGER * 7.;
            let usage = usage.filter(|_| !tight);
            let marks = usize::from(status.is_some()) + usize::from(usage.is_some());
            let fit = match &settings {
                _ if inline.is_some() => FooterFit::Icon,
                Some(settings) => FooterFit::for_row(
                    queue.as_ref().map_or(size.width, |_| {
                        size.width - touch_size(FOOTER_HEIGHT, window)
                    }),
                    settings,
                    marks,
                    window,
                    cx,
                ),
                None => FooterFit::Labeled,
            };
            let gap = if inline.is_none() && size.width >= labeled && fit == FooterFit::Labeled {
                space::SIBLING
            } else {
                rems(0.)
            };
            let model = settings.as_ref().and_then(|settings| {
                SessionSettings::render_panel_button(settings, fit, window, cx)
            });
            // Align the paperclip's stroke with Kit's fixed input inset even
            // when the button grows to a touch target or the UI is scaled.
            let icon = rems(1.).to_pixels(window.rem_size());
            let inset = (touch_size(FOOTER_HEIGHT, window) - icon) / 2.;
            let clip = gpui_kit::component::Size::Medium.input_px() - inset - icon / 16.;
            let apart = queue.is_some() && gap == rems(0.);
            h_flex()
                .size_full()
                .gap(gap / 2.)
                .child(attach.ml(clip))
                .child(lead(
                    settings.as_ref().map(|settings| {
                        SessionSettings::render_mode(settings, fit, window, cx).into_any_element()
                    }),
                    inline.as_ref(),
                    size.width,
                ))
                .children(inline.map(|text| text.flex_1().min_w(LEAST_TEXT)))
                .child(
                    // Clipped, so what has no room left never lies under
                    // Stop, past the room a focus ring takes.
                    h_flex()
                        .min_w_0()
                        .overflow_hidden()
                        .p(FOCUS_RING)
                        .m(-FOCUS_RING)
                        .gap(gap)
                        .children(status)
                        .children(usage)
                        .children(model),
                )
                .children(queue)
                .child(
                    action
                        .when(apart, |button| button.ml(space::PART))
                        .when(room == Room::Page, |button| button.mr(-space::PART)),
                )
        })
        .h(touch_size(FOOTER_HEIGHT, window))
    }
}

/// The footer's leading `controls`, which take the room left in its row of
/// `width`, unless the text is `inline` there. Never narrower than they are, up
/// to their share of the row: the trailing ones give way instead.
fn lead<E>(controls: Option<AnyElement>, inline: Option<&E>, width: Pixels) -> impl IntoElement {
    let share = if inline.is_some() { 3. } else { 2. };
    h_flex()
        .when(inline.is_none(), Styled::flex_1)
        .child(h_flex().max_w(width / share).children(controls))
}

/// `text_box` over `footer`: closer on a phone's page, where the footer's
/// buttons pad their own glyphs, but clear of what a finger hits in the box.
fn over_footer(
    text_box: Option<impl IntoElement>,
    footer: impl IntoElement,
    room: Room,
) -> impl IntoElement {
    v_flex()
        .w_full()
        .gap(match room {
            Room::Sides => space::SIBLING,
            Room::Page => space::PART,
        })
        .children(text_box)
        .child(footer)
}

/// The files dropped or pasted as `paths`. A browser tells a page no paths,
/// so there they are the files it was last given.
fn external(paths: &ExternalPaths) -> Vec<Picked> {
    #[cfg(not(target_family = "wasm"))]
    let files = paths.paths().to_vec();
    #[cfg(target_family = "wasm")]
    let files = {
        let _ = paths;
        crate::web::files::take_dropped()
    };
    files
}

/// `text` and `quotes`, each a Markdown block quote of its own, a blank
/// line apart. The quotes go first, unless `text` is a slash command, which
/// rho runs only from the start of a prompt.
fn with_quotes<'a>(quotes: impl IntoIterator<Item = &'a str>, text: &str) -> String {
    let blocks = quotes.into_iter().map(|quote| {
        quote
            .lines()
            .map(|line| {
                if line.is_empty() {
                    ">".to_owned()
                } else {
                    format!("> {line}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    let text = (!text.is_empty()).then(|| text.to_owned());
    let blocks: Vec<String> = if text.as_deref().is_some_and(|text| text.starts_with('/')) {
        text.into_iter().chain(blocks).collect()
    } else {
        blocks.chain(text).collect()
    };
    blocks.join("\n\n")
}

pub(crate) fn paths(prompt: &Prompt) -> impl Iterator<Item = &str> {
    prompt.attachments().iter().filter_map(path_name)
}

fn path_name(attachment: &Attachment) -> Option<&str> {
    match attachment {
        Attachment::File(file) if file.needs_upload() => Some(file.name()),
        _ => None,
    }
}

fn update_required(target: &str, file: &str) -> String {
    format!("Update Rho on {target} or remove {file} to send this message.")
}

/// Whether `attachment` goes as its path here, for the agent to read
/// itself, or uploads where the agent has no such path.
pub(crate) fn by_path(attachment: &Attachment) -> bool {
    path_name(attachment).is_some()
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui_kit::{
        AppContext as _, Context, Entity, Focusable as _, IntoElement, OperatingSystem,
        PlatformInfo, PlatformTarget, Render, TestAppContext, TestDispatcher, Window,
    };

    use super::{with_quotes, Composer, ComposerMode, ComposerState};
    use crate::settings::{SendKey, Settings};
    use crate::store::StateDb;

    /// A composer whose Send counts.
    struct Counted {
        state: Entity<ComposerState>,
        sent: Rc<Cell<usize>>,
    }

    impl Render for Counted {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            let count = Rc::clone(&self.sent);
            let on_send = move |_: &mut Window, _: &mut gpui_kit::App| count.set(count.get() + 1);
            Composer::new(&self.state, ComposerMode::Send, on_send, |_, _| {})
        }
    }

    /// The send key is the computer's, Cmd+Enter on a Mac and Ctrl+Enter
    /// elsewhere, in a page by the browser's computer, whichever Enter is
    /// chosen. The headless UI tests can't choose the computer.
    #[test]
    fn the_send_key_is_the_computers() {
        // Where the app runs, the key that sends, and one that doesn't.
        let computers = [
            (
                OperatingSystem::Mac,
                PlatformTarget::Native,
                "cmd-enter",
                "ctrl-enter",
            ),
            (
                OperatingSystem::Mac,
                PlatformTarget::Web,
                "cmd-enter",
                "ctrl-enter",
            ),
            (
                OperatingSystem::Ios,
                PlatformTarget::Web,
                "cmd-enter",
                "ctrl-enter",
            ),
            (
                OperatingSystem::Linux,
                PlatformTarget::Web,
                "ctrl-enter",
                "cmd-enter",
            ),
        ];
        let cases = computers
            .into_iter()
            .flat_map(|computer| SendKey::CHOICES.map(|send_key| (computer, send_key)));
        for ((os, target, sends, doesnt), send_key) in cases {
            let text_system = crate::ui_tests::text_system();
            let mut cx =
                TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system);
            cx.set_platform_info(PlatformInfo { os, target });
            cx.update(|cx| {
                crate::init(cx, &StateDb::in_memory());
                let mut settings = cx.global::<Settings>().clone();
                settings.send_key = send_key;
                settings.apply(cx);
            });
            let sent = Rc::new(Cell::new(0));
            let (view, cx) = cx.add_window_view(|window, cx| Counted {
                state: cx.new(|cx| ComposerState::new(None, window, cx)),
                sent: Rc::clone(&sent),
            });
            cx.update(|window, cx| {
                let focus = view.read(cx).state.focus_handle(cx);
                window.focus(&focus, cx);
            });
            cx.simulate_keystrokes(doesnt);
            assert_eq!(sent.get(), 0, "{doesnt} on {os:?} {target:?}, {send_key:?}");
            cx.simulate_keystrokes(sends);
            assert_eq!(sent.get(), 1, "{sends} on {os:?} {target:?}, {send_key:?}");
        }
    }

    /// Each quote is a block quote of its own, every line marked, so a
    /// blank line inside one doesn't end it; a slash command stays first.
    #[test]
    fn quotes_go_before_the_text_as_block_quotes() {
        let cases: [(&[&str], &str, &str); 4] = [
            (&[], "just text", "just text"),
            (&["one\n\ntwo"], "why?", "> one\n>\n> two\n\nwhy?"),
            (&["a", "b"], "", "> a\n\n> b"),
            (&["a"], "/review", "/review\n\n> a"),
        ];
        for (quotes, text, sent) in cases {
            assert_eq!(with_quotes(quotes.iter().copied(), text), sent);
        }
    }
}
