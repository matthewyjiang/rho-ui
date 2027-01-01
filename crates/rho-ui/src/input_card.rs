//! The card pinned above a session's composer while a turn waits for a
//! person: permission to run a tool, approval of a plan, questions, or a
//! secret for the session's commands or an MCP server.
//!
//! An approval or a plan approval is a row of buttons, with a text box for
//! what some of them carry: a denial's reason, a plan approval's feedback.
//! It opens with the keyboard on the card itself, where Space and Enter do
//! nothing, so a key meant for the composer never answers; Tab goes to its
//! buttons.
//! Questions are GPUI Kit's questionnaire, one question at a time, beside
//! Decline, under why the agent asks, if it says. A secret is the sign-in
//! screen's masked key box, with Give (Save for an MCP server's) on Enter
//! and Decline on Esc. A value the daemon would refuse, as blank or too
//! short, stays in the box, saying why under it. Otherwise the box empties
//! as the value goes, and stays empty if the daemon refuses it, so the
//! secret never lingers in the card.
//!
//! Between its header and its answers, which stay put, the card's middle
//! (a command to run, why the agent asks, a plan, the question that shows)
//! scrolls once the card reaches the height the session view gives it
//! ([`CARD_MAX_SHARE`]); a control there that takes the keyboard scrolls
//! into view. A questionnaire gives its reason the room the answers leave,
//! with its own scroll area so the choices start in view.
//!
//! What an agent does to another session keeps more of it in place
//! ([`control`]).
//!
//! Where a phone's keyboard leaves no room for both, the card and the message
//! take turns ([`Shape`]).
//!
//! Work the bot asks to start, for someone on Discord, shows its whole task
//! as typed, and can't be let start before the end of it has shown.
//!
//! A request with a timeout shows its countdown to the agent carrying on
//! with its own fallback answer, and what the agent assumes in it. One
//! queued behind an older request shows the fallback without a countdown
//! until the daemon starts its clock. The user's first key or click in the
//! card holds it either way ([`InputCardEvent::Hold`]), so it waits for
//! them.

use std::{collections::BTreeMap, path::Path, time::Duration};

use web_time::SystemTime;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{
    questionnaire::handle_key_down, ScrollBounce, SelectableText, TestSupportExt as _,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    questionnaire::{
        Questionnaire, QuestionnaireActions, QuestionnaireChoice, QuestionnaireChoiceDefinition,
        QuestionnaireChoices, QuestionnaireDescription, QuestionnaireError, QuestionnaireEvent,
        QuestionnaireInput, QuestionnaireInputDefinition, QuestionnaireItem,
        QuestionnaireItemDefinition, QuestionnaireItemStatus, QuestionnaireNext,
        QuestionnairePrevious, QuestionnaireProgress, QuestionnaireSkip, QuestionnaireState,
        QuestionnaireSubmission, QuestionnaireSubmit, QuestionnaireTitle,
    },
    scroll::{ScrollableElement as _, Scrollbar, ScrollbarMode},
    tag::Tag,
    text::{MarkdownExtensions, TextViewState, TextViewStyle},
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, ElementExt as _, Icon, IconName, Sizable as _,
    Size, ThemeStyled as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, fill, linear_color_stop, linear_gradient, relative, rems, AnyElement, App,
    AppContext as _, Autocapitalize, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rems,
    Render, Role, SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled,
    Subscription, Task, TextInputAction, Window,
};
use rho_ui_core::{
    Answer, ChoiceKind, Form, InputChoice, InputId, InputRequest, PermissionMode, Question,
    Questions, SecretRefusal, SecretTarget, Suggestion, Timeout,
};

use crate::{
    composer::Composition,
    design::{problem_line, space, touch_pad, Pill as _, Touch as _, TOOL},
    in_view::InView,
    keys,
    path_links::PathLinks,
    scroll_keys::{ScrollKey, LINES_CONTEXT},
    sign_in,
    typed::{waits_while, Waits},
    window_fit::{self, Room},
    workspaces::tilde,
    StopTurn,
};

mod control;

/// How often the countdown redraws.
const TICK: Duration = Duration::from_secs(1);

/// The share of the session view's height the card takes at most, so the
/// transcript keeps a strip of what led to the request. At 150% in an 800
/// px window the composer takes a fifth of the view: 65% left the
/// transcript 30 px, cutting its last line; 55% keeps the prompt and the
/// line under it there, and at 100% shows five of a question's choices.
pub(crate) const CARD_MAX_SHARE: f32 = 0.55;

/// Between the card's rows: less on a phone's page, where the answers take
/// more of its height.
fn row_gap(window: &Window) -> Rems {
    match Room::of(window) {
        Room::Sides => space::SIBLING,
        Room::Page => space::PART,
    }
}

/// How tall the way back leaves the card's header: a [`TOOL`].
const HEADER_CONTROL: Rems = Rems(1.5);

/// How much of the card shows.
#[derive(Clone, Copy, Default)]
pub(crate) enum Shape {
    #[default]
    Whole,
    /// Its header alone, while the user writes the message.
    Folded,
    /// In the composer's place: its answers may scroll with what it asks
    /// ([`InputCard::answers_scroll`]), and its header names the
    /// permission mode and has the way back to the message.
    Alone,
}

/// Where the folder is drawn, of what an approval lets through there.
#[derive(Clone, Copy, Default)]
enum FolderPlace {
    #[default]
    Above,
    /// Once the page was short, where a long path's lines would push a command
    /// out of view. It stays there as a phone's keyboard comes and goes.
    Below,
}

/// The narrowest a card's text box gets beside its buttons, in rems: 192
/// px at 100%, room for a short reason or a pasted key's first characters.
/// An approval's row wraps the box under its buttons sooner.
const TEXT_BOX_MIN_REMS: f32 = 12.;

/// A questionnaire's text size, in rems: the app's small text. Kit's own
/// sizes are in pixels, so they stay put when the UI scale changes; this
/// one goes to Kit as [`Size::Size`], which sizes the choices' text,
/// padding and indicators from it.
const QUESTION_TEXT_REMS: f32 = 0.875;

/// A choice's padding left of its indicator, as a share of Kit's
/// [`Size::Size`]: its private `QuestionnaireMetrics::choice_padding_x`,
/// to check when Kit changes. The text box starts on the same edge.
const CHOICE_INSET: f32 = 0.75;

/// A choice label's line height, as a share of its text size: the line
/// Kit's private `answer_line_height` centers a choice's indicator on at
/// [`Size::Size`], to check when Kit changes.
const CHOICE_LINE: f32 = 1.5;

/// A choice's padding above and below its label, as a share of Kit's
/// [`Size::Size`]: its private `QuestionnaireMetrics::choice_padding_y`,
/// to check when Kit changes.
const CHOICE_PAD: f32 = 0.625;

/// What the user did with the card.
pub(crate) enum InputCardEvent {
    /// Send `answer` to request `id`. The card takes no other answer until
    /// [`InputCard::answer_failed`].
    Answer(InputId, Answer),
    /// The user started on request `id`, which has a timeout: hold it.
    Hold(InputId),
    /// The user goes back to the message.
    WriteMessage,
}

/// How the card is answered: [`Form`], with what the user fills in.
enum Body {
    Choices {
        choices: Vec<InputChoice>,
        /// The text box, and the choice Enter in it answers with, if any.
        text: Option<(Entity<InputState>, Option<InputChoice>)>,
    },
    Questions {
        state: Entity<QuestionnaireState>,
        split_reason: bool,
        minimized: bool,
        /// The answer that last had the keyboard.
        last_answer: Option<(Control, FocusHandle)>,
        decline: InputChoice,
    },
    Secret {
        /// The variable or header it is given as.
        name: String,
        target: SecretTarget,
        /// The masked box the user types the secret in.
        value: Entity<InputState>,
        decline: InputChoice,
        /// Why the last Enter sent nothing, until the user types.
        refused: Option<SecretRefusal>,
    },
    Unsupported,
}

