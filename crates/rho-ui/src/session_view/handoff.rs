//! Handing the session's reasoning over to another model. A model can't
//! be sent the reasoning blocks another one wrote, so after a switch, or
//! when a saved session opens on such a model, the daemon's
//! provider-context report says what its requests leave out, and a card
//! above the composer offers what rho's TUI does:
//!
//! - Compact on the model that wrote them first: switch back to it, send
//!   `/compact`, and once that turn began, `model_after_compaction` for the
//!   model the session was on. The daemon switches only if the compaction
//!   shortened the conversation, even if rho-ui goes meanwhile, and answers
//!   once the turn ended, which says how it went.
//! - Switch back to that model.
//!
//! Closing the card continues without the blocks; it shows again only for
//! blocks the user hasn't gone without yet. The Context surface's left-out
//! line offers the compaction too ([`SessionView::compact_on_writer`]).

use std::collections::BTreeSet;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Task, Window,
};
use rho_ui_core::{
    Capability, DaemonError, ModelRef, OptionChange, Prompt, ReportError, RunState, SessionOptions,
    SessionProviderContextReport,
};

use super::{Link, Loading, Outgoing, SessionEvent, SessionView};
use crate::design::TOOL;
use crate::design::{ghost_on_secondary, space};

/// The command that compacts the conversation.
const COMPACT: &str = "compact";

/// What the session view keeps of the handoff.
#[derive(Default)]
pub(super) struct Handoff {
    /// The session's model as the view last saw it.
    model: Option<ModelRef>,
    /// The model the latest report was asked for: the session's model
    /// changing asks again.
    checked: Option<ModelRef>,
    /// That read, until it lands.
    read: Option<Task<()>>,
    /// The blocks the user chose to go without, by the daemon's ids.
    seen: BTreeSet<u64>,
    stage: Stage,
}

/// Where the handoff is, as the card shows it.
#[derive(Default)]
enum Stage {
    #[default]
    Quiet,
    /// The session's model can't read the offer's blocks.
    Offered(Offer),
    /// Switching from the card `from` shows, which shows again if the
    /// switch fails.
    Switching { offer: Offer, from: From },
    /// Compacting on the model that wrote the blocks, then switching.
    Compacting {
        offer: Offer,
        step: Step,
        stopped: Stopped,
    },
    /// The compaction shortened the conversation, and the session moved.
    Moved(Offer),
    /// The session stayed on the model that wrote the blocks.
    Kept { offer: Offer, because: Because },
}

/// The card a switch started from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum From {
    Offered,
    Kept(Because),
}

/// How far "compact first" has come.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Switching to the model that wrote the blocks.
    ToWriter,
    /// `/compact` is on its way.
    Prompting,
    /// Its turn runs, and the daemon switches once it ends.
    Running,
    /// The daemon answered, the session `moved` or not; the outcome shows
    /// once the turn's end is in too, which says how it ended.
    Answered { moved: bool },
}

/// Whether the user stopped the compaction.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stopped {
    No,
    Yes,
}

/// Why the session stayed on the model that wrote the blocks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Because {
    /// The compaction ran but removed nothing, so the daemon didn't switch.
    NotShortened,
    /// A step failed; the session's error says which.
    Failed,
}

/// What a report offers: the blocks the session's model can't read, the
/// model that wrote them, and the one the session is on.
#[derive(Clone)]
struct Offer {
    /// The model that wrote the blocks.
    writer: ModelRef,
    /// The model the session is on, and its auth profile.
    target: ModelRef,
    target_auth: String,
    blocks: Vec<u64>,
    /// "reasoning blocks", or "blocks" of several kinds.
    noun: String,
    /// Whether compacting would summarize the conversation, and the session
    /// offers `/compact` ([`SessionView::offer`]).
    can_compact: bool,
}

