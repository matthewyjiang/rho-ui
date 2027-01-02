//! Installing the program a runtime's sessions run, Claude Code's adapter,
//! where the daemon offers to ([`rho_ui_core::RuntimeInfo::install`]): the
//! installs on each connection ([`RuntimeInstalls`]), the button that starts
//! one, and the model list's row for it. [`super::install_notice`] offers it
//! beside the messages that the program is missing.
//!
//! An install is the machine's, not one picker's, so every picker on a
//! connection shows the same one, as does the machine's first-run setup
//! ([`crate::onboarding`]), which can start it too. Its end alone doesn't
//! say that sessions can run there: the runtimes are listed again, and the
//! pickers take that list as the install ends. One whose connection drops
//! goes on in the daemon: the next connection starts from what its own list
//! says.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex,
    label::Label,
    list::{ListItem, ListState},
    ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Global,
    InteractiveElement as _, IntoElement, KeyBinding, MouseButton, NoAction, ParentElement as _,
    SharedString, Styled as _, Window,
};
use rho_ui_core::{Connection, Daemon, DaemonError, Runtime};

use super::model_list::{lane, runtime_id, ModelList};
use super::{Availability, Fetched, ListFor};
use crate::design::{space, TOOL};
use crate::previews;

/// The key context of the buttons of the rows that install and sign in.
const CONTEXT: &str = "RuntimeInstall";

/// Leaves Enter on the row's buttons to the button: the list around them
/// would confirm its selected row, and pick a model.
pub(crate) fn bind_keys(cx: &mut App) {
    let secondary = if cx.platform_info().is_mac() {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };
    cx.bind_keys(["enter", secondary].map(|key| KeyBinding::new(key, NoAction, Some(CONTEXT))));
}

/// How an install goes, from its start until a list shows what came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Attempt {
    Running,
    Failed(Failure),
}

impl Attempt {
    /// What the button that installs `name` does after `attempt`, the last
    /// one if any, wherever Rho UI offers it.
    pub(crate) fn says(attempt: Option<&Self>, name: &str) -> String {
        match attempt {
            None => format!("Install {name}"),
            Some(Self::Running) => format!("Installing {name}…"),
            Some(Self::Failed(_)) => format!("Retry installing {name}"),
        }
    }
}

/// Why an install failed, in the daemon's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failure {
    /// Its first line, for people.
    pub(crate) why: SharedString,
    /// The end of what the installer printed, if anything.
    pub(crate) output: Option<SharedString>,
}

impl Failure {
    pub(crate) fn new(message: &str) -> Self {
        let message = message.trim();
        let (why, output) = message.split_once('\n').unwrap_or((message, ""));
        let output = output.trim();
        Self {
            why: why.trim_end().to_owned().into(),
            output: (!output.is_empty()).then(|| output.to_owned().into()),
        }
    }
}

struct Install {
    on: Connection,
    runtime: Runtime,
    attempt: Attempt,
}

/// The installs on every connection. One is gone once it worked, or lost
/// its connection.
#[derive(Default)]
pub(crate) struct RuntimeInstalls(Vec<Install>);

struct Shared(Entity<RuntimeInstalls>);

impl Global for Shared {}

/// An install on `on` started or ended.
pub(crate) struct InstallChanged {
    pub(super) runtime: Runtime,
    pub(crate) on: Connection,
    /// The runtimes as listed after an install that worked.
    pub(crate) listed: Option<Fetched>,
}

impl EventEmitter<InstallChanged> for RuntimeInstalls {}

impl RuntimeInstalls {
    /// The app's.
    pub(crate) fn shared(cx: &mut App) -> Entity<Self> {
        if let Some(Shared(installs)) = cx.try_global() {
            return installs.clone();
        }
        let installs = cx.new(|_| Self::default());
        cx.set_global(Shared(installs.clone()));
        installs
    }

    /// The installs on `daemon`'s connection.
    pub(crate) fn attempts(&self, daemon: &Daemon) -> Vec<(Runtime, Attempt)> {
        self.0
            .iter()
            .filter(|install| install.on.is_of(daemon))
            .map(|install| (install.runtime, install.attempt.clone()))
            .collect()
    }

