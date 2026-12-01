//! The theme palette, opened by a theme button on the Appearance page: the
//! themes for one mode, those chosen lately first, in Kit's `Command`.
//! Opening it shows the saved theme for that mode, and moving through the
//! list shows each on the whole window; Enter keeps the highlighted one
//! ([`Settings::set_theme`]), and Escape or a click outside puts back the
//! saved ones.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{
    button::Button,
    command::{Command, CommandGroup, CommandItem, CommandState},
    dialog::DialogEntrance,
    h_flex,
    kbd::Kbd,
    tag::Tag,
    v_flex, ActiveTheme as _, IndexPath, ThemeMode, WindowExt as _,
};
use gpui_kit::{
    div, rems, App, AppContext as _, Context, Div, Entity, IntoElement, Keystroke,
    ParentElement as _, Render, SharedString, Styled as _, WeakEntity, Window,
};

use super::appearance::swatches;
use crate::{
    design::Pill as _,
    settings::{update, Appearance, Settings},
    themes::{self, Offered, RecentThemes, Themes},
};

/// The palette's width: Kit's dialog default (28 rems), which holds the
/// longest bundled name ("Catppuccin Latte") with its swatches and the
/// footer's hint on one line.
const WIDTH_REMS: f32 = 28.;

/// A group of rows: the recent themes, or all of the mode's.
struct Section {
    label: SharedString,
    themes: Vec<Offered>,
}

/// The palette's view.
pub(super) struct ThemePicker {
    state: Entity<CommandState>,
    mode: ThemeMode,
    sections: Vec<Section>,
    /// The saved theme for [`Self::mode`], shown and highlighted when the
    /// palette opens.
    saved: Offered,
    /// Whether the highlight has been put on the saved theme yet.
    placed: bool,
    /// The theme showing: the saved one until the highlight moves.
    shown: Offered,
}

/// Opens the palette for `mode`'s themes over the settings dialog, its
/// field taking the keyboard, and shows `mode`'s saved theme.
pub(super) fn open(mode: ThemeMode, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| ThemePicker::new(mode, window, cx));
    themes::preview(Rc::clone(&view.read(cx).saved.config), cx);
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            let state = view.read(cx).state.clone();
            state.update(cx, |state, cx| state.focus(window, cx));
        }
        let content = view.clone();
        dialog
            .entrance(DialogEntrance::Fade)
            .w(window.rem_size() * WIDTH_REMS)
            .p_0()
            // After Enter too, when the theme kept is already saved.
            .on_close(|_, _, cx| cx.global::<Settings>().clone().apply(cx))
            .content(move |body, _, _| body.child(content.clone()))
    });
}

impl ThemePicker {
    fn new(mode: ThemeMode, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let recent = RecentThemes::of(mode, cx);
        let themes = cx.global::<Themes>();
        let all: Vec<Offered> = themes.of(mode).cloned().collect();
        let saved = themes.chosen(cx.global::<Settings>(), mode).clone();
        let label = Appearance::from(mode).label();
        let sections = [("Recent", recent), (label, all)]
            .into_iter()
            .filter(|(_, themes)| !themes.is_empty())
            .map(|(label, themes)| Section {
                label: label.into(),
                themes,
            })
            .collect();
        Self {
            state: cx.new(|cx| CommandState::new(window, cx)),
            mode,
            sections,
            shown: saved.clone(),
            saved,
            placed: false,
        }
    }

    fn theme(&self, index: IndexPath) -> Option<&Offered> {
        self.sections.get(index.section)?.themes.get(index.row)
    }

    /// Shows the highlighted theme on the whole window.
    fn preview(&mut self, index: IndexPath, cx: &mut App) {
        if let Some(theme) = self.theme(index).cloned() {
            themes::preview(Rc::clone(&theme.config), cx);
            self.shown = theme;
        }
    }

    /// Customize: writes a new theme file that extends the one showing,
    /// uses the new theme, and opens the file to edit. Says so if it can't.
    #[cfg(not(target_family = "wasm"))]
    fn customize(&self, window: &mut Window, cx: &mut App) {
        use gpui_kit::component::notification::Notification;

        let base = &self.shown;
        let themes = cx.global::<Themes>();
        let mut name = format!("{} Custom", base.name());
        for n in 2.. {
            if themes.get(&name).is_none() {
                break;
            }
            name = format!("{} Custom {n}", base.name());
        }
        let text = themes::custom::stub(&name, &base.config);
        let path = match themes::folder::add(&name, &text, cx) {
            Ok(path) => path,
            Err(error) => {
                let note = Notification::error(error.to_string()).title("Couldn't write the theme");
                window.push_notification(note, cx);
                return;
            }
        };
        if let Some(theme) = cx.global::<Themes>().get(&name).cloned() {
            use_theme(&theme, window, cx);
        } else {
            let file = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            let note = Notification::error(format!(
                "{} doesn't read: the Appearance page says why",
                file.unwrap_or_default()
            ));
            window.push_notification(note, cx);
        }
        cx.open_with_system(&path);
    }

    /// Keeps the highlighted theme, and closes.
    fn keep(&self, index: IndexPath, window: &mut Window, cx: &mut App) {
        if let Some(theme) = self.theme(index) {
            use_theme(theme, window, cx);
        }
    }

