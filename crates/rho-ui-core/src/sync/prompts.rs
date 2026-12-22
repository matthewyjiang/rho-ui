//! The prompts group: the user's global instructions, `~/.rho/AGENTS.md`
//! (`rho/instructions/file/*`), and global prompt template files,
//! `~/.rho/prompts/` (`rho/prompt_templates/*`), a row each. Each file is
//! written on its own against the revision it was read at, so one that
//! changed on the target since fails its own row and stays as it is.
//!
//! Templates match by name, ignoring case, as rho finds them. Of a
//! machine's files of one name, the row is of the one its rho uses: that
//! text is copied, and that file is edited or removed. A file rho skips is
//! never copied, and `config.toml`'s templates aren't files. rho adds a
//! template only as `<name>.md`, and only while no file has the name, so
//! what Revert could then not put back can't be copied over or removed.

use rho_protocol::{
    ConfigRevision, PromptTemplateFile, PromptTemplateOverride, PromptTemplateSource,
    PromptTemplateStatus, PromptTemplatesListResponse,
};
use serde::{Deserialize, Serialize};

use super::apply::Unwritten;
use super::excerpt::Excerpt;
use super::{
    Action, Change, Copy, GroupKind, Part, Planned, RevertRow, RevertState, Row, RowKey, Side,
};
use crate::{Daemon, DaemonError};

/// The instructions row's id in the group; a template's is
/// [`template_id`].
const INSTRUCTIONS: &str = "instructions";

/// The instructions row's label.
const INSTRUCTIONS_LABEL: &str = "Global instructions";

/// The id of template `name`'s row, the same however its case is written.
fn template_id(name: &str) -> String {
    format!("template:{}", name.to_ascii_lowercase())
}

/// A global prompt template file, as its machine's rho lists it.
#[derive(Clone, Debug)]
pub(super) struct Template {
    /// What follows `/prompt:`.
    name: String,
    /// Its name and revision.
    at: PromptTemplateFile,
    /// `None` when it isn't text.
    text: Option<String>,
    standing: Standing,
}

/// How a template file stands among the folder's files of its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    /// rho uses it, unless `config.toml` or a project overrides them all.
    First,
    /// rho uses another file of its name.
    Beaten,
    /// rho can't use it.
    Skipped,
}

impl Template {
    /// The files `listed` names, in its order.
    pub(super) fn files(listed: PromptTemplatesListResponse) -> Vec<Self> {
        listed
            .templates
            .into_iter()
            .filter_map(|template| {
                let PromptTemplateSource::File { file, revision, .. } = template.source else {
                    return None;
                };
                let standing = match template.status {
                    PromptTemplateStatus::Overridden {
                        by: PromptTemplateOverride::File { .. },
                    } => Standing::Beaten,
                    PromptTemplateStatus::Used | PromptTemplateStatus::Overridden { .. } => {
                        Standing::First
                    }
                    _ => Standing::Skipped,
                };
                Some(Self {
                    name: template.name,
                    at: PromptTemplateFile::new(file, revision),
                    text: template.text,
                    standing,
                })
            })
            .collect()
    }

    /// The file, for a write of it.
    fn file(&self) -> PromptFile {
        PromptFile::Template {
            name: self.name.clone(),
            at: Some(self.at.clone()),
        }
    }

    fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }
}

/// A file of the group as a sync read it on the target, which a write names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum PromptFile {
    /// The global instructions, at their revision; no file has its own.
    Instructions { revision: ConfigRevision },
    /// Prompt template `name`, in the file `at`, or in none yet.
    Template {
        name: String,
        at: Option<PromptTemplateFile>,
    },
}

impl PromptFile {
    /// The name of the template file it is in once written: rho edits one
    /// in place, and adds `<name>.md`. `None` for the instructions.
    fn written(&self) -> Option<String> {
        match self {
            Self::Instructions { .. } => None,
            Self::Template { at: Some(at), .. } => Some(at.file.clone()),
            Self::Template { name, at: None } => Some(format!("{name}.md")),
        }
    }

    /// What a row says when there is no such file.
    fn missing(&self) -> &'static str {
        match self {
            Self::Instructions { .. } => "No file",
            Self::Template { .. } => "No template",
        }
    }
}

/// The file of `templates` that rho uses for `name`, and its text. When
/// `config.toml` overrides every file of the name, that is the last, which
/// would win without it.
fn used<'a>(templates: &'a [Template], name: &str) -> Option<(&'a Template, &'a str)> {
    templates
        .iter()
        .rev()
        .filter(|template| template.standing == Standing::First && template.is(name))
        .find_map(|template| Some((template, template.text.as_deref()?)))
}

/// Each name's file of `templates` that rho uses, and its text, in order.
fn all_used(templates: &[Template]) -> impl Iterator<Item = (&Template, &str)> {
    templates.iter().filter_map(|template| {
        used(templates, &template.name).filter(|(first, _)| first.at.file == template.at.file)
    })
}

