//! The fake daemon's skills, `rho/skills/*`: kept in memory, listed, read,
//! written and deleted, shaped and refused as rho's are.
//!
//! Rho ships `rho-config`, `rho-init`, which only a person loads, and
//! `rho-workflow-authoring`. In `~/.rho/skills` the user has `release-notes`;
//! in `~/.agents/skills` they have `pdf-tools`, whose folder holds a script, a
//! text and a binary file too, `team-style`, a link into their dotfiles, and
//! another `release-notes`, which the first overrides. Rho skips three there:
//! `My Skill`, whose folder no skill can be named after, `draft-email`, which
//! lacks a description and can be edited, and `unfinished`, which has no
//! `SKILL.md`. The plugin `rho-pstack` has `architect`, and every project
//! `deploy`, which only a person loads.
//!
//! [`FakeDaemon`] serves `rho/fs/read` of the skills' files too, so a client
//! can open one that is on no disk.

use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

use rho_protocol::{
    ConfigRevision, ErrorCode, FsResolved, HostPath, PluginScope, RpcError, SkillAccess, SkillFile,
    SkillFolder, SkillInfo, SkillOverride, SkillSource, SkillStatus, SkillsDeleteParams,
    SkillsDeleteResponse, SkillsFileGetParams, SkillsFileGetResponse, SkillsFileSetParams,
    SkillsFileSetResponse, SkillsListParams, SkillsListResponse,
};

use super::{configured::in_workspace, configured::rho_home, FakeDaemon, Script};

/// Whether the fake daemon serves `rho/skills/*`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkillMethods {
    /// It serves them.
    #[default]
    Served,
    /// As a daemon from before them: each answers `MethodNotFound`.
    Missing,
}

/// What a test makes of the folder of one of the user's skills.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillPlace {
    /// A link that leads to no folder.
    BrokenLink(PathBuf),
    /// A folder rho can't list whole, whose `SKILL.md` leads there when it
    /// is a link.
    Unlistable(Option<PathBuf>),
}

/// The file that makes a folder a skill.
const SKILL_FILE: &str = "SKILL.md";

/// The files of a skill's folder, by path from it.
type Files = BTreeMap<String, Vec<u8>>;

/// A skill's folder.
#[derive(Clone, Debug)]
struct Skill {
    source: SkillSource,
    /// The folder's name.
    name: String,
    files: Files,
    /// Where the folder leads, when it is a link.
    link: Option<PathBuf>,
    /// What else a test made of its folder.
    made: Option<SkillPlace>,
}

/// The fake daemon's skills.
#[derive(Debug)]
pub(super) struct FakeSkills {
    methods: SkillMethods,
    /// All but a project's, highest precedence first.
    skills: Vec<Skill>,
    /// Whether the next delete stops halfway.
    stops_halfway: bool,
}

/// What rho reads of a `SKILL.md` it can use.
struct Read {
    description: String,
    model_invocation: bool,
}

fn invalid(message: String) -> RpcError {
    RpcError::new(ErrorCode::InvalidParams, message)
}

fn changed(path: &Path) -> RpcError {
    RpcError::new(
        ErrorCode::ConfigConflict,
        format!(
            "{} changed since it was read; read it again",
            path.display()
        ),
    )
}

fn hash(of: impl Hash) -> String {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    format!("{:x}", hasher.finish())
}

fn own(folder: SkillFolder) -> SkillSource {
    SkillSource::User { folder }
}

/// Where the user keeps their skills of `folder`.
fn user_folder(folder: SkillFolder) -> PathBuf {
    match folder {
        SkillFolder::Rho => rho_home().join("skills"),
        _ => rho_home().with_file_name(".agents").join("skills"),
    }
}

/// Why no skill can be named `name`, if none can.
fn refused_name(name: &str) -> Option<&'static str> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    (name.is_empty() || !name.chars().all(plain))
        .then_some("skill name must be lowercase alphanumeric with hyphen separators")
}

/// What rho reads of `text`, the `SKILL.md` in folder `name`, or why it skips it.
fn parse(name: &str, text: &str) -> Result<Read, String> {
    let front = text
        .strip_prefix("---\n")
        .ok_or("SKILL.md must start with YAML frontmatter")?;
    let (front, _) = front
        .split_once("\n---")
        .ok_or("unterminated YAML frontmatter")?;
    let field = |key: &str| {
        front.lines().find_map(|line| {
            let value = line.strip_prefix(key)?.strip_prefix(':')?;
            Some(value.trim().to_owned())
        })
    };
    let missing = |key: &str| format!("invalid SKILL.md frontmatter: missing field `{key}`");
    let named = field("name").ok_or_else(|| missing("name"))?;
    let description = field("description").ok_or_else(|| missing("description"))?;
    if let Some(why) = refused_name(&named) {
        return Err(why.to_owned());
    }
    if named != name {
        return Err("skill name must match directory name".to_owned());
    }
    Ok(Read {
        description,
        model_invocation: field("disable-model-invocation").as_deref() != Some("true"),
    })
}