    /// How installing `runtime`'s program on `daemon`'s connection goes, if
    /// it was tried.
    pub(super) fn attempt(&self, daemon: &Daemon, runtime: Runtime) -> Option<Attempt> {
        self.0
            .iter()
            .find(|install| install.runtime == runtime && install.on.is_of(daemon))
            .map(|install| install.attempt.clone())
    }

    fn attempt_mut(&mut self, daemon: &Daemon, runtime: Runtime) -> Option<&mut Attempt> {
        self.0
            .iter_mut()
            .find(|install| install.runtime == runtime && install.on.is_of(daemon))
            .map(|install| &mut install.attempt)
    }

    /// Has `daemon` install `runtime`'s program, unless it is at it.
    pub(crate) fn start(&mut self, runtime: Runtime, daemon: Daemon, cx: &mut Context<'_, Self>) {
        self.0.retain(|install| !install.on.is_gone());
        match self.attempt_mut(&daemon, runtime) {
            Some(Attempt::Running) => return,
            Some(attempt) => *attempt = Attempt::Running,
            None => self.0.push(Install {
                on: daemon.connection(),
                runtime,
                attempt: Attempt::Running,
            }),
        }
        cx.emit(InstallChanged {
            runtime,
            on: daemon.connection(),
            listed: None,
        });
        cx.spawn(async move |this, cx| {
            let ended = match daemon.install_runtime(runtime).await {
                Ok(()) => match Fetched::read(&daemon, ListFor::Background).await {
                    // Trying again lists them again: the install is there.
                    Fetched::Failed(error) => Err(error),
                    listed @ Fetched::Listed(..) => Ok(listed),
                },
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                this.0
                    .retain(|install| !(install.runtime == runtime && install.on.is_of(&daemon)));
                let listed = match ended {
                    Ok(listed) => Some(listed),
                    // The connection went, not the install.
                    Err(DaemonError::Closed | DaemonError::Stopping(_)) => None,
                    Err(error) => {
                        this.0.push(Install {
                            on: daemon.connection(),
                            runtime,
                            attempt: Attempt::Failed(Failure::new(&error.to_string())),
                        });
                        None
                    }
                };
                cx.emit(InstallChanged {
                    runtime,
                    on: daemon.connection(),
                    listed,
                });
            });
        })
        .detach();
    }
}

/// What a daemon offers to install, and how the last try went, if any.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Offer {
    pub(super) runtime: Runtime,
    /// What a person runs to install it by hand.
    pub(super) command: SharedString,
    pub(super) attempt: Option<Attempt>,
}

impl Offer {
    /// Why the last try failed, until the next.
    pub(super) fn failure(&self) -> Option<&Failure> {
        match &self.attempt {
            Some(Attempt::Failed(failure)) => Some(failure),
            None | Some(Attempt::Running) => None,
        }
    }

    /// The button that starts the install and says how it goes.
    pub(super) fn start_button(
        &self,
        id: SharedString,
        says: SharedString,
        availability: Availability,
        focus: &InstallFocus,
    ) -> Button {
        let (label, icon) = match self.attempt {
            None => ("Install", Lucide::Download),
            Some(Attempt::Running) => ("Installing…", Lucide::Download),
            Some(Attempt::Failed(_)) => ("Retry", Lucide::RotateCw),
        };
        let running = self.attempt == Some(Attempt::Running);
        Button::new(id)
            .outline()
            .with_size(TOOL)
            .icon(icon)
            .label(label)
            .accessibility_label(says)
            .track_focus(&focus.start)
            .loading(running)
            .disabled(running || availability == Availability::Disabled)
    }
}

/// Copies the command that installs a program by hand.
pub(super) fn copy_command(id: SharedString, command: &SharedString) -> Clipboard {
    Clipboard::new(id)
        .with_size(TOOL)
        .label("Copy command")
        .value(command.clone())
}

/// Whether the list shows what a failed install printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Output {
    Shown,
    Hidden,
}

/// The keyboard's places in the install row.
#[derive(Clone)]
pub(super) struct InstallFocus {
    /// All its buttons.
    pub(super) row: FocusHandle,
    /// The one that starts an install, there in every state.
    pub(super) start: FocusHandle,
}