/// How far apart two clicks may be a double click: Windows' default, the
/// longest of the platforms (GPUI's is 400 ms on Linux).
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// The requests waiting behind the card's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Queue {
    /// How many.
    pub(crate) behind: usize,
    /// The soonest timeout among them whose clock runs: the daemon may
    /// answer one before its card shows. A queued one counts nothing down.
    pub(crate) timeout: Option<Timeout>,
}

impl Queue {
    /// The requests after the first of `inputs`.
    pub(crate) fn of(inputs: &[InputRequest]) -> Self {
        let behind = inputs.get(1..).unwrap_or_default();
        let now = SystemTime::now();
        let timeout = behind
            .iter()
            .filter_map(InputRequest::timeout)
            .filter(|timeout| !timeout.is_queued())
            .min_by_key(|timeout| timeout.remaining(now));
        Self {
            behind: behind.len(),
            timeout: timeout.cloned(),
        }
    }
}

/// The first open [`InputRequest`] and what the user has filled in.
pub(crate) struct InputCard {
    request: InputRequest,
    queue: Queue,
    body: Body,
    /// The request's [`prose`], parsed once.
    prose: Option<Entity<TextViewState>>,
    /// Where its links open: as the session's messages' do.
    links: Entity<PathLinks>,
    /// The folder a command to approve runs in, or that of the session the
    /// request acts on, with home as `~`.
    folder: Option<SharedString>,
    folder_place: FolderPlace,
    /// What the session's Rho calls its machine.
    machine: Option<SharedString>,
    control: control::ControlParts,
    /// The card's middle, which scrolls between its header and its answers.
    middle: InView<Control>,
    /// The last frame's viewport height and whether the explanation scrolled
    /// separately. Either can change the position of the focused answer.
    middle_layout: (Pixels, bool),
    /// Whether the end of the middle has shown: what the bot asks isn't
    /// allowed by someone who saw only how it begins.
    read_whole: bool,
    /// What to call the account that asked for work.
    asker: Option<SharedString>,
    /// Tracked by the card, so its owner can tell the keyboard is in it.
    /// An approval takes the keyboard here.
    focus_handle: FocusHandle,
    /// Tracked by the questionnaire toggle.
    toggle_focus: FocusHandle,
    /// An answer is on its way to the daemon.
    sending: bool,
    /// It took another card's place just now: a click meant for that one,
    /// or the second of a double click, answers nothing here.
    fresh: Option<Task<()>>,
    /// The choice it carries, by id.
    chosen: Option<String>,
    /// Why the daemon couldn't do what the last answer allowed.
    problem: Option<SharedString>,
    /// A hold went out for this request.
    held: bool,
    /// For an answer half typed.
    _waits: Waits,
    shape: Shape,
    composition: Composition,
    /// What the header of [`Shape::Alone`] names.
    mode: Option<PermissionMode>,
    /// The words and color of the notice that hooks are off, where it may be out
    /// of sight.
    pub(crate) hooks_off: Option<(SharedString, Hsla)>,
    _subscriptions: Vec<Subscription>,
    /// Redraws the countdown.
    tick: Option<Task<()>>,
}

impl EventEmitter<InputCardEvent> for InputCard {}

impl InputCard {
    /// The card for `request`, on the machine its Rho calls `machine`, whose
    /// home directory is `home`, in the session with `links`.
    pub(crate) fn new(
        request: InputRequest,
        queue: Queue,
        home: Option<&Path>,
        machine: Option<SharedString>,
        links: Entity<PathLinks>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let (body, subscriptions) = Self::build_body(request.form(), window, cx);
        let mut card = Self {
            folder: folder(&request, home),
            folder_place: FolderPlace::default(),
            prose: prose(&request).map(|text| cx.new(|cx| TextViewState::markdown(text, cx))),
            request,
            queue,
            body,
            links,
            machine,
            control: control::ControlParts::default(),
            middle: InView::default(),
            middle_layout: (Pixels::ZERO, false),
            read_whole: false,
            asker: None,
            focus_handle: cx.focus_handle(),
            toggle_focus: cx.focus_handle(),
            sending: false,
            fresh: None,
            chosen: None,
            problem: None,
            held: false,
            _waits: waits_while(cx, Self::is_typed_in),
            shape: Shape::default(),
            composition: Composition::Editable,
            mode: None,
            hooks_off: None,
            _subscriptions: subscriptions,
            tick: None,
        };
        card.sync_tick(cx);
        card
    }

    fn build_body(
        form: &Form,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> (Body, Vec<Subscription>) {
        let mut subscriptions = Vec::new();
        let body = match form {
            Form::Choices { choices, text } => {
                let text = text.as_ref().map(|text| {
                    let state = cx.new(|cx| own_text(text.hint, window, cx));
                    subscriptions.push(cx.subscribe_in(
                        &state,
                        window,
                        |this: &mut Self, _, event: &InputEvent, _, cx| {
                            if let InputEvent::PressEnter { .. } = event {
                                this.enter_text(cx);
                            }
                        },
                    ));
                    (state, text.enter.clone())
                });
                Body::Choices {
                    choices: choices.clone(),
                    text,
                }
            }
            Form::Questions(questions) => {
                let state = questionnaire(questions, window, cx);
                subscriptions.push(cx.subscribe_in(
                    &state,
                    window,
                    |this: &mut Self, _, event: &QuestionnaireEvent, _, cx| match event {
                        QuestionnaireEvent::Submit(submission) => {
                            this.send(Answer::questions(answers(submission)), cx);
                        }
                        // The next question starts at the top.
                        QuestionnaireEvent::CurrentItemChanged { .. } => {
                            this.remember_answer(None);
                            this.middle.scroll_to_top();
                            cx.notify();
                        }
                        _ => {}
                    },
                ));
                subscriptions.extend(follow_answers(&state, questions, window, cx));
                Body::Questions {
                    state,
                    split_reason: false,
                    minimized: false,
                    last_answer: None,
                    decline: questions.decline.clone(),
                }
            }
            Form::Secret {
                name,
                decline,
                target,
                ..
            } => {
                let value = sign_in::key_box(name.clone(), window, cx);
                subscriptions.push(cx.subscribe_in(
                    &value,
                    window,
                    |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                        InputEvent::PressEnter { .. } => this.save_secret(window, cx),
                        InputEvent::Change => this.clear_refusal(cx),
                        _ => {}
                    },
                ));
                Body::Secret {
                    name: name.clone(),
                    target: *target,
                    value,
                    decline: decline.clone(),
                    refused: None,
                }
            }
            Form::Unsupported => Body::Unsupported,
        };
        (body, subscriptions)
    }

    pub(crate) fn id(&self) -> InputId {
        self.request.id()
    }

    /// Takes the daemon's word on the same request, as once it is held,
    /// and on those behind it.
    pub(crate) fn set_request(
        &mut self,
        request: &InputRequest,
        queue: Queue,
        cx: &mut Context<'_, Self>,
    ) {
        if self.request == *request && self.queue == queue {
            return;
        }
        self.request = request.clone();
        self.queue = queue;
        self.sync_tick(cx);
        cx.notify();
    }

    /// Whether the card asks for a secret. Its box keeps the keyboard while
    /// an answer goes, so a refused one leaves the user typing there again.
    pub(crate) fn asks_secret(&self) -> bool {
        matches!(self.body, Body::Secret { .. })
    }

