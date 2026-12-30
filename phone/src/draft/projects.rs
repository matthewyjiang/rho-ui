use super::*;
use crate::design::{GROUP, PART, SIBLING};
use nsh_base::{SheetEvent, input, sheet};
use std::{collections::HashMap, path::Path};

type Offers = Signal<HashMap<String, Result<StartChoices, String>>>;

impl Draft {
    pub(super) fn projects(self, showing: Signal<bool>, editor: ElementRef) -> impl IntoElement {
        let offers: Offers = signal(HashMap::new());
        let machines = self.live.machines();
        effect(move || {
            for row in machines.get() {
                let id = row.saved.id;
                if row.state != ConnectionState::Connected {
                    continue;
                }
                let client = self.live.client.get();
                spawn(async move {
                    let choices = client.start_choices(&id).await.map_err(|e| e.to_string());
                    offers.update(|map| {
                        map.insert(id, choices);
                    });
                });
            }
        });
        effect(move || {
            let rows = machines.get();
            let map = offers.get();
            if self.destination.get().is_some() || self.locked() {
                return;
            }
            let filter = self.filter.get();
            let connected = rows
                .iter()
                .filter(|r| r.state == ConnectionState::Connected);
            if connected.clone().any(|r| !map.contains_key(&r.saved.id)) {
                return;
            }
            let best = connected.filter_map(|row| {
                let id = &row.saved.id;
                let choices = map.get(id)?.as_ref().ok()?;
                let preferred = choices.projects.iter().find(|p| matches!(&filter, Some(Filter::Project(name)) if name == &p.name));
                let project = preferred.or_else(|| choices.projects.first());
                let matched = preferred.is_some() || matches!(&filter, Some(Filter::Machine { id: selected, .. }) if selected == id);
                Some(((matched, project.is_some(), project.and_then(|p| p.used)), &row.saved, project, choices))
            }).max_by_key(|(rank, ..)| *rank);
            if let Some((_, machine, project, choices)) = best {
                let Some(pairing) = self.live.client.get().machine_pairing(&machine.id) else {
                    return;
                };
                self.select(
                    Destination {
                        pairing,
                        machine: machine.id.clone(),
                        label: machine.label.clone(),
                        supports_lead: choices.home.is_some(),
                        projects: project.cloned().into_iter().collect(),
                    },
                    choices,
                );
            }
        });
        let open = move || {
            editor.blur();
            showing.set(true);
        };
        view()
            .px_4()
            .child(dynamic(move || {
                let target = self.destination.get();
                let rows = machines.get();
                let machine = rows
                    .iter()
                    .find(|r| target.as_ref().is_some_and(|d| d.machine == r.saved.id));
                let mut error = self.error.get();
                if let Some(row) = machine.filter(|r| r.state != ConnectionState::Connected) {
                    error = format!("{} is offline", row.saved.label);
                } else if target.is_none() {
                    if rows.iter().all(|r| r.state != ConnectionState::Connected) {
                        error = "Offline".into();
                    } else if let Some(reason) =
                        offers.with(|map| map.values().find_map(|r| r.as_ref().err().cloned()))
                    {
                        error = reason;
                    }
                }
                let mut row = view().flex_row().items_center().gap(SIBLING);
                let pick = button()
                    .test_id("project")
                    .min_h(px(44.))
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .gap(SIBLING)
                    .active(|s| s.opacity(0.65))
                    .disabled(self.busy)
                    .on_press(open);
                if let Some(d) = &target
                    && self.pending.with(Option::is_some)
                    && (!self.busy.get()
                        || machine.is_none_or(|row| row.state != ConnectionState::Connected))
                {
                    let waiting = format!("Waiting for {}", d.label);
                    return row.child(
                        pick.accessibility_label(waiting.clone())
                            .child(status(waiting))
                            .child(icon(Icon::Open, 14., quiet)),
                    );
                }
                if !error.is_empty() {
                    return row.child(
                        pick.accessibility_label(error.clone())
                            .child(icon(Icon::Failed, 18., || theme().destructive))
                            .child(
                                text(error)
                                    .flex_shrink_1()
                                    .text_color(|| theme().destructive)
                                    .text_size(SMALL),
                            )
                            .child(icon(Icon::Open, 14., quiet)),
                    );
                }
                let projects = target.map(|d| d.projects).unwrap_or_default();
                let names = if projects.is_empty() {
                    "Project".into()
                } else {
                    projects
                        .iter()
                        .map(|p| p.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let label = machine.map(|r| r.saved.label.clone()).unwrap_or_default();
                let compact = rows.len() > 1 && window().width < px(320.) * font_scale();
                let mut pick = pick
                    .accessibility_label(format!("{names} · {label}"))
                    .children(projects.first().filter(|_| !compact).map(|p| {
                        crate::rows::project_mark(
                            self.live,
                            &p.name,
                            machine.map(|row| (row.saved.id.as_str(), p.path.as_str())),
                        )
                    }))
                    .child(short(names));
                if rows.len() > 1 && machine.is_some() {
                    pick = pick
                        .child(icon(Icon::Laptop, 16., quiet))
                        .child(short(label));
                }
                row = row.child(pick.child(icon(Icon::Open, 14., quiet)));
                if !self.lead.get()
                    && let Some(project) = projects.first()
                {
                    let project_git = project.git;
                    let worktree = self.worktree.get();
                    let title = if worktree {
                        "New worktree"
                    } else {
                        "In folder"
                    };
                    let color = move || if worktree { theme().primary } else { quiet() };
                    row = row.child(
                        button()
                            .min_h(px(44.))
                            .flex_row()
                            .items_center()
                            .gap(PART)
                            .active(|s| s.opacity(0.65))
                            .disabled(move || self.locked() || !project_git)
                            .accessibility_label(title)
                            .on_press(move || self.worktree.set(!worktree))
                            .child(icon(
                                if worktree { Icon::Branch } else { Icon::Folder },
                                18.,
                                color,
                            ))
                            .children(
                                (!compact).then(|| text(title).text_size(SMALL).text_color(color)),
                            )
                            .min_w(px(44.))
                            .justify_center(),
                    );
                }
                row
            }))
            .child(
                sheet()
                    .open(move || Some(showing.get()))
                    .close_on_swipe(true)
                    .accessibility_label("Project")
                    .backdrop_style(|s| s.bg(crate::design::backdrop))
                    .on_open_change(move |e: &SheetEvent| {
                        if let SheetEvent::OpenChange(next, _) = e {
                            showing.set(*next);
                        }
                    })
                    .on_close(move || {
                        showing.set(false);
                        editor.focus();
                    })
                    .child(when(showing, move || self.sheet(offers, showing))),
            )
    }

    fn excluded(self, machine: &str) -> bool {
        self.attachments.uncertain()
            || self.pending.with(Option::is_some)
                && self
                    .destination
                    .with(|d| d.as_ref().is_some_and(|d| d.machine == machine))
    }

    fn sheet(self, offers: Offers, showing: Signal<bool>) -> impl IntoElement {
        let query = signal(String::new());
        let folder = signal(None::<(String, Option<String>)>);
        let browser = resource(
            move || folder.get(),
            move |(id, path), _| async move {
                self.live
                    .client
                    .get()
                    .folders(&id, path)
                    .await
                    .map_err(|e| e.to_string())
            },
        );
        let choose = move |machine: String, project: Project| {
            let Some(Ok(choices)) = offers.with(|map| map.get(&machine).cloned()) else {
                return;
            };
            let mut projects = self
                .destination
                .get()
                .filter(|d| self.lead.get() && d.machine == machine)
                .map(|d| d.projects)
                .unwrap_or_default();
            if let Some(index) = projects.iter().position(|p| p.path == project.path) {
                projects.remove(index);
            } else {
                projects.push(project);
            }
            let Some(label) = self.live.machines().with(|rows| {
                rows.iter()
                    .find(|r| r.saved.id == machine)
                    .map(|r| r.saved.label.clone())
            }) else {
                return;
            };
            let Some(pairing) = self.live.client.get().machine_pairing(&machine) else {
                return;
            };
            if self.busy.get() || self.excluded(&machine) {
                return;
            }
            self.pending.set(None);
            self.select(
                Destination {
                    pairing,
                    label,
                    machine,
                    projects,
                    supports_lead: choices.home.is_some(),
                },
                &choices,
            );
            folder.set(None);
            if !self.lead.get() {
                showing.set(false);
            }
        };
        let browse = move |id| {
            dismiss_keyboard();
            folder.set(Some((id, None)));
        };
        let back = move || folder.set(None);
        crate::design::sheet_body()
            .rounded_t(px(20.))
            .bg(|| theme().background)
            .px_4()
            .pt(SIBLING)
            .pb(|| safe_area().bottom + SIBLING)
            .max_h(|| window().height - safe_area().top - keyboard_height() - SIBLING)
            .child(
                view()
                    .self_center()
                    .w(px(40.))
                    .h(PART)
                    .rounded(px(2.))
                    .bg(|| theme().input),
            )
            .child(dynamic(move || {
                let rows = self.live.machines().get();
                let mut body = view().min_h(px(0.)).flex_shrink_1();
                let mut header = view().flex_row().items_center().gap(GROUP).min_h(px(56.));
                let mut list = view();
                if let Some((id, path)) = folder.get() {
                    let home = offers.with(|map| map.get(&id)?.as_ref().ok()?.home.clone());
                    let name = rows
                        .iter()
                        .find(|m| m.saved.id == id)
                        .map(|r| r.saved.label.clone())
                        .unwrap_or_default();
                    let parent = path
                        .as_deref()
                        .filter(|path| Some(*path) != home.as_deref())
                        .and_then(|p| Path::new(p).parent())
                        .map(|p| p.display().to_string());
                    let machine = id.clone();
                    let title = relative(
                        path.as_deref().or(home.as_deref()).unwrap_or(""),
                        home.as_deref(),
                    );
                    header = header
                        .child(
                            button()
                                .accessibility_label("Back to projects")
                                .min_h(px(44.))
                                .min_w(px(44.))
                                .active(|s| s.opacity(0.65))
                                .justify_center()
                                .on_press(move || {
                                    if let Some(parent) = &parent {
                                        folder.set(Some((machine.clone(), Some(parent.clone()))));
                                    } else {
                                        back();
                                    }
                                })
                                .child(icon(Icon::Back, 20., ink)),
                        )
                        .child(heading(title))
                        .child(icon(Icon::Laptop, 16., quiet))
                        .child(short(name));
                    body = body.child(header);
                    if browser.loading() {
                        return body.child(status("Loading…"));
                    }
                    if let Some(error) = browser.error() {
                        return body.child(status(error));
                    }
                    let Some(folders) = browser.get() else {
                        return body;
                    };
                    for sub in folders.subfolders {
                        let machine = id.clone();
                        list = list.child(
                            button()
                                .accessibility_label(sub.name.clone())
                                .min_h(px(52.))
                                .flex_row()
                                .items_center()
                                .gap(GROUP)
                                .active(|s| s.opacity(0.65))
                                .on_press(move || {
                                    folder.set(Some((machine.clone(), Some(sub.path.clone()))))
                                })
                                .child(icon(Icon::Folder, 18., quiet))
                                .child(text(sub.name).text_size(BODY).text_color(ink).flex_1())
                                .child(icon(Icon::Folded, 16., quiet)),
                        );
                    }
                    let use_folder = format!("Use {}", folders.project.name);
                    return body
                        .child(scroll().min_h(px(0.)).flex_shrink_1().child(list))
                        .child(
                            button()
                                .accessibility_label(use_folder.clone())
                                .min_h(px(48.))
                                .rounded(GROUP)
                                .bg(|| theme().primary)
                                .justify_center()
                                .items_center()
                                .active(|s| s.opacity(0.65))
                                .on_press(move || choose(id.clone(), folders.project.clone()))
                                .child(
                                    text(use_folder)
                                        .text_size(BODY)
                                        .text_color(|| theme().primary_foreground),
                                ),
                        );
                }
                header = header.child(heading("Project".into()));
                let map = offers.get();
                let selected = self.destination.get();
                let mut projects = Vec::new();
                for row in &rows {
                    let id = row.saved.id.clone();
                    if self.excluded(&id) {
                        continue;
                    }
                    let Some(Ok(choices)) = map.get(&id) else {
                        continue;
                    };
                    if self.lead.get() && choices.home.is_none() {
                        continue;
                    }
                    if choices.home.is_some() && row.state == ConnectionState::Connected {
                        let action = if rows.len() == 1 {
                            "Browse".into()
                        } else {
                            format!("Browse {}", row.saved.label)
                        };
                        let button = button()
                            .min_h(px(48.))
                            .accessibility_label(action.clone())
                            .flex_row()
                            .items_center()
                            .gap(SIBLING)
                            .active(|s| s.opacity(0.65))
                            .on_press(move || browse(id.clone()))
                            .child(icon(Icon::Folder, 18., || theme().primary))
                            .child(text(action).text_size(BODY).text_color(|| theme().primary));
                        if rows.len() == 1 {
                            header = header.child(button);
                        } else {
                            list = list.child(button);
                        }
                    }
                    let extra = selected
                        .iter()
                        .filter(|d| d.machine == row.saved.id)
                        .flat_map(|d| &d.projects)
                        .filter(|p| !choices.projects.iter().any(|other| other.path == p.path));
                    for project in choices.projects.iter().chain(extra) {
                        projects.push((
                            row.saved.clone(),
                            row.state == ConnectionState::Connected,
                            choices.home.clone(),
                            project.clone(),
                        ));
                    }
                }
                if self.lead.get() {
                    header = header.child(
                        button()
                            .min_h(px(44.))
                            .min_w(px(44.))
                            .accessibility_label("Done")
                            .active(|s| s.opacity(0.65))
                            .justify_center()
                            .on_press(move || showing.set(false))
                            .child(text("Done").text_size(BODY).text_color(|| theme().primary)),
                    );
                }
                body = body.child(header);
                if projects.len() > 4 {
                    body = body.child(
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
                                    .test_id("project-query")
                                    .label("Search projects")
                                    .placeholder("Search projects")
                                    .placeholder_color(|| color(quiet()))
                                    .caret_color(|| color(ink()))
                                    .text_size(BODY)
                                    .text_color(ink)
                                    .flex_1()
                                    .h(|| px(48.).max(BODY * font_scale() + GROUP))
                                    .auto_capitalize(AutoCapitalize::None)
                                    .value(query)
                                    .on_change(move |s: &str| query.set(s.into())),
                            ),
                    );
                }
                projects.sort_by_key(|(_, _, _, p)| std::cmp::Reverse(p.used));
                body.child(
                    scroll()
                        .min_h(px(0.))
                        .flex_shrink_1()
                        .child(dynamic(move || {
                            let mut matches = view();
                            let mut first = true;
                            let search = query.get().to_lowercase();
                            for (saved, online, home, project) in &projects {
                                if !project.path.to_lowercase().contains(&search)
                                    && !saved.label.to_lowercase().contains(&search)
                                {
                                    continue;
                                }
                                if first && search.is_empty() && project.used.is_some() {
                                    matches =
                                        matches.child(view().pt(GROUP).child(status("Recent")));
                                }
                                first = false;
                                let machine = saved.id.clone();
                                let checked = selected.as_ref().is_some_and(|d| {
                                    d.machine == machine
                                        && d.projects.iter().any(|p| p.path == project.path)
                                });
                                let parent = Path::new(&project.path)
                                    .parent()
                                    .and_then(Path::to_str)
                                    .unwrap_or("");
                                let subtitle = format!(
                                    "{}  ·  {}",
                                    saved.label,
                                    if *online {
                                        relative(parent, home.as_deref())
                                    } else {
                                        "Offline".into()
                                    }
                                );
                                let target = (*project).clone();
                                matches = matches.child(
                                    button()
                                        .accessibility_label(format!(
                                            "{} · {}",
                                            project.name, saved.label
                                        ))
                                        .selected(checked)
                                        .min_h(px(64.))
                                        .flex_row()
                                        .items_center()
                                        .gap(SIBLING)
                                        .active(|s| s.opacity(0.65))
                                        .on_press(move || choose(machine.clone(), target.clone()))
                                        .child(crate::rows::project_mark(
                                            self.live,
                                            &project.name,
                                            Some((&saved.id, &project.path)),
                                        ))
                                        .child(
                                            view()
                                                .flex_1()
                                                .child(
                                                    text(project.name.clone())
                                                        .text_size(BODY)
                                                        .text_color(ink),
                                                )
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .gap(PART)
                                                        .items_center()
                                                        .child(icon(Icon::Laptop, 14., quiet))
                                                        .child(status(subtitle)),
                                                ),
                                        )
                                        .children(
                                            checked.then(|| {
                                                icon(Icon::Check, 18., || theme().primary)
                                            }),
                                        ),
                                );
                            }
                            matches
                        }))
                        .child(list),
                )
            }))
    }
}

