//! The projects a lead's draft picks for its lead. A lead reaches only
//! folders on its own machine, so each pick lands on the draft's machine:
//! a checkout picked there as itself, one picked on another machine as
//! its project's checkout here, the most recently used if there are
//! several. A pick whose project this machine lacks is missing: it stays
//! picked, so that switching back finds it, but the lead doesn't get it.
//! Where the picks land is worked out whenever it is needed, from the
//! picks and the user's projects as they are then ([`LeadPicks::land`]).

use std::fmt::Write as _;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    label::Label,
    list::{ListItem, ListState},
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    accesskit::Toggled, div, rems, App, Context, Entity, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window,
};

use super::{checkbox, newest_checkout, Candidate, ProjectList, ProjectPicker, Tone};
use crate::design::{space, TOOL};
use crate::{
    badge::Badge,
    cloning::Source,
    design::{pill, Pill as _},
    machines::{MachineId, Place},
    workspaces::Workspaces,
};

/// The element ID of the row that says a lead's machine has no projects.
pub(super) const NONE_HERE_ID: &str = "project-none-here";

/// The warning tint of what the lead won't get: the note above the list,
/// and each missing project's row in it, alike.
const MISSING_FILL: f32 = 0.07;
const MISSING_BORDER: f32 = 0.3;

/// The element ID of a lead's pick that the draft's machine lacks, named
/// for the checkout `place` it was picked as:
/// `project-missing-<machine>:<path>`.
pub(super) fn missing_id(place: &Place) -> SharedString {
    format!("project-missing-{}:{}", place.machine, place.path.display()).into()
}

/// Where one pick lands on a machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Landed {
    /// On the checkout at this index into the workspaces.
    At(usize),
    /// Nowhere: the machine holds no checkout of its project.
    Missing,
}

/// Lands `pick` on `machine`, among `candidates`, the user's projects.
fn land(pick: Candidate<'_>, machine: &MachineId, candidates: &[Candidate<'_>]) -> Landed {
    if pick.machine == machine {
        return Landed::At(pick.ix);
    }
    newest_checkout(pick.key, machine, candidates).map_or(Landed::Missing, Landed::At)
}

/// A lead's draft's picks, on the machine its lead will run on.
pub(super) struct LeadPicks {
    machine: MachineId,
    /// Each pick, by its index into the workspaces, as it was picked: a
    /// checkout of one of the user's projects, on any machine, in the
    /// order picked.
    picked: Vec<usize>,
    /// The folders an earlier lead worked in, which needn't be the user's
    /// projects, for the lead that goes on from it.
    given: Vec<usize>,
}

impl LeadPicks {
    /// None yet, on `machine`.
    pub(super) fn new(machine: MachineId) -> Self {
        Self {
            machine,
            picked: Vec::new(),
            given: Vec::new(),
        }
    }

    pub(super) fn machine(&self) -> &MachineId {
        &self.machine
    }

    /// Moves the picks to `machine`, where they land from then on.
    pub(super) fn set_machine(&mut self, machine: MachineId) {
        self.machine = machine;
    }

    /// Where the picks land on the machine, among `known`, the user's
    /// projects.
    pub(super) fn land(&self, workspaces: &Workspaces, known: &[usize]) -> Landing {
        self.land_on(&self.machine, workspaces, known)
    }

    /// Where the picks would land on `machine`, as its menu item says.
    pub(super) fn land_on(
        &self,
        machine: &MachineId,
        workspaces: &Workspaces,
        known: &[usize],
    ) -> Landing {
        let mut candidates = Candidate::all(known, workspaces);
        candidates.extend(
            self.given_besides(known)
                .map(|ix| Candidate::of(ix, workspaces)),
        );
        let pairs = self
            .picked
            .iter()
            .map(|&pick| {
                let landed = land(Candidate::of(pick, workspaces), machine, &candidates);
                (pick, landed)
            })
            .collect();
        Landing { pairs }
    }