    /// It takes another card's place, under the pointer that may be
    /// answering that one: its choices wait until a double click is over.
    pub(crate) fn take_place(&mut self, cx: &mut Context<'_, Self>) {
        self.fresh = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DOUBLE_CLICK).await;
            let _ = this.update(cx, |this, cx| {
                this.fresh = None;
                cx.notify();
            });
        }));
    }

    pub(crate) fn request(&self) -> &InputRequest {
        &self.request
    }

    /// Whether it was told what to call the account that asked for work.
    pub(crate) fn has_asker(&self) -> bool {
        self.asker.is_some()
    }

    /// Calls the account that asked for work `name`.
    pub(crate) fn name_asker(&mut self, name: SharedString, cx: &mut Context<'_, Self>) {
        if self.asker.as_ref() != Some(&name) {
            self.asker = Some(name);
            cx.notify();
        }
    }

    /// Whether an answer from this card is on its way to the daemon.
    pub(crate) fn is_sending(&self) -> bool {
        self.sending
    }

    /// The daemon didn't take the answer: the card takes one again, with
    /// what the user filled in still there; but for a secret, which the
    /// box let go as it was sent, so the user types it again. Returns
    /// whether the card says `why`, as it does for what the bot asked.
    pub(crate) fn answer_failed(&mut self, why: &str, cx: &mut Context<'_, Self>) -> bool {
        self.sending = false;
        let says = self.request.from_bot();
        self.problem = says.then(|| why.to_owned().into());
        cx.notify();
        says
    }

    /// Whether the keyboard is in the card.
    pub(crate) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle.contains_focused(window, cx)
    }

    pub(crate) fn shape(&self) -> Shape {
        self.shape
    }

    /// Gives the card its shape and the session's mode, for the view that is
    /// drawing it.
    pub(crate) fn show_as(
        &mut self,
        shape: Shape,
        mode: Option<PermissionMode>,
        composition: Composition,
    ) {
        self.composition = composition;
        self.take_shape(shape);
        self.mode = mode;
        self.hooks_off = None;
    }

    fn take_shape(&mut self, shape: Shape) {
        // The answers move into the middle, which can stay as high as it was.
        if matches!(shape, Shape::Alone) && !matches!(self.shape, Shape::Alone) {
            self.middle_layout = (Pixels::ZERO, false);
        }
        self.shape = shape;
    }

    /// A hold failed, so the next key tries again.
    pub(crate) fn hold_failed(&mut self) {
        self.held = false;
    }

    /// Moves the keyboard into the card: to the current question, or its
    /// choice the agent marked, or a secret's box, or else the card itself,
    /// from which Tab goes to the first answer, and which has it after a tap
    /// in a page ([`keys::raises_keyboard`]).
    pub(crate) fn focus(&mut self, window: &mut Window, cx: &mut App) {
        // What takes the keyboard may not be drawn yet, and only a card that
        // is open draws it.
        if window_fit::is_low_for_request(window) {
            self.take_shape(Shape::Alone);
        }
        if keys::raises_keyboard(window, cx) {
            window.focus(&self.focus_handle, cx);
            return;
        }
        let state = match &self.body {
            Body::Questions {
                state,
                minimized: false,
                ..
            } => state,
            Body::Secret { value, .. } => {
                value.update(cx, |value, cx| value.focus(window, cx));
                return;
            }
            Body::Questions {
                minimized: true, ..
            } => {
                window.focus(&self.toggle_focus, cx);
                return;
            }
            Body::Choices { .. } | Body::Unsupported => {
                window.focus(&self.focus_handle, cx);
                return;
            }
        };
        let current = state.read(cx).current_item().cloned();
        let marked = self.marked_choice(current.as_deref());
        state.update(cx, |state, cx| {
            let focused =
                marked.is_some_and(|(item, value)| state.focus_choice(item, value, window, cx));
            if !focused {
                state.focus_current_item(window, cx);
            }
        });
    }

    /// The choice the agent suggests, without picking it, for question
    /// `item`: its ID and the choice's value.
    fn marked_choice(&self, item: Option<&str>) -> Option<(&str, &str)> {
        let Form::Questions(questions) = self.request.form() else {
            return None;
        };
        let question = questions
            .questions
            .iter()
            .find(|question| Some(question.id.as_str()) == item)?;
        let value = question.marked()?.choices.first()?;
        Some((&question.id, value))
    }

    /// The user started on the request: the first time, hold it if it
    /// times out, queued or not.
    fn start(&mut self, cx: &mut Context<'_, Self>) {
        if !self.held && self.request.timeout().is_some() {
            self.held = true;
            cx.emit(InputCardEvent::Hold(self.request.id()));
        }
    }

    fn send(&mut self, answer: Answer, cx: &mut Context<'_, Self>) {
        if !self.sending {
            self.sending = true;
            cx.emit(InputCardEvent::Answer(self.request.id(), answer));
            cx.notify();
        }
    }

    /// Whether the user typed an answer, or a denial's reason, not sent yet.
    /// A secret isn't counted.
    fn is_typed_in(&self, cx: &App) -> bool {
        let Body::Questions { state, .. } = &self.body else {
            return !self.typed(cx).trim().is_empty();
        };
        let Form::Questions(questions) = self.request.form() else {
            return false;
        };
        questions.questions.iter().any(|question| {
            // Kit's field of one line leaves these out.
            let suggested = (question.picked())
                .and_then(|picked| picked.own.as_deref())
                .map(|own| own.replace(['\n', '\r', '\t'], ""));
            (state.read(cx).input_state(&question.id)).is_some_and(|input| {
                let typed = input.read(cx).value();
                !typed.trim().is_empty() && Some(typed.as_ref()) != suggested.as_deref()
            })
        })
    }

    /// The text the user typed for the choices that carry it.
    fn typed(&self, cx: &App) -> SharedString {
        match &self.body {
            Body::Choices {
                text: Some((text, _)),
                ..
            } => text.read(cx).value(),
            _ => SharedString::default(),
        }
    }

    fn choose(&mut self, choice: &InputChoice, cx: &mut Context<'_, Self>) {
        let answer = choice.answer(&self.typed(cx));
        if !self.sending {
            self.chosen = Some(choice.id().to_owned());
            self.problem = None;
        }
        self.send(answer, cx);
    }

    /// Gives the secret typed in the box, unless an answer is on its way,
    /// or the daemon would refuse it, which the card then says. The box
    /// empties first, so the value lives on only in the answer on its way
    /// to the daemon.
    fn save_secret(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Body::Secret {
            target,
            value,
            refused,
            ..
        } = &mut self.body
        else {
            return;
        };
        if self.sending {
            return;
        }
        let answer = match target.answer(&value.read(cx).value()) {
            Ok(answer) => answer,
            Err(refusal) => {
                *refused = Some(refusal);
                cx.notify();
                return;
            }
        };
        value.update(cx, |value, cx| value.set_value("", window, cx));
        self.send(answer, cx);
    }

    /// The user typed in the secret's box: what they type next may be sent.
    fn clear_refusal(&mut self, cx: &mut Context<'_, Self>) {
        if let Body::Secret { refused, .. } = &mut self.body {
            if refused.take().is_some() {
                cx.notify();
            }
        }
    }

    /// Declines the secret, as Esc in its card does: Esc would otherwise
    /// move the keyboard to the composer, and the rest of a secret typed
    /// there could reach the agent.
    fn decline_secret(&mut self, cx: &mut Context<'_, Self>) {
        if let Body::Secret { decline, .. } = &self.body {
            let decline = decline.clone();
            self.choose(&decline, cx);
        }
    }

    /// Enter in the text box answers with what was typed, as a denial's
    /// reason or a plan's revisions.
    fn enter_text(&mut self, cx: &mut Context<'_, Self>) {
        let Body::Choices {
            text: Some((_, Some(enter))),
            ..
        } = &self.body
        else {
            return;
        };
        let enter = enter.clone();
        if !self.typed(cx).trim().is_empty() {
            self.choose(&enter, cx);
        }
    }

    /// Redraws once a second while this request, or one behind it, counts
    /// down.
    fn sync_tick(&mut self, cx: &mut Context<'_, Self>) {
        let counts = self
            .request
            .timeout()
            .is_some_and(|timeout| !timeout.is_queued());
        if !counts && self.queue.timeout.is_none() {
            self.tick = None;
        } else if self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }));
        }
    }

    fn remember_answer(&mut self, answer: Option<(Control, FocusHandle)>) {
        if let Body::Questions { last_answer, .. } = &mut self.body {
            *last_answer = answer;
        }
    }

    /// Keeps the control with the keyboard in view as the middle loses
    /// height, as when a phone's own keyboard rises over the page, or as the
    /// card opens alone.
    fn middle_resized(
        &mut self,
        layout: (Pixels, bool),
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        let before = std::mem::replace(&mut self.middle_layout, layout);
        let answers_scroll = self.answers_scroll(window);
        let last = match &self.body {
            Body::Questions { last_answer, .. } => last_answer.clone(),
            Body::Choices {
                text: Some((text, _)),
                ..
            }
            | Body::Secret { value: text, .. }
                if answers_scroll =>
            {
                Some((Control::Text, text.focus_handle(cx)))
            }
            Body::Choices { .. } | Body::Secret { .. } | Body::Unsupported => None,
        };
        let shown = last.is_some_and(|(control, focus)| {
            (answers_scroll || layout.0 < before.0 || layout.1 != before.1)
                && focus.is_focused(window)
                && self.middle.reveal(&control)
        });
        if shown {
            cx.notify();
        }
    }

    /// Whether the bot asks for something with more to it than has shown.
    fn has_unread(&self) -> bool {
        self.request.from_bot() && !self.read_whole
    }

    /// The middle was drawn: notes whether its end shows.
    fn note_read(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        let scroll = &self.middle.scroll;
        let below = scroll.max_offset().y + scroll.offset().y;
        if !self.read_whole
            && !scroll.bounds().is_empty()
            && below < rems(0.1).to_pixels(window.rem_size())
        {
            self.read_whole = true;
            cx.notify();
        }
    }

    fn toggle_questions(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        match self.shape {
            Shape::Whole => {}
            Shape::Folded => return self.focus(window, cx),
            Shape::Alone => return cx.emit(InputCardEvent::WriteMessage),
        }
        let Body::Questions {
            minimized,
            last_answer,
            ..
        } = &mut self.body
        else {
            return;
        };
        *minimized = !*minimized;
        if *minimized {
            window.focus(&self.toggle_focus, cx);
        } else if let Some((_, answer)) = last_answer {
            window.focus(answer, cx);
        } else {
            self.focus(window, cx);
        }
        cx.notify();
    }

    /// Whether only the header shows.
    pub(crate) fn minimized(&self) -> bool {
        match (self.shape, &self.body) {
            (Shape::Folded, _) => true,
            (Shape::Whole, Body::Questions { minimized, .. }) => *minimized,
            (Shape::Whole | Shape::Alone, _) => false,
        }
    }

    fn question_toggle(&self, window: &Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let minimized = self.minimized();
        let (icon, label) = match (self.shape, minimized) {
            (Shape::Alone, _) => (Lucide::ChevronDown, "Back to message"),
            (Shape::Folded, _) => (Lucide::ChevronUp, "Restore request"),
            (Shape::Whole, true) => (Lucide::ChevronUp, "Restore questionnaire"),
            (Shape::Whole, false) => (Lucide::ChevronDown, "Minimize questionnaire"),
        };
        let button = Button::new("questions-toggle")
            .ghost()
            .with_size(TOOL)
            .icon(icon)
            .accessibility_label(label)
            .tooltip(label)
            .aria_expanded(!minimized)
            .track_focus(&self.toggle_focus)
            .when(matches!(self.shape, Shape::Alone), |toggle| {
                toggle.touch_area(window)
            })
            .on_click(cx.listener(|this, event, window, cx| {
                if !matches!(event, gpui_kit::ClickEvent::Mouse(_)) {
                    this.toggle_questions(window, cx);
                }
            }));
        // Kit's click waits for release. Holding on press can remove the
        // countdown and move the button out from under the pointer.
        div()
            .flex_shrink_0()
            .capture_any_mouse_down(cx.listener(
                |this, event: &gpui_kit::MouseDownEvent, window, cx| {
                    if event.button == gpui_kit::MouseButton::Left {
                        this.toggle_questions(window, cx);
                    }
                },
            ))
            .child(button)
    }

    /// The permission mode's name, where the composer that has its button is
    /// away.
    fn render_mode(&self, cx: &App) -> Option<impl IntoElement> {
        let mode = (self.mode).filter(|_| matches!(self.shape, Shape::Alone))?;
        Some(
            div()
                .id("input-mode")
                .test_support()
                .flex_shrink_0()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(mode.label()),
        )
    }

    /// The title, or the question alone where the middle shows what it is
    /// about, then icons for who asks and what waits behind it, each named
    /// by its tooltip. Questions are no warning, and their title only
    /// names the subject of the question under it, so both are quiet; of
    /// several, it says which one shows.
    fn render_header(&self, window: &Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let queue = (self.queue.behind > 0).then(|| {
            let more = format!("{} more waiting", self.queue.behind);
            let left = self
                .queue
                .timeout
                .as_ref()
                .and_then(|timeout| timeout.remaining(SystemTime::now()))
                .map(countdown);
            let label = match &left {
                Some(left) => format!("{more}; one continues without you in {left}"),
                None => more,
            };
            hint("input-queue", label, cx)
                .flex_shrink_0()
                .child(Icon::new(Lucide::Layers).xsmall().flex_shrink_0())
                .child(format!("+{}", self.queue.behind))
                .when_some(left, |this, left| {
                    this.text_color(cx.theme().warning)
                        .child(Icon::new(Lucide::Timer).xsmall().flex_shrink_0())
                        .child(left)
                })
                .test_support()
        });
        let muted = cx.theme().muted_foreground;
        let (icon, title, questions) = match &self.body {
            Body::Questions { state, .. } => (
                Icon::new(Lucide::MessageCircleQuestionMark).text_color(muted),
                muted,
                Some(state),
            ),
            Body::Secret { .. } => (
                Icon::new(Lucide::KeyRound).text_color(cx.theme().warning),
                cx.theme().foreground,
                None,
            ),
            Body::Choices { .. } | Body::Unsupported => (
                Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning),
                cx.theme().foreground,
                None,
            ),
        };
        let toggle = (questions.is_some() || !matches!(self.shape, Shape::Whole))
            .then(|| self.question_toggle(window, cx));
        let words = match (self.request.subject(), self.request.control()) {
            (Some(subject), _) => subject.question,
            (None, Some(control)) => control.question(),
            (None, None) => self.request.title(),
        };
        let progress = questions
            .filter(|state| state.read(cx).total() > 1)
            .map(|state| {
                // Kit sizes this in pixels too; see `QUESTION_TEXT_REMS`.
                QuestionnaireProgress::new(state)
                    .flex_shrink_0()
                    .text_xs()
                    .line_height(rems(1.))
            });
        h_flex()
            .id("input-header")
            .test_support()
            .gap(space::SIBLING)
            .child(icon.small().flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(title)
                    .when(self.minimized(), gpui_kit::Styled::truncate)
                    .child(words.to_owned()),
            )
            .children(progress)
            .when(self.request.from_subagent(), |this| {
                this.child(
                    hint("input-subagent", "A subagent asks".into(), cx)
                        .flex_shrink_0()
                        .child(Icon::new(Lucide::Bot).xsmall().flex_shrink_0())
                        .test_support(),
                )
            })
            .children(queue)
            .children(self.hooks_off.clone().map(|(says, tint)| {
                hint("input-hooks-off", says.into(), cx)
                    .role(Role::Alert)
                    .test_support()
                    .child(Icon::new(IconName::TriangleAlert).xsmall().text_color(tint))
            }))
            .children(self.render_mode(cx))
            .map(|header| match self.shape {
                // A finger's size is more than the header's: it lies over its
                // edges and the gap to its words, and leaves what is asked its
                // room.
                Shape::Alone if self.composition == Composition::ReadOnly => header,
                Shape::Alone => header.child(
                    h_flex()
                        .flex_shrink_0()
                        .h(HEADER_CONTROL)
                        .mx(-space::SIBLING)
                        .children(toggle),
                ),
                Shape::Whole | Shape::Folded => header.children(toggle),
            })
    }

    /// The countdown to the agent carrying on with its fallback answer,
    /// then what it assumes in it, if it said. A queued clock shows the
    /// fallback quietly, with no countdown: the daemon gives the whole
    /// timeout once the requests before it close.
    fn render_timeout(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let timeout = (self.request.timeout()).filter(|_| !matches!(self.shape, Shape::Folded))?;
        let fallback = timeout.fallback();
        let (line, label, color) = match timeout.remaining(SystemTime::now()) {
            None => (
                format!("Continuing with {fallback} (queued)"),
                format!("Continuing with {fallback} (queued)"),
                cx.theme().muted_foreground,
            ),
            Some(left) if left.is_zero() => {
                let line = format!("Continuing with {fallback}");
                (line.clone(), line, cx.theme().warning)
            }
            Some(left) => {
                let line = format!("Continuing with {fallback} in {}", countdown(left));
                let label = format!("{line} unless you start on it");
                (line, label, cx.theme().warning)
            }
        };
        // One short line, as rho asks the model for; a longer one is cut,
        // whole in its tooltip, so the questions stay in view.
        let assumption = timeout.assumption().map(|assumption| {
            hint("input-assumption", assumption.to_owned(), cx)
                .child(div().min_w_0().truncate().child(assumption.to_owned()))
                .test_support()
        });
        Some(
            v_flex()
                .gap_0p5()
                .child(
                    hint("input-timeout", label, cx)
                        .text_color(color)
                        .child(Icon::new(Lucide::Timer).xsmall().flex_shrink_0())
                        .child(div().min_w_0().truncate().child(line))
                        .test_support(),
                )
                .children(assumption)
                .into_any_element(),
        )
    }

    fn render_folder(&self, cx: &App) -> Option<impl IntoElement> {
        let folder = self.folder.clone()?;
        Some(
            h_flex()
                .id("approval-folder")
                .aria_label(folder.clone())
                .test_support()
                .min_w_0()
                .gap_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(Icon::new(Lucide::Folder).xsmall().flex_shrink_0())
                .child(div().min_w_0().child(folder)),
        )
    }

    fn place_folder(&mut self, window: &Window) {
        if window_fit::is_short(window) {
            self.folder_place = FolderPlace::Below;
        }
    }

    /// What an approval lets through, such as a command, with the folder it
    /// runs in: whole, as the user must read it to answer.
    fn render_subject(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let subject = self.request.subject()?;
        let text = div()
            .id("approval-subject")
            .test_support()
            .text_sm()
            .font_family(cx.theme().mono_font_family.clone())
            .child(SelectableText::new(
                "approval-subject-text",
                subject.text.clone(),
            ));
        let folder = self.render_folder(cx);
        let parts = v_flex().gap(space::PART);
        let parts = match self.folder_place {
            FolderPlace::Above => parts.children(folder).child(text),
            FolderPlace::Below => parts.child(text).children(folder),
        };
        Some(parts.into_any_element())
    }

    /// The work the bot asks to start: who asked, where it runs and how, a
    /// line each, over the whole task and where its result is told. All of it
    /// is shown as it was written, never as Markdown: people on Discord had
    /// the bot ask.
    fn render_work(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let work = self.request.work()?;
        let fact = |id: &'static str, icon: Lucide, words: &str| {
            hint(id, words.to_owned(), cx)
                .items_start()
                .child(Icon::new(icon).xsmall().flex_shrink_0().mt_0p5())
                .child(div().min_w_0().child(words.to_owned()))
                .test_support()
        };
        let asker = work.asker.as_ref().map(|asker| {
            let id = || asker.id.clone().into();
            let name = self.asker.clone().unwrap_or_else(id);
            format!("{name} in #{}", asker.channel)
        });
        let own = self.machine.as_deref();
        let machine = match work.machine.as_deref() {
            Some(linked) if own.is_some_and(|own| own.eq_ignore_ascii_case(linked)) => {
                Some(format!("{linked} (linked)"))
            }
            linked => linked.or(own).map(ToOwned::to_owned),
        };
        let facts = v_flex()
            .gap(space::PART)
            .children(asker.map(|asker| fact("work-asker", Lucide::User, &asker)))
            .child(fact("work-folder", Lucide::Folder, &work.folder))
            .children(machine.map(|machine| fact("work-machine", Lucide::Server, &machine)))
            .child(fact("work-mode", Lucide::Shield, work.mode));
        let task = div()
            .id("work-task")
            .test_support()
            .text_sm()
            .child(SelectableText::new("work-task-text", work.task.clone()));
        // Whoever says yes should know that others read the result.
        let told = work.asker.as_ref().map(|asker| {
            let words = SharedString::from(format!("How it went is told in #{}.", asker.channel));
            div()
                .id("work-told")
                .test_support()
                .aria_label(words.clone())
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(words)
        });
        Some(
            v_flex()
                .gap(space::SIBLING)
                .child(facts)
                .child(task)
                .children(told)
                .into_any_element(),
        )
    }

    /// Small print under the title: why rho asks for approval, or what gets
    /// a secret. A plan's description is its [`Self::prose`], and the bot's
    /// work is shown in parts ([`Self::render_work`]).
    fn render_description(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        if self.request.form().is_plan() || self.request.work().is_some() {
            return None;
        }
        let description = self.request.description()?.to_owned();
        Some(
            div()
                .id("approval-detail")
                .test_support()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .font_family(cx.theme().mono_font_family.clone())
                .child(description)
                .into_any_element(),
        )
    }

    /// Why the agent asks questions or for a secret, or the plan to
    /// approve, as body text: it carries what the user needs to answer,
    /// sometimes a whole design. A hairline under a reason sets it apart
    /// from the question.
    fn render_prose(&self, window: &Window, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let prose = self.prose.as_ref()?;
        let plan = self.request.form().is_plan();
        // Its headings, bold at the questions' text size, stay under the
        // question they lead to; Kit's would set a `##` larger than it.
        let style = TextViewStyle {
            heading_base_font_size: window.rem_size() * QUESTION_TEXT_REMS,
            ..TextViewStyle::default()
        }
        .heading_font_size(|_, body| body);
        let (id, text_id) = if plan {
            ("approval-plan", "approval-plan-text")
        } else {
            ("question-reason", "question-reason-text")
        };
        let text = div().id(text_id).test_support().text_sm().child(
            crate::decoded::text_view(prose)
                .style(style)
                // As HTML, `Vec<Rule>` would lose its `<Rule>` and a comment
                // would not show, in a plan the user approves.
                .markdown_extensions(MarkdownExtensions::default().raw_html(false))
                .on_link_click(crate::link_menu::on_url_click(&self.links))
                .selectable(true),
        );
        let prose = div().id(id).test_support();
        if self.split_reason() {
            let scroll = self.control.reason_scroll();
            let page = div()
                .id("question-reason-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .pr(Scrollbar::width())
                .child(text.pb_2());
            let bar = Scrollbar::vertical(scroll)
                .viewport_from_layout()
                .mode(ScrollbarMode::Always);
            return Some(
                prose
                    .relative()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(ScrollBounce::new("question-reason-bounce", scroll, page))
                    .child(question_fade(scroll))
                    .child(div().absolute().inset_0().child(bar))
                    .into_any_element(),
            );
        }
        Some(
            prose
                .when(!plan, |this| {
                    this.pb_2().border_b_1().border_color(cx.theme().border)
                })
                .child(text)
                .into_any_element(),
        )
    }

    /// `choices` as buttons. With [`Emphasis::Default`], one is primary: the
    /// one that lets the turn go on once, else the first.
    fn buttons(
        &self,
        choices: &[InputChoice],
        emphasis: Emphasis,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let default_ix = match emphasis {
            Emphasis::Default => choices
                .iter()
                .position(|choice| choice.kind() == ChoiceKind::Accept)
                .or(Some(0)),
            Emphasis::None => None,
        };
        // Starting work takes the daemon seconds, where other answers are
        // taken at once.
        let waits = self.sending && self.request.from_bot();
        let locked = self.sending || self.fresh.is_some();
        let unread = self.has_unread();
        let choices = choices.iter().cloned().enumerate();
        choices
            .map(|(ix, choice)| {
                let kind = choice.kind();
                Button::new(SharedString::from(format!("approval-{}", choice.id())))
                    .with_size(TOOL)
                    .touch_area(window)
                    .label(choice.label().to_owned())
                    .disabled(locked || (unread && kind == ChoiceKind::Accept))
                    .loading(waits && self.chosen.as_deref() == Some(choice.id()))
                    .map(|button| {
                        if Some(ix) == default_ix {
                            button.primary()
                        } else if kind == ChoiceKind::Reject {
                            button.outline()
                        } else {
                            button
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(&choice, cx)))
                    .into_any_element()
            })
            .collect()
    }

    /// The question that shows.
    fn render_questions(
        &self,
        state: &Entity<QuestionnaireState>,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let Form::Questions(questions) = self.request.form() else {
            return None;
        };
        let text = window.rem_size() * QUESTION_TEXT_REMS;
        let items: Vec<_> = questions
            .questions
            .iter()
            .map(|question| render_question(state, question, text, &self.middle, window, cx))
            .collect();
        Some(
            Questionnaire::new(state)
                .with_size(Size::Size(text))
                .text_size(text)
                .line_height(relative(CHOICE_LINE))
                .children(items)
                .into_any_element(),
        )
    }

    /// Decline on the left of the row, and the moves between questions on
    /// its right.
    fn render_question_actions(
        &self,
        state: &Entity<QuestionnaireState>,
        decline: &InputChoice,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let navigation = state.read(cx).navigation_state();
        let keys = state.clone();
        // Outside Kit's questionnaire, which takes the keys inside it: its
        // arrows and confirm work from these buttons too, as they did there.
        let row = div().capture_key_down(move |event, window, cx| {
            handle_key_down(&keys, event, window, cx);
        });
        let actions = QuestionnaireActions::new(state)
            .gap(space::SIBLING)
            .children(self.buttons(std::slice::from_ref(decline), Emphasis::None, window, cx))
            .child(div().flex_1())
            .when(navigation.is_previous_visible(), |this| {
                let previous = QuestionnairePrevious::new(state)
                    .with_size(TOOL)
                    .touch_area(window);
                this.child(action("questions-previous", previous))
            })
            .when(navigation.is_skip_visible(), |this| {
                let skip = QuestionnaireSkip::new(state)
                    .with_size(TOOL)
                    .touch_area(window);
                this.child(action("questions-skip", skip))
            })
            .when(navigation.is_next_visible(), |this| {
                let next = QuestionnaireNext::new(state)
                    .with_size(TOOL)
                    .touch_area(window);
                this.child(action("questions-next", next))
            })
            // Submitting answers everything: it keeps its word.
            .when(navigation.is_submit_visible(), |this| {
                let submit = QuestionnaireSubmit::new(state)
                    .with_size(TOOL)
                    .touch_area(window);
                this.child(action("questions-submit", submit))
            });
        row.child(actions).into_any_element()
    }

    /// Scrolls the card's middle as `key` says; at its end, or with none
    /// shown, a key for a page is the transcript's.
    fn scroll_key(&self, key: ScrollKey, window: &Window, cx: &mut Context<'_, Self>) {
        if !self.minimized() && self.control.scroll(&self.middle, key, window) {
            cx.notify();
        } else if matches!(key, ScrollKey::PageUp | ScrollKey::PageDown) {
            cx.propagate();
        }
    }

    /// The buttons, and the text box that fills their row, so the card is no
    /// taller for it. Over them, why an answer couldn't be carried out and
    /// what shows more of a task that work can't start before.
    fn render_choices(
        &self,
        choices: &[InputChoice],
        text: Option<&Entity<InputState>>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let row = h_flex()
            .flex_wrap()
            .gap_x(space::SIBLING)
            .gap_y(row_gap(window))
            .children(self.buttons(choices, Emphasis::Default, window, cx))
            .when_some(text, |this, text| {
                this.child(self.text_box(Input::new(text).id("input-text"), window))
            });
        let problem = self.problem.clone();
        let problem = problem.map(|why| problem_line("work-problem", why, cx));
        let more = self.has_unread().then(|| {
            Button::new("work-more")
                .ghost()
                .with_size(TOOL)
                .touch_area(window)
                .w_full()
                .icon(Lucide::ChevronDown)
                .label("More below")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.scroll_key(ScrollKey::PageDown, window, cx);
                }))
        });
        let answer = v_flex().gap(space::PART).children(problem).children(more);
        answer.child(row).into_any_element()
    }

    /// The box beside the buttons, noted for the middle to show it.
    fn text_box(&self, input: Input, window: &Window) -> impl IntoElement + use<> {
        let holder = div().id(Control::Text.element_id());
        (self.middle.note(holder, Control::Text))
            .flex_1()
            .min_w(rems(TEXT_BOX_MIN_REMS))
            .child(input.with_size(TOOL).touch_row(window))
    }

    /// What the middle asks, with `questions` last.
    fn render_asked(
        &self,
        questions: Option<AnyElement>,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        if let Some(control) = self.request.control() {
            return self.render_control(control, cx);
        }
        (self.render_prose(window, cx).into_iter())
            .chain(self.render_subject(cx))
            .chain(self.render_work(cx))
            .chain(self.render_description(cx))
            .chain(questions.map(|item| {
                let card = cx.entity().downgrade();
                div()
                    .flex_shrink_0()
                    .child(item)
                    .when(self.prose.is_some(), |this| {
                        this.on_prepaint(move |bounds, window, cx| {
                            let _ = card.update(cx, |_, cx| {
                                cx.defer_in(window, move |this, window, cx| {
                                    this.fit_question(bounds.size.height, window, cx);
                                });
                            });
                        })
                    })
                    .into_any_element()
            }))
            .collect()
    }

    fn inset<E: Styled>(&self, card: E, window: &Window) -> E {
        if self.minimized() || !matches!(self.shape, Shape::Whole) {
            return card.py_1();
        }
        // A question can fill the view. Match the footer's side insets
        // where the card would otherwise run into the title bar.
        let card = if self.has_question_reason() {
            card.mt_4()
        } else {
            card
        };
        match Room::of(window) {
            Room::Sides => card.py_3(),
            Room::Page => card.py_2(),
        }
    }

    fn split_reason(&self) -> bool {
        matches!(
            self.body,
            Body::Questions {
                split_reason: true,
                ..
            }
        )
    }

    fn has_question_reason(&self) -> bool {
        matches!(self.body, Body::Questions { .. }) && self.prose.is_some()
    }

    /// Scroll the reason separately only if the whole question fits below
    /// six lines of Markdown. Otherwise let the card scroll as one page.
    fn fit_question(&mut self, question: Pixels, window: &Window, cx: &mut Context<'_, Self>) {
        let Body::Questions { split_reason, .. } = &mut self.body else {
            return;
        };
        let line = window
            .text_style()
            .line_height
            .to_pixels(rems(QUESTION_TEXT_REMS).into(), window.rem_size())
            .round();
        let reason = line * 6. + space::SIBLING.to_pixels(window.rem_size());
        let fits = !matches!(self.shape, Shape::Alone)
            && self.middle.scroll.bounds().size.height >= question + reason;
        if *split_reason != fits {
            *split_reason = fits;
            self.middle.scroll_to_top();
            self.control.reset_reason();
            cx.notify();
        }
    }

    /// `parts` in the card's middle, which scrolls when the card has less
    /// room than they take, between the header and the answers, which stay
    /// put. It is Kit's `overflow_y_scrollbar` taken apart, as that keeps
    /// its scroll handle to itself, and [`InView::reveal`] needs it. The
    /// scrollbar rides on a wrapper: on the scrolled part, it would scroll
    /// away.
    fn render_middle(
        &self,
        parts: Vec<AnyElement>,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        if parts.is_empty() {
            return None;
        }
        let scroll = &self.middle.scroll;
        let page = v_flex()
            .id("input-card-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .px_3()
            .gap(space::SIBLING)
            .children(parts);
        let (card, before) = (cx.entity().downgrade(), self.middle_layout);
        let split = self.split_reason();
        let unread = self.has_unread();
        Some(
            div()
                .on_prepaint(move |bounds, window, cx| {
                    if unread {
                        let card = card.clone();
                        // Once the task is laid out, too.
                        window.defer(cx, move |window, cx| {
                            let _ = card.update(cx, |this, cx| this.note_read(window, cx));
                        });
                    }
                    let layout = (bounds.size.height, split);
                    if layout != before {
                        // Once the frame is drawn, so where each answer is
                        // now is known.
                        window.defer(cx, move |window, cx| {
                            let _ = card.update(cx, |this, cx| {
                                this.middle_resized(layout, window, cx);
                            });
                        });
                    }
                })
                .id("input-card-body")
                .relative()
                .flex()
                .flex_col()
                .min_h_0()
                .child(ScrollBounce::new("input-card-bounce", scroll, page))
                .when(matches!(self.body, Body::Questions { .. }), |this| {
                    this.child(question_fade(scroll))
                })
                .vertical_scrollbar(scroll)
                .test_support()
                .into_any_element(),
        )
    }
}

