//! The Skills page: every skill a session in the chosen project on the
//! chosen machine would find (see [`crate::configured`]), by where it comes
//! from, then those rho skips. One another skill overrides, or rho skips, says
//! why. The user's own, in `~/.rho/skills` and `~/.agents/skills`, are added
//! ([`add`]), edited and, once they confirm, deleted ([`delete`]) here; any
//! other, and a linked one, is viewed ([`file`]).
//!
//! The machine and project shown are MCP & hooks', from the same read.
//!
//! Its element IDs are `skill/{source}/{name}/{part}`, with a source's folder
//! or plugin in it where it has one ([`ids`]).

mod add;
mod delete;
mod file;

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::Button,
    setting::{SettingField, SettingItem},
    Sizable as _,
};
use gpui_kit::{Context, Entity, Task, WeakEntity};
use rho_ui_core::{SkillAccess, SkillFolder, SkillInfo, SkillOverride, SkillSource, SkillStatus};

use super::{
    configured::{Shown, Spot},
    controls::{Controls, Opens},
    detailed::DetailedRow,
    Destination, Mark, Section, SettingsView,
};
use crate::{
    configured::{Answer, Configured, OwnSkill, SkillKey},
    words::counted,
    workspaces::tilde,
};

/// The page's own state.
#[derive(Default)]
pub(super) struct SkillsFields {
    /// Counts the files of the skill the user asked to delete, then asks;
    /// dropped, it asks nothing.
    asking: Option<Task<()>>,
}

impl SettingsView {
    pub(super) fn skills_page(&self, cx: &mut Context<'_, Self>) -> Destination {
        let view = cx.entity().downgrade();
        let page = Destination::new("Skills", Lucide::BookOpen);
        let mut head = match self.configured_head(page, view.clone(), cx) {
            Ok(head) => head,
            Err(page) => return *page,
        };
        let reading = head.reading;
        let listed = match &reading.skills {
            Answer::Listed(listed) => &listed.skills[..],
            unread => return head.unlisted(unread, "skills"),
        };
        let shown = head.shown();
        let rows = Rows {
            configured: head.configured,
            entity: &self.configured.configured,
            view,
            spot: &head.spot,
            shown: &shown,
        };
        let count = listed.iter().filter(|skill| !is_skipped(skill)).count();
        let add = rows.add(count);
        let groups = rows.groups(listed);
        head.items.push(add);
        head.page(groups)
    }
}

/// The page's cards, in its order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Card {
    Yours,
    Shared,
    Project,
    Plugin,
    BuiltIn,
    /// A source a newer rho sends.
    Other,
    /// Whatever its source.
    Skipped,
}

impl Card {
    const ALL: [Self; 7] = [
        Self::Yours,
        Self::Shared,
        Self::Project,
        Self::Plugin,
        Self::BuiltIn,
        Self::Other,
        Self::Skipped,
    ];

    fn of(skill: &SkillInfo) -> Self {
        if is_skipped(skill) {
            return Self::Skipped;
        }
        match &skill.source {
            SkillSource::User {
                folder: SkillFolder::Rho,
            } => Self::Yours,
            SkillSource::User {
                folder: SkillFolder::Agents,
            } => Self::Shared,
            SkillSource::Project { .. } => Self::Project,
            SkillSource::Plugin { .. } => Self::Plugin,
            SkillSource::BuiltIn => Self::BuiltIn,
            _ => Self::Other,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Yours => "Your skills",
            Self::Shared => "Shared skills",
            Self::Project => "Project skills",
            Self::Plugin => "Plugin skills",
            Self::BuiltIn => "Built-in skills",
            Self::Other => "Other skills",
            Self::Skipped => "Skipped files",
        }
    }
}

fn is_skipped(skill: &SkillInfo) -> bool {
    matches!(skill.status, SkillStatus::Skipped { .. })
}

