//! A single control, compact until the editor has focus. The same choices
//! drive the label, the checks and the handoff question.
use crate::design::{BODY, GROUP, Icon, PART, SIBLING, SMALL, icon, ink, quiet};
use nsh_base::{SheetEvent, button, input, sheet, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{ModelPick, PermissionMode, Runtime, SessionSettings, Setting};

type Choices = Signal<Option<SessionSettings>>;

fn label(s: &SessionSettings) -> String {
    [
        s.mode.map(|m| m.label()),
        Some(s.model.label.as_str()),
        s.reasoning.map(|r| r.label()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

const SHIELD: f32 = 18.;
const CHEVRON: f32 = 13.;

fn summary_min(s: &SessionSettings) -> Points {
    let font = format!("{}px system-ui", SMALL.0 * font_scale());
    let measure = |text: &str| measure_text(&font, text);
    let part = |value: &str| measure(value) + measure("·") + PART * 2.;
    let model = &s.model.label;
    let truncated = format!("{model:.1}…");
    px(SHIELD + CHEVRON)
        + PART * 2.
        + s.mode.map_or(Points::ZERO, |m| part(m.label()))
        + measure(model).min(measure(&truncated))
        + s.reasoning.map_or(Points::ZERO, |r| part(r.label()))
}

pub(crate) fn picker(
    choices: Choices,
    focused: Signal<bool>,
    summary: impl Fn() -> bool + Copy + 'static,
    editor: ElementRef,
    choose: impl Fn(Setting) -> Option<ModelPick> + Copy + 'static,
) -> impl IntoElement {
    let showing = signal(false);
    let restore = signal(false);
    let width = signal(Points::ZERO);
    let active = move || choices.with(|s| s.is_some());
    let fits = move || {
        summary() && choices.with(|s| s.as_ref().is_some_and(|s| summary_min(s) <= width.get()))
    };
    let trigger = button()
        .test_id("settings-picker")
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width))
        .min_h(px(48.))
        .min_w(px(48.))
        .flex_row()
        .items_center()
        .gap(PART)
        .style_when(summary, |s| s.flex_1())
        .disabled(move || !active())
        .expanded(move || Some(showing.get()))
        .has_popup(true)
        .active(|s| s.opacity(0.65))
        .accessibility_label(move || {
            Some(SharedString::from(choices.with(|s| {
                s.as_ref()
                    .map_or_else(|| "Session settings".to_owned(), label)
            })))
        })
        .on_press_down(move || restore.set(focused.get_untracked()))
        .on_press(move || {
            if focused.get_untracked() {
                restore.set(true);
            }
            if !needs_probe(choices) {
                choose(Setting::OpenPicker);
            }
            editor.blur();
            showing.set(true);
        })
        .child(dynamic(move || {
            let bypass =
                choices.with(|s| s.as_ref().and_then(|s| s.mode) == Some(PermissionMode::Bypass));
            icon(
                if bypass {
                    Icon::ShieldOff
                } else {
                    Icon::Shield
                },
                SHIELD,
                quiet,
            )
        }))
        .child(when(fits, move || {
            dynamic(move || {
                let mut row = view()
                    .test_id("settings-label")
                    .gap(PART)
                    .flex_row()
                    .items_center()
                    .flex_shrink_1();
                if let Some((mode, model, level)) = choices.with(|s| {
                    s.as_ref()
                        .map(|s| (s.mode, s.model.label.clone(), s.reasoning))
                }) {
                    let part = |value: &'static str| text(value).text_size(SMALL).flex_shrink_0();
                    if let Some(mode) = mode {
                        row = row
                            .child(part(mode.label()).text_color(ink))
                            .child(part("·").text_color(ink));
                    }
                    row = row.child(
                        text(model)
                            .text_size(SMALL)
                            .text_color(quiet)
                            .flex_shrink_1()
                            .number_of_lines(1),
                    );
                    if let Some(level) = level {
                        row = row
                            .child(part("·").text_color(quiet))
                            .child(part(level.label()).text_color(quiet));
                    }
                }
                row
            })
        }))
        .child(icon(Icon::Open, CHEVRON, quiet));
    view()
        .style_when(summary, |s| s.flex_1())
        .child(trigger)
        .child(
            sheet()
                .open(move || Some(showing.get() && active()))
                .close_on_swipe(true)
                .accessibility_label("Session settings")
                .backdrop_style(|s| s.bg(crate::design::backdrop))
                .on_open_change(move |e: &SheetEvent| {
                    if let SheetEvent::OpenChange(next, _) = e {
                        showing.set(*next)
                    }
                })
                .on_close(move || {
                    showing.set(false);
                    if restore.get_untracked() {
                        editor.focus();
                    }
                    restore.set(false);
                })
                .child(when(showing, move || panel(choices, showing, choose))),
        )
}

fn heading(title: impl Into<SharedString>) -> impl IntoElement {
    text(title.into())
        .text_color(quiet)
        .text_size(SMALL)
        .font_weight(FontWeight::SEMIBOLD)
        .py(SIBLING)
}

fn choice(
    name: String,
    checked: bool,
    enabled: bool,
    action: impl Fn() + 'static,
) -> impl IntoElement {
    let bypass = name == "Bypass";
    button()
        .min_h(px(48.))
        .flex_row()
        .items_center()
        .gap(SIBLING)
        .active(|s| s.opacity(0.65))
        .disabled(!enabled)
        .selected(checked)
        .accessibility_label(name.clone())
        .on_press(action)
        .children(bypass.then(|| icon(Icon::ShieldOff, 18., ink)))
        .child(text(name).text_size(BODY).text_color(ink).flex_1())
        .children(checked.then(|| icon(Icon::Check, 20., || theme().primary)))
}

fn needs_probe(choices: Choices) -> bool {
    choices.with(|s| {
        s.as_ref().is_some_and(|s| {
            s.others.iter().any(|r| {
                r.runtime == Runtime::Antigravity && r.models.is_empty() && r.unavailable.is_none()
            })
        })
    })
}

fn panel(
    choices: Choices,
    showing: Signal<bool>,
    choose: impl Fn(Setting) -> Option<ModelPick> + Copy + 'static,
) -> impl IntoElement {
    let query = signal(String::new());
    let ask = signal(None::<(ModelPick, ModelPick)>);
    let searching = signal(false);
    let search = element_ref();
    let change = move |edit: Setting| {
        if let Some(from) = choose(edit.clone())
            && let Setting::Model { to, .. } = edit
        {
            search.blur();
            ask.set(Some((from, to)));
        } else {
            ask.set(None);
        }
    };
    let close = move || showing.set(false);
    effect(move || {
        if needs_probe(choices) {
            choose(Setting::LoadModels);
        }
    });
    let search_field = when(
        move || {
            choices.with(|s| {
                s.as_ref()
                    .is_some_and(|s| s.models.len() > 4 || !s.others.is_empty())
            })
        },
        move || {
            view()
                .flex_row()
                .items_center()
                .gap(SIBLING)
                .bg(|| theme().secondary)
                .rounded(GROUP)
                .px(GROUP)
                .child(icon(Icon::Search, 18., quiet))
                .child(
                    input()
                        .element_ref(&search)
                        .test_id("model-query")
                        .label("Search models")
                        .placeholder("Search models")
                        .placeholder_color(|| color(quiet()))
                        .caret_color(|| color(ink()))
                        .text_size(BODY)
                        .text_color(ink)
                        .flex_1()
                        .h(|| px(48.).max(BODY * font_scale() + GROUP))
                        .auto_capitalize(AutoCapitalize::None)
                        .return_key_type(ReturnKeyType::Search)
                        .value(query)
                        .on_change(move |s: &str| query.set(s.into()))
                        .on_focus(move || searching.set(true))
                        .on_blur(move || searching.set(false)),
                )
        },
    );
    let upper = dynamic(move || {
        let mut rows = view();
        let Some(s) = choices.get() else {
            return rows;
        };
        if searching.get() || ask.get().is_some() {
            return rows;
        }
        if !s.modes.is_empty() {
            rows = rows.child(heading("Mode"));
            for mode in s.modes {
                rows = rows.child(choice(
                    mode.label().into(),
                    Some(mode) == s.mode,
                    true,
                    move || change(Setting::Mode(mode)),
                ));
            }
        }
        if !s.levels.is_empty() {
            rows = rows.child(heading("Reasoning"));
            for levels in s.levels.chunks(2) {
                let mut pair = view().flex_row().gap(GROUP);
                for &level in levels {
                    pair = pair.child(view().flex_1().child(choice(
                        level.label().into(),
                        Some(level) == s.reasoning,
                        true,
                        move || change(Setting::Reasoning(level)),
                    )));
                }
                rows = rows.child(pair);
            }
        }
        rows
    });
    let models = dynamic(move || {
        let mut rows = view();
        let Some(s) = choices.get() else {
            return rows;
        };
        if let Some(error) = s.error {
            rows = rows.child(
                text(error)
                    .text_color(|| theme().destructive)
                    .text_size(SMALL),
            );
        }
        if let Some(next) = &s.switching {
            let status = if s.waiting {
                "After this turn"
            } else {
                "Switching"
            };
            rows = rows.child(
                text(format!("{status} · {}", next.label))
                    .text_size(SMALL)
                    .text_color(quiet),
            );
            if s.waiting {
                rows = rows.child(choice("Cancel switch".into(), false, true, move || {
                    change(Setting::CancelSwitch)
                }));
            }
        }
        let filter = query.get().trim().to_lowercase();
        let groups = std::iter::once((s.runtime.name().to_owned(), s.models, None)).chain(
            s.others
                .into_iter()
                .map(|r| (r.label, r.models, r.unavailable)),
        );
        for (name, models, why) in groups {
            let mut matches = models
                .into_iter()
                .filter(|m| {
                    m.label.to_lowercase().contains(&filter)
                        || name.to_lowercase().contains(&filter)
                })
                .peekable();
            if matches.peek().is_none() && !filter.is_empty() {
                continue;
            }
            rows = rows.child(heading(name.clone()));
            if let Some(reason) = why {
                rows = rows.child(text(reason).text_size(BODY).text_color(quiet));
                continue;
            }
            for model in matches {
                let current = model == s.model;
                rows = rows.child(choice(
                    model.label.clone(),
                    current,
                    !current && s.switching.is_none(),
                    move || {
                        change(Setting::Model {
                            to: model.clone(),
                            confirmed_from: None,
                        })
                    },
                ));
            }
        }
        if let Some(reason) = s.fixed {
            rows = rows
                .child(heading("Other runtimes"))
                .child(text(reason).text_color(quiet).text_size(BODY));
        }
        rows
    });
    let confirm = dynamic(move || {
        let mut body = view();
        if let Some((from, to)) = ask.get() {
            let Some(s) = choices.get() else {
                return body;
            };
            let target = s.destination(&to);
            let name = target.map_or(to.label.as_str(), |r| r.runtime.name());
            let action = if s.running {
                "Switch after turn"
            } else {
                "Switch"
            };
            let when = if s.running { "After this turn, " } else { "" };
            let warning = match (target, s.hidden_tools) {
                (Some(r), _) if s.one_way.contains(&r.runtime) => {
                    " You can’t switch back to Rho.".to_owned()
                }
                (Some(_), Some(left)) => {
                    format!(" {}’s tool calls no longer show in the chat.", left.name())
                }
                _ => String::new(),
            };
            let consequence = if target.is_some() && !s.summarizes {
                warning.trim().to_owned()
            } else {
                format!(
                    "{when}{} will get a summary, not the full conversation.{warning}",
                    to.label
                )
            };
            body = body
                .pt(GROUP)
                .child(
                    text(format!("Switch to {name}?"))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(BODY)
                        .text_color(ink),
                )
                .child(
                    text(consequence)
                        .text_color(quiet)
                        .text_size(BODY)
                        .py(GROUP),
                )
                .child(
                    button()
                        .min_h(px(48.))
                        .rounded(GROUP)
                        .bg(|| theme().primary)
                        .items_center()
                        .justify_center()
                        .accessibility_label(action)
                        .active(|s| s.opacity(0.65))
                        .on_press(move || {
                            change(Setting::Model {
                                to: to.clone(),
                                confirmed_from: Some(from.clone()),
                            });
                            if ask.get_untracked().is_none() {
                                close();
                            }
                        })
                        .child(
                            text(action)
                                .text_size(BODY)
                                .text_color(|| theme().primary_foreground),
                        ),
                )
                .child(
                    button()
                        .min_h(px(48.))
                        .items_center()
                        .justify_center()
                        .accessibility_label("Cancel")
                        .on_press(move || ask.set(None))
                        .child(
                            text("Cancel")
                                .text_size(BODY)
                                .text_color(|| theme().primary),
                        ),
                );
        }
        body
    });
    crate::design::sheet_body()
        .rounded_t(px(20.))
        .bg(|| theme().background)
        .px_4()
        .pt(SIBLING)
        .pb(|| safe_area().bottom + SIBLING)
        .max_h(|| window().height - safe_area().top - keyboard_height() - SIBLING)
        .child(
            view().items_center().child(
                view()
                    .w(px(40.))
                    .h(PART)
                    .rounded(px(2.))
                    .bg(|| theme().input),
            ),
        )
        .child(when(
            move || ask.get().is_none(),
            move || {
                view().flex_row().justify_end().child(
                    button()
                        .min_h(px(44.))
                        .min_w(px(48.))
                        .justify_center()
                        .accessibility_label("Done")
                        .test_id("settings-done")
                        .on_press(close)
                        .child(text("Done").text_size(BODY).text_color(|| theme().primary)),
                )
            },
        ))
        .child(
            scroll()
                .test_id("settings-list")
                .min_h(px(0.))
                .flex_shrink_1()
                .child(
                    view().child(confirm).child(upper).child(
                        view()
                            .style_when(move || ask.get().is_some(), |s| s.hidden())
                            .child(heading("Model"))
                            .child(search_field)
                            .child(models),
                    ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use crate::tests::phone;
    use nsh_core::prelude::*;
    use rho_mobile_core::FakeMachine;
    use std::time::Duration;

    /// A handoff inside Rho summarizes too, but only leaving Rho is irreversible.
    #[test]
    fn the_picker_confirms_the_destination_and_cancels_from_the_title() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_session("trail", "Plan the ridge walk");
        let mut app = phone(&desk, None);
        app.set_viewport(Size {
            width: px(390.),
            height: px(844.),
        })?;
        app.wait_for("label:Plan the ridge walk")?;
        app.press("label:Plan the ridge walk")?;
        app.wait_for("text:Small · Medium")?;
        app.type_text("id:composer", "flaky")?;
        app.press("id:send")?;
        app.wait_for("label:Stop")?;
        app.press("id:settings-picker")?;
        app.wait_for("label:Sonnet")?;
        app.scroll("id:settings-list", px(300.))?;
        app.press("label:Large")?;
        app.wait_for("text:After this turn, Large will get a summary, not the full conversation.")?;
        assert!(!app.screen().matches("id:settings-done")?);
        app.press("label:Cancel")?;
        app.scroll("id:settings-list", px(400.))?;
        app.press("label:Sonnet")?;
        app.wait_for("text:Switch to Claude Code?")?;
        app.wait_for("text:After this turn, Sonnet will get a summary, not the full conversation. You can’t switch back to Rho.")?;
        app.press("label:Switch after turn")?;
        app.wait_for_gone("label:Switch after turn", Duration::from_secs(5))?;
        app.wait_for("text:Small → Sonnet after turn")?;
        app.press("label:Cancel switch")?;
        app.wait_for("text:Small · Medium")?;
        Ok(())
    }

    /// A lead's sheet offers the way to Claude Code and back, each question
    /// saying what that way costs. Stop cancels a switch in between.
    #[test]
    fn a_lead_switches_runtime_and_stops_a_switch() -> Result<(), String> {
        let desk = FakeMachine::start_switching_leads();
        desk.save_lead("trail", "Plan the ridge walk");
        let mut app = phone(&desk, None);
        app.set_viewport(Size {
            width: px(390.),
            height: px(844.),
        })?;
        app.wait_for("label:Plan the ridge walk")?;
        app.press("label:Plan the ridge walk")?;
        app.wait_for("text:Small · Medium")?;
        app.type_text("id:composer", "move")?;
        app.press("id:send")?;
        app.wait_until("the reply", Duration::from_secs(5), |s| {
            desk.prompts("trail") == 1 && s.matches("label:Stop") == Ok(false)
        })?;

        desk.hold_model_switch("trail");
        app.press("id:settings-picker")?;
        app.wait_for("label:Sonnet")?;
        assert!(!app.screen().matches("text:Antigravity")?);
        app.scroll("id:settings-list", px(700.))?;
        app.press("label:Sonnet")?;
        app.wait_for("text:Sonnet will get a summary, not the full conversation.")?;
        app.press("label:Switch")?;
        app.wait_for("text:Handing off to Claude Code · Sonnet")?;
        app.wait_for("label:Stop")?;
        app.press("label:Stop")?;
        app.wait_for_gone(
            "text:Handing off to Claude Code · Sonnet",
            Duration::from_secs(5),
        )?;
        app.wait_for_gone("label:Stop", Duration::from_secs(5))?;

        app.press("id:settings-picker")?;
        app.wait_for("label:Sonnet")?;
        app.scroll("id:settings-list", px(700.))?;
        app.press("label:Sonnet")?;
        app.wait_for("label:Switch")?;
        app.press("label:Switch")?;
        app.wait_for("text:Sonnet")?;
        app.type_text("id:composer", "move")?;
        app.press("id:send")?;
        app.wait_until("Claude Code's reply", Duration::from_secs(5), |s| {
            desk.prompts("trail") == 2 && s.matches("label:Stop") == Ok(false)
        })?;
        app.press("id:settings-picker")?;
        app.wait_for("label:Small")?;
        app.press("label:Small")?;
        app.wait_for("text:Switch to Rho?")?;
        app.wait_for("text:Small will get a summary, not the full conversation. Claude Code’s tool calls no longer show in the chat.")?;
        app.press("label:Switch")?;
        app.wait_for("text:Small · Medium")?;
        Ok(())
    }

    #[test]
    fn focus_expands_the_picker_and_returns_after_a_choice() -> Result<(), String> {
        let desk = FakeMachine::start();
        desk.save_session("trails", "Plot a route");
        let mut app = phone(&desk, None);
        app.set_viewport(Size {
            width: px(393.),
            height: px(852.),
        })?;
        app.wait_for("label:Plot a route")?;
        app.press("label:Plot a route")?;
        app.wait_for("id:settings-picker")?;
        assert!(!app.screen().matches("id:settings-label")?);
        app.wait_for("text:Small · Medium")?;
        let compact = app.screen().layout("id:composer")?.unwrap().bounds.top();
        app.type_text("id:composer", "Include the ridge")?;
        app.wait_for("id:settings-label")?;
        assert!(app.screen().layout("id:composer")?.unwrap().bounds.top() < compact);
        app.set_environment("large text", |e| e.font_scale = 53. / 17.)?;
        app.wait_for_gone("id:settings-label", Duration::from_secs(5))?;
        assert!(app.screen().matches("label:Auto · Small · Medium")?);
        app.set_viewport(Size {
            width: px(844.),
            height: px(390.),
        })?;
        app.wait_for("id:settings-label")?;
        app.set_viewport(Size {
            width: px(393.),
            height: px(852.),
        })?;
        app.wait_for_gone("id:settings-label", Duration::from_secs(5))?;
        app.set_environment("keyboard", |e| {
            e.font_scale = 1.;
            e.keyboard_height = px(303.);
        })?;
        app.press("id:settings-picker")?;
        app.wait_for("text:Mode")?;
        app.press("label:Plan")?;
        app.press("label:High")?;
        app.press("id:settings-done")?;
        app.wait_for_gone("id:settings-done", Duration::from_secs(5))?;
        app.wait_for("id:settings-label")?;
        app.wait_for("text:Small · High")?;
        let bounds = |name| app.screen().layout(name).unwrap().unwrap().bounds;
        let model = bounds("text:Small");
        let left = model.left() - bounds("text:Plan").right();
        let right = bounds("text:High").left() - model.right();
        assert!(left > px(0.) && left == right, "{left:?} vs {right:?}");
        app.press_char("!")?;
        assert_eq!(
            app.screen().input_text("id:composer")?,
            Some("Include the ridge!")
        );
        app.press("label:Back")?;
        app.wait_for("label:Plot a route")?;
        app.press("label:Plot a route")?;
        app.wait_for("id:settings-picker")?;
        assert!(!app.screen().matches("id:settings-label")?);
        assert_eq!(
            app.screen().input_text("id:composer")?,
            Some("Include the ridge!")
        );
        Ok(())
    }
}