/// Fade the last line into the card while more text follows it.
fn question_fade(scroll: &gpui_kit::ScrollHandle) -> impl IntoElement {
    let scroll = scroll.clone();
    // Kit has no scroll-edge fade. Paint from this frame’s offset, not the previous one.
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            if scroll.max_offset().y + scroll.offset().y > Pixels::ZERO {
                let ground = cx.theme().secondary;
                let fade = linear_gradient(
                    180.,
                    linear_color_stop(ground.opacity(0.), 0.),
                    linear_color_stop(ground, 1.),
                );
                window.paint_quad(fill(bounds, fade));
            }
        },
    )
    .absolute()
    .bottom_0()
    .left_0()
    .right_0()
    .h(rems(1.5))
}

/// The folder `request` is about, from `home`.
fn folder(request: &InputRequest, home: Option<&Path>) -> Option<SharedString> {
    let folder = match request.control() {
        Some(control) => &control.folder,
        None => request.subject()?.folder.as_deref()?,
    };
    Some(tilde(folder, home).into())
}

/// The box for the user's own words in place of a choice, which Enter sends.
fn own_text(
    hint: &'static str,
    window: &mut Window,
    cx: &mut Context<'_, InputState>,
) -> InputState {
    InputState::new(window, cx)
        .placeholder(hint)
        .autocorrect(true)
        .autocapitalize(Autocapitalize::Sentences)
        .input_action(TextInputAction::Send)
}