impl InstallFocus {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            row: cx.focus_handle(),
            start: cx.focus_handle(),
        }
    }

    /// Keeps the keyboard, if a button of the row has it, on one the row
    /// still has at `attempt`: only a failure shows more than the first.
    pub(super) fn keep(&self, attempt: Option<&Attempt>, window: &mut Window, cx: &mut App) {
        let failed = matches!(attempt, Some(Attempt::Failed(_)));
        if !failed && self.row.contains_focused(window, cx) {
            self.start.focus(window, cx);
        }
    }
}

/// The row that installs `offer`'s runtime, on the rows' text lane. Enter
/// on the row, which the list confirms, does as its first button does;
/// `focus` keeps the keyboard on that button as the row moves. A click
/// counts on the buttons alone.
pub(super) fn install_item(
    offer: &Offer,
    availability: Availability,
    focus: &InstallFocus,
    output: Output,
    cx: &Context<'_, ListState<ModelList>>,
) -> ListItem {
    let runtime = offer.runtime;
    let id = |part: &str| SharedString::from(format!("{part}-{}", runtime_id(runtime)));
    let name = previews::label(runtime, cx);
    let says = SharedString::from(Attempt::says(offer.attempt.as_ref(), &name));
    let start = offer
        .start_button(id("runtime-install"), says.clone(), availability, focus)
        .on_click(cx.listener(move |list, _, _, cx| list.delegate().install(runtime, cx)));
    let failure = offer.failure();
    let buttons = h_flex()
        .key_context(CONTEXT)
        // Tells whether one of its buttons has the keyboard; a press beside
        // them leaves the keyboard where it is.
        .track_focus(&focus.row)
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .gap(space::PART)
        .child(start)
        .when_some(failure, |row, failure| {
            row.child(copy_command(id("runtime-install-copy"), &offer.command))
                .when(failure.output.is_some(), |row| {
                    row.child(
                        Button::new(id("runtime-install-output"))
                            .ghost()
                            .with_size(TOOL)
                            .label("Details")
                            .aria_expanded(output == Output::Shown)
                            .on_click(cx.listener(|list, _, window, cx| {
                                list.delegate_mut().toggle_install_output(window, cx);
                                cx.notify();
                            })),
                    )
                })
        });
    action_row(id("model-install"), says, buttons, cx)
}

/// The row that signs `runtime`'s agent in, on the rows' text lane, after
/// `why`. Enter on the row does as its button does.
pub(super) fn sign_in_item(
    runtime: Runtime,
    why: &'static str,
    cx: &Context<'_, ListState<ModelList>>,
) -> ListItem {
    let id = |part: &str| SharedString::from(format!("{part}-{}", runtime_id(runtime)));
    let content = h_flex()
        .justify_between()
        .gap(space::SIBLING)
        .child(Label::new(why).text_color(cx.theme().warning).truncate())
        .child(
            h_flex()
                .key_context(CONTEXT)
                .flex_shrink_0()
                .on_any_mouse_down(|_, window, _| window.prevent_default())
                .child(
                    Button::new(id("runtime-sign-in"))
                        .outline()
                        .with_size(TOOL)
                        .label("Sign in…")
                        .accessibility_label(format!("Sign in to {}", runtime.name()))
                        .on_click(cx.listener(move |list, _, window, cx| {
                            list.delegate().sign_in(runtime, window, cx);
                        })),
                ),
        );
    let says = format!("{why}. Sign in to {}", runtime.name());
    action_row(id("model-sign-in"), says.into(), content, cx)
}

/// A row of a runtime's section that `content` acts for, on the rows' text
/// lane. A click beside its buttons does nothing.
fn action_row(
    id: SharedString,
    says: SharedString,
    content: impl IntoElement,
    cx: &App,
) -> ListItem {
    let row = ListItem::new(id)
        .rounded(cx.theme().radius)
        .accessibility_label(says)
        .py_0()
        .child(lane(None, content));
    gpui_kit::InteractiveElement::on_mouse_down(row, MouseButton::Left, |_, _, cx| {
        cx.stop_propagation();
    })
}