    /// What Enter does besides, when [`Self::mode`] isn't the one showing.
    fn note(&self, cx: &App) -> Option<String> {
        let appearance = cx.global::<Settings>().appearance;
        let wanted = Appearance::from(self.mode).label().to_lowercase();
        let showing = appearance.mode(cx.window_appearance());
        if showing == self.mode {
            None
        } else if appearance.after_choosing(self.mode) != appearance {
            Some(format!("Choosing one switches rho-ui to {wanted}."))
        } else {
            let now = Appearance::from(showing).label().to_lowercase();
            Some(format!(
                "Your desktop is {now}: a {wanted} theme shows when it turns {wanted}."
            ))
        }
    }

    /// `theme`'s row: its file's name where it's a custom theme, and
    /// marked as in use when it's the saved one.
    fn item(&self, theme: &Offered, cx: &App) -> CommandItem {
        let in_use = theme.name() == self.saved.name();
        let (name, look) = (theme.name().clone(), theme.look);
        let file: Option<SharedString> = cx
            .global::<Themes>()
            .file_of(name.as_ref())
            .map(|file| file.to_owned().into());
        CommandItem::new().label(name.clone()).child(move |_, cx| {
            let muted = cx.theme().muted_foreground;
            h_flex()
                .w_full()
                .gap_2()
                .child(swatches(look))
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .children(
                    file.clone()
                        .map(|file| Tag::secondary().outline().pill(cx.theme()).child(file)),
                )
                .children(in_use.then(|| div().text_xs().text_color(muted).child("In use")))
        })
    }

    /// The saved theme's place in the full list, the last section.
    fn saved_index(&self) -> Option<IndexPath> {
        let section = self.sections.len().checked_sub(1)?;
        let row = self.sections[section]
            .themes
            .iter()
            .position(|theme| theme.name() == self.saved.name())?;
        Some(IndexPath::new(row).section(section))
    }
}

impl Render for ThemePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if !self.placed {
            self.placed = true;
            if let Some(index) = self.saved_index() {
                let state = self.state.clone();
                // Raw GPUI: once this frame has put the rows in Kit's model,
                // which only a render of the palette does.
                window.on_next_frame(move |window, cx| {
                    state.update(cx, |state, cx| {
                        state.set_selected_index(Some(index), window, cx);
                    });
                });
            }
        }
        let groups: Vec<CommandGroup> = self
            .sections
            .iter()
            .map(|section| {
                let items = section.themes.iter().map(|theme| self.item(theme, cx));
                CommandGroup::new()
                    .label(section.label.clone())
                    .items(items)
            })
            .collect();
        let saved = self.saved.name().clone();
        let note = self.note(cx);
        let mode = Appearance::from(self.mode).label().to_lowercase();
        // Weak: Kit's state keeps these callbacks, and this view keeps it.
        let (on_select, on_confirm) = (cx.weak_entity(), cx.weak_entity());
        let customize = cx.weak_entity();
        let mut command = Command::new(&self.state)
            .bordered(false)
            .placeholder(format!("Search {mode} themes"))
            .max_h(rems(24.))
            .on_select(move |index, _, cx| {
                let _ = on_select.update(cx, |this, cx| this.preview(index, cx));
            })
            .on_confirm(move |index, window, cx| {
                let _ = on_confirm.update(cx, |this, cx| this.keep(index, window, cx));
            })
            .footer(move |_, _, cx| {
                let muted = cx.theme().muted_foreground;
                v_flex()
                    .px_3()
                    .py_1p5()
                    .gap_1()
                    .text_xs()
                    .text_color(muted)
                    .child(
                        // As tall as Kit's small button, with or without it.
                        h_flex()
                            .h_6()
                            .gap_3()
                            // Only the last gives way to a long name.
                            .child(hint(&["up", "down"], "try").flex_none())
                            .child(hint(&["enter"], "use").flex_none())
                            .child(hint(&["escape"], &format!("keep {saved}")))
                            .child(div().flex_1())
                            .children(
                                customize_button(&customize, cx)
                                    .map(|button| div().flex_none().child(button)),
                            ),
                    )
                    .children(note.clone())
            });
        for group in groups {
            command = command.group(group);
        }
        command
    }
}

/// A key hint: `keys` as Kit's key chips, then what they do.
fn hint(keys: &[&'static str], does: &str) -> Div {
    let chips: Vec<Kbd> = keys
        .iter()
        .map(|key| Keystroke::parse(key).expect("a key rho-ui names"))
        .map(|key| Kbd::new(key).outline())
        .collect();
    h_flex()
        .min_w_0()
        .gap_1()
        .children(chips)
        .child(div().min_w_0().truncate().child(does.to_owned()))
}

/// Uses `theme` for its mode, lists it as recent, and closes the palette.
fn use_theme(theme: &Offered, window: &mut Window, cx: &mut App) {
    RecentThemes::push(theme, cx);
    let (name, mode) = (theme.name().clone(), theme.mode());
    update(cx, |settings| settings.set_theme(name, mode));
    window.close_dialog(cx);
}

/// The footer's Customize button, where there's a folder to write to.
#[cfg(not(target_family = "wasm"))]
fn customize_button(view: &WeakEntity<ThemePicker>, cx: &App) -> Option<Button> {
    use gpui_kit::{
        assets::IconName as Lucide,
        component::{button::ButtonVariants as _, Sizable as _},
    };

    let view = view.clone();
    themes::watched(cx).is_some().then(|| {
        Button::new("customize-theme")
            .ghost()
            .small()
            .icon(Lucide::SquarePen)
            .label("Customize")
            .tooltip("Write a theme file that extends this one, and open it")
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| this.customize(window, cx));
            })
    })
}

#[cfg(target_family = "wasm")]
fn customize_button(_: &WeakEntity<ThemePicker>, _: &App) -> Option<Button> {
    None
}