/// The Markdown the user reads to answer `request`: why the agent asks, or
/// the plan to approve.
fn prose(request: &InputRequest) -> Option<&str> {
    match request.form() {
        Form::Questions(questions) => questions.reason.as_deref(),
        Form::Secret { reason, .. } => reason.as_deref(),
        form if form.is_plan() => request.description(),
        Form::Choices { .. } | Form::Unsupported => None,
    }
}

/// A control in the card's middle that takes the keyboard.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Control {
    /// The choice of a question, by question ID and value.
    Choice(SharedString, SharedString),
    /// The box for the user's own answer to a question.
    Other(SharedString),
    /// The box beside the buttons, in the middle where
    /// [`InputCard::answers_scroll`].
    Text,
}

impl Control {
    /// Its element ID, which UI tests find it by. A choice whose value is
    /// `other` has the box's; it is still a control of its own here.
    fn element_id(&self) -> SharedString {
        match self {
            Self::Choice(question, value) => format!("question-{question}-{value}").into(),
            Self::Other(question) => format!("question-{question}-other").into(),
            Self::Text => "input-answer".into(),
        }
    }
}

/// Remembers and shows whichever answer to `questions` takes the keyboard.
fn follow_answers(
    state: &Entity<QuestionnaireState>,
    questions: &Questions,
    window: &mut Window,
    cx: &mut Context<'_, InputCard>,
) -> Vec<Subscription> {
    answer_focus(state, questions, cx)
        .into_iter()
        .map(|(control, focus)| {
            let answer = focus.clone();
            cx.on_focus(&focus, window, move |this, _, cx| {
                this.remember_answer(Some((control.clone(), answer.clone())));
                if this.middle.reveal(&control) {
                    cx.notify();
                }
            })
        })
        .collect()
}