/// The user's own skill `skill` is, if it is one this rho-ui can name.
fn own(skill: &SkillInfo) -> Option<OwnSkill> {
    match skill.source {
        SkillSource::User {
            folder: folder @ (SkillFolder::Rho | SkillFolder::Agents),
        } => Some(OwnSkill {
            folder,
            name: skill.name.clone(),
        }),
        _ => None,
    }
}

/// The start of `skill`'s element IDs, the `ix`th listed.
fn ids(ix: usize, skill: &SkillInfo) -> String {
    let name = &skill.name;
    match &skill.source {
        SkillSource::BuiltIn => format!("skill/built-in/{name}"),
        SkillSource::User {
            folder: SkillFolder::Rho,
        } => format!("skill/rho/{name}"),
        SkillSource::User {
            folder: SkillFolder::Agents,
        } => format!("skill/agents/{name}"),
        SkillSource::Project { directory } => {
            format!("skill/project/{}/{name}", directory.display())
        }
        SkillSource::Plugin {
            plugin,
            scope,
            directory,
        } => format!("skill/plugin/{scope:?}/{plugin}/{directory}/{name}"),
        // Two of these may look the same here.
        _ => format!("skill/other/{ix}/{name}"),
    }
}

/// The folder of the skill whose `SKILL.md` is at `path`. The path is its
/// machine's, whose separator may not be this one's.
fn folder(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_suffix("SKILL.md") {
        Some(folder) => PathBuf::from(folder.trim_end_matches(['/', '\\'])),
        None => path.to_path_buf(),
    }
}

/// Where `skill` is, as the page names it, `~` for `home`; its name, when
/// it has no path to show.
fn place(skill: &SkillInfo, home: Option<&Path>) -> String {
    match &skill.path {
        Some(path) => tilde(&folder(path), home),
        None => skill.name.clone(),
    }
}

/// What the page's rows are drawn from.
struct Rows<'a> {
    configured: &'a Configured,
    entity: &'a Entity<Configured>,
    view: WeakEntity<SettingsView>,
    spot: &'a Spot,
    shown: &'a Shown<'a>,
}