impl Offer {
    /// What `report` offers the session, now on `options`: nothing unless
    /// some blocks are left out and the session may switch to their writer.
    fn from_report(
        report: &SessionProviderContextReport,
        options: &SessionOptions,
    ) -> Option<Self> {
        let writer = report
            .source
            .as_ref()
            .filter(|_| report.source_selectable)?;
        if report.omitted_blocks == 0 {
            return None;
        }
        let model = options.model();
        let target = model.current();
        // A late answer for a model the session left.
        if (
            report.target.provider.as_str(),
            report.target.model.as_str(),
        ) != (target.provider(), target.model())
        {
            return None;
        }
        let count = report.omitted_blocks;
        let kind = match report.omitted_kinds.as_slice() {
            [kind] => format!("{kind} "),
            _ => String::new(),
        };
        let noun = if count == 1 { "block" } else { "blocks" };
        Some(Self {
            writer: ModelRef::new(writer.provider.clone(), writer.model.clone()),
            target: target.clone(),
            target_auth: model.auth().to_owned(),
            blocks: report.omitted_block_ids.iter().map(|id| id.0).collect(),
            noun: format!("{count} {kind}{noun}"),
            can_compact: report.can_compact,
        })
    }
}

impl SessionView {
    /// Follows the session's model, and asks the daemon what it can't be
    /// sent once the session is open and idle on a model it wasn't asked
    /// for. An offer was for the model the session left.
    pub(super) fn check_handoff(&mut self, cx: &mut Context<'_, Self>) {
        self.settle_handoff();
        let Some(model) = self
            .session
            .options()
            .map(|options| options.model().current().clone())
        else {
            return;
        };
        if self.handoff.model.as_ref() != Some(&model) {
            if self.handoff.model.replace(model.clone()).is_some() {
                cx.emit(SessionEvent::ModelChanged);
            }
            if matches!(self.handoff.stage, Stage::Offered(_)) {
                self.handoff.stage = Stage::Quiet;
            }
        }
        if !self.follows_for_handoff()
            || self.session.state().is_busy()
            || self.handoff.checked.as_ref() == Some(&model)
        {
            return;
        }
        self.handoff.checked = Some(model);
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        self.handoff.read = Some(cx.spawn(async move |this, cx| {
            let report = daemon.session_report(&id).await;
            let _ = this.update(cx, |this, cx| this.handoff_read(report, cx));
        }));
    }

    /// Whether the view writes the session and follows it, caught up, and
    /// the session's runtime reports its context, which rho's own does.
    fn follows_for_handoff(&self) -> bool {
        !self.is_subagent()
            && self.unavailable(Capability::ContextReports).is_none()
            && matches!(self.loading, Loading::Ready)
            && !self.session.is_replaying()
            && self.link == Link::Following
    }

    /// The report [`Self::check_handoff`] asked for.
    fn handoff_read(
        &mut self,
        report: Result<SessionProviderContextReport, ReportError>,
        cx: &mut Context<'_, Self>,
    ) {
        self.handoff.read = None;
        let report = match report {
            Ok(report) => report,
            // Asked again once the session is idle and loaded.
            Err(ReportError::Busy | ReportError::NotLoaded) => {
                self.handoff.checked = None;
                return;
            }
            // An older rho, or a failed read: nothing to offer.
            Err(ReportError::Unserved | ReportError::Daemon(_)) => return,
        };
        let offer = self.offer(&report);
        let handoff = &mut self.handoff;
        match handoff.stage {
            Stage::Quiet | Stage::Offered(_) => {
                handoff.stage = offer
                    .filter(|offer| offer.blocks.iter().any(|id| !handoff.seen.contains(id)))
                    .map_or(Stage::Quiet, Stage::Offered);
            }
            // What a compaction left for the model it moved to, the user
            // chose to go without.
            Stage::Moved(_) | Stage::Kept { .. } => {
                handoff
                    .seen
                    .extend(offer.into_iter().flat_map(|offer| offer.blocks));
            }
            Stage::Switching { .. } | Stage::Compacting { .. } => {}
        }
        cx.notify();
    }

    /// What `report` offers the session now.
    fn offer(&self, report: &SessionProviderContextReport) -> Option<Offer> {
        let mut offer = Offer::from_report(report, self.session.options()?)?;
        offer.can_compact &= self.offers_compact();
        Some(offer)
    }

    /// Whether the session offers `/compact`.
    fn offers_compact(&self) -> bool {
        self.session
            .commands()
            .iter()
            .any(|command| command.name() == COMPACT)
    }

    /// The handoff's outcome is old news once the user sends a prompt.
    pub(super) fn handoff_prompted(&mut self) {
        if matches!(self.handoff.stage, Stage::Moved(_) | Stage::Kept { .. }) {
            self.handoff.stage = Stage::Quiet;
        }
    }