/// Each control that answers `questions`, a choice or a box for the
/// user's own text, with the focus it takes.
fn answer_focus(
    state: &Entity<QuestionnaireState>,
    questions: &Questions,
    cx: &App,
) -> Vec<(Control, FocusHandle)> {
    let state = state.read(cx);
    questions
        .questions
        .iter()
        .flat_map(|question| {
            let id = SharedString::from(question.id.clone());
            let choices = question.choices.iter().filter_map({
                let id = id.clone();
                move |choice| {
                    let focus = state.choice_focus_handle(&question.id, &choice.value)?;
                    let control = Control::Choice(id.clone(), choice.value.clone().into());
                    Some((control, focus.clone()))
                }
            });
            let other = state
                .input_state(&question.id)
                .map(|input| (Control::Other(id), input.read(cx).focus_handle(cx)));
            choices.chain(other)
        })
        .collect()
}

/// One of Kit's questionnaire buttons, named `id` for UI tests: Kit's own
/// ID carries its state's entity ID.
fn action(id: &'static str, button: impl IntoElement) -> impl IntoElement {
    div().id(id).test_support().flex_shrink_0().child(button)
}

/// `question` as Kit draws the one that shows: what it asks, its choices,
/// and a box for the user's own text. `text` is the questionnaire's text
/// size.
fn render_question(
    state: &Entity<QuestionnaireState>,
    question: &Question,
    text: Pixels,
    middle: &InView<Control>,
    window: &Window,
    cx: &App,
) -> QuestionnaireItem {
    let item = SharedString::from(question.id.clone());
    let muted = cx.theme().muted_foreground;
    let suggested = question.marked();
    // Kit's own grows with the text, past what a finger needs.
    let pad = touch_pad(text * CHOICE_LINE, window).map(|pad| pad.max(text * CHOICE_PAD));
    let choices = question.choices.iter().map(|choice| {
        let selected = state
            .read(cx)
            .choice_state(&question.id, &choice.value)
            .is_some_and(|choice| choice.is_selected());
        let label = h_flex()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(choice.label.clone()),
            )
            .when(
                suggested.is_some_and(|it| it.names(&choice.value)),
                |this| {
                    let tag = Tag::secondary().outline().pill(cx.theme());
                    this.child(tag.flex_shrink_0().child("Suggested"))
                },
            );
        let description = choice
            .description
            .clone()
            .map(|description| div().text_color(muted).child(description));
        let control = Control::Choice(item.clone(), choice.value.clone().into());
        let holder = div().id(control.element_id());
        middle.note(holder, control).test_support().w_full().child(
            // Kit's text column is a flex item as wide as its
            // unwrapped text; letting it shrink wraps a long
            // description instead of spilling out of the card.
            QuestionnaireChoice::new(state, item.clone(), choice.value.clone())
                .content_style(StyleRefinement::default().min_w_0())
                .when_some(pad, Styled::py)
                // Kit outlines an empty indicator in the color of an
                // input's border, which the card's background hides.
                .when(!selected, |this| {
                    let outline = StyleRefinement::default().border_color(muted.opacity(0.6));
                    this.indicator_style(outline)
                })
                .child(label)
                .children(description),
        )
    });
    // What it asks and the help under it read as one heading; Kit spaces
    // an item's parts evenly, and pads a title that has no help.
    let heading = v_flex()
        .gap_0p5()
        .pb_1()
        .child(
            QuestionnaireTitle::new(state, item.clone())
                .text_base()
                .mb_0(),
        )
        .child(QuestionnaireDescription::new(state, item.clone()).text_size(text));
    QuestionnaireItem::new(state, item.clone())
        .gap(space::PART)
        .child(heading)
        .child(
            QuestionnaireChoices::new(state, item.clone())
                .gap(space::PART)
                .children(choices),
        )
        // Only where there is a box: an empty wrapper would still take a gap.
        .when(question.takes_text, |this| {
            // Kit's input has no height of its own at `Size::Size`, and a
            // named size drops the choices' inset.
            let input = QuestionnaireInput::new(state, item.clone())
                .with_size(Size::Medium)
                .pl(text * CHOICE_INSET)
                .touch_row(window);
            let control = Control::Other(item.clone());
            let holder = div().id(control.element_id()).test_support();
            this.child(middle.note(holder, control).child(input))
        })
        .child(QuestionnaireError::new(state, item))
}

