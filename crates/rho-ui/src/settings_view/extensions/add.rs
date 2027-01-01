use super::{review, Target};
use crate::design::{space, FIELD, TOOL};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    collapsible::Collapsible,
    dialog::{DialogEntrance, DialogFooter, DialogId},
    h_flex,
    input::{Input, InputEvent, InputState},
    radio::{Radio, RadioGroup},
    v_flex, ActiveTheme as _, Disableable as _, IconName, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window,
};
use rho_ui_core::{
    ExtensionAction as Action, ExtensionOrigin as Origin, ExtensionsPrepareParams as Request,
    ExtensionsPrepareResponse as Response,
};
use std::{cell::Cell, path::PathBuf};

struct Add {
    target: Target,
    dialog: Option<DialogId>,
    source: Entity<InputState>,
    path: Entity<InputState>,
    git_ref: Entity<InputState>,
    project: Option<PathBuf>,
    origin: Origin,
    options: bool,
    step: Step,
    _edits: [Subscription; 3],
}

enum Step {
    Source(Option<SharedString>),
    Choose {
        names: Vec<String>,
        selected: Option<usize>,
    },
    Preparing,
    Closed,
}

pub(super) fn open(target: Target, project: Option<PathBuf>, window: &mut Window, cx: &mut App) {
    let mut input = |hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
    let source = input("rtk, owner/repo, Git URL, or ./file.star");
    let path = input("Optional");
    let git_ref = input("Optional");
    let view = cx.new(|cx| Add {
        target,
        dialog: None,
        project,
        _edits: [&source, &path, &git_ref].map(|field| {
            cx.subscribe(field, |this: &mut Add, _, e, cx| {
                if matches!(e, InputEvent::Change) && matches!(this.step, Step::Source(_)) {
                    this.step = Step::Source(None);
                    cx.notify();
                }
            })
        }),
        path,
        git_ref,
        origin: Origin::User,
        options: false,
        step: Step::Source(None),
        source: source.clone(),
    });
    let first = Cell::new(true);
    let form = view.clone();
    let id = crate::confirm::open_dialog(window, cx, move |dialog, window, cx| {
        if first.replace(false) {
            source.focus_handle(cx).focus(window, cx);
        }
        let closing = view.downgrade();
        let title = if matches!(view.read(cx).step, Step::Choose { .. }) {
            "Choose an extension"
        } else {
            "Add extension"
        };
        dialog
            .entrance(DialogEntrance::Fade)
            .title(title)
            .on_close(move |_, _, cx| {
                let _ = closing.update(cx, |this, _| this.step = Step::Closed);
            })
            .child(view.clone())
    });
    form.update(cx, |this, _| this.dialog = Some(id));
}

impl Add {
    fn local(&self, cx: &App) -> bool {
        let value = self.source.read(cx).value();
        let source = value.trim();
        ["./", "../", "/", ".\\", "..\\", "\\\\"]
            .iter()
            .any(|prefix| source.starts_with(prefix))
            || source.as_bytes().get(1) == Some(&b':')
    }

