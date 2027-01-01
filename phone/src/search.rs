//! Floating home controls. Cancel ends title search, not the selected filter.

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::design::{
    BODY, GROUP, Icon, PART, SIBLING, SMALL, chat_fill, icon, ink, on_primary, quiet,
};
use crate::live::Live;
#[derive(Clone, PartialEq)]
pub enum Filter {
    Machine { id: String, label: String },
    Project(String),
}
impl Filter {
    fn label(self) -> String {
        match self {
            Self::Machine { label, .. } | Self::Project(label) => label,
        }
    }
}

const HEIGHT: Points = px(48.0);

fn field_height() -> Points {
    HEIGHT.max(px(22.) * font_scale() + px(26.))
}

/// The home list reserves this much, so its last row can scroll fully above
/// Search. Large type stacks Filter and Cancel, which is taller than the
/// idle bar; the list keeps that room so opening Search does not cover a row.
pub(crate) fn overlay_height() -> Points {
    let field = field_height();
    let bar = if font_scale() > 1.3 {
        field + SIBLING + field
    } else {
        field.max(HEIGHT)
    };
    let below = if keyboard_height() > px(0.) {
        px(10.)
    } else {
        safe_area().bottom
    };
    px(24.) + bar + below
}

pub fn controls(
    query: Signal<String>,
    filter: Signal<Option<Filter>>,
    new: impl Fn() + Copy + 'static,
    height: Signal<Points>,
) -> impl IntoElement {
    let searching = signal(false);
    let showing = signal(false);
    view()
        .absolute()
        .pointer_events(PointerEvents::BoxNone)
        .left(px(0.0))
        .right(px(0.0))
        .bottom(keyboard_height)
        .on_layout(move |frame: &Bounds<Points>| height.set(frame.size.height))
        .child(
            view()
                .h(px(24.))
                .bg_linear(deg(180.))
                .gradient_from(|| theme().background.opacity(0.))
                .gradient_to(|| theme().background),
        )
        .child(
            view()
                .bg(|| theme().background)
                .pl(|| safe_area().left + GROUP)
                .pr(|| safe_area().right + GROUP)
                .pb(|| {
                    if keyboard_height() > px(0.) {
                        px(10.)
                    } else {
                        safe_area().bottom
                    }
                })
                .child(
                    when(
                        move || searching.get(),
                        move || editor(query, filter, searching, showing),
                    )
                    .otherwise(move || {
                        view()
                            .flex_row()
                            .items_center()
                            .gap(SIBLING)
                            .child(
                                card()
                                    .flex_1()
                                    .child(
                                        button()
                                            .accessibility_label("Search")
                                            .flex_1()
                                            .min_h(field_height)
                                            .flex_row()
                                            .items_center()
                                            .pl(px(14.))
                                            .gap(GROUP)
                                            .active(|s| s.opacity(0.7))
                                            .on_press(move || searching.set(true))
                                            .child(icon(Icon::Search, 20.0, quiet))
                                            .child(
                                                text(move || {
                                                    SharedString::from(
                                                        filter
                                                            .get()
                                                            .map(Filter::label)
                                                            .unwrap_or_else(|| "Search".into()),
                                                    )
                                                })
                                                .flex_1()
                                                .text_size(BODY)
                                                .line_height(px(22.))
                                                .truncate()
                                                .text_color(move || {
                                                    if filter.get().is_some() {
                                                        ink()
                                                    } else {
                                                        quiet()
                                                    }
                                                }),
                                            ),
                                    )
                                    .child(when(
                                        move || filter.get().is_some(),
                                        move || clear("Clear filter", move || filter.set(None)),
                                    )),
                            )
                            .child(
                                button()
                                    .accessibility_label("New session")
                                    .size(HEIGHT)
                                    .rounded(HEIGHT * 0.5)
                                    .bg(|| theme().primary)
                                    .items_center()
                                    .justify_center()
                                    .active(|s| s.opacity(0.7))
                                    .on_press(new)
                                    .child(icon(Icon::Edit, 22., on_primary)),
                            )
                    }),
                ),
        )
        .child(crate::panel(showing, "Filter", choices(filter, showing)))
}

fn card() -> View {
    view()
        .flex_row()
        .items_center()
        .rounded(px(24.))
        .bg(chat_fill)
}

fn clear(label: &'static str, action: impl Fn() + 'static) -> impl IntoElement {
    button()
        .accessibility_label(label)
        .size(px(44.))
        .items_center()
        .justify_center()
        .active(|s| s.opacity(0.7))
        .on_press(action)
        .child(
            image(asset!("icons/circle-x.svg"))
                .size(px(17.0))
                .tint_color(quiet),
        )
}

