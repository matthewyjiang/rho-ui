//! rho-ui's own settings: light or dark and the theme for each, UI scale,
//! fonts, whether scrolling glides, which sessions send desktop
//! notifications, whether the sidebar warns of a development build, which
//! experimental features it offers, the machines it connects to, and the
//! forge CLIs' programs on each. They live in `settings` in rho-ui's config
//! folder ([`AppDir::Config`]: by default `~/.config/rho-ui`), one
//! `key = value` per line. In a browser they are that file on the server's
//! machine, as `rho-ui serve` shares it. The look applies to GPUI Kit's
//! theme; the app follows the machines.

use std::collections::HashSet;
use std::fmt::Display;
use std::future::Future;
#[cfg(not(target_family = "wasm"))]
use std::io;
#[cfg(not(target_family = "wasm"))]
use std::path::PathBuf;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{px, App, Global, PlatformTarget, SharedString, WindowAppearance};
#[cfg(not(target_family = "wasm"))]
use rho_ui_core::platform::{self, AppDir};
#[cfg(not(target_family = "wasm"))]
use rho_ui_core::server::settings::{with_changes, without_late_trust};
use rho_ui_core::server::wire::SettingsFile;
#[cfg(target_family = "wasm")]
use rho_ui_core::server::{wire::StateWrite, StateWriter, NO_SERVER};
use rho_ui_core::{BridgeAddress, Daemon, HookTrust, LocalNetwork};

use crate::{
    attention::Call,
    experimental::{Feature, FEATURES},
    keys::mac_keys,
    machine_icon::MachineIcon,
    machines::{MachineId, Reach, RemoteMachine, LOCAL},
    themes,
};

/// Why nothing is saved without a config folder.
#[cfg(not(target_family = "wasm"))]
pub(crate) const NO_FOLDER: &str = "found no config folder (set HOME)";

/// The UI font when none is set: the system's own on macOS and Windows.
/// Linux has no one system font, and a browser has only the fonts the page
/// loads (`web.rs`), Noto Sans among them.
pub(crate) const DEFAULT_UI_FONT: &str = if cfg!(target_os = "macos") {
    SYSTEM_FONT
} else if cfg!(target_os = "windows") {
    "Segoe UI"
} else {
    "Noto Sans"
};
/// The code font when none is set. A browser has it too: the page loads
/// it (`web.rs`).
pub(crate) const DEFAULT_CODE_FONT: &str = "JetBrainsMono Nerd Font";

/// GPUI's name for the platform's own UI font.
pub(crate) const SYSTEM_FONT: &str = ".SystemUIFont";

/// GPUI Kit's base sizes, which the scale multiplies. The UI size is also
/// the rem, so every rem-based length follows it.
const BASE_UI_SIZE: f32 = 16.;
const BASE_CODE_SIZE: f32 = 13.;

/// How large text and controls are, in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UiScale(u16);

impl UiScale {
    /// The scales on offer.
    pub(crate) const CHOICES: [UiScale; 7] = [
        UiScale(80),
        UiScale(90),
        UiScale(100),
        UiScale(110),
        UiScale(125),
        UiScale(150),
        UiScale(175),
    ];

    /// One of [`Self::CHOICES`], if `percent` is.
    pub(crate) fn from_percent(percent: u16) -> Option<Self> {
        Self::CHOICES.into_iter().find(|scale| scale.0 == percent)
    }

    pub(crate) fn percent(self) -> u16 {
        self.0
    }

    fn factor(self) -> f32 {
        f32::from(self.0) / 100.
    }
}

impl Default for UiScale {
    fn default() -> Self {
        UiScale(100)
    }
}

/// Whether rho-ui shows its light or dark theme.
///
/// Dark by default, not [`Appearance::System`]: on Linux the app starts
/// before the desktop portal says light or dark, so a dark desktop would
/// see a light first frame, and with no portal (bare sway or i3) stay
/// light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Appearance {
    /// The one the desktop asks for, changing when it does.
    System,
    Light,
    #[default]
    Dark,
}

impl Appearance {
    pub(crate) const CHOICES: [Appearance; 3] =
        [Appearance::Dark, Appearance::Light, Appearance::System];

    /// What the settings file calls it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Appearance::System => "system",
            Appearance::Light => "light",
            Appearance::Dark => "dark",
        }
    }

    /// What settings call it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Appearance::System => "System",
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::CHOICES
            .into_iter()
            .find(|choice| choice.name() == name)
    }

    /// The appearance after choosing a theme for `mode`: a fixed one
    /// switches to that mode, so the choice shows; System stays, and shows
    /// it when the desktop asks for that mode.
    pub(crate) fn after_choosing(self, mode: ThemeMode) -> Self {
        match self {
            Appearance::System => Appearance::System,
            Appearance::Light | Appearance::Dark => mode.into(),
        }
    }

    /// The theme mode to show while the desktop asks for `system`.
    pub(crate) fn mode(self, system: WindowAppearance) -> ThemeMode {
        self.fixed().unwrap_or_else(|| system.into())
    }

    /// The mode it holds to, unless it follows the desktop.
    pub(crate) fn fixed(self) -> Option<ThemeMode> {
        match self {
            Appearance::System => None,
            Appearance::Light => Some(ThemeMode::Light),
            Appearance::Dark => Some(ThemeMode::Dark),
        }
    }
}

impl From<ThemeMode> for Appearance {
    fn from(mode: ThemeMode) -> Self {
        if mode.is_dark() {
            Appearance::Dark
        } else {
            Appearance::Light
        }
    }
}

/// Whether a wheel notch glides and a touchpad swipe carries on
/// ([`crate::kinetic`]).
///
/// A setting of its own because the desktop's switch says more than this:
/// on Windows it is "Animation effects", which people turn off for speed,
/// and which then stops scrolling from gliding in rho-ui too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SmoothScroll {
    /// On, unless the desktop asks for reduced motion.
    #[default]
    System,
    On,
    Off,
}