    /// Checks the checkout at `ix`, on the machine, or unchecks it: unpicks
    /// every pick that lands on it.
    pub(super) fn toggle(&mut self, ix: usize, landing: &Landing) {
        if landing.reaches(ix) {
            self.picked
                .retain(|&pick| landing.at(pick) != Some(Landed::At(ix)));
        } else {
            self.picked.push(ix);
        }
    }

    /// Picks the checkout at `ix`, on the machine, in place of any pick of
    /// its project made on another machine, which would land on it or
    /// on another checkout of it here: as a project just added or cloned
    /// is picked.
    pub(super) fn pick(&mut self, ix: usize, workspaces: &Workspaces) {
        let key = workspaces.get(ix).project_key();
        self.picked.retain(|&pick| {
            let picked = workspaces.get(pick);
            *picked.machine() == self.machine || picked.project_key() != key
        });
        if !self.picked.contains(&ix) {
            self.picked.push(ix);
        }
    }

    /// Unpicks `pick`, a missing one.
    pub(super) fn unpick(&mut self, pick: usize) {
        self.picked.retain(|&picked| picked != pick);
    }

    /// Unpicks every pick that `landing` says is missing.
    pub(super) fn unpick_missing(&mut self, landing: &Landing) {
        self.picked
            .retain(|&pick| landing.at(pick) != Some(Landed::Missing));
    }

    pub(super) fn clear(&mut self) {
        self.picked.clear();
    }

    /// Drops the picks `keep` turns down, as projects no longer the user's,
    /// but not those given.
    pub(super) fn keep(&mut self, keep: impl Fn(usize) -> bool) {
        self.picked
            .retain(|&pick| self.given.contains(&pick) || keep(pick));
    }

    /// The folders given that `known`, the user's projects, lacks, which are
    /// listed with them on their machine, and landed on as they are.
    pub(super) fn given_besides<'a>(
        &'a self,
        known: &'a [usize],
    ) -> impl Iterator<Item = usize> + 'a {
        (self.given.iter().copied()).filter(|ix| !known.contains(ix))
    }

    /// Each pick as it was picked, in that order.
    pub(super) fn picked(&self) -> &[usize] {
        &self.picked
    }

    /// Picks `picked` in place of what was.
    pub(super) fn set(&mut self, picked: Vec<usize>) {
        self.picked = picked;
    }

    /// Picks `given`, the folders an earlier lead worked in, in place of
    /// what was.
    pub(super) fn give(&mut self, given: Vec<usize>) {
        self.given.clone_from(&given);
        self.picked = given;
    }
}

/// Where a lead's draft's picks land on one machine.
pub(super) struct Landing {
    /// Each pick, and where it lands, in the order picked.
    pairs: Vec<(usize, Landed)>,
}

impl Landing {
    fn at(&self, pick: usize) -> Option<Landed> {
        self.pairs
            .iter()
            .find_map(|&(picked, landed)| (picked == pick).then_some(landed))
    }

    /// The checkouts the lead reaches, each once, in the order picked.
    pub(super) fn here(&self) -> Vec<usize> {
        let mut here = Vec::with_capacity(self.pairs.len());
        for &(_, landed) in &self.pairs {
            if let Landed::At(ix) = landed {
                if !here.contains(&ix) {
                    here.push(ix);
                }
            }
        }
        here
    }

    /// Whether the checkout at `ix` is one the lead reaches.
    pub(super) fn reaches(&self, ix: usize) -> bool {
        self.pairs
            .iter()
            .any(|&(_, landed)| landed == Landed::At(ix))
    }

    /// The picks the machine lacks, in the order picked.
    pub(super) fn missing(&self) -> Vec<usize> {
        self.pairs
            .iter()
            .filter(|(_, landed)| *landed == Landed::Missing)
            .map(|&(pick, _)| pick)
            .collect()
    }

    /// The projects the picks stand for: those the lead reaches and those
    /// the machine lacks.
    pub(super) fn total(&self) -> usize {
        self.here().len() + self.missing().len()
    }