impl Skill {
    fn new(source: SkillSource, name: &str, files: &[(&str, &[u8])]) -> Self {
        Self {
            source,
            name: name.to_owned(),
            files: files
                .iter()
                .map(|(path, bytes)| ((*path).to_owned(), bytes.to_vec()))
                .collect(),
            link: None,
            made: None,
        }
    }

    /// One whose folder holds only a `SKILL.md` that says what it is for.
    fn plain(source: SkillSource, name: &str, description: &str) -> Self {
        let text = format!(
            "---\nname: {name}\ndescription: {description}\n---\n\nFollow the steps of {name}.\n"
        );
        Self::new(source, name, &[(SKILL_FILE, text.as_bytes())])
    }

    /// As [`Self::plain`], for a skill the model may not load itself.
    fn by_hand(source: SkillSource, name: &str, description: &str) -> Self {
        let rest = format!("{description}\ndisable-model-invocation: true");
        Self::plain(source, name, &rest)
    }

    /// Its folder; `None` for one rho ships.
    fn folder(&self) -> Option<PathBuf> {
        match &self.source {
            SkillSource::User { folder } => Some(user_folder(*folder).join(&self.name)),
            SkillSource::Project { directory } => Some(in_workspace(directory, &self.name)),
            SkillSource::Plugin {
                plugin, directory, ..
            } => {
                let plugins = rho_home().with_file_name(".agents").join("plugins");
                Some(plugins.join(plugin).join("skills").join(directory))
            }
            _ => None,
        }
    }

    fn path(&self) -> Option<PathBuf> {
        let folder = self.folder()?;
        Some(match self.source {
            SkillSource::Project { .. } => in_workspace(&folder, SKILL_FILE),
            _ => folder.join(SKILL_FILE),
        })
    }

    fn text(&self) -> Option<String> {
        String::from_utf8(self.files.get(SKILL_FILE)?.clone()).ok()
    }

    fn read(&self) -> Result<Read, String> {
        if !self.files.contains_key(SKILL_FILE) {
            return Err("the folder has no SKILL.md".to_owned());
        }
        let text = self.text().ok_or_else(|| {
            "could not read SKILL.md: stream did not contain valid UTF-8".to_owned()
        })?;
        parse(&self.name, &text)
    }

    fn access(&self) -> SkillAccess {
        let editable = matches!(self.source, SkillSource::User { .. })
            && self.link.is_none()
            && self.made.is_none()
            && refused_name(&self.name).is_none()
            && self.text().is_some();
        if editable {
            SkillAccess::Editable
        } else {
            SkillAccess::ReadOnly
        }
    }

    /// The two halves of its revision: its `SKILL.md`'s, which an edit
    /// compares, and the rest's, which a delete compares too.
    fn revision(&self) -> ConfigRevision {
        let rest: Vec<_> = self
            .files
            .iter()
            .filter(|(path, _)| *path != SKILL_FILE)
            .collect();
        let (file, rest) = (hash(self.files.get(SKILL_FILE)), hash((rest, &self.link)));
        ConfigRevision::new(format!("{file}.{rest}"))
    }

    fn info(&self, all: &[Self]) -> SkillInfo {
        let read = self.read();
        let winner = all
            .iter()
            .find(|other| other.name == self.name && other.read().is_ok());
        let (read, status) = match read {
            Err(message) => (None, SkillStatus::Skipped { message }),
            Ok(read) => match winner.filter(|winner| winner.source != self.source) {
                Some(winner) => {
                    let by = SkillOverride::new(winner.source.clone(), winner.path());
                    (Some(read), SkillStatus::Overridden { by })
                }
                None => (Some(read), SkillStatus::Used),
            },
        };
        let link = match &self.made {
            Some(SkillPlace::BrokenLink(to)) => Some(to.clone()),
            Some(SkillPlace::Unlistable(to)) => to.clone(),
            None => self.link.clone(),
        };
        let whole = self.link.is_none() && self.made.is_none();
        let files = (matches!(self.source, SkillSource::User { .. }) && whole)
            .then(|| u64::try_from(self.files.len()).unwrap_or(u64::MAX));
        SkillInfo::new(
            self.name.clone(),
            read.as_ref().map(|read| read.description.clone()),
            self.source.clone(),
            self.path(),
            link,
            files,
            self.access(),
            read.as_ref().map(|read| read.model_invocation),
            status,
        )
    }
}