impl SmoothScroll {
    pub(crate) const CHOICES: [SmoothScroll; 3] =
        [SmoothScroll::System, SmoothScroll::On, SmoothScroll::Off];

    /// What the settings file calls it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            SmoothScroll::System => "system",
            SmoothScroll::On => "on",
            SmoothScroll::Off => "off",
        }
    }

    /// What settings call it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            SmoothScroll::System => "System",
            SmoothScroll::On => "On",
            SmoothScroll::Off => "Off",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::CHOICES
            .into_iter()
            .find(|choice| choice.name() == name)
    }

    /// Whether there is anything to choose: a page scrolls as its browser
    /// and system do, whatever the desktop app on the server's machine,
    /// which shares the setting, chose.
    pub(crate) fn applies(cx: &App) -> bool {
        cx.platform_info().target != PlatformTarget::Web
    }

    /// Whether scrolling glides now.
    pub(crate) fn glides(self, cx: &App) -> bool {
        if !Self::applies(cx) {
            return false;
        }
        match self {
            SmoothScroll::System => !cx.reduce_motion(),
            SmoothScroll::On => true,
            SmoothScroll::Off => false,
        }
    }
}

/// Which Enter sends the composer's message ([`crate::composer`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SendKey {
    /// Enter sends, and Shift+Enter or Alt+Enter starts a line.
    #[default]
    Enter,
    /// Cmd+Enter or Ctrl+Enter, by the computer ([`mac_keys`]), sends, and
    /// Enter starts a line.
    ModEnter,
}

impl SendKey {
    pub(crate) const CHOICES: [SendKey; 2] = [SendKey::Enter, SendKey::ModEnter];

    /// What the settings file calls it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            SendKey::Enter => "enter",
            SendKey::ModEnter => "mod_enter",
        }
    }

    /// Its keys, as the computer the keyboard is on names them.
    pub(crate) fn label(self, cx: &App) -> &'static str {
        match self {
            SendKey::Enter => "Enter",
            SendKey::ModEnter if mac_keys(cx) => "⌘Enter",
            SendKey::ModEnter => "Ctrl+Enter",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::CHOICES
            .into_iter()
            .find(|choice| choice.name() == name)
    }
}

/// Which sessions send a desktop notification while rho-ui is in the
/// background ([`crate::attention`]). The window's title counts them all
/// whatever this says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Notifications {
    /// A session that needs the user, and one whose turn ended.
    #[default]
    All,
    /// Only a session that needs the user.
    NeedsYou,
    Off,
}

impl Notifications {
    pub(crate) const CHOICES: [Notifications; 3] = [
        Notifications::All,
        Notifications::NeedsYou,
        Notifications::Off,
    ];

    /// What the settings file calls it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Notifications::All => "all",
            Notifications::NeedsYou => "needs_you",
            Notifications::Off => "off",
        }
    }

    /// What settings call it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Notifications::All => "Needs you and Done",
            Notifications::NeedsYou => "Needs you only",
            Notifications::Off => "Off",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::CHOICES
            .into_iter()
            .find(|choice| choice.name() == name)
    }

    /// Whether a session that starts to want `call` sends one.
    pub(crate) fn sends(self, call: Call) -> bool {
        match self {
            Notifications::All => true,
            Notifications::NeedsYou => call == Call::NeedsYou,
            Notifications::Off => false,
        }
    }
}

/// When the transcript reveals a reply or thought.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Streaming {
    #[default]
    Live,
    Paragraph,
    Off,
}

impl Streaming {
    pub(crate) const CHOICES: [Self; 3] = [Self::Live, Self::Paragraph, Self::Off];

    fn name(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Paragraph => "paragraph",
            Self::Off => "off",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Paragraph => "Paragraph",
            Self::Off => "Off",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Settings {
    pub(crate) streaming: Streaming,
    temporary_streaming: Option<Streaming>,
    pub(crate) appearance: Appearance,
    /// The names of the themes for light and for dark; see
    /// [`crate::themes::Themes::pick`].
    pub(crate) light_theme: SharedString,
    pub(crate) dark_theme: SharedString,
    pub(crate) ui_scale: UiScale,
    pub(crate) smooth_scroll: SmoothScroll,
    /// Whether the transcript has its rail of turns
    /// ([`crate::transcript::RailSource`]).
    pub(crate) turn_ticks: bool,
    pub(crate) send_key: SendKey,
    pub(crate) notifications: Notifications,
    pub(crate) ui_font: SharedString,
    pub(crate) code_font: SharedString,
    /// Whether the sidebar warns where Rho or rho-ui is a development build
    /// ([`crate::machines::Fit::Unordered`]).
    pub(crate) warn_other_builds: bool,
    /// The keys of the [`FEATURES`] switched on; see [`Self::is_on`].
    experimental: HashSet<&'static str>,
    /// What the sidebar calls this machine.
    pub(crate) local_label: SharedString,
    /// The icon chosen for this machine; `None` shows
    /// [`MachineIcon::default_for`] it.
    pub(crate) local_icon: Option<MachineIcon>,
    /// Where this machine clones projects; see
    /// [`crate::machines::Machine::clone_folder`].
    pub(crate) local_clone_folder: String,
    /// Whether this machine's sessions trust their projects' hooks.
    pub(crate) local_hook_trust: HookTrust,
    /// The remote machines, in the order added.
    pub(crate) machines: Vec<RemoteMachine>,
    /// Where [`Self::save`] writes.
    saved: Saved,
    /// [`Self::to_text`] as last loaded or saved: what changed since is all
    /// that a save writes, as other apps share the file.
    written: String,
    /// Why changes last only until rho-ui closes, as "couldn't read …",
    /// while they do: the settings file can't be read, or the last write
    /// of it failed. The app says so.
    pub(crate) unsaved: Option<SharedString>,
}

/// Where [`Settings::save`] writes.
#[derive(Clone, Debug, Default)]
enum Saved {
    /// Nowhere: changes last until rho-ui quits, and projects' hooks aren't
    /// trusted (tests, and a file that couldn't be read).
    #[default]
    Nowhere,
    /// The settings file.
    #[cfg(not(target_family = "wasm"))]
    File(PathBuf),
    /// In a browser, the settings file on the server's machine.
    #[cfg(target_family = "wasm")]
    Server(StateWriter),
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            light_theme: themes::DEFAULT_LIGHT.into(),
            dark_theme: themes::DEFAULT_DARK.into(),
            ui_scale: UiScale::default(),
            streaming: Streaming::default(),
            temporary_streaming: None,
            smooth_scroll: SmoothScroll::default(),
            turn_ticks: true,
            send_key: SendKey::default(),
            notifications: Notifications::default(),
            ui_font: DEFAULT_UI_FONT.into(),
            code_font: DEFAULT_CODE_FONT.into(),
            warn_other_builds: true,
            experimental: HashSet::new(),
            local_label: LOCAL.into(),
            local_icon: None,
            local_clone_folder: String::new(),
            local_hook_trust: HookTrust::default(),
            machines: Vec::new(),
            saved: Saved::Nowhere,
            written: String::new(),
            unsaved: None,
        }
    }
}