    /// The checkouts on `machine` that picks made on other machines
    /// landed on.
    fn moved(&self, machine: &MachineId, workspaces: &Workspaces) -> Vec<usize> {
        let mut moved = Vec::new();
        for &(pick, landed) in &self.pairs {
            if let Landed::At(ix) = landed {
                if workspaces.get(pick).machine() != machine && !moved.contains(&ix) {
                    moved.push(ix);
                }
            }
        }
        moved
    }
}

/// A lead's draft's count and warning.
impl ProjectPicker {
    /// Picks `picked`, by index into the workspaces, for a lead's draft, in
    /// place of what was: those an earlier run left.
    pub(crate) fn set_picks(
        &mut self,
        picked: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.change_picks(window, cx, |picks, _, _| picks.set(picked));
    }

    /// Picks `given`, by index into the workspaces, the folders an earlier
    /// lead worked in, for the draft of the lead that goes on from it.
    pub(crate) fn give_picks(
        &mut self,
        given: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.change_picks(window, cx, |picks, _, _| picks.give(given));
    }

    /// Unpicks every project of a lead's draft.
    pub(crate) fn clear_picks(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.change_picks(window, cx, |picks, _, _| picks.clear());
    }

    /// How many projects a lead's draft picked, and any its machine lacks,
    /// with Clear; or that it picked none.
    pub(super) fn render_count(&self, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let list = self.list.read(cx).delegate();
        let (here, missing) = list.landing(cx).map_or((0, 0), |landing| {
            (landing.here().len(), landing.missing().len())
        });
        let theme = cx.theme();
        let mut parts: Vec<gpui_kit::AnyElement> = Vec::new();
        if here > 0 {
            let noun = if here == 1 { "project" } else { "projects" };
            parts.push(div().child(format!("{here} {noun}")).into_any_element());
        }
        if missing > 0 {
            let left_out = div()
                .text_color(theme.warning)
                .child(format!("{missing} left out"));
            parts.push(left_out.into_any_element());
        }
        let clear = (!parts.is_empty()).then(|| {
            Button::new("lead-picks-clear")
                .ghost()
                .with_size(TOOL)
                .label("Clear")
                .on_click(cx.listener(|this, _, window, cx| this.clear_picks(window, cx)))
        });
        let mut count = h_flex()
            .flex_shrink_0()
            .gap_1()
            .pl_1()
            .text_xs()
            .text_color(theme.muted_foreground);
        if parts.is_empty() {
            count = count.pr_1().child("None picked");
        }
        for (n, part) in parts.into_iter().enumerate() {
            count = count.when(n > 0, |count| count.child("·")).child(part);
        }
        count.when_some(clear, |count, clear| count.child("·").child(clear))
    }