/// The skills the module says, but a project's.
fn seeded() -> Vec<Skill> {
    let (rho, agents) = (own(SkillFolder::Rho), own(SkillFolder::Agents));
    let mut team_style = Skill::plain(agents.clone(), "team-style", "House style for docs.");
    team_style.link = Some(
        rho_home()
            .with_file_name("dotfiles")
            .join("skills")
            .join("team-style"),
    );
    let pdf_tools = "---\nname: pdf-tools\n\
        description: Reads, splits and joins PDF files.\n---\n\n\
        Use scripts/split.py to split a file by page.\n\
        Read reference.md for the options.\n";
    vec![
        Skill::plain(SkillSource::BuiltIn, "rho-config", "Configures Rho."),
        Skill::by_hand(SkillSource::BuiltIn, "rho-init", "Writes AGENTS.md."),
        Skill::plain(
            SkillSource::BuiltIn,
            "rho-workflow-authoring",
            "Writes and runs Rho workflows.",
        ),
        Skill::plain(
            rho,
            "release-notes",
            "Drafts release notes from merged pull requests.",
        ),
        Skill::new(
            agents.clone(),
            "My Skill",
            &[(
                SKILL_FILE,
                b"---\nname: my-skill\ndescription: Mine.\n---\n\nDo it my way.\n",
            )],
        ),
        Skill::new(
            agents.clone(),
            "draft-email",
            &[(SKILL_FILE, b"---\nname: draft-email\n---\n\nBe brief.\n")],
        ),
        Skill::new(
            agents.clone(),
            "pdf-tools",
            &[
                (SKILL_FILE, pdf_tools.as_bytes()),
                ("assets/icon.bin", b"\0\x01\x02\x03"),
                ("reference.md", b"# Options\n\n--pages 1-3\n"),
                ("scripts/split.py", b"import sys\n\nprint(sys.argv)\n"),
            ],
        ),
        Skill::plain(agents.clone(), "release-notes", "Another agent's notes."),
        team_style,
        Skill::new(agents, "unfinished", &[("notes.txt", b"Later.\n")]),
        Skill::plain(
            SkillSource::Plugin {
                plugin: "rho-pstack".to_owned(),
                scope: PluginScope::User,
                directory: "architect".to_owned(),
            },
            "architect",
            "Sketches a design before code.",
        ),
    ]
}

impl FakeSkills {
    pub(super) fn new(script: &Script) -> Self {
        Self {
            methods: script.skills,
            skills: seeded(),
            stops_halfway: false,
        }
    }