/// The instructions row, if the two machines' differ, then the templates
/// that differ: the source's, in its order, then those only the target has.
pub(super) fn rows(source: &Side, target: &Side) -> Vec<Row> {
    let mut rows: Vec<Row> = instructions_row(source, target).into_iter().collect();
    match &source.templates {
        Part::Read(from) => rows.extend(template_rows(from, target)),
        Part::Failed(why) => rows.push(Row::unread(
            GroupKind::Prompts,
            "templates",
            "Prompt templates",
            source,
            why,
        )),
        Part::Lacks => {}
    }
    rows
}

fn instructions_row(source: &Side, target: &Side) -> Option<Row> {
    let from = match &source.instructions {
        Part::Read(from) => from.text.as_deref(),
        Part::Failed(why) => {
            return Some(Row::unread(
                GroupKind::Prompts,
                INSTRUCTIONS,
                INSTRUCTIONS_LABEL,
                source,
                why,
            ))
        }
        Part::Lacks => return None,
    };
    let to = target.take(&target.instructions);
    let there = to.as_ref().ok().and_then(|file| file.text.as_deref());
    if from == there {
        return None;
    }
    let copy = match to {
        Ok(file) => Copy::Write(Change::Prompt {
            file: PromptFile::Instructions {
                revision: file.revision.clone(),
            },
            before: file.text.clone(),
            after: from.map(str::to_owned),
        }),
        Err(why) => Copy::Cannot(why),
    };
    let (id, label) = (INSTRUCTIONS.to_owned(), INSTRUCTIONS_LABEL.to_owned());
    Some(row(id, label, [from, there], copy))
}

fn template_rows(from: &[Template], target: &Side) -> Vec<Row> {
    let ours = all_used(from).filter_map(|(template, text)| our_row(&template.name, text, target));
    let there = target.templates.read().map_or(&[][..], Vec::as_slice);
    let only_theirs = all_used(there)
        // One the source's rho skips is there all the same.
        .filter(|(held, _)| !from.iter().any(|ours| ours.is(&held.name)))
        .map(|(held, text)| their_row(held, text, there, &target.label));
    ours.chain(only_theirs).collect()
}

/// The row of the source's template `name`, `text`, unless the target has
/// the same.
fn our_row(name: &str, text: &str, target: &Side) -> Option<Row> {
    let there = match target.take(&target.templates) {
        Ok(there) => there,
        Err(why) => return Some(template_row(name, [Some(text), None], Copy::Cannot(why))),
    };
    if let Some((held, before)) = used(there, name) {
        let copy = || write_over(held, before, Some(text));
        return (before != text).then(|| template_row(name, [Some(text), Some(before)], copy()));
    }
    if let Some(skipped) = there.iter().find(|held| held.is(name)) {
        let why = format!(
            "Rho on {} skips its {}, which Revert couldn't put back",
            target.label, skipped.at.file
        );
        return Some(Row {
            target: Some(format!("{}, skipped", skipped.at.file)),
            action: Action::Change,
            ..template_row(name, [Some(text), None], Copy::Cannot(why))
        });
    }
    let change = Change::Prompt {
        file: PromptFile::Template {
            name: name.to_owned(),
            at: None,
        },
        before: None,
        after: Some(text.to_owned()),
    };
    Some(template_row(name, [Some(text), None], Copy::Write(change)))
}

/// The row of `held`, `text`, one of the templates `there` on the machine
/// `label`, which only it has.
fn their_row(held: &Template, text: &str, there: &[Template], label: &str) -> Row {
    let twin = there
        .iter()
        .find(|other| other.is(&held.name) && other.at.file != held.at.file);
    let copy = match twin {
        Some(twin) => Copy::Cannot(format!(
            "{label} has {} too, so Revert couldn't put {} back beside it",
            twin.at.file, held.at.file
        )),
        None => write_over(held, text, None),
    };
    template_row(&held.name, [None, Some(text)], copy)
}

/// Writes `after` over `held`, which holds `before`, under its own name.
fn write_over(held: &Template, before: &str, after: Option<&str>) -> Copy {
    Copy::Write(Change::Prompt {
        file: held.file(),
        before: Some(before.to_owned()),
        after: after.map(str::to_owned),
    })
}

/// Template `name`'s row, whose text on each side is `[source, target]`.
fn template_row(name: &str, texts: [Option<&str>; 2], copy: Copy) -> Row {
    row(template_id(name), format!("/prompt:{name}"), texts, copy)
}

/// The row of a file whose text on each side is `[source, target]`.
fn row(id: String, label: String, [source, target]: [Option<&str>; 2], copy: Copy) -> Row {
    let excerpt = Excerpt::of([[source, target]]);
    Row {
        key: RowKey {
            kind: GroupKind::Prompts,
            id,
        },
        label,
        source: source.map(|text| excerpt.show(text)),
        target: target.map(|text| excerpt.show(text)),
        action: Action::of(source, target),
        one_machine: false,
        restart: false,
        note: None,
        offer: None,
        copy,
    }
}