impl Rows<'_> {
    /// How many skills there are, with Add skill….
    fn add(&self, count: usize) -> SettingItem {
        let (configured, spot) = (self.entity.clone(), self.spot.clone());
        let home = self.shown.home.map(Path::to_path_buf);
        let field = SettingField::render(move |options, _, _| {
            let (configured, spot, home) = (configured.clone(), spot.clone(), home.clone());
            Button::new("skill-add")
                .outline()
                .with_size(options.size())
                .icon(Lucide::Plus)
                .label("Add skill…")
                .on_click(move |_, window, cx| {
                    add::open(&configured, &spot, home.as_deref(), window, cx);
                })
        });
        let title = counted(u64::try_from(count).unwrap_or(u64::MAX), "skill");
        SettingItem::new(title, field).keywords([
            "Add a skill",
            "SKILL.md",
            "~/.agents/skills",
            "~/.rho/skills",
        ])
    }

    /// A card for each kind that has skills.
    fn groups(&self, listed: &[SkillInfo]) -> Vec<Section> {
        Card::ALL
            .into_iter()
            .filter_map(|card| {
                let items: Vec<SettingItem> = listed
                    .iter()
                    .enumerate()
                    .filter(|(_, skill)| Card::of(skill) == card)
                    .map(|(ix, skill)| self.row(&ids(ix, skill), skill))
                    .collect();
                (!items.is_empty()).then(|| Section::named(card.title()).items(items))
            })
            .collect()
    }

    /// `skill`'s row: why a session doesn't use it, or that only the user can
    /// load it, if so, what it's for, and where it is.
    fn row(&self, ids: &str, skill: &SkillInfo) -> SettingItem {
        let own = own(skill);
        let machine = self.shown.machine;
        let deleting = own
            .as_ref()
            .is_some_and(|own| self.configured.is_deleting_skill(machine, own));
        let place = place(skill, self.shown.home);
        let title = if is_skipped(skill) {
            place.clone()
        } else {
            skill.name.clone()
        };
        let (status, unused) = match &skill.status {
            SkillStatus::Skipped { message } => {
                (Some((Mark::Bad, "Skipped")), Some(message.clone()))
            }
            SkillStatus::Overridden { by } => {
                (Some((Mark::Warn, "Overridden")), Some(self.overridden(by)))
            }
            _ => (None, None),
        };
        let by_hand = (skill.model_invocation == Some(false))
            .then(|| format!("Only when you type ${}", skill.name));
        // On one line, so that a long one leaves room for where it is.
        let description = skill.description.as_deref();
        let description =
            description.map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "));
        let lines: Vec<String> = description
            .into_iter()
            .chain(self.source(skill, &place))
            .collect();
        let editable = skill.access == SkillAccess::Editable;
        let controls = Controls {
            ids: ids.to_owned().into(),
            name: title.clone(),
            status,
            opens: Some(Opens {
                label: if editable { "Edit…" } else { "View…" },
                open: file::open_listed(self.spot, skill, place, self.entity),
            }),
            deletion: own.map(|skill| delete::asks(self.view.clone(), skill)),
            deleting,
        };
        let row = DetailedRow::new(
            format!("{ids}/details"),
            title,
            // `$name` loads the skill used instead, if there is one.
            unused.or(by_hand),
            lines,
            move |options, window, cx| controls.render(options, window, cx),
        )
        .wrap_last_warning();
        let row = match &skill.path {
            Some(path) => row.keyword(path.display().to_string()),
            None => row,
        };
        row.item()
    }

    /// Which skill wins over one that `by` overrides.
    fn overridden(&self, by: &SkillOverride) -> String {
        match (&by.source, &by.path) {
            (SkillSource::BuiltIn, _) => "Rho's built-in skill is used instead.".to_owned(),
            (_, Some(path)) => {
                let folder = tilde(&folder(path), self.shown.home);
                format!("{folder} is used instead.")
            }
            (SkillSource::Plugin { plugin, .. }, None) => {
                format!("Plugin {plugin}'s is used instead.")
            }
            _ => "Another skill is used instead.".to_owned(),
        }
    }

    /// Where `skill`, at `place`, comes from, and how many files it has, if
    /// more than one, as one line.
    fn source(&self, skill: &SkillInfo, place: &str) -> Option<String> {
        let from = match (&skill.link, &skill.source) {
            (Some(link), _) => Some(format!("Links to {}", tilde(link, self.shown.home))),
            (None, SkillSource::Plugin { plugin, .. }) => Some(format!("From plugin {plugin}")),
            // A skipped one's title says where it is.
            (None, _) => {
                (skill.path.is_some() && !is_skipped(skill)).then(|| format!("In {place}"))
            }
        };
        let files = skill
            .files
            .filter(|&files| files > 1)
            .map(|files| counted(files, "file"));
        let parts: Vec<String> = from.into_iter().chain(files).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// `skill` as its daemon finds it again for `spot`'s project.
fn key(spot: &Spot, skill: &SkillInfo) -> SkillKey {
    SkillKey {
        workspace: spot.workspace.clone(),
        source: skill.source.clone(),
        name: skill.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::folder;

    /// A Windows machine's skill keeps its folder on any client, which its
    /// other files are read from.
    #[test]
    fn a_skills_folder_is_found_in_its_machines_path() {
        for (path, want) in [
            ("/home/me/.rho/skills/a/SKILL.md", "/home/me/.rho/skills/a"),
            (
                r"C:\Users\me\.rho\skills\a\SKILL.md",
                r"C:\Users\me\.rho\skills\a",
            ),
        ] {
            assert_eq!(folder(Path::new(path)), Path::new(want));
        }
    }
}
