use gpui_kit::base::{SelectableText, TestSupportExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    collapsible::Collapsible,
    dialog::DialogTitle,
    h_flex,
    input::Input,
    separator::Separator,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, Anchor, AnyElement, App, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};

use super::{AddProject, Failure, Request, Source, State};
use crate::{design::TOOL, menus::DropdownMenu as _, workspaces};

impl AddProject {
    fn machine_button(&self, cx: &mut Context<'_, Self>) -> AnyElement {
        let machines = self.machines.read(cx);
        let machine = self.machine.clone();
        let view = cx.weak_entity();
        let choices = super::super::MachineChoice::all(machines, cx);
        let button = Button::new("add-on")
            .ghost()
            .with_size(TOOL)
            .icon(Icon::new(machines.icon(&machine)))
            .label(machines.label(&machine))
            .disabled(self.busy());
        if choices.len() < 2 || self.busy() {
            return button.into_any_element();
        }
        button
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                choices.iter().fold(menu, |menu, m| {
                    let (id, view) = (m.id.clone(), view.clone());
                    menu.item(
                        super::super::machine_item(m)
                            .disabled(m.unavailable || !m.presence.takes_drafts())
                            .checked(id == machine)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    view.machine = id.clone();
                                    view.state = State::Choosing;
                                    view.preview(cx);
                                    cx.notify();
                                });
                            }),
                    )
                })
            })
            .into_any_element()
    }

    fn destination(
        &self,
        source: &Source,
        held: Option<&crate::machines::Place>,
        cx: &App,
    ) -> AnyElement {
        let (lead, path) = if let Some(held) = held {
            let machine = self.machines.read(cx).label(&self.machine);
            (format!("Already on {machine} at"), held.path.clone())
        } else {
            let Some(folder) = self.folder.as_ref() else {
                return div().into_any_element();
            };
            let path = self
                .workspaces
                .read(cx)
                .path_style(&self.machine)
                .join(&folder.path, source.folder().as_ref());
            let repo = source.host().map_or_else(
                || source.name.clone(),
                |host| format!("{host}/{}", source.name),
            );
            (format!("Clones {repo} into"), path)
        };
        let shown = workspaces::tilde(&path, self.folder.as_ref().map(|root| root.home.as_path()));
        let full = path.display().to_string();
        h_flex()
            .id("add-project-preview")
            .test_support()
            .aria_label(format!("{lead} {shown}"))
            .w_full()
            .flex_wrap()
            .gap_x_1()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(div().min_w_0().child(lead))
            .child(
                div()
                    .id("add-project-path")
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_middle()
                    .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                    .child(shown),
            )
            .into_any_element()
    }

    fn failure(&self, failure: &Failure, cx: &mut Context<'_, Self>) -> AnyElement {
        let Failure {
            request,
            why,
            expanded: open,
        } = failure;
        let title = match request {
            Request::Clone(source) => format!("Couldn't clone {}", source.name),
            Request::Folder(place) => format!("Couldn't open {}", place.path.display()),
        };
        let advice = match request {
            Request::Clone(source) if why.contains("terminal prompts disabled") => {
                source.host().map(|host| {
                    let on = self.machines.read(cx).label(&self.machine);
                    if host.eq_ignore_ascii_case("github.com") {
                        format!(
                            "Sign in to GitHub on {on} with gh auth login, or use the SSH link."
                        )
                    } else {
                        format!("Sign in to {host} on {on}, or use the SSH link.")
                    }
                })
            }
            _ => None,
        };
        let output = why
            .lines()
            .filter(|line| !line.starts_with("Cloning into "))
            .collect::<Vec<_>>()
            .join("\n");
        let toggle = Button::new("clone-details")
            .ghost()
            .small()
            .ml_neg_2()
            .icon(if *open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .label("Details")
            .aria_expanded(*open)
            .on_click(cx.listener(|this, _, _, cx| {
                if let State::Failed(Failure { expanded, .. }) = &mut this.state {
                    *expanded = !*expanded;
                    cx.notify();
                }
            }));
        v_flex()
            .w_full()
            .gap_1()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .id("add-project-error")
                    .test_support()
                    .aria_label(title.clone())
                    .text_color(cx.theme().danger)
                    .child(title),
            )
            .children(advice)
            .child(
                Collapsible::new()
                    .open(*open)
                    .child(h_flex().child(toggle))
                    .content(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(SelectableText::new("clone-output", output)),
                    ),
            )
            .into_any_element()
    }

    fn details(
        &self,
        source: Option<&Source>,
        held: Option<&crate::machines::Place>,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let note = div().w_full().text_sm().text_color(theme.muted_foreground);
        let error = theme.danger;
        let text: SharedString = match &self.state {
            State::Failed(failure) => return self.failure(failure, cx),
            State::Cloning { .. } | State::Opening => self.progress(cx),
            State::Done(place) => place.path.display().to_string().into(),
            State::Choosing if self.workspaces.read(cx).host(&self.machine).is_err() => {
                return note
                    .text_color(error)
                    .child(self.away(cx))
                    .into_any_element()
            }
            State::Choosing if self.input.read(cx).value().trim().is_empty() => {
                return Self::folder_row(cx)
            }
            State::Choosing => match source {
                Some(source) => return self.destination(source, held, cx),
                None => {
                    return note
                        .text_color(error)
                        .child("Enter a Git link or owner/repo")
                        .into_any_element()
                }
            },
        };
        note.id("add-project-preview")
            .test_support()
            .aria_label(text.clone())
            .child(text)
            .into_any_element()
    }

    fn folder_row(cx: &mut Context<'_, Self>) -> AnyElement {
        let rule = || div().flex_1().child(Separator::horizontal());
        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(rule())
                    .child("or")
                    .child(rule()),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .text_sm()
                    .child("Open an existing folder")
                    .child(
                        Button::new("choose-project-folder")
                            .outline()
                            .icon(IconName::Folder)
                            .label("Choose folder…")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_folder(None, window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }
}

impl Render for AddProject {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let source = Source::typed(&self.input.read(cx).value());
        let retry = matches!(self.state, State::Failed(..));
        let held = source.as_ref().and_then(|s| self.existing(s, cx));
        let unavailable = self.workspaces.read(cx).host(&self.machine).is_err();
        let label = if retry {
            "Retry"
        } else if held.is_some() {
            "Use project"
        } else {
            "Clone"
        };
        let submit = if self.cloning().is_some() {
            Button::new("cancel-clone")
                .outline()
                .label("Cancel")
                .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)))
        } else {
            Button::new("project-clone")
                .primary()
                .label(label)
                .disabled(self.busy() || unavailable || (!retry && source.is_none()))
                .when(!retry && held.is_none(), |b| {
                    b.icon(gpui_kit::assets::IconName::Download)
                })
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
        };
        v_flex()
            .id("add-project")
            .test_support()
            .w_full()
            .min_w_0()
            .gap_4()
            .child(
                h_flex()
                    .justify_between()
                    .child(DialogTitle::new().child("Add a project"))
                    .child(
                        Button::new("add-project-close")
                            .ghost()
                            .with_size(TOOL)
                            .icon(IconName::Close)
                            .accessibility_label("Close")
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .child(
                Input::new(&self.input)
                    .id("add-project-source")
                    .aria_label("Paste a Git link or owner/repo")
                    .prefix(Icon::new(gpui_kit::assets::IconName::Link).small())
                    .disabled(self.busy()),
            )
            .child(self.details(source.as_ref(), held.as_ref(), cx))
            .child(div().mx_neg_4().child(Separator::horizontal()))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_2()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap_1()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Add on")
                            .child(self.machine_button(cx)),
                    )
                    .child(submit),
            )
    }
}