    /// The label of the model to compact on that `report` offers, for the
    /// Context surface's left-out line: `None` when it offers no
    /// compaction, or the view doesn't write the session.
    pub(crate) fn writer_to_compact_on(
        &self,
        report: &SessionProviderContextReport,
    ) -> Option<String> {
        let offer = self.offer(report).filter(|offer| offer.can_compact)?;
        (!self.is_subagent()).then(|| self.model_label(&offer.writer))
    }

    /// Compacts on the model that wrote the blocks `report` says the
    /// session's model can't read, then switches back, as the card's
    /// button does; for the Context surface's left-out line.
    pub(crate) fn compact_on_writer(
        &mut self,
        report: &SessionProviderContextReport,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(offer) = self.offer(report) {
            self.compact_first(offer, window, cx);
        }
    }

    /// Whether compacting first would start now: the view follows the
    /// session, no turn runs or prompt is on its way, and no handoff is
    /// under way.
    pub(crate) fn can_compact_on_writer(&self) -> bool {
        let under_way = matches!(
            self.handoff.stage,
            Stage::Switching { .. } | Stage::Compacting { .. }
        );
        !under_way && self.follows_for_handoff() && !self.is_busy() && self.offers_compact()
    }

    /// Switches to the model that wrote `offer`'s blocks, then sends
    /// `/compact` ([`Self::handoff_began`] goes on once its turn began).
    fn compact_first(&mut self, offer: Offer, window: &mut Window, cx: &mut Context<'_, Self>) {
        let on_target = self
            .session
            .options()
            .is_some_and(|options| options.model().current() == &offer.target);
        if !offer.can_compact || !on_target || !self.can_compact_on_writer() {
            return;
        }
        self.error = None;
        let writer = offer.writer.clone();
        self.handoff.stage = Stage::Compacting {
            offer,
            step: Step::ToWriter,
            stopped: Stopped::No,
        };
        // No prompt goes meanwhile.
        self.outgoing = Some(Outgoing::Sent);
        cx.notify();
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        cx.spawn_in(window, async move |this, cx| {
            let switched = daemon
                .set_option(&id, OptionChange::Model(writer.clone()))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.outgoing = None;
                let stage = std::mem::take(&mut this.handoff.stage);
                match (switched, stage) {
                    (
                        Ok(options),
                        Stage::Compacting {
                            offer,
                            stopped: Stopped::No,
                            ..
                        },
                    ) => {
                        this.session.set_options(options);
                        this.handoff.stage = Stage::Compacting {
                            offer,
                            step: Step::Prompting,
                            stopped: Stopped::No,
                        };
                        this.submit(Prompt::from(format!("/{COMPACT}")), window, cx);
                    }
                    // Stopped before it compacted: it stays on the writer.
                    (Ok(options), _) => this.session.set_options(options),
                    (Err(error), stage) => {
                        if let Stage::Compacting { offer, .. } = stage {
                            this.handoff.stage = Stage::Offered(offer);
                        }
                        this.error = Some(format!(
                            "Couldn't switch to {}: {error}",
                            this.model_label(&writer)
                        ));
                    }
                }
                this.after_change(window, cx);
            });
        })
        .detach();
    }

    /// `prompt`'s turn began. The `/compact` of compacting first has the
    /// daemon switch to the model the session was on once the turn ends
    /// having shortened the conversation; its answer then says how it went.
    pub(super) fn handoff_began(
        &mut self,
        prompt: &Prompt,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Stage::Compacting {
            offer,
            step: step @ Step::Prompting,
            stopped,
        } = &mut self.handoff.stage
        else {
            return;
        };
        if prompt.text() != format!("/{COMPACT}") {
            return;
        }
        if *stopped == Stopped::Yes {
            // Stopped while it went: stop the turn it began.
            self.handoff.stage = Stage::Quiet;
            self.stop(window, cx);
            return;
        }
        *step = Step::Running;
        let (target, auth) = (offer.target.clone(), offer.target_auth.clone());
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        cx.spawn_in(window, async move |this, cx| {
            let after = daemon
                .switch_model_after_compaction(&id, target, &auth)
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.compaction_answered(after);
                this.after_change(window, cx);
            });
        })
        .detach();
    }

    /// The daemon answered the switch after compacting.
    fn compaction_answered(&mut self, after: Result<SessionOptions, DaemonError>) {
        let Stage::Compacting { offer, step, .. } = &mut self.handoff.stage else {
            return;
        };
        match after {
            Ok(options) => {
                *step = Step::Answered {
                    moved: options.model().current() == &offer.target,
                };
                self.session.set_options(options);
            }
            Err(error) => {
                let target = offer.target.clone();
                // rho switches all the same if the compaction shortened the
                // conversation, and says so once the session is followed.
                self.error = Some(format!(
                    "Lost the compaction's outcome: {error}. Rho still moves the session to {} \
                     if it shortened the conversation.",
                    self.model_label(&target)
                ));
                self.handoff.stage = Stage::Quiet;
            }
        }
    }

    /// Shows how compacting first went, once the daemon answered and the
    /// turn's end is in: the session moved, or the turn that kept it on the
    /// writer was stopped, failed, or removed nothing.
    fn settle_handoff(&mut self) {
        let settled = matches!(
            self.handoff.stage,
            Stage::Compacting {
                step: Step::Answered { .. },
                ..
            }
        ) && !self.session.state().is_busy();
        if !settled {
            return;
        }
        let Stage::Compacting {
            offer,
            step: Step::Answered { moved },
            stopped,
        } = std::mem::take(&mut self.handoff.stage)
        else {
            return;
        };
        self.handoff.stage = match (moved, stopped, self.session.state()) {
            (true, _, _) => {
                // Read again: blocks the compaction kept are gone without.
                self.handoff.checked = None;
                Stage::Moved(offer)
            }
            (false, Stopped::Yes, _) | (false, _, RunState::Cancelled) => Stage::Quiet,
            (false, _, RunState::Failed(_)) => Stage::Kept {
                offer,
                because: Because::Failed,
            },
            (false, _, _) => Stage::Kept {
                offer,
                because: Because::NotShortened,
            },
        };
    }

    /// Whether `prompt`, going back to the composer unsent, is the
    /// `/compact` of compacting first, which then leaves the session on the
    /// model that wrote the blocks, and doesn't go back.
    pub(super) fn handoff_unsent(&mut self, prompt: &Prompt) -> bool {
        let ours = matches!(
            self.handoff.stage,
            Stage::Compacting {
                step: Step::Prompting,
                ..
            }
        ) && prompt.text() == format!("/{COMPACT}");
        if !ours {
            return false;
        }
        if let Stage::Compacting {
            offer,
            stopped: Stopped::No,
            ..
        } = std::mem::take(&mut self.handoff.stage)
        {
            self.handoff.stage = Stage::Kept {
                offer,
                because: Because::Failed,
            };
        }
        true
    }

    /// The user stops the turn, or the prompt on its way: compacting first
    /// stops with it, keeping the session on the model that wrote the
    /// blocks.
    pub(super) fn handoff_stopping(&mut self) {
        if let Stage::Compacting { stopped, .. } = &mut self.handoff.stage {
            *stopped = Stopped::Yes;
        }
    }

    /// Switches the session to `to`, from the card `from` shows. Going on to
    /// a model other than the one that wrote `offer`'s blocks leaves them
    /// out, which the user then has chosen.
    fn switch_for_handoff(
        &mut self,
        offer: Offer,
        to: ModelRef,
        from: From,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.is_busy() {
            return;
        }
        self.error = None;
        self.handoff.stage = Stage::Switching { offer, from };
        cx.notify();
        let daemon = self.daemon.clone();
        let id = self.session.id().clone();
        cx.spawn_in(window, async move |this, cx| {
            let switched = daemon
                .set_option(&id, OptionChange::Model(to.clone()))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Stage::Switching { offer, from, .. } = std::mem::take(&mut this.handoff.stage)
                else {
                    return;
                };
                match switched {
                    Ok(options) => {
                        if to != offer.writer {
                            this.handoff.seen.extend(offer.blocks.iter().copied());
                        }
                        this.session.set_options(options);
                    }
                    Err(error) => {
                        this.handoff.stage = match from {
                            From::Offered => Stage::Offered(offer),
                            From::Kept(because) => Stage::Kept { offer, because },
                        };
                        this.error = Some(format!(
                            "Couldn't switch to {}: {error}",
                            this.model_label(&to)
                        ));
                    }
                }
                this.after_change(window, cx);
            });
        })
        .detach();
    }

    /// Closes the card: an offer's blocks go without from now on.
    fn close_handoff(&mut self, cx: &mut Context<'_, Self>) {
        if let Stage::Offered(offer) = &self.handoff.stage {
            self.handoff.seen.extend(offer.blocks.iter().copied());
        }
        self.handoff.stage = Stage::Quiet;
        cx.notify();
    }

    /// `model`'s label among the session's models, else its reference.
    pub(crate) fn model_label(&self, model: &ModelRef) -> String {
        self.session
            .options()
            .and_then(|options| {
                options
                    .model()
                    .available()
                    .iter()
                    .find(|choice| choice.model() == model)
            })
            .map_or_else(|| model.to_string(), |choice| choice.label().to_owned())
    }

    /// The card above the composer, or the outcome's alert, while the
    /// handoff has something to say.
    pub(super) fn render_handoff(&self, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let card = match &self.handoff.stage {
            Stage::Quiet => return None,
            Stage::Offered(offer) => self.offer_card(offer, Switching::No, cx),
            Stage::Switching {
                offer,
                from: From::Offered,
                ..
            } => self.offer_card(offer, Switching::Yes, cx),
            Stage::Switching {
                offer,
                from: From::Kept(because),
                ..
            } => self.kept_card(offer, *because, Switching::Yes, cx),
            Stage::Compacting { offer, stopped, .. } => self.compacting_card(offer, *stopped, cx),
            Stage::Moved(offer) => return Some(self.moved_alert(offer, cx)),
            Stage::Kept { offer, because } => self.kept_card(offer, *because, Switching::No, cx),
        };
        Some(card.render(cx))
    }

    /// What `offer`'s blocks are, and what to do: compact first, or switch
    /// back, which `switching` is under way.
    fn offer_card(&self, offer: &Offer, switching: Switching, cx: &mut Context<'_, Self>) -> Card {
        let switching = switching == Switching::Yes;
        let writer = self.model_label(&offer.writer);
        let target = self.model_label(&offer.target);
        let what = if offer.can_compact {
            format!(
                "{writer} wrote them, so this session's requests leave them out. Compacting \
                 on {writer} first turns the conversation, its reasoning included, into a \
                 summary {target} can read."
            )
        } else {
            format!(
                "{writer} wrote them, so this session's requests leave them out. Switching \
                 back to {writer} keeps them."
            )
        };
        let compact = offer.can_compact.then(|| {
            let offer = offer.clone();
            Button::new("handoff-compact")
                .primary()
                .with_size(TOOL)
                .icon(Lucide::FoldVertical)
                .label(format!("Compact on {writer} first"))
                .disabled(switching || !self.can_compact_on_writer())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.compact_first(offer.clone(), window, cx);
                }))
        });
        let back = {
            let offer = offer.clone();
            Button::new("handoff-switch-back")
                .outline()
                .with_size(TOOL)
                .label("Switch back")
                .disabled(switching)
                .loading(switching)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let writer = offer.writer.clone();
                    this.switch_for_handoff(offer.clone(), writer, From::Offered, window, cx);
                }))
        };
        Card {
            id: "handoff-offer",
            mark: Icon::new(Lucide::TriangleAlert)
                .small()
                .flex_shrink_0()
                .text_color(cx.theme().warning)
                .into_any_element(),
            title: format!("{target} can't read {}", offer.noun),
            what,
            border: cx.theme().warning,
            close: Some(close_button(cx)),
            actions: h_flex()
                .gap(space::SIBLING)
                .children(compact)
                .child(back)
                .into_any_element(),
        }
    }

    /// The compaction under way, with Stop until `stopped`.
    fn compacting_card(&self, offer: &Offer, stopped: Stopped, cx: &mut Context<'_, Self>) -> Card {
        let writer = self.model_label(&offer.writer);
        let target = self.model_label(&offer.target);
        let stop = Button::new("handoff-stop")
            .outline()
            .with_size(TOOL)
            .icon(Lucide::Square)
            .label("Stop")
            .disabled(stopped == Stopped::Yes)
            .on_click(cx.listener(|this, _, window, cx| this.stop(window, cx)));
        Card {
            id: "handoff-compacting",
            mark: Spinner::new().small().into_any_element(),
            title: format!("Compacting on {writer}, then switching to {target}"),
            what: format!(
                "The session moves to {target} once the compaction ends having shortened the \
                 conversation. Stop keeps it on {writer}."
            ),
            border: cx.theme().border,
            close: None,
            actions: h_flex().child(stop).into_any_element(),
        }
    }

    /// The session moved to the model it was on, compacted.
    fn moved_alert(&self, offer: &Offer, cx: &mut Context<'_, Self>) -> AnyElement {
        let writer = self.model_label(&offer.writer);
        let target = self.model_label(&offer.target);
        let said = format!("Compacted on {writer}. The session is on {target}.");
        // Wrapped so UI tests can find it: Kit's Alert does not register
        // its ID with them.
        div()
            .id("handoff-moved")
            .test_support()
            .child(
                Alert::success("handoff-moved-alert", SharedString::from(said))
                    .small()
                    .on_close(cx.listener(|this, _, _, cx| this.close_handoff(cx))),
            )
            .into_any_element()
    }

    /// The session stayed on the model that wrote the blocks, `because`,
    /// with the switch it didn't make, which `switching` is under way.
    fn kept_card(
        &self,
        offer: &Offer,
        because: Because,
        switching: Switching,
        cx: &mut Context<'_, Self>,
    ) -> Card {
        let writer = self.model_label(&offer.writer);
        let target = self.model_label(&offer.target);
        let why = match because {
            Because::NotShortened => "The compaction didn't shorten the conversation",
            Because::Failed => "The compaction didn't finish",
        };
        let anyway = {
            let offer = offer.clone();
            Button::new("handoff-switch-anyway")
                .outline()
                .with_size(TOOL)
                .label(format!("Switch to {target} anyway"))
                .disabled(switching == Switching::Yes)
                .loading(switching == Switching::Yes)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let target = offer.target.clone();
                    let from = From::Kept(because);
                    this.switch_for_handoff(offer.clone(), target, from, window, cx);
                }))
        };
        Card {
            id: "handoff-kept",
            mark: Icon::new(Lucide::Info)
                .small()
                .flex_shrink_0()
                .text_color(cx.theme().warning)
                .into_any_element(),
            title: format!("Kept {writer}"),
            what: format!(
                "{why}, so the session stays on {writer} and its {} still reach the model.",
                offer.noun
            ),
            border: cx.theme().warning,
            close: Some(close_button(cx)),
            actions: h_flex().child(anyway).into_any_element(),
        }
    }
}