fn editor(
    query: Signal<String>,
    filter: Signal<Option<Filter>>,
    searching: Signal<bool>,
    showing: Signal<bool>,
) -> impl IntoElement {
    let field = element_ref();
    let line = computed(|| {
        let font = format!("{}px system-ui", BODY.0 * font_scale());
        nsh_core::element::text_metrics(&font, "Search").height
    });
    dynamic(move || {
        let stacked = font_scale() > 1.3;
        untracked(|| {
            let layout = if stacked {
                view()
            } else {
                view().flex_row().items_center()
            };
            let search = card().flex_col();
            let search = if stacked { search } else { search.flex_1() };
            layout
                .gap(SIBLING)
                .child(
                    search
                        .child(when(
                            move || filter.get().is_some(),
                            move || {
                                view()
                                    .w_full()
                                    .flex_row()
                                    .items_center()
                                    .pl(px(14.))
                                    .child(
                                        text(move || {
                                            SharedString::from(
                                                filter.get().map(Filter::label).unwrap_or_default(),
                                            )
                                        })
                                        .flex_1()
                                        .text_size(SMALL)
                                        .line_height(px(20.))
                                        .truncate()
                                        .text_color(ink),
                                    )
                                    .child(clear("Clear filter", move || filter.set(None)))
                            },
                        ))
                        .child(
                            view()
                                .w_full()
                                .flex_row()
                                .items_center()
                                .pl(px(14.0))
                                .gap(GROUP)
                                .child(icon(Icon::Search, 20.0, quiet))
                                .child(
                                    input()
                                        .element_ref(&field)
                                        .test_id("search-input")
                                        .label("Search")
                                        .auto_focus(true)
                                        .auto_capitalize(AutoCapitalize::None)
                                        .return_key_type(ReturnKeyType::Search)
                                        .value(query)
                                        .on_change(move |s: &str| query.set(s.to_owned()))
                                        .placeholder("Search")
                                        .placeholder_color(|| color(quiet()))
                                        .caret_color(|| color(theme().primary))
                                        .flex_1()
                                        .min_w(px(0.))
                                        .h(field_height)
                                        .py(move || (field_height() - line.get()).max(px(0.)) * 0.5)
                                        .text_size(BODY)
                                        .text_color(ink),
                                )
                                .child(when(
                                    move || query.with(|s| !s.is_empty()),
                                    move || {
                                        clear("Clear search", move || {
                                            query.set(String::new());
                                            field.commit_composition();
                                            field.focus();
                                        })
                                    },
                                )),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(SIBLING)
                        .child(
                            card().child(
                                button()
                                    .accessibility_label("Filter")
                                    .w(field_height)
                                    .h(field_height)
                                    .items_center()
                                    .justify_center()
                                    .active(|s| s.opacity(0.7))
                                    .on_press(move || {
                                        field.blur();
                                        showing.set(true);
                                    })
                                    .child(
                                        image(asset!("search/list-filter.svg"))
                                            .size(px(20.))
                                            .flex_shrink_0()
                                            .tint_color(ink),
                                    ),
                            ),
                        )
                        .child(
                            card().child(
                                button()
                                    .accessibility_label("Cancel")
                                    .min_h(field_height)
                                    .min_w(px(44.0))
                                    .px(GROUP)
                                    .items_center()
                                    .justify_center()
                                    .active(|s| s.opacity(0.7))
                                    .on_press(move || {
                                        query.set(String::new());
                                        field.blur();
                                        searching.set(false);
                                    })
                                    .child(
                                        text("Cancel")
                                            .line_height(px(22.))
                                            .text_size(BODY)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(ink)
                                            .number_of_lines(1),
                                    ),
                            ),
                        ),
                )
        })
    })
}

fn choices(filter: Signal<Option<Filter>>, showing: Signal<bool>) -> impl IntoElement {
    let live = use_context::<Live>().unwrap();
    dynamic(move || {
        let machines = live.machines().with(|rows| {
            rows.iter()
                .map(|r| Filter::Machine {
                    id: r.saved.id.clone(),
                    label: r.saved.label.clone(),
                })
                .collect::<Vec<_>>()
        });
        let projects = live.sessions.with(|s| {
            s.rows
                .iter()
                .flat_map(|row| row.projects.iter().cloned())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(Filter::Project)
                .collect()
        });
        let mut rows = view();
        for (title, names) in [("Machines", machines), ("Projects", projects)] {
            rows = rows.child(
                text(title)
                    .pt(GROUP)
                    .text_size(SMALL)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(quiet),
            );
            for choice in names {
                let name = choice.clone().label();
                let value = choice.clone();
                let selected = move || filter.with(|f| f.as_ref() == Some(&value));
                rows = rows.child(
                    button()
                        .accessibility_label(name.clone())
                        .selected(selected.clone())
                        .min_h(|| px(48.0).max(BODY * font_scale() + GROUP))
                        .py(PART)
                        .flex_row()
                        .items_center()
                        .gap(SIBLING)
                        .active(|s| s.opacity(0.7))
                        .on_press(move || {
                            filter.set(Some(choice.clone()));
                            showing.set(false);
                        })
                        .child(
                            text(name)
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(BODY)
                                .text_color(ink),
                        )
                        .child(when(selected, || {
                            icon(Icon::Check, 20.0, || theme().primary)
                        })),
                );
            }
        }
        scroll()
            .max_h(|| window().height * 0.6)
            .child(rows.pb(GROUP))
    })
}