/// Writes `after` over `file`, or deletes it, on the machine `label`:
/// `change`, whole. A write the daemon got but didn't answer may have landed,
/// so it counts as landed too, which keeps what it overwrote for Revert.
pub(super) async fn write(
    target: &Daemon,
    label: &str,
    file: &PromptFile,
    after: Option<&String>,
    change: &Change,
) -> Result<(), Unwritten> {
    // Over a connection already gone nothing lands, and a sync that wrote
    // nothing must not replace the last one's snapshot.
    if let Err(error) = target.status().await {
        return Err(Unwritten {
            reason: error.to_string(),
            rest: None,
        });
    }
    let wrote = match (file, after) {
        (PromptFile::Instructions { revision }, after) => {
            target
                .set_instructions_file(revision.clone(), after.cloned())
                .await
        }
        (PromptFile::Template { name, at }, Some(text)) => {
            target
                .set_prompt_template(at.clone(), name.clone(), text.clone())
                .await
        }
        (PromptFile::Template { at: Some(at), .. }, None) => {
            target.delete_prompt_template(at.clone()).await
        }
        (PromptFile::Template { at: None, .. }, None) => Ok(()),
    };
    wrote.map_err(|error| match error {
        DaemonError::Conflict(_) => Unwritten {
            reason: format!(
                "It changed on {label} since it was read, or another Rho is editing it."
            ),
            rest: None,
        },
        DaemonError::Refused(reason) => Unwritten { reason, rest: None },
        other => Unwritten {
            reason: other.to_string(),
            rest: Some(Box::new(change.clone())),
        },
    })
}

/// `file` as `side` holds it now, and its text, or why it can't say. A
/// template is the file a sync read or left, else the one its rho uses,
/// else any of the name.
fn held(side: &Side, file: &PromptFile) -> Result<(PromptFile, Option<String>), String> {
    let PromptFile::Template { name, .. } = file else {
        let now = side.take(&side.instructions)?;
        let revision = now.revision.clone();
        return Ok((PromptFile::Instructions { revision }, now.text.clone()));
    };
    let templates = side.take(&side.templates)?;
    let mut named = templates.iter().filter(|template| template.is(name));
    let written = file.written();
    let found = named
        .clone()
        .find(|template| Some(&template.at.file) == written.as_ref())
        .or_else(|| used(templates, name).map(|(template, _)| template))
        .or_else(|| named.next());
    let Some(found) = found else {
        let (name, at) = (name.clone(), None);
        return Ok((PromptFile::Template { name, at }, None));
    };
    match &found.text {
        Some(text) => Ok((found.file(), Some(text.clone()))),
        None => Err(format!(
            "{} on {} can't be read as text",
            found.at.file, side.label
        )),
    }
}

/// A failed write of `after` over `file`, to try again on `now`, the target
/// read again: only over `before` in the file it was read in, or over
/// `after`, which may have landed. What else it holds, no one has seen.
pub(super) fn retry(
    now: &Side,
    file: &PromptFile,
    [before, after]: [Option<&String>; 2],
) -> Result<Change, String> {
    let (found, text) = held(now, file)?;
    let as_read = text.as_ref() == before && found.written() == file.written();
    if !as_read && text.as_ref() != after {
        return Err(format!(
            "It changed on {} since it was read, so it was left as it is.",
            now.label
        ));
    }
    Ok(Change::Prompt {
        file: found,
        before: text,
        after: after.cloned(),
    })
}

/// `item`'s row of a revert: unchanged while the target still has what the
/// sync wrote, in the file it wrote, `file`.
pub(super) fn revert_row(
    item: &Planned,
    file: &PromptFile,
    [before, after]: [Option<&String>; 2],
    target: &Side,
) -> RevertRow {
    let missing = file.missing();
    let (found, now) = match held(target, file) {
        Ok(held) => held,
        Err(why) => {
            let show = show_apart([[before, after]; 2], missing);
            let values = [show(before), show(after)];
            return RevertRow::blocked(item, values, "Unknown".to_owned(), why);
        }
    };
    // What the target changed since, then what reverting would change.
    let since = show_apart([[after, now.as_ref()], [after, before]], missing);
    let reverted = show_apart([[before, now.as_ref()], [before, after]], missing);
    let values = [before, after, now.as_ref()];
    // The same text in another file isn't what the sync left.
    let elsewhere = now.is_some() && found.written() != file.written();
    let back = Change::Prompt {
        file: found,
        before: now.clone(),
        after: before.cloned(),
    };
    let mut row = RevertRow::of(item, values, since, back);
    row.before = reverted(before);
    if elsewhere && now.as_ref() != before {
        row.state = RevertState::Changed;
    }
    row
}

/// How a revert's row shows a version of a file, or `missing` for none: by
/// what tells apart the first of `pairs` that differs.
fn show_apart(
    pairs: [[Option<&String>; 2]; 2],
    missing: &'static str,
) -> impl Fn(Option<&String>) -> String {
    let excerpt = Excerpt::of(pairs.map(|pair| pair.map(|text| text.map(String::as_str))));
    move |text| text.map_or_else(|| missing.to_owned(), |text| excerpt.show(text))
}