/// Whether the card's switch is under way.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Switching {
    No,
    Yes,
}

/// Closes the card, continuing without the blocks.
fn close_button(cx: &mut Context<'_, SessionView>) -> Button {
    Button::new("handoff-close")
        .custom(ghost_on_secondary(cx))
        .xsmall()
        .icon(gpui_kit::component::IconName::Close)
        .accessibility_label("Continue without them")
        .tooltip("Continue without them")
        .on_click(cx.listener(|this, _, _, cx| this.close_handoff(cx)))
}

/// A card above the composer, drawn as the sign-in card is: a title with
/// its mark and maybe a close button, what it means, and its actions.
pub(super) struct Card {
    pub(super) id: &'static str,
    pub(super) mark: AnyElement,
    pub(super) title: String,
    pub(super) what: String,
    pub(super) border: Hsla,
    pub(super) close: Option<Button>,
    pub(super) actions: AnyElement,
}

impl Card {
    pub(super) fn render(self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .id(self.id)
            .test_support()
            .w_full()
            .gap(space::SIBLING)
            .p_3()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(self.border)
            .bg(theme.secondary)
            .child(
                h_flex()
                    .gap(space::SIBLING)
                    .justify_between()
                    .child(
                        h_flex()
                            .gap(space::SIBLING)
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.mark)
                            .child(div().min_w_0().child(SharedString::from(self.title))),
                    )
                    .children(self.close),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(self.what)),
            )
            .child(self.actions)
            .into_any_element()
    }
}

#[cfg(test)]
impl SessionView {
    /// Whether the handoff has read what the session's model can't be
    /// sent, and the read landed, for UI tests.
    pub(crate) fn handoff_settled(&self) -> bool {
        let model = self
            .session
            .options()
            .map(|options| options.model().current());
        self.handoff.read.is_none() && model.is_some() && self.handoff.checked.as_ref() == model
    }

    /// The handoff's stage by name, for UI tests.
    pub(crate) fn handoff_stage(&self) -> &'static str {
        match self.handoff.stage {
            Stage::Quiet => "quiet",
            Stage::Offered(_) => "offered",
            Stage::Switching { .. } => "switching",
            Stage::Compacting { .. } => "compacting",
            Stage::Moved(_) => "moved",
            Stage::Kept { .. } => "kept",
        }
    }
}
