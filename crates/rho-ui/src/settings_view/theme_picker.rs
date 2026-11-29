//! The theme palette, opened by a theme button on the Appearance page: the
//! themes for one mode, those chosen lately first, in Kit's `Command`.
//! Opening it shows the saved theme for that mode, and moving through the
//! list shows each on the whole window; Enter keeps the highlighted one
//! ([`Settings::set_theme`]), and Escape or a click outside puts back the
//! saved ones.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{
    command::{Command, CommandGroup, CommandItem, CommandState},
    dialog::DialogEntrance,
    h_flex, v_flex, ActiveTheme as _, IndexPath, ThemeMode, WindowExt as _,
};
use gpui_kit::{
    div, px, rems, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window,
};

use crate::{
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
            saved,
            placed: false,
        }
    }

    fn theme(&self, index: IndexPath) -> Option<&Offered> {
        self.sections.get(index.section)?.themes.get(index.row)
    }

    /// Shows the highlighted theme on the whole window.
    fn preview(&self, index: IndexPath, cx: &mut App) {
        if let Some(theme) = self.theme(index) {
            themes::preview(Rc::clone(&theme.config), cx);
        }
    }

    /// Keeps the highlighted theme, and closes.
    fn keep(&self, index: IndexPath, window: &mut Window, cx: &mut App) {
        let Some(theme) = self.theme(index) else {
            return;
        };
        RecentThemes::push(theme, cx);
        let (name, mode) = (theme.name().clone(), theme.mode());
        update(cx, |settings| settings.set_theme(name, mode));
        window.close_dialog(cx);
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

    /// `theme`'s row, marked as in use when it's the saved one.
    fn item(&self, theme: &Offered) -> CommandItem {
        let in_use = theme.name() == self.saved.name();
        let (name, look) = (theme.name().clone(), theme.look);
        CommandItem::new().label(name.clone()).child(move |_, cx| {
            let muted = cx.theme().muted_foreground;
            // Raw GPUI: Kit has no color swatch for a row.
            let swatch = |color| {
                div()
                    .size(px(10.))
                    .rounded_full()
                    .border_1()
                    .border_color(look.border)
                    .bg(color)
            };
            h_flex()
                .w_full()
                .gap_2()
                .child(h_flex().gap_0p5().children(
                    [look.background, look.primary, look.keyword, look.string].map(swatch),
                ))
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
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
                let items = section.themes.iter().map(|theme| self.item(theme));
                CommandGroup::new()
                    .label(section.label.clone())
                    .items(items)
            })
            .collect();
        let hint = format!(
            "↑↓ to try · Enter to use · Esc to keep {}",
            self.saved.name()
        );
        let note = self.note(cx);
        let mode = Appearance::from(self.mode).label().to_lowercase();
        // Weak: Kit's state keeps these callbacks, and this view keeps it.
        let (on_select, on_confirm) = (cx.weak_entity(), cx.weak_entity());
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
                v_flex()
                    .px_3()
                    .py_2()
                    .gap_0p5()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(hint.clone())
                    .children(note.clone())
            });
        for group in groups {
            command = command.group(group);
        }
        command
    }
}