impl Global for Settings {}

impl Settings {
    pub(crate) fn streaming(&self) -> Streaming {
        self.temporary_streaming.unwrap_or(self.streaming)
    }

    pub(crate) fn cycle_streaming(&mut self) -> Streaming {
        let next = match self.streaming() {
            Streaming::Live => Streaming::Paragraph,
            Streaming::Paragraph => Streaming::Off,
            Streaming::Off => Streaming::Live,
        };
        self.temporary_streaming = (next != self.streaming).then_some(next);
        next
    }

    pub(crate) fn save_streaming(&mut self, mode: Streaming) {
        self.streaming = mode;
        self.temporary_streaming = None;
    }
}

impl Settings {
    /// Reads the settings file; see [`Self::load_from`].
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn load() -> Self {
        Self::file().map_or_else(|| Self::unreadable(NO_FOLDER), Self::load_from)
    }

    /// Reads the settings file at `path`. A missing file, or a value it
    /// doesn't understand, keeps the defaults. A file that exists but can't
    /// be read keeps them too, and is never written over: changes then last
    /// only until the app quits.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn load_from(path: PathBuf) -> Self {
        let file = read(&path);
        Self::from_file(file, Saved::File(path))
    }

    /// The settings `file` holds, to save to `saved`.
    fn from_file(file: SettingsFile, saved: Saved) -> Self {
        let loaded = match file {
            SettingsFile::Missing => Self::default(),
            SettingsFile::Text { text } => parse(&text),
            SettingsFile::Unreadable { why } => return Self::unreadable(why),
        };
        Self {
            saved,
            written: loaded.to_text(),
            ..loaded
        }
    }

    /// The defaults, in place of settings that can't be read, because of
    /// `why`, and aren't written over.
    pub(crate) fn unreadable(why: impl Into<SharedString>) -> Self {
        Self {
            unsaved: Some(why.into()),
            ..Self::default()
        }
    }

    /// Writes what changed to the settings file. A write that fails leaves
    /// why in [`Self::unsaved`], until one lands, which brings its changes
    /// along.
    fn save(&mut self) {
        let text = self.to_text();
        match &self.saved {
            Saved::Nowhere => {}
            #[cfg(not(target_family = "wasm"))]
            Saved::File(path) => {
                let written = write_changes(path, &self.written, &text);
                self.unsaved = written.err().map(Into::into);
                self.written = if self.unsaved.is_none() {
                    text
                } else {
                    without_late_trust(&self.written, &text)
                };
            }
            #[cfg(target_family = "wasm")]
            Saved::Server(writer) => {
                let was = std::mem::replace(&mut self.written, text.clone());
                let sent = writer.write(StateWrite::Settings {
                    was: Some(was),
                    text,
                    // The writer fills these in.
                    number: 0,
                    trust_offs: 0,
                });
                if !sent {
                    self.unsaved = Some(NO_SERVER.into());
                }
            }
        }
    }

    /// The settings the server's machine keeps, `file`, saved back through
    /// `writer`: a browser's. One that couldn't be read there keeps the
    /// defaults, as [`Self::load`] does.
    #[cfg(target_family = "wasm")]
    pub(crate) fn shared(file: SettingsFile, writer: StateWriter) -> Self {
        Self::from_file(file, Saved::Server(writer))
    }

    /// Waits until the server has answered every change a page made, of the
    /// settings or the state database ([`StateWriter::synced`]).
    pub(crate) fn synced(cx: &App) -> impl Future<Output = ()> + use<> {
        #[cfg(not(target_family = "wasm"))]
        let _ = cx;
        #[cfg(target_family = "wasm")]
        let writer = match &cx.global::<Self>().saved {
            Saved::Server(writer) => Some(writer.clone()),
            Saved::Nowhere => None,
        };
        async move {
            #[cfg(target_family = "wasm")]
            if let Some(writer) = writer {
                writer.synced().await;
            }
        }
    }

    /// Whether a page changed settings that its server may not have saved.
    pub(crate) fn changes_unsaved(cx: &App) -> bool {
        #[cfg(not(target_family = "wasm"))]
        let _ = cx;
        #[cfg(target_family = "wasm")]
        if let Saved::Server(writer) = &cx.global::<Self>().saved {
            return !writer.saved_settings();
        }
        false
    }

    /// Whether the page changed a setting after the `heard` changes that
    /// news of the settings knows of ([`StateWriter::wrote_since`]).
    #[cfg(target_family = "wasm")]
    pub(crate) fn wrote_since(&self, heard: u64) -> bool {
        matches!(&self.saved, Saved::Server(writer) if writer.wrote_since(heard))
    }

    /// Shows the settings file's `text`, which another app changed.
    #[cfg(any(target_family = "wasm", test))]
    pub(crate) fn take_over(text: String, cx: &mut App) {
        let current = cx.global::<Self>();
        let new = Self {
            temporary_streaming: current.temporary_streaming,
            unsaved: current.unsaved.clone(),
            ..Self::from_file(SettingsFile::Text { text }, current.saved.clone())
        };
        if new.written != current.written {
            new.apply(cx);
        }
    }

    /// Where the settings file is: `settings` in rho-ui's config folder.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn file() -> Option<PathBuf> {
        platform::app_dir(AppDir::Config).map(|dir| dir.join("settings"))
    }

    /// The remote machine of ID `id`, if it is on the list.
    pub(crate) fn machine(&self, id: &str) -> Option<&RemoteMachine> {
        self.machines
            .iter()
            .find(|machine| machine.id.as_str() == id)
    }

    pub(crate) fn machine_mut(&mut self, id: &str) -> Option<&mut RemoteMachine> {
        self.machines
            .iter_mut()
            .find(|machine| machine.id.as_str() == id)
    }

    /// The bridge machine reached at `address`, if one is.
    pub(crate) fn bridge_machine_at(
        &self,
        address: &rho_ui_core::BridgeAddress,
    ) -> Option<MachineId> {
        self.machines
            .iter()
            .find(|machine| {
                matches!(&machine.reach, Reach::Bridge { address: at, .. } if at == address)
            })
            .map(RemoteMachine::id)
    }

    /// A new remote machine's ID, from `host`; see [`MachineId::new_remote`].
    pub(crate) fn new_machine_id(&self, host: &str) -> MachineId {
        MachineId::new_remote(host, |id| self.machine(id).is_some())
    }

    /// Whether the user chose to have `machine`'s sessions trust their
    /// projects' hooks. The environment they run in may say otherwise:
    /// [`rho_ui_core::Daemon::hook_trust`].
    pub(crate) fn hook_trust(&self, machine: &MachineId) -> HookTrust {
        if machine.is_local() {
            return self.local_hook_trust;
        }
        self.machine(machine.as_str())
            .map_or_else(HookTrust::default, |remote| remote.hook_trust)
    }

    /// Chooses whether `machine`'s sessions trust their projects' hooks.
    pub(crate) fn set_hook_trust(&mut self, machine: &MachineId, trust: HookTrust) {
        if machine.is_local() {
            self.local_hook_trust = trust;
        } else if let Some(remote) = self.machine_mut(machine.as_str()) {
            remote.hook_trust = trust;
        }
    }

    /// Has the sessions `daemon` opens on `machine` from now on trust their
    /// projects' hooks as the user chose, for as long as
    /// [`Self::hook_trust_now`] does.
    pub(crate) fn give_hook_trust(&self, machine: &MachineId, daemon: &Daemon) {
        let (settings, machine) = (self.clone(), machine.clone());
        daemon.set_hook_trust(move || settings.hook_trust_now(&machine));
    }

    /// [`Self::hook_trust`], unless the settings file doesn't say so now:
    /// another app may have taken it back since. A file that is gone or
    /// can't be read gives none.
    fn hook_trust_now(&self, machine: &MachineId) -> HookTrust {
        if self.hook_trust(machine) == HookTrust::Untrusted {
            return HookTrust::Untrusted;
        }
        self.trust_in_file()
            .is_some_and(|text| self.is_trusted_in(&parse(&text), machine))
            .into()
    }

    /// The settings file as it is now, or in a browser its lines that say
    /// where projects' hooks are trusted; `None` if that can't be known.
    fn trust_in_file(&self) -> Option<String> {
        match &self.saved {
            Saved::Nowhere => None,
            #[cfg(not(target_family = "wasm"))]
            Saved::File(path) => match read(path) {
                SettingsFile::Text { text } => Some(text),
                SettingsFile::Missing => Some(String::new()),
                SettingsFile::Unreadable { .. } => None,
            },
            #[cfg(target_family = "wasm")]
            Saved::Server(writer) => writer.hook_trust(),
        }
    }

    /// Whether `file` trusts projects' hooks on `machine`, meaning the one
    /// that has the same address here: another app may have moved the ID to
    /// another machine.
    fn is_trusted_in(&self, file: &Self, machine: &MachineId) -> bool {
        let address = |settings: &Self| {
            let remote = settings.machine(machine.as_str())?;
            Some(remote.reach.address().to_owned())
        };
        file.hook_trust(machine) == HookTrust::Trusted && address(file) == address(self)
    }

    /// Forgets the trust in projects' hooks that the settings file's `text`
    /// no longer has: another app took it back. It counts as not written
    /// either, so trusting them here again is a change to save.
    fn drop_hook_trust(&mut self, text: &str) {
        let file = parse(text);
        let machines = self.machines.iter().map(RemoteMachine::id);
        for machine in machines.chain([MachineId::local()]).collect::<Vec<_>>() {
            if self.is_trusted_in(&file, &machine) {
                continue;
            }
            self.set_hook_trust(&machine, HookTrust::Untrusted);
            let place = if machine.is_local() {
                machine.to_string()
            } else {
                format!("machine.{machine}")
            };
            let trusts = format!("{place}.trust_project_hooks = true");
            let lines = self.written.lines().filter(|line| *line != trusts);
            self.written = lines.flat_map(|line| [line, "\n"]).collect();
        }
    }

    /// Shows trust in projects' hooks as the server says the settings file
    /// has it now ([`Self::hook_trust_now`]), also while a dialog keeps
    /// [`Self::take_over`] waiting.
    #[cfg(target_family = "wasm")]
    pub(crate) fn show_hook_trust(cx: &mut App) {
        let settings = cx.global::<Self>().clone();
        cx.set_global(settings);
        cx.refresh_windows();
    }

    /// Whether the user switched the experimental `feature` on.
    pub(crate) fn is_on(&self, feature: &Feature) -> bool {
        self.experimental.contains(feature.key)
    }

    /// Switches the experimental `feature` on.
    pub(crate) fn switch_on(&mut self, feature: &Feature) {
        self.experimental.insert(feature.key);
    }

    /// Switches the experimental `feature` off.
    pub(crate) fn switch_off(&mut self, feature: &Feature) {
        self.experimental.remove(feature.key);
    }

    /// The icon `machine` shows: the one chosen, else its default.
    pub(crate) fn icon(&self, machine: &MachineId) -> MachineIcon {
        let chosen = if machine.is_local() {
            self.local_icon
        } else {
            self.machine(machine.as_str())
                .and_then(|remote| remote.icon)
        };
        chosen.unwrap_or_else(|| MachineIcon::default_for(machine))
    }

    /// Chooses the icon `machine` shows.
    pub(crate) fn set_icon(&mut self, machine: &MachineId, icon: MachineIcon) {
        if machine.is_local() {
            self.local_icon = Some(icon);
        } else if let Some(remote) = self.machine_mut(machine.as_str()) {
            remote.icon = Some(icon);
        }
    }

    /// The settings file's text: `key = value` lines, `local.<program>` for
    /// each of this machine's CLIs with a program set, and for each remote
    /// machine `machine.<id>.label`, how it is reached (`.ssh` and `.rho`,
    /// or `.bridge` and `.trusted`), `.clone_folder` and `.<program>`;
    /// `local.icon` and `machine.<id>.icon` once one is chosen, and
    /// `experimental.<key>`, `local.trust_project_hooks` and
    /// `machine.<id>.trust_project_hooks` while on.
    fn to_text(&self) -> String {
        let mut text = String::new();
        let mut line = |key: &str, value: &dyn Display| write_line(&mut text, key, value);
        line("appearance", &self.appearance.name());
        line("light_theme", &self.light_theme);
        line("dark_theme", &self.dark_theme);
        line("ui_scale", &self.ui_scale.percent());
        line("smooth_scroll", &self.smooth_scroll.name());
        line("turn_ticks", &self.turn_ticks);
        line("send_key", &self.send_key.name());
        line("output_streaming", &self.streaming.name());
        line("notifications", &self.notifications.name());
        line("ui_font", &self.ui_font);
        line("code_font", &self.code_font);
        line("warn_other_builds", &self.warn_other_builds);
        for feature in FEATURES {
            if self.is_on(feature) {
                line(&format!("experimental.{}", feature.key), &true);
            }
        }
        line("local.label", &self.local_label);
        line("local.clone_folder", &self.local_clone_folder);
        if let Some(icon) = self.local_icon {
            line("local.icon", &icon.name());
        }
        if self.local_hook_trust == HookTrust::Trusted {
            line("local.trust_project_hooks", &true);
        }
        for machine in &self.machines {
            let mut line = |field: &str, value: &dyn Display| {
                line(&format!("machine.{}.{field}", machine.id), value);
            };
            line("label", &machine.label);
            match &machine.reach {
                Reach::Ssh { host, rho } => {
                    line("ssh", host);
                    line("rho", rho);
                }
                Reach::Bridge { address, trusted } => {
                    let trusted: Vec<String> = trusted.iter().map(ToString::to_string).collect();
                    line("bridge", address);
                    line("trusted", &trusted.join("; "));
                }
            }
            line("clone_folder", &machine.clone_folder);
            if let Some(icon) = machine.icon {
                line("icon", &icon.name());
            }
            if machine.hook_trust == HookTrust::Trusted {
                line("trust_project_hooks", &true);
            }
        }
        text
    }

    /// The name of the theme chosen for `mode`.
    pub(crate) fn theme(&self, mode: ThemeMode) -> &SharedString {
        if mode.is_dark() {
            &self.dark_theme
        } else {
            &self.light_theme
        }
    }

    /// Chooses theme `name` for `mode`; see [`Appearance::after_choosing`].
    pub(crate) fn set_theme(&mut self, name: SharedString, mode: ThemeMode) {
        if mode.is_dark() {
            self.dark_theme = name;
        } else {
            self.light_theme = name;
        }
        self.appearance = self.appearance.after_choosing(mode);
    }

    /// Makes `self` the current settings and applies them to the theme and
    /// every window.
    #[expect(
        clippy::disallowed_methods,
        reason = "the base font size is the rem itself"
    )]
    pub(crate) fn apply(self, cx: &mut App) {
        // First: loading a mode's theme resets what the theme file sets.
        let mode = self.appearance.mode(cx.window_appearance());
        themes::show(&self, mode, cx);
        let installed = font_families(cx);
        // A font that isn't installed falls back to the default, and if that
        // is missing too, to GPUI Kit's own choice: a missing family can
        // break text layout.
        let pick = |wanted: &SharedString, default: &str| {
            [wanted.as_ref(), default]
                .into_iter()
                .find(|family| installed.iter().any(|name| name == family))
                .map(SharedString::from)
        };
        let ui_font = pick(&self.ui_font, DEFAULT_UI_FONT);
        let code_font = pick(&self.code_font, DEFAULT_CODE_FONT);
        let factor = self.ui_scale.factor();
        // `update`, not `global_mut`: it also copies fonts and sizes into
        // the Base theme that Markdown code blocks read, and refreshes every
        // window.
        Theme::update(cx, |theme| {
            theme.font_size = px(BASE_UI_SIZE * factor);
            theme.mono_font_size = px(BASE_CODE_SIZE * factor);
            if let Some(family) = ui_font {
                theme.font_family = family;
            }
            if let Some(family) = code_font {
                theme.mono_font_family = family;
            }
        });
        cx.set_global(self);
    }
}

