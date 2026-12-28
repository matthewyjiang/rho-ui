//! A panel's view in the desktop app: nsh runs its code on a thread of its
//! own, and draws in an element here.

use std::{cell::RefCell, sync::Arc};

use futures::channel::mpsc::UnboundedSender;
use gpui_kit::{AnyElement, App, AppContext as _, Entity, IntoElement as _, Window};
use nsh_core::access::Capabilities;
use nsh_engine::Chunk;
use nsh_platform_gpui::{App as Program, AppOptions, AppView, Appearance, Bundle};
use rho_ui_core::panel::PanelCode;
use serde_json::Value;

use super::{Heard, Look, CALLS, ENTRY};
use crate::panels::compile;

/// nsh runs what waits for the code, such as the last letter typed, before it
/// ends code that listens for that, and drops it otherwise.
const LAST: &str =
    "import { Application } from \"nsh/desktop\";\nApplication.on(\"quit\", () => {});\n";

/// How a [`Call`](super::Call) is answered.
pub(super) type Reply = Box<dyn FnOnce(Result<Value, String>) + Send>;

/// See [`super::PanelSurface`].
pub(super) struct Script {
    view: Entity<AppView>,
}

impl Script {
    /// Nothing runs yet. What the code says goes to `heard`.
    pub(super) fn new(heard: UnboundedSender<Heard>, window: &mut Window, cx: &mut App) -> Self {
        nsh_platform_gpui::set_ui_sets(vec![compile::controls()]);
        hear_promises();
        let options = AppOptions {
            inline_root: true,
            app_id: "io.github.matthewyjiang.rho-ui".to_owned(),
            ..AppOptions::default()
        };
        let view = cx.new(|cx| AppView::new(options, window, cx));
        let nsh = view.read(cx);
        let host = nsh.host();
        for name in CALLS {
            let heard = heard.clone();
            host.handle(*name, move |mut call| {
                let data = call.take_data();
                let answer = Box::new(move |answer| call.reply(answer));
                if let Some(call) = Heard::call(name, &data, answer) {
                    let _ = heard.unbounded_send(call);
                }
            });
        }
        host.handle("hello", {
            let heard = heard.clone();
            move |_| PANEL.set(Some(heard.clone()))
        });
        nsh.on_app_error(move |error| {
            let _ = heard.unbounded_send(if error.is_fatal() {
                Heard::Ended(error.message.clone())
            } else {
                Heard::Failed(error.message.clone())
            });
        });
        Self { view }
    }

    /// Runs `code`, in place of what ran.
    pub(super) fn run(&self, code: &PanelCode, look: &Look, cx: &mut App) {
        self.wear(look, cx);
        let mut bundle = Bundle::source(format!("{LAST}{ENTRY}"));
        let mut may = Capabilities::default();
        may.host = vec!["*".into()];
        bundle.policy.declared = Some(may);
        let chunk = |(name, code): &(String, String)| Chunk::source(name.clone(), code.clone());
        let mut chunks: Vec<Chunk> = code.rho_ui.iter().map(chunk).collect();
        chunks.push(Chunk::source("view", code.view.clone()));
        bundle.chunks = Arc::new(chunks);
        self.view.read(cx).load(Program::Js(bundle));
    }

    /// Ends the code. What it said by then is in `heard`.
    pub(super) fn stop(self, cx: &App) {
        self.view.read(cx).stop();
    }

    /// Tells the code, once it runs.
    pub(super) fn send(&self, event: &str, data: &Value, cx: &App) {
        self.view
            .read(cx)
            .host()
            .send(event, data.clone())
            .expect("the events' names are short");
    }

    pub(super) fn wear(&self, look: &Look, cx: &mut App) {
        let appearance = if look.dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        self.view.update(cx, |view, cx| {
            view.set_appearance(appearance, cx);
            view.set_ui_scale(look.scale, cx);
        });
    }

    pub(super) fn element(&self) -> AnyElement {
        self.view.clone().into_any_element()
    }
}

thread_local! {
    /// Whose panel's code runs on this thread.
    static PANEL: RefCell<Option<UnboundedSender<Heard>>> = const { RefCell::new(None) };
}

/// Hears what a promise throws and nobody catches, which nsh only logs, on
/// the thread that ran the code.
struct Promises;

/// How that line starts.
const UNHANDLED: &str = "unhandled rejection: ";

impl log::Log for Promises {
    fn enabled(&self, line: &log::Metadata<'_>) -> bool {
        line.target() == "js" && line.level() == log::Level::Error
    }

    fn log(&self, line: &log::Record<'_>) {
        if !self.enabled(line.metadata()) {
            return;
        }
        let text = line.args().to_string();
        if let Some(why) = text.strip_prefix(UNHANDLED) {
            PANEL.with_borrow(|panel| {
                if let Some(panel) = panel {
                    let _ = panel.unbounded_send(Heard::Failed(why.to_owned()));
                }
            });
        }
    }

    fn flush(&self) {}
}

fn hear_promises() {
    // Once it is set, so it stays.
    if log::set_logger(&Promises).is_ok() {
        log::set_max_level(log::LevelFilter::Error);
    }
}