/// Whether a row of buttons stresses its default answer.
#[derive(Clone, Copy)]
enum Emphasis {
    Default,
    None,
}

impl Render for InputCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.place_folder(window);
        let minimized = self.minimized();
        let (questions, mut actions) = match &self.body {
            _ if minimized => (None, None),
            Body::Unsupported => (None, None),
            Body::Questions { state, decline, .. } => (
                self.render_questions(state, window, cx),
                Some(self.render_question_actions(state, decline, window, cx)),
            ),
            Body::Choices { choices, text } => {
                let text = text.as_ref().map(|(text, _)| text);
                (None, Some(self.render_choices(choices, text, window, cx)))
            }
            Body::Secret {
                name,
                target,
                value,
                decline,
                refused,
                ..
            } => {
                // The daemon stores an MCP server's secret; the session's
                // commands are given theirs for the turn.
                let label = match target {
                    SecretTarget::McpServer => "Save",
                    SecretTarget::Session => "Give",
                };
                let save = Button::new("secret-save")
                    .with_size(TOOL)
                    .touch_area(window)
                    .primary()
                    .label(label)
                    .disabled(self.sending)
                    .on_click(cx.listener(|this, _, window, cx| this.save_secret(window, cx)));
                let decline =
                    self.buttons(std::slice::from_ref(decline), Emphasis::None, window, cx);
                let row = h_flex()
                    .flex_wrap()
                    .gap_x(space::SIBLING)
                    .gap_y(row_gap(window))
                    .child(
                        self.text_box(Input::new(value).id("secret-value").mask_toggle(), window),
                    )
                    .child(save)
                    .children(decline);
                let refusal = refused.map(|refusal| {
                    problem_line("secret-refusal", refusal.message(name).into(), cx)
                });
                let answer = v_flex().gap(space::PART).child(row).children(refusal);
                (None, Some(answer.into_any_element()))
            }
        };
        let mut timeout = self.render_timeout(cx);
        let mut parts = if minimized {
            Vec::new()
        } else {
            self.render_asked(questions, window, cx)
        };
        if self.answers_scroll(window) {
            parts.extend(timeout.take());
            if let Some(answer) = actions.take() {
                parts.push(if self.request.control().is_some() {
                    div().flex_shrink_0().child(answer).into_any_element()
                } else {
                    answer
                });
            }
        }
        // The header, and the answers under the middle with the countdown
        // to the agent going on without them, stay put while the middle
        // scrolls.
        let pinned = |element: AnyElement| div().flex_shrink_0().px_3().child(element);
        v_flex()
            .id("input-card")
            .test_support()
            // Named, so a screen reader reads the whole request, command and
            // all, as the card takes the keyboard.
            .role(Role::Group)
            .aria_label(self.spoken())
            .track_focus(&self.focus_handle)
            // Esc anywhere in a secret's card declines, before the session
            // view takes it to leave the card.
            .when(self.asks_secret(), |this| {
                this.on_action(cx.listener(|this, _: &StopTurn, _, cx| this.decline_secret(cx)))
            })
            .on_action(cx.listener(|this, key, window, cx| this.scroll_key(*key, window, cx)))
            .w_full()
            // Shrinks below its content, which the middle then scrolls.
            .min_h_0()
            .gap(row_gap(window))
            .map(|this| self.inset(this, window))
            .rounded(cx.theme().radius_lg)
            .border_1()
            // The composer's frame, which the card sits on.
            .border_color(cx.theme().input)
            .bg(cx.theme().secondary)
            .when(self.focus_handle.is_focused(window), |this| {
                this.key_context(LINES_CONTEXT).focus_ring_style(window, cx)
            })
            // The first key, paste or click in the card starts on it.
            .capture_key_down(cx.listener(|this, _, _, cx| this.start(cx)))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| this.start(cx)))
            .child(pinned(self.render_header(window, cx).into_any_element()))
            .children(self.render_middle(parts, cx))
            .children(timeout.map(pinned))
            .children(actions.map(pinned))
    }
}