    /// Refuses `method` as a daemon from before skills would.
    fn served(&self, method: &str) -> Result<(), RpcError> {
        if self.methods == SkillMethods::Missing {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                format!("unknown method {method}"),
            ));
        }
        Ok(())
    }

    /// Every skill a session in `workspace` would find, highest precedence
    /// first.
    fn found(&self, workspace: Option<&Path>) -> Vec<Skill> {
        let plugins = |skill: &&Skill| matches!(skill.source, SkillSource::Plugin { .. });
        let project = workspace.map(|workspace| {
            let source = SkillSource::Project {
                directory: in_workspace(workspace, ".agents/skills"),
            };
            Skill::by_hand(source, "deploy", "Ships a branch to staging.")
        });
        let loose = self.skills.iter().filter(|skill| !plugins(skill)).cloned();
        loose
            .chain(project)
            .chain(self.skills.iter().filter(plugins).cloned())
            .collect()
    }

    /// Answers `rho/skills/list`.
    pub(super) fn list(&self, params: &SkillsListParams) -> Result<SkillsListResponse, RpcError> {
        self.served(rho_protocol::SKILLS_LIST)?;
        let found = self.found(params.workspace.as_deref());
        let skills = found.iter().map(|skill| skill.info(&found)).collect();
        Ok(SkillsListResponse::new(skills))
    }

    /// Answers `rho/skills/file/get`.
    pub(super) fn get(
        &self,
        params: &SkillsFileGetParams,
    ) -> Result<SkillsFileGetResponse, RpcError> {
        self.served(rho_protocol::SKILLS_FILE_GET)?;
        let skill = self
            .found(params.workspace.as_deref())
            .into_iter()
            .find(|skill| skill.source == params.source && skill.name == params.name)
            .ok_or_else(|| invalid(format!("there is no skill '{}' there", params.name)))?;
        let others = skill.files.iter().filter(|(path, _)| *path != SKILL_FILE);
        let others = others.map(|(path, bytes)| {
            SkillFile::new(path.clone(), u64::try_from(bytes.len()).unwrap_or(u64::MAX))
        });
        Ok(SkillsFileGetResponse::new(
            skill.path(),
            skill.text(),
            skill.revision(),
            others.collect(),
        ))
    }

    /// The user's skill `name` in `folder`.
    fn own(&mut self, folder: SkillFolder, name: &str) -> Option<&mut Skill> {
        self.skills
            .iter_mut()
            .find(|skill| skill.source == own(folder) && skill.name == name)
    }

    /// Handles `rho/skills/file/set`.
    pub(super) fn set(
        &mut self,
        params: SkillsFileSetParams,
    ) -> Result<SkillsFileSetResponse, RpcError> {
        self.served(rho_protocol::SKILLS_FILE_SET)?;
        let SkillsFileSetParams {
            folder,
            name,
            revision,
            text,
            ..
        } = params;
        if let Some(why) = refused_name(&name) {
            return Err(invalid(why.to_owned()));
        }
        parse(&name, &text).map_err(invalid)?;
        let path = user_folder(folder).join(&name).join(SKILL_FILE);
        let bytes = text.into_bytes();
        let Some(read) = revision else {
            let user = |skill: &&Skill| matches!(skill.source, SkillSource::User { .. });
            let mut users = self.skills.iter().filter(user);
            if let Some(taken) = users.find(|skill| skill.name.eq_ignore_ascii_case(&name)) {
                let folder = taken.folder().unwrap_or_default();
                return Err(invalid(format!(
                    "skill '{name}' already exists, in {}",
                    folder.display()
                )));
            }
            let skill = Skill::new(own(folder), &name, &[(SKILL_FILE, &bytes)]);
            let revision = skill.revision();
            self.skills.push(skill);
            return Ok(SkillsFileSetResponse::new(path, revision));
        };
        let skill = self.own(folder, &name).ok_or_else(|| changed(&path))?;
        if skill.access() != SkillAccess::Editable {
            return Err(invalid(format!(
                "{} is a link, or in a linked folder, or not a file, so rho does not change it",
                path.display()
            )));
        }
        let file = |revision: &ConfigRevision| {
            let halves = revision.as_str().split_once('.');
            halves.map(|(file, _)| file.to_owned())
        };
        if file(&read) != file(&skill.revision()) {
            return Err(changed(&path));
        }
        skill.files.insert(SKILL_FILE.to_owned(), bytes);
        Ok(SkillsFileSetResponse::new(path, skill.revision()))
    }

    /// Handles `rho/skills/delete`.
    pub(super) fn delete(
        &mut self,
        params: &SkillsDeleteParams,
    ) -> Result<SkillsDeleteResponse, RpcError> {
        self.served(rho_protocol::SKILLS_DELETE)?;
        let SkillsDeleteParams {
            folder,
            name,
            revision,
            ..
        } = params;
        let path = user_folder(*folder).join(name);
        let halfway = std::mem::take(&mut self.stops_halfway);
        let skill = self.own(*folder, name).ok_or_else(|| changed(&path))?;
        if skill.revision() != *revision {
            return Err(changed(&path));
        }
        let real = skill.link.is_none();
        if real {
            let mut others = self.skills.iter();
            let link = others.find(|other| {
                matches!(other.source, SkillSource::User { .. })
                    && other.link.as_ref().is_some_and(|to| to.starts_with(&path))
            });
            if let Some(link) = link.and_then(Skill::folder) {
                return Err(invalid(format!(
                    "{} links to {} or into it, so deleting this would break that; delete that \
                     link first",
                    link.display(),
                    path.display()
                )));
            }
        }
        let skill = self.own(*folder, name).ok_or_else(|| changed(&path))?;
        if halfway {
            skill.files.remove(SKILL_FILE);
            skill.name = format!("{name}.0f1e.deleting");
            let rest = path.with_file_name(&skill.name);
            return Err(RpcError::new(
                ErrorCode::InternalError,
                format!(
                    "deleted only part of {}, whose rest is now {}: permission denied",
                    path.display(),
                    rest.display()
                ),
            ));
        }
        let source = own(*folder);
        self.skills
            .retain(|skill| skill.source != source || skill.name != *name);
        Ok(SkillsDeleteResponse::new())
    }

    /// What `folder` is for `rho/fs/look`, if the user keeps skills in it or
    /// it is one's.
    pub(super) fn resolve(&self, folder: &Path) -> Option<FsResolved> {
        let real = |folder: &Path| {
            let path = HostPath::new(folder.to_string_lossy());
            FsResolved::Folder {
                real: path.clone(),
                project: path,
            }
        };
        if [SkillFolder::Rho, SkillFolder::Agents]
            .map(user_folder)
            .iter()
            .any(|it| it == folder)
        {
            return Some(real(folder));
        }
        let mut skills = self.skills.iter();
        let skill = skills.find(|skill| skill.folder().as_deref() == Some(folder))?;
        Some(match (&skill.made, &skill.link) {
            (Some(SkillPlace::BrokenLink(_)), _) => FsResolved::NotFolder,
            (_, link) => real(link.as_deref().unwrap_or(folder)),
        })
    }

    /// The bytes of the file at `path` in the skill's folder `folder`, for
    /// `rho/fs/read`, unless no skill has it.
    pub(super) fn file(&self, folder: &Path, path: &str) -> Option<Vec<u8>> {
        let mut skills = self.skills.iter();
        let skill = skills.find(|skill| skill.folder().as_deref() == Some(folder))?;
        skill.files.get(path).cloned()
    }
}