/// The font families a setting can name. macOS leaves its system font out
/// of the installed ones, though it draws any app's text, so it is added
/// there, first.
pub(crate) fn font_families(cx: &App) -> Vec<String> {
    let mut families = cx.text_system().all_font_names();
    if cfg!(target_os = "macos") {
        families.insert(0, SYSTEM_FONT.to_owned());
    }
    families
}

/// Applies and saves a change to the current settings. One that can't be
/// saved applies all the same, and the app says why; see
/// [`Settings::unsaved`].
pub(crate) fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    let mut settings = cx.global::<Settings>().clone();
    // First, so that trusting projects' hooks again is a change. A page
    // waits for what the server says of its last one, which this would undo.
    #[cfg(target_family = "wasm")]
    let trust = match &settings.saved {
        Saved::Server(writer) => writer.settled_hook_trust(),
        Saved::Nowhere => None,
    };
    #[cfg(not(target_family = "wasm"))]
    let trust = settings.trust_in_file();
    if let Some(text) = trust {
        settings.drop_hook_trust(&text);
    }
    change(&mut settings);
    settings.save();
    settings.apply(cx);
}

/// Reads the settings file at `path`, telling a missing file from one
/// that exists but can't be read, which nothing may write over.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn read(path: &std::path::Path) -> SettingsFile {
    match std::fs::read_to_string(path) {
        Ok(text) => SettingsFile::Text { text },
        Err(error) if error.kind() == io::ErrorKind::NotFound => SettingsFile::Missing,
        Err(error) => SettingsFile::Unreadable {
            why: format!("couldn't read {}: {error}", path.display()),
        },
    }
}

