//! The Prompts page: the user's global instructions on the chosen machine,
//! `~/.rho/AGENTS.md`, the prompt templates its sessions expand with
//! `/prompt:<name>`, the files of `~/.rho/prompts/` and `config.toml`'s, and
//! the per-model prompts of `~/.rho/model-prompts/` ([`models`]; see
//! [`crate::configured`]). Each file is written, edited and, once the user
//! confirms, deleted here ([`dialogs`], [`delete`]); `config.toml`'s templates
//! are only shown. A template another one overrides says which, and the files
//! rho skips are listed last, with why.
//!
//! The machine and project shown are MCP & hooks', from the same read. The
//! project decides only which templates its own override.
//!
//! Its element IDs are `instructions/{part}`, `prompt/{file}/{part}` and
//! `model-prompt/{file}/{part}`, by the file's name in the folder, and
//! `prompt-config/{name}/{part}`.

mod delete;
mod dialogs;
mod models;

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::Button,
    setting::{RenderOptions, SettingField, SettingItem},
    Sizable as _,
};
use gpui_kit::{App, Context, Entity, Window};
use rho_ui_core::{
    InstructionsFileGetResponse, PromptTemplate, PromptTemplateOverride, PromptTemplateSource,
    PromptTemplateStatus, PromptTemplatesListResponse,
};

use super::{
    configured::{too_old, unlisted, Shown},
    controls::{Controls, Opens},
    detailed::DetailedRow,
    status_mark, Destination, Mark, Section, SettingsView,
};
use crate::{
    configured::{Answer, ChangeState, Configured, GlobalFile, Outcome},
    machines::MachineId,
    repo::folder_name,
    rho_settings::RhoSettings,
    workspaces::tilde,
};
use delete::Deletion;
pub(super) use dialogs::form;
use dialogs::Template;

/// Where rho reads the global instructions, for a machine that couldn't say.
const INSTRUCTIONS: &str = "~/.rho/AGENTS.md";

impl SettingsView {
    pub(super) fn prompts_page(&self, cx: &mut Context<'_, Self>) -> Destination {
        let view = cx.entity().downgrade();
        let page = Destination::new("Prompts", Lucide::ScrollText);
        let head = match self.configured_head(page, view, cx) {
            Ok(head) => head,
            Err(page) => return *page,
        };
        let shown = head.shown();
        if let (Answer::TooOld, _) | (_, Answer::TooOld) =
            (&head.reading.instructions, &head.reading.prompts)
        {
            let status = too_old(&shown, "its global instructions and prompt templates");
            return head.page([Section::new().item(status)]);
        }
        let project = head.spot.workspace.as_deref().map(folder_name);
        let rows = Rows {
            configured: head.configured,
            entity: &self.configured.configured,
            shown: &shown,
            project: project.as_deref(),
            rho_settings: &self.rho.settings,
        };
        let instructions = Section::named("Global instructions")
            .item(rows.instructions(&head.reading.instructions));
        let (templates, skipped) = match &head.reading.prompts {
            Answer::Listed(listed) => rows.templates(listed),
            unread => {
                let status = unlisted(unread, "prompt templates", &shown);
                (Section::named("Prompt templates").items(status), None)
            }
        };
        let models = Section::named("Per-model prompts");
        let models = match &head.reading.model_prompts {
            Answer::Listed(listed) => models.items(rows.model_prompts(listed)),
            unread => models.items(unlisted(unread, "per-model prompts", &shown)),
        };
        head.page([instructions, templates, models].into_iter().chain(skipped))
    }
}

/// What the page's rows are drawn from.
struct Rows<'a> {
    configured: &'a Configured,
    entity: &'a Entity<Configured>,
    shown: &'a Shown<'a>,
    /// The name of the project whose templates may override these.
    project: Option<&'a str>,
    /// The models its Rho lists, which a per-model prompt can be for.
    rho_settings: &'a Entity<RhoSettings>,
}