    /// In a lead's draft whose machine lacks some of the picks, the warning
    /// that the lead won't get them, with their clone when there is one
    /// to make, and Uncheck. Kit's `Alert` takes no buttons, so this draws
    /// its small warning with them.
    pub(crate) fn missing_warning(picker: &Entity<Self>, cx: &App) -> Option<impl IntoElement> {
        let list = picker.read(cx).list.read(cx).delegate();
        let landing = list.landing(cx)?;
        let missing = landing.missing();
        let first = *missing.first()?;
        let workspaces = list.workspaces.read(cx);
        let name = |ix: &usize| workspaces.get(*ix).name.clone();
        let names: Vec<SharedString> = missing.iter().map(name).collect();
        let moved = landing.moved(list.machine(), workspaces);
        let moved: Vec<SharedString> = moved.iter().map(name).collect();
        let machine = list.machines.read(cx).label(list.machine());
        let (text, bold) = warning_text(&names, &moved, &machine);
        let source = match missing.as_slice() {
            [_] => workspaces.get(first).origin().and_then(Source::new),
            _ => None,
        };
        let theme = cx.theme();
        let semibold = gpui_kit::HighlightStyle {
            font_weight: Some(gpui_kit::FontWeight::SEMIBOLD),
            ..gpui_kit::HighlightStyle::default()
        };
        let text = gpui_kit::StyledText::new(text)
            .with_highlights(bold.into_iter().map(|range| (range, semibold)));
        let clone = source.map(|source| {
            let view = picker.downgrade();
            Button::new("lead-missing-clone")
                .secondary()
                .with_size(TOOL)
                .icon(Icon::new(gpui_kit::assets::IconName::Download))
                .label(format!("Clone {}", names[0]))
                .on_click(move |_, window, cx| {
                    let source = source.clone();
                    let _ = view.update(cx, |this, cx| this.clone_repo(source, window, cx));
                })
        });
        let view = picker.downgrade();
        let uncheck = Button::new("lead-missing-uncheck")
            .ghost()
            .with_size(TOOL)
            .label("Uncheck")
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.change_picks(window, cx, |picks, landing, _| {
                        picks.unpick_missing(landing);
                    });
                });
            });
        let warning = theme.warning;
        Some(
            h_flex()
                .id("lead-missing")
                .test_support()
                .w_full()
                .items_start()
                .gap(space::PART)
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .border_1()
                .border_color(warning.opacity(MISSING_BORDER))
                .bg(warning.opacity(MISSING_FILL))
                .text_sm()
                .text_color(warning)
                .child(
                    div()
                        .mt_0p5()
                        .child(Icon::new(IconName::TriangleAlert).small()),
                )
                .child(div().flex_1().min_w_0().child(text))
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1()
                        .text_color(theme.foreground)
                        .children(clone)
                        .child(uncheck),
                ),
        )
    }
}

/// What the warning of picks a lead's machine lacks says: that the lead
/// won't get `missing`, and that `moved` moved to their checkouts there,
/// with the byte ranges of the projects' names, which it sets in bold.
fn warning_text(
    missing: &[SharedString],
    moved: &[SharedString],
    machine: &str,
) -> (String, Vec<std::ops::Range<usize>>) {
    let mut text = String::new();
    let mut bold = Vec::new();
    push_names(&mut text, &mut bold, missing);
    let (verb, pronoun) = if missing.len() == 1 {
        ("isn't", "it")
    } else {
        ("aren't", "them")
    };
    let _ = write!(
        text,
        " {verb} on {machine}, so the lead won't get {pronoun}."
    );
    if !moved.is_empty() {
        text.push(' ');
        push_names(&mut text, &mut bold, moved);
        text.push_str(if moved.len() == 1 {
            " moved to its checkout there."
        } else {
            " moved to their checkouts there."
        });
    }
    (text, bold)
}

/// Writes `names` to `text` as English lists them, `a, b and c`, noting
/// where each is in `bold`.
fn push_names(text: &mut String, bold: &mut Vec<std::ops::Range<usize>>, names: &[SharedString]) {
    for (n, name) in names.iter().enumerate() {
        if n > 0 {
            text.push_str(if n + 1 == names.len() { " and " } else { ", " });
        }
        let start = text.len();
        text.push_str(name);
        bold.push(start..text.len());
    }
}

/// What a lead's draft's machine menu says of a machine that holds `held`
/// of its `picked` picks; nothing with none picked.
pub(super) fn picks_note(held: usize, picked: usize) -> Option<SharedString> {
    match (held, picked) {
        (_, 0) => None,
        (0, _) => Some("none of your picks".into()),
        (held, picked) => Some(format!("{held} of {picked} picks there").into()),
    }
}