/// Writes to the settings file at `path` what an app changed in its own
/// settings, from `was` to `now`. One that can't be read isn't written
/// over.
///
/// # Errors
///
/// Says why it isn't saved.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn write_changes(path: &std::path::Path, was: &str, now: &str) -> Result<(), String> {
    change(path, |file| with_changes(file, was, now))
}

/// Writes to the settings file at `path` what `change` makes of its text,
/// which no other app writes meanwhile. One that can't be read isn't
/// written over.
///
/// # Errors
///
/// Says why it isn't saved.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn change(
    path: &std::path::Path,
    change: impl FnOnce(&str) -> String,
) -> Result<(), String> {
    let _lock = lock(path);
    let file = match read(path) {
        SettingsFile::Missing => String::new(),
        SettingsFile::Text { text } => text,
        SettingsFile::Unreadable { why } => return Err(why),
    };
    write_file(path, &change(&file))
}

/// Writes `text` over the settings file at `path`, for `rho-ui serve`,
/// which is Unix only.
///
/// # Errors
///
/// Says why it isn't saved.
#[cfg(unix)]
pub(crate) fn write(path: &std::path::Path, text: &str) -> Result<(), String> {
    let _lock = lock(path);
    write_file(path, text)
}

/// Keeps other apps from writing the settings file at `path` until the lock
/// is dropped, so none writes over what it didn't read. Where the system
/// can't lock, there is none. Another file has it, as each write replaces
/// the settings file.
#[cfg(not(target_family = "wasm"))]
fn lock(path: &std::path::Path) -> Option<std::fs::File> {
    let _ = std::fs::create_dir_all(path.parent()?);
    let lock = std::fs::File::create(path.with_extension("lock")).ok()?;
    lock.lock().ok()?;
    Some(lock)
}