/// A small row of icons and short text that `label` names, in full, as
/// its tooltip and to assistive technology. Finish it with
/// `.test_support()` for UI tests to find it.
fn hint(id: &'static str, label: String, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
    let tooltip = SharedString::from(label);
    h_flex()
        .id(id)
        .aria_label(tooltip.clone())
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .gap_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
}

/// `left` as minutes and seconds, rounded up: `4:59`.
fn countdown(left: Duration) -> String {
    let secs = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// Kit's questionnaire for `questions`. It takes no shortcut keys: it takes
/// the keyboard as it opens, and a digit or letter meant for the composer
/// would answer a question.
fn questionnaire(
    questions: &Questions,
    window: &mut Window,
    cx: &mut App,
) -> Entity<QuestionnaireState> {
    let items: Vec<_> = questions
        .questions
        .iter()
        .map(|question| item(question, window, cx))
        .collect();
    cx.new(|cx| {
        QuestionnaireState::new(items, cx)
            .expect("the core keeps IDs and values unique, and one suggestion per single choice")
    })
}

/// `question` as Kit's questionnaire item. A suggestion to pick is picked:
/// its choices selected, its own text in the text box. A suggestion to mark
/// names its choices "suggested" to assistive technology, as their tag
/// does on screen, and shows its own text as the text box's placeholder.
fn item(question: &Question, window: &mut Window, cx: &mut App) -> QuestionnaireItemDefinition {
    let (picked, marked) = (question.picked(), question.marked());
    let names = |suggestion: Option<&Suggestion>, value: &str| {
        suggestion.is_some_and(|suggestion| suggestion.names(value))
    };
    let choices = question.choices.iter().map(|choice| {
        let label = if names(marked, &choice.value) {
            format!("{} (suggested)", choice.label)
        } else {
            choice.label.clone()
        };
        let definition = QuestionnaireChoiceDefinition::new(choice.value.clone(), label)
            .with_default_selected(names(picked, &choice.value));
        match &choice.description {
            Some(description) => definition.with_description(description.clone()),
            None => definition,
        }
    });
    let mut definition =
        QuestionnaireItemDefinition::new(question.id.clone(), question.prompt.clone())
            .with_required(question.required)
            .with_multiple(question.multiple)
            .with_choices(choices.collect::<Vec<_>>());
    if let Some(help) = &question.help {
        definition = definition.with_description(help.clone());
    }
    if question.takes_text {
        let placeholder = if question.choices.is_empty() {
            "Your answer"
        } else {
            "Or your own answer"
        };
        let picked = picked.and_then(|suggestion| suggestion.own.clone());
        let marked = marked.and_then(|suggestion| suggestion.own.as_deref());
        let state = cx.new(|cx| {
            let state = InputState::new(window, cx)
                .autocorrect(true)
                .autocapitalize(Autocapitalize::Sentences);
            match (picked, marked) {
                (Some(own), _) => state.placeholder(placeholder).default_value(own),
                (None, Some(own)) => state.placeholder(format!("Suggested: {own}")),
                (None, None) => state.placeholder(placeholder),
            }
        });
        definition = definition.with_input(QuestionnaireInputDefinition::new(state, placeholder));
    }
    definition
}

/// A questionnaire's answers as the daemon takes them: each answered
/// question's chosen values, then its own text. A skipped question is left
/// out.
fn answers(submission: &QuestionnaireSubmission) -> BTreeMap<String, Vec<String>> {
    submission
        .items()
        .iter()
        .filter(|item| item.status() == QuestionnaireItemStatus::Answered)
        .map(|item| {
            let answer = item.answer();
            let values = answer
                .choices()
                .iter()
                .map(ToString::to_string)
                .chain(answer.freeform().map(|text| text.trim().to_owned()));
            (item.name().to_string(), values.collect())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_countdown_rounds_up_to_the_second() {
        assert_eq!(countdown(Duration::from_millis(299_001)), "5:00");
        assert_eq!(countdown(Duration::from_secs(299)), "4:59");
        assert_eq!(countdown(Duration::from_millis(400)), "0:01");
    }
}