impl ProjectList {
    /// A lead's pick the draft's machine lacks, picked as the checkout
    /// `pick` on another: dimmed, in amber, saying the lead won't get it,
    /// with Clone to the machine for a repository with an origin. Its row
    /// unchecks it.
    pub(super) fn missing_item(
        &self,
        pick: usize,
        cx: &mut Context<'_, ListState<Self>>,
    ) -> ListItem {
        let workspace = self.workspaces.read(cx).get(pick);
        let here = self.machines.read(cx).label(self.machine());
        let theme = cx.theme();
        let warning = theme.warning;
        let clone = workspace.origin().and_then(Source::new).map(|source| {
            let cloning = self.clones(&source.url, cx);
            let picker = self.picker.clone();
            let button = Button::new("project-missing-clone")
                .secondary()
                .xsmall()
                .pill(theme)
                .flex_shrink_0()
                .disabled(cloning)
                .loading(cloning)
                .accessibility_label(SharedString::from(format!("Clone to {here}")))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    let source = source.clone();
                    let _ = picker.update(cx, |picker, cx| {
                        picker.clone_repo(source, window, cx);
                    });
                });
            if cloning {
                button.label("Cloning…")
            } else {
                button
                    .icon(Icon::new(gpui_kit::assets::IconName::Download).with_size(pill::ICON))
                    .label(format!("Clone to {here}"))
            }
        });
        let why = h_flex()
            .flex_1()
            .gap(space::PART)
            .min_w_0()
            .text_xs()
            .text_color(warning)
            .child(Icon::new(IconName::TriangleAlert).xsmall().flex_shrink_0())
            .child(div().min_w_0().truncate().child(format!("Not on {here}")));
        let tile = h_flex()
            .gap(space::SIBLING)
            .flex_shrink_0()
            .child(checkbox(Toggled::True, Tone::Warning, cx))
            .child(
                Badge::new(workspace.mark(), rems(super::LINE_TILE_REMS))
                    .opacity(0.6)
                    .into_any_element(),
            );
        ListItem::new(missing_id(workspace.place()))
            .accessibility_label(workspace.name.clone())
            .aria_toggled(Toggled::True)
            .bg(warning.opacity(MISSING_FILL))
            .child(
                h_flex()
                    .w_full()
                    .gap(space::SIBLING)
                    .py_0p5()
                    .child(tile)
                    .child(Label::new(workspace.name.clone()).text_sm().flex_shrink_0())
                    .child(why)
                    .children(clone),
            )
    }

    /// What a lead's draft lists first when its machine has none of the
    /// projects.
    pub(super) fn none_here_item(&self, cx: &App) -> ListItem {
        let here = self.machines.read(cx).label(self.machine());
        // As tall as a project's row: Kit's list gives every row the
        // first one's height.
        ListItem::new(NONE_HERE_ID).disabled(true).child(
            h_flex()
                .w_full()
                .min_h(rems(super::LINE_TILE_REMS))
                .justify_center()
                .py_0p5()
                .text_color(cx.theme().muted_foreground)
                .child(Label::new(format!("No projects on {here} yet")).text_sm()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pick on the machine stays itself; one from another machine lands
    /// on its project's checkout here, the most recently used of several,
    /// and is missing where the machine has none.
    #[test]
    fn a_pick_lands_on_its_projects_checkout_on_the_machine() {
        let (here, there) = (MachineId::local(), MachineId::remote("workstation"));
        let checkout = |ix, machine, key, used| Candidate {
            ix,
            machine,
            key,
            used,
        };
        let known = [
            checkout(0, &here, "rho-ui", 5),
            checkout(1, &here, "petal", 0),
            checkout(2, &there, "rho-ui", 1),
            checkout(3, &there, "rho-ui", 9),
            checkout(4, &there, "rho", 0),
        ];
        let table = [
            ("picked on the machine", known[1], &here, Landed::At(1)),
            ("the newest checkout there", known[0], &there, Landed::At(3)),
            (
                "back to where it was picked",
                known[3],
                &here,
                Landed::At(0),
            ),
            (
                "a project the machine lacks",
                known[1],
                &there,
                Landed::Missing,
            ),
            (
                "not one of the user's here",
                known[4],
                &here,
                Landed::Missing,
            ),
        ];
        for (case, pick, machine, expected) in table {
            assert_eq!(land(pick, machine, &known), expected, "{case}");
        }
    }
}