#[cfg(not(target_family = "wasm"))]
fn write_file(path: &std::path::Path, text: &str) -> Result<(), String> {
    crate::store::write_atomic(path, text)
        .map_err(|error| format!("couldn't write {}: {error}", path.display()))
}

/// Reads `key = value` lines. Unknown keys and bad values are skipped. A
/// remote machine is listed where its first line is, and one whose bridge
/// address can't be read is skipped.
fn parse(text: &str) -> Settings {
    let mut settings = Settings::default();
    let mut unreadable = Vec::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "appearance" => {
                if let Some(appearance) = Appearance::from_name(value) {
                    settings.appearance = appearance;
                }
            }
            "output_streaming" => {
                if let Some(mode) = Streaming::CHOICES
                    .into_iter()
                    .find(|mode| mode.name() == value)
                {
                    settings.streaming = mode;
                }
            }
            "ui_scale" => {
                if let Some(scale) = value.parse().ok().and_then(UiScale::from_percent) {
                    settings.ui_scale = scale;
                }
            }
            "smooth_scroll" => {
                if let Some(smooth_scroll) = SmoothScroll::from_name(value) {
                    settings.smooth_scroll = smooth_scroll;
                }
            }
            "send_key" => {
                if let Some(send_key) = SendKey::from_name(value) {
                    settings.send_key = send_key;
                }
            }
            "notifications" => {
                if let Some(notifications) = Notifications::from_name(value) {
                    settings.notifications = notifications;
                }
            }
            "light_theme" if !value.is_empty() => settings.light_theme = value.to_owned().into(),
            "dark_theme" if !value.is_empty() => settings.dark_theme = value.to_owned().into(),
            "ui_font" if !value.is_empty() => settings.ui_font = value.to_owned().into(),
            "code_font" if !value.is_empty() => settings.code_font = value.to_owned().into(),
            "turn_ticks" => {
                if let Ok(shown) = value.parse() {
                    settings.turn_ticks = shown;
                }
            }
            "warn_other_builds" => {
                if let Ok(warn) = value.parse() {
                    settings.warn_other_builds = warn;
                }
            }
            "local.label" if !value.is_empty() => settings.local_label = value.to_owned().into(),
            "local.icon" => settings.local_icon = MachineIcon::from_name(value),
            "local.trust_project_hooks" => settings.local_hook_trust = (value == "true").into(),
            "local.clone_folder" => value.clone_into(&mut settings.local_clone_folder),
            key => {
                if let Some(key) = key.strip_prefix("experimental.") {
                    let feature = FEATURES.iter().find(|feature| feature.key == key);
                    match (feature, value) {
                        (Some(feature), "true") => settings.switch_on(feature),
                        (Some(feature), "false") => settings.switch_off(feature),
                        _ => {}
                    }
                } else if let Some((id, field)) = key
                    .strip_prefix("machine.")
                    .and_then(|rest| rest.rsplit_once('.'))
                {
                    if !machine_field(&mut settings.machines, id, field, value) {
                        unreadable.push(id.to_owned());
                    }
                }
            }
        }
    }
    settings
        .machines
        .retain(|machine| !unreadable.iter().any(|id| machine.id.as_str() == id));
    settings
}