impl FakeDaemon {
    /// The files of the user's skill `name` in `folder` now: each one's
    /// bytes, by its path from the skill's folder; `None` when there is no
    /// such skill.
    pub fn skill_files(
        &self,
        folder: SkillFolder,
        name: &str,
    ) -> Option<BTreeMap<String, Vec<u8>>> {
        let mut state = self.service.lock();
        Some(state.skills.own(folder, name)?.files.clone())
    }

    /// Writes `file` of the user's skill `name` in `folder`, or deletes it
    /// when `None`, as a hand edit does.
    ///
    /// # Panics
    ///
    /// Panics if the user has no such skill.
    pub fn edit_skill_file(
        &self,
        folder: SkillFolder,
        name: &str,
        file: &str,
        bytes: Option<&[u8]>,
    ) {
        let mut state = self.service.lock();
        let skill = state.skills.own(folder, name).expect("a skill of theirs");
        match bytes {
            Some(bytes) => skill.files.insert(file.to_owned(), bytes.to_vec()),
            None => skill.files.remove(file),
        };
    }

    /// Adds the user's skill `name` in `folder`, whose `SKILL.md` is `text`,
    /// as they do by hand.
    pub fn add_skill(&self, folder: SkillFolder, name: &str, text: &str) {
        let skill = Skill::new(own(folder), name, &[(SKILL_FILE, text.as_bytes())]);
        self.service.lock().skills.skills.push(skill);
    }

    /// Deletes the user's skill `name` in `folder`, as they do by hand.
    pub fn remove_skill(&self, folder: SkillFolder, name: &str) {
        let source = own(folder);
        let skills = &mut self.service.lock().skills.skills;
        skills.retain(|skill| skill.source != source || skill.name != name);
    }

    /// Links `from`'s skill `name` to the user's skill of that name in `to`,
    /// as they do by hand.
    ///
    /// # Panics
    ///
    /// Panics if the user has no such skill.
    pub fn link_skill(&self, from: SkillFolder, to: SkillFolder, name: &str) {
        let skills = &mut self.service.lock().skills;
        let target = skills.own(to, name).expect("a skill of theirs").clone();
        let link = Skill {
            source: own(from),
            link: target.folder(),
            ..target
        };
        skills.skills.insert(0, link);
    }

    /// Makes `place` of the folder of the user's skill `name` in `folder`.
    ///
    /// # Panics
    ///
    /// Panics if the user has no such skill.
    pub fn place_skill(&self, folder: SkillFolder, name: &str, place: SkillPlace) {
        let mut state = self.service.lock();
        let skill = state.skills.own(folder, name).expect("a skill of theirs");
        skill.made = Some(place);
    }

    /// Makes the next delete of a skill stop halfway, as one does at a file
    /// it can't remove: what is left has another name, and no `SKILL.md`.
    pub fn stop_next_skill_delete_halfway(&self) {
        self.service.lock().skills.stops_halfway = true;
    }
}