fn relative(path: &str, home: Option<&str>) -> String {
    home.and_then(|h| Path::new(path).strip_prefix(h).ok())
        .map_or_else(
            || path.into(),
            |rest| Path::new("~").join(rest).display().to_string(),
        )
}

fn heading(title: String) -> impl IntoElement {
    text(title)
        .flex_1()
        .text_size(BODY)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink)
}
fn status(title: impl Into<String>) -> impl IntoElement {
    text(title.into())
        .text_size(SMALL)
        .text_color(quiet)
        .flex_shrink_1()
}

fn short(name: String) -> impl IntoElement {
    let width = signal(Points::ZERO);
    let font = move || format!("{}px sans-serif", SMALL.0 * font_scale());
    let intrinsic = name.clone();
    let name_for_min = name.clone();
    view()
        .w(move || measure_text(&font(), &intrinsic) + px(2.))
        .flex_shrink_1()
        .min_w(move || measure_text(&font(), "…XX").min(measure_text(&font(), &name_for_min)))
        .on_layout(move |frame: &Bounds<Points>| width.set(frame.size.width))
        .child(
            text(move || {
                let font = format!("{}px sans-serif", SMALL.0 * font_scale());
                if width.get() == Points::ZERO || measure_text(&font, &name) <= width.get() {
                    return name.clone();
                }
                let chars: Vec<char> = name.chars().collect();
                let mut label = String::from("…");
                for count in 1..chars.len() {
                    let next = format!(
                        "{}…{}",
                        chars[..count / 2].iter().collect::<String>(),
                        chars[chars.len() - count.div_ceil(2)..]
                            .iter()
                            .collect::<String>()
                    );
                    if measure_text(&font, &next) > width.get() {
                        break;
                    }
                    label = next;
                }
                label
            })
            .text_size(SMALL)
            .text_color(quiet)
            .number_of_lines(1),
        )
}