/// Sets `field` of the remote machine `id`, listing it if new: one reached
/// over ssh at the host `id` until a line says how it is reached. An ID
/// that can't name a machine is skipped. Returns `false` for a bridge
/// address that can't be read, which leaves the machine unreachable.
fn machine_field(machines: &mut Vec<RemoteMachine>, id: &str, field: &str, value: &str) -> bool {
    if crate::machines::id_problem(id).is_some() {
        return true;
    }
    let ix = machines
        .iter()
        .position(|machine| machine.id.as_str() == id);
    let ix = ix.unwrap_or_else(|| {
        machines.push(RemoteMachine::new(id));
        machines.len() - 1
    });
    let machine = &mut machines[ix];
    match (field, &mut machine.reach) {
        ("label", _) => value.clone_into(&mut machine.label),
        ("icon", _) => machine.icon = MachineIcon::from_name(value),
        ("trust_project_hooks", _) => machine.hook_trust = (value == "true").into(),
        ("clone_folder", _) => value.clone_into(&mut machine.clone_folder),
        ("ssh", Reach::Ssh { host, .. }) if !value.is_empty() => value.clone_into(host),
        ("rho", Reach::Ssh { rho, .. }) if !value.is_empty() => value.clone_into(rho),
        ("bridge", reach) => match BridgeAddress::parse(value) {
            Ok(address) => {
                let trusted = match reach {
                    Reach::Bridge { trusted, .. } => std::mem::take(trusted),
                    Reach::Ssh { .. } => Vec::new(),
                };
                *reach = Reach::Bridge { address, trusted };
            }
            Err(_) => return false,
        },
        ("trusted", Reach::Bridge { trusted, .. }) => {
            *trusted = value.split(';').filter_map(LocalNetwork::parse).collect();
        }
        _ => {}
    }
    true
}

/// Adds the line that sets `key` to `value`, without control characters: a
/// machine's name or a folder can come from another machine, and a line
/// break in it would start a setting of its own.
fn write_line(text: &mut String, key: &str, value: &dyn Display) {
    let value = value.to_string();
    let shown = value.chars().filter(|c| !c.is_control());
    text.extend(key.chars().chain(" = ".chars()).chain(shown));
    text.push('\n');
}

#[cfg(test)]
mod tests {
    use gpui_kit::{PlatformInfo, TestAppContext};

    use super::*;

    /// A page's browser scrolls smoothly itself, so nothing glides on top,
    /// even when the desktop app sharing the setting chose to.
    #[test]
    fn nothing_glides_in_a_page() {
        let mut cx = TestAppContext::single();
        assert!(cx.update(|cx| SmoothScroll::On.glides(cx)), "on a desktop");

        let os = cx.update(|cx| cx.platform_info().os);
        cx.set_platform_info(PlatformInfo {
            os,
            target: PlatformTarget::Web,
        });
        assert!(!cx.update(|cx| SmoothScroll::On.glides(cx)), "in a page");
    }

    #[test]
    fn parsing_keeps_defaults_for_missing_or_bad_values() {
        let settings = parse(
            "appearance = light\nui_scale = 125\ncode_font = Fira Code\nui_font =\nbogus = 1\n",
        );
        assert_eq!(settings.appearance, Appearance::Light);
        assert_eq!(settings.ui_scale, UiScale(125));
        assert_eq!(settings.code_font, "Fira Code");
        assert_eq!(settings.ui_font, DEFAULT_UI_FONT);
        assert_eq!(settings.dark_theme, themes::DEFAULT_DARK);
        assert_eq!(parse("ui_scale = 133").ui_scale, UiScale::default());
        assert_eq!(parse("appearance = sepia").appearance, Appearance::Dark);
    }

    /// Only what is on is written, off takes its line out, and the line of a
    /// feature that left Experimental, or isn't there yet, changes nothing
    /// and stays for the version that knows it.
    #[test]
    fn an_experimental_switch_is_a_line_while_on() {
        const FILE: &str = "experimental.kiro = true\nexperimental.gone = true\n\
                            experimental.devin = maybe\n";
        let mut settings = parse(FILE);
        assert_eq!(settings.experimental, HashSet::from(["kiro"]));
        assert_eq!(
            parse(&settings.to_text()).experimental,
            settings.experimental
        );
        let was = settings.to_text();
        settings.switch_off(FEATURES[0]);
        assert_eq!(
            with_changes(FILE, &was, &settings.to_text()),
            "experimental.gone = true\nexperimental.devin = maybe\n"
        );
        // Of two lines, the last counts.
        let twice = parse("experimental.kiro = true\nexperimental.kiro = false\n");
        assert!(!twice.is_on(FEATURES[0]));
    }