impl Rows<'_> {
    fn machine(&self) -> &MachineId {
        self.shown.machine
    }

    /// Whether `file` is being deleted, and why its last deletion failed.
    fn deletion(&self, file: &GlobalFile) -> (bool, Option<String>) {
        match self.configured.deletion_state(self.machine(), file) {
            Some(ChangeState::Busy(())) => (true, None),
            Some(ChangeState::Settled((), Outcome::Failed(why))) => (false, Some(why.to_string())),
            Some(ChangeState::Settled((), Outcome::Done(_))) | None => (false, None),
        }
    }

    /// The global instructions' row, which says so when there are none or
    /// they can't be read.
    fn instructions(&self, read: &Answer<InstructionsFileGetResponse>) -> SettingItem {
        let details = "instructions/details";
        let read = match read {
            Answer::Listed(read) => read,
            Answer::TooOld => return too_old(self.shown, "its global instructions"),
            Answer::Failed(why) => {
                let status = |_: &RenderOptions, _: &mut Window, cx: &mut App| {
                    let label = format!("{INSTRUCTIONS}: Not read");
                    status_mark(
                        "instructions/status".into(),
                        label,
                        Mark::Bad,
                        "Not read",
                        cx,
                    )
                };
                return DetailedRow::new(details, INSTRUCTIONS, [why.to_string()], [], status)
                    .item();
            }
        };
        let title = tilde(&read.path, self.shown.home);
        let (deleting, failed) = self.deletion(&GlobalFile::Instructions);
        let line = match read.text.as_deref().map(str::trim) {
            None => "Not set",
            Some("") => "Empty",
            Some(_) => "New sessions use it. Open ones may keep the old text.",
        };
        let deletion = read.text.is_some().then(|| Deletion {
            title: "Delete the global instructions?".into(),
            effect: format!("Rho deletes {title} on {}.", self.shown.place()),
            machine: self.machine().clone(),
            file: GlobalFile::Instructions,
            revision: read.revision.clone(),
            configured: self.entity.clone(),
        });
        let controls = Controls {
            ids: "instructions".into(),
            name: title.clone(),
            status: None,
            opens: Some(Opens {
                label: if read.text.is_some() {
                    "Edit…"
                } else {
                    "Write…"
                },
                open: dialogs::instructions(self.machine(), title.clone(), self.entity),
            }),
            deletion: deletion.map(Deletion::asks),
            deleting,
        };
        DetailedRow::new(
            details,
            title,
            failed,
            [line.to_owned()],
            move |options, window, cx| controls.render(options, window, cx),
        )
        .keyword("Global instructions prompt")
        .item()
    }

    /// The templates, under how many there are, and the files rho skipped, if
    /// any.
    fn templates(&self, listed: &PromptTemplatesListResponse) -> (Section, Option<Section>) {
        let skipped = |template: &&PromptTemplate| {
            matches!(template.status, PromptTemplateStatus::Skipped { .. })
        };
        let row = |template: &PromptTemplate| self.template(template);
        let (skipped, templates): (Vec<_>, Vec<_>) = listed.templates.iter().partition(skipped);
        let templates = Section::named("Prompt templates")
            .item(self.add(templates.len()))
            .items(templates.into_iter().map(row));
        let skipped = (!skipped.is_empty())
            .then(|| Section::named("Skipped files").items(skipped.into_iter().map(row)));
        (templates, skipped)
    }

    /// How many templates there are, with Add template….
    fn add(&self, count: usize) -> SettingItem {
        let open = dialogs::template(self.machine(), Template::New, self.entity);
        let field = SettingField::render(move |options, _, _| {
            let open = Rc::clone(&open);
            Button::new("prompt-add")
                .outline()
                .with_size(options.size())
                .icon(Lucide::Plus)
                .label("Add template…")
                .on_click(move |_, window, cx| open(window, cx))
        });
        let title = match count {
            0 => "No templates".to_owned(),
            1 => "1 template".to_owned(),
            count => format!("{count} templates"),
        };
        SettingItem::new(title, field).keywords(["Prompt templates", "Slash commands", "Add"])
    }

    /// `template`'s row: how its text starts, and why a session doesn't use
    /// it, if it doesn't. A type this rho-ui doesn't know leaves the row
    /// without what it would say.
    fn template(&self, template: &PromptTemplate) -> SettingItem {
        let command = format!("/prompt:{}", template.name);
        let start = template.text.as_deref().and_then(first_line);
        let overridden = match &template.status {
            PromptTemplateStatus::Overridden { by } => Some(self.overridden(by, &command)),
            _ => None,
        };
        let (ids, title, controls) = if let PromptTemplateSource::File {
            file,
            path,
            revision,
        } = &template.source
        {
            let skipped = matches!(template.status, PromptTemplateStatus::Skipped { .. });
            let path = tilde(path, self.shown.home);
            let title = if skipped { path.clone() } else { command };
            let edits = Template::File {
                file: file.clone(),
                name: template.name.clone(),
            };
            let opens = template.text.is_some().then(|| Opens {
                label: "Edit…",
                open: dialogs::template(self.machine(), edits, self.entity),
            });
            let deletion = Deletion {
                title: format!("Delete {title}?"),
                effect: format!("Rho deletes {path} on {}.", self.shown.place()),
                machine: self.machine().clone(),
                file: GlobalFile::Template(file.clone()),
                revision: revision.clone(),
                configured: self.entity.clone(),
            };
            (format!("prompt/{file}"), title, (opens, Some(deletion)))
        } else {
            let opens = template.text.clone().map(|text| Opens {
                label: "View…",
                open: dialogs::view(command.clone(), text),
            });
            let ids = format!("prompt-config/{}", template.name);
            (ids, command, (opens, None))
        };
        let (opens, deletion) = controls;
        let (deleting, failed) = deletion
            .as_ref()
            .map_or((false, None), |deletion| self.deletion(&deletion.file));
        let (status, skipped) = match &template.status {
            PromptTemplateStatus::Overridden { .. } => (Some((Mark::Warn, "Overridden")), None),
            PromptTemplateStatus::Skipped { message } => {
                (Some((Mark::Bad, "Skipped")), Some(message.clone()))
            }
            _ => (None, None),
        };
        let in_config = matches!(template.source, PromptTemplateSource::Config)
            .then(|| "In config.toml".to_owned());
        // What rho says of a skipped file matters more than how it starts.
        let warnings: Vec<String> = failed.into_iter().chain(skipped).collect();
        let start = start.filter(|_| warnings.is_empty());
        let lines: Vec<String> = start
            .into_iter()
            .chain(overridden)
            .chain(in_config)
            .collect();
        let details = format!("{ids}/details");
        let controls = Controls {
            ids: ids.into(),
            name: title.clone(),
            status,
            opens,
            deletion: deletion.map(Deletion::asks),
            deleting,
        };
        DetailedRow::new(
            details,
            title,
            warnings,
            lines,
            move |options, window, cx| controls.render(options, window, cx),
        )
        .item()
    }

    /// What wins over `command`'s template.
    fn overridden(&self, by: &PromptTemplateOverride, command: &str) -> String {
        match by {
            PromptTemplateOverride::Project { .. } => match self.project {
                Some(project) => format!("Project {project} uses its own {command}."),
                None => format!("The project uses its own {command}."),
            },
            PromptTemplateOverride::Config => format!("config.toml has its own {command}."),
            PromptTemplateOverride::File { file } => format!("{file} is used instead."),
            _ => "Another template is used instead.".to_owned(),
        }
    }
}

/// The first line of `text` that says something.
fn first_line(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(line.to_owned())
}
