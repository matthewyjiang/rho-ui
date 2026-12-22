//! The clones that run, as their project windows may be closed: a line for
//! each in the footer, and one icon in the rail.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, Context, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window,
};

use super::{SidebarEvent, SidebarView};
use crate::{
    design::{space, IconLine, OnIconLine as _, CHROME, PANE_INSET, TOOL},
    projects::Cloning,
};

impl SidebarView {
    /// What the sidebar says of `clone`, which runs.
    fn clone_line(&self, clone: &Cloning, cx: &App) -> SharedString {
        let on = (self.machines.read(cx).tag(&clone.machine))
            .map_or_default(|tag| format!(" on {}", tag.label));
        format!("Cloning {}{on}…", clone.source.folder()).into()
    }

    /// A line for each clone that runs, as its project window may be
    /// closed. It opens that window again.
    pub(super) fn render_clones(&self, window: &Window, cx: &Context<'_, Self>) -> Vec<AnyElement> {
        let line = IconLine::of(rems(0.75), window, cx);
        let clones = self.projects.read(cx).clones().iter();
        clones
            .map(|clone| {
                let (text, picker) = (self.clone_line(clone, cx), clone.picker);
                let id = format!("clone-{}:{}", clone.machine, clone.source.url);
                let button = Button::new(SharedString::from(id))
                    .ghost()
                    .with_size(TOOL)
                    .w_full()
                    .justify_start()
                    .accessibility_label(text.clone())
                    .child(
                        h_flex()
                            .w_full()
                            .gap(space::SIBLING)
                            .text_color(cx.theme().muted_foreground)
                            .child(Icon::new(Lucide::Download).xsmall().flex_shrink_0())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .on_icon_line(line)
                                    .child(text),
                            ),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SidebarEvent::OpenClone(picker));
                    }));
                div().px(PANE_INSET).child(button).into_any_element()
            })
            .collect()
    }

    /// The rail's stand-in for the footer's lines of clones that run
    /// ([`Self::render_clones`]): it names the one, or says how many, and
    /// opens the sidebar.
    pub(super) fn clones_button(&self, cx: &Context<'_, Self>) -> Option<Button> {
        let label = match self.projects.read(cx).clones() {
            [] => return None,
            [clone] => self.clone_line(clone, cx),
            several => format!("Cloning {} projects…", several.len()).into(),
        };
        let muted = cx.theme().muted_foreground;
        let button = Button::new("rail-clones")
            .ghost()
            .with_size(CHROME)
            .icon(Icon::new(Lucide::Download).text_color(muted))
            .accessibility_label(label.clone())
            .tooltip(label)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::ToggleCollapsed)));
        Some(button)
    }
}