    #[test]
    fn temporary_streaming_does_not_change_the_next_launch() {
        let mut settings = parse("output_streaming = paragraph\n");
        assert_eq!(settings.cycle_streaming(), Streaming::Off);
        settings.smooth_scroll = SmoothScroll::Off;
        assert_eq!(parse(&settings.to_text()).streaming(), Streaming::Paragraph);
        settings.save_streaming(Streaming::Live);
        assert_eq!(settings.streaming(), Streaming::Live);
        assert_eq!(parse(&settings.to_text()).streaming(), Streaming::Live);
    }

    /// Trust counts only while the settings file gives it to the machine at
    /// the address this app has for it, wherever another app moved its ID;
    /// an app that couldn't read the file at its start gives none.
    #[test]
    fn trust_in_projects_hooks_is_the_settings_files_now() {
        use HookTrust::{Trusted, Untrusted};
        const TRUSTING: &str = "local.trust_project_hooks = true\n\
                                machine.box.bridge = ws://127.0.0.1:8766\n\
                                machine.box.trust_project_hooks = true\n";
        let dir = tempfile::tempdir().expect("a temporary folder");
        let path = dir.path().join("settings");
        std::fs::write(&path, TRUSTING).expect("a settings file");
        let mut settings = Settings::load_from(path.clone());
        let machines = [MachineId::local(), MachineId::remote("box")];
        let now = |settings: &Settings| machines.clone().map(|it| settings.hook_trust_now(&it));
        assert_eq!(now(&settings), [Trusted; 2]);
        let moved = TRUSTING.replace("8766", "9000");
        std::fs::write(&path, &moved).expect("another app's change");
        assert_eq!(now(&settings), [Trusted, Untrusted]);
        for gone in ["", "local.trust_project_hooks = false\n"] {
            std::fs::write(&path, gone).expect("another app's change");
            assert_eq!(now(&settings), [Untrusted; 2]);
        }
        std::fs::remove_file(&path).expect("the settings file");
        assert_eq!(now(&settings), [Untrusted; 2]);

        std::fs::write(&path, b"\xff").expect("a file that can't be read");
        assert_eq!(now(&settings), [Untrusted; 2]);
        settings = Settings::load_from(path);
        settings.set_hook_trust(&MachineId::local(), Trusted);
        assert_eq!(now(&settings), [Untrusted; 2]);
    }

    /// A renamed machine's Rho answers the name it kept.
    #[test]
    fn a_machines_name_sets_nothing_else() {
        let mut machine = RemoteMachine::new("box");
        machine.label = "box\nlocal.label = other\nui_scale = 125".to_owned();
        let settings = Settings {
            machines: vec![machine],
            ..Settings::default()
        };
        let read = parse(&settings.to_text());
        assert_eq!(read.local_label, LOCAL);
        assert_eq!(read.ui_scale, UiScale::default());
        assert_eq!(
            read.machines[0].label,
            "boxlocal.label = otherui_scale = 125"
        );
    }

    #[test]
    fn machines_survive_a_save_in_the_order_added() {
        let mut settings = Settings {
            light_theme: "Ayu Light".into(),
            smooth_scroll: SmoothScroll::On,
            turn_ticks: false,
            send_key: SendKey::ModEnter,
            notifications: Notifications::NeedsYou,
            warn_other_builds: false,
            local_label: "laptop".into(),
            local_icon: Some(MachineIcon::Desktop),
            local_clone_folder: "~/code".to_owned(),
            local_hook_trust: HookTrust::Trusted,
            ..Settings::default()
        };
        let mut workstation = RemoteMachine::new("workstation");
        workstation.label = "Workstation".to_owned();
        workstation.reach = Reach::Ssh {
            host: "me@workstation.example.edu".to_owned(),
            rho: "~/.cargo/bin/rho".to_owned(),
        };
        workstation.clone_folder = "/scratch/me".to_owned();
        workstation.icon = Some(MachineIcon::Gpu);
        workstation.hook_trust = HookTrust::Trusted;
        let address = BridgeAddress::parse("ws://192.168.1.20:8766").expect("an address");
        let devbox = RemoteMachine {
            reach: Reach::Bridge {
                address: address.clone(),
                trusted: ["192.168.1.0/24 via 3c:84:6a:01:02:03", "10.0.0.0/8"]
                    .into_iter()
                    .filter_map(LocalNetwork::parse)
                    .collect(),
            },
            ..RemoteMachine::bridge(MachineId::remote("devbox"), address, Vec::new())
        };
        settings.machines = vec![
            workstation,
            RemoteMachine::new("me@node0.example.edu"),
            devbox,
        ];
        let read = parse(&settings.to_text());
        assert_eq!(read.machines, settings.machines);
        assert_eq!(read.light_theme, "Ayu Light");
        assert_eq!(read.smooth_scroll, SmoothScroll::On);
        assert!(!read.turn_ticks);
        assert_eq!(read.send_key, SendKey::ModEnter);
        assert_eq!(read.notifications, Notifications::NeedsYou);
        assert!(!read.warn_other_builds);
        assert_eq!(read.local_label, "laptop");
        assert_eq!(read.local_icon, Some(MachineIcon::Desktop));
        assert_eq!(read.local_clone_folder, "~/code");
        assert_eq!(read.local_hook_trust, HookTrust::Trusted);
        assert_eq!(read.machines[1].shown_label(), "me@node0.example.edu");
        assert!(
            parse("machine.local.label = x\nmachine.-x.rho = y\n")
                .machines
                .is_empty(),
            "IDs that can't name a machine are skipped"
        );
        assert!(
            parse("machine.devbox.label = x\nmachine.devbox.bridge = http://devbox\n")
                .machines
                .is_empty(),
            "a machine whose bridge address can't be read is skipped"
        );
        assert_eq!(
            parse("local.icon = toaster\n").local_icon,
            None,
            "an icon rho-ui doesn't know shows the default"
        );
    }
}