    fn request(&self, cx: &App) -> Option<Request> {
        let text = |field: &Entity<InputState>| {
            let value = field.read(cx).value();
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        let source = text(&self.source)?;
        let path = match &self.step {
            Step::Choose { names, selected } => Some(names.get((*selected)?)?.clone()),
            Step::Source(_) if self.local(cx) => None,
            Step::Source(_) => text(&self.path),
            _ => return None,
        };
        let git_ref = if self.local(cx) {
            None
        } else {
            text(&self.git_ref)
        };
        Some(Request::new(
            self.target.spot.workspace.clone(),
            Action::Add {
                source,
                path,
                git_ref,
                origin: self.origin,
            },
        ))
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(request) = self.request(cx) else {
            return;
        };
        self.step = Step::Preparing;
        cx.notify();
        let target = self.target.clone();
        cx.spawn_in(window, async move |view, cx| {
            let answer = target.prepare(&request).await;
            let _ = view.update_in(cx, |this, window, cx| {
                if !matches!(this.step, Step::Preparing) {
                    return;
                }
                this.step = match answer {
                    Ok(Response::Select { names }) => Step::Choose {
                        names,
                        selected: None,
                    },
                    Ok(Response::Review { preview }) if preview.update.is_none() => {
                        let Some(id) = this.dialog else { return };
                        let origin = this.origin;
                        window.defer(cx, move |window, cx| {
                            window.close_dialog_by_id(id, cx);
                            review::change(target, request, origin, *preview, window, cx);
                        });
                        Step::Closed
                    }
                    Err(error) => Step::Source(Some(error.into())),
                    _ => Step::Source(Some(
                        format!(
                            "Update Rho on {} to add, update, or remove extensions here.",
                            target.label
                        )
                        .into(),
                    )),
                };
                window.refresh();
                cx.notify();
            });
        })
        .detach();
    }

    fn fields(&self, cx: &Context<'_, Self>) -> gpui_kit::Div {
        let busy = matches!(self.step, Step::Preparing);
        let field = |input: &Entity<InputState>, id: &'static str, label: &'static str| {
            v_flex().gap(space::PART).child(label).child(
                Input::new(input)
                    .id(id)
                    .aria_label(label)
                    .with_size(FIELD)
                    .disabled(busy),
            )
        };
        let mut body =
            v_flex()
                .gap(space::GROUP)
                .child(field(&self.source, "extension-source", "Source"));
        if let Some(project) = &self.project {
            let view = cx.weak_entity();
            body = body.child(
                v_flex().gap(space::PART).child("Applies to").child(
                    RadioGroup::vertical("extension-origin")
                        .selected_index(Some(usize::from(self.origin == Origin::Project)))
                        .disabled(busy)
                        .child(Radio::new("extension-user").label("All projects"))
                        .child(
                            Radio::new("extension-project")
                                .label("Only this project")
                                .child(
                                    div()
                                        .w_0()
                                        .min_w_full()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(project.display().to_string()),
                                ),
                        )
                        .on_click(move |ix, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.origin = if *ix == 0 {
                                    Origin::User
                                } else {
                                    Origin::Project
                                };
                                cx.notify();
                            });
                        }),
                ),
            );
        }
        if !self.local(cx) {
            let filled = [&self.path, &self.git_ref]
                .iter()
                .any(|input| !input.read(cx).value().trim().is_empty());
            let open = self.options || filled;
            let toggle = Button::new("extension-options")
                .ghost()
                .with_size(TOOL)
                .ml_neg_2()
                .icon(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .label("Options")
                .aria_expanded(open)
                .disabled(busy || filled)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.options = !this.options;
                    cx.notify();
                }));
            body = body.child(
                Collapsible::new()
                    .gap(space::SIBLING)
                    .open(open)
                    .child(h_flex().child(toggle))
                    .content(
                        v_flex()
                            .gap(space::GROUP)
                            .child(field(
                                &self.git_ref,
                                "extension-ref",
                                "Branch, tag, or commit",
                            ))
                            .child(field(&self.path, "extension-path", "Path in repository")),
                    ),
            );
        }
        body
    }
}

impl Render for Add {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let mut footer = DialogFooter::new();
        let body = if let Step::Choose { names, selected } = &self.step {
            let view = cx.weak_entity();
            footer = footer.child(
                Button::new("extension-back")
                    .ghost()
                    .label("Back")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.step = Step::Source(None);
                        window.refresh();
                        cx.notify();
                    })),
            );
            v_flex()
                .gap(space::SIBLING)
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.source.read(cx).value()),
                )
                .child(
                    RadioGroup::vertical("extension-choices")
                        .selected_index(*selected)
                        .children(names.iter().enumerate().map(|(i, name)| {
                            Radio::new(format!("extension-choice-{i}")).label(name.clone())
                        }))
                        .on_click(move |i, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                if let Step::Choose { selected, .. } = &mut this.step {
                                    *selected = Some(*i);
                                    cx.notify();
                                }
                            });
                        }),
                )
        } else {
            self.fields(cx)
        };
        let status = match &self.step {
            Step::Source(Some(error)) => {
                Some(div().text_color(cx.theme().danger).child(error.clone()))
            }
            Step::Preparing => Some(div().child("Preparing extension…")),
            _ => None,
        };
        v_flex()
            .gap(space::GROUP)
            .text_sm()
            .child(body)
            .children(status)
            .child(
                footer
                    .child(
                        Button::new("extension-cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("extension-continue")
                            .primary()
                            .label("Continue")
                            .disabled(self.request(cx).is_none())
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
    }
}
