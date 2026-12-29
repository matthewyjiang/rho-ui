//! What the user entered on a session's surfaces and the session hasn't
//! taken, by surface and place in its data model.
//!
//! It goes back into a surface that is built again, and is dropped once
//! - an event carried it and the session took that,
//! - the agent wrote that place or made the surface again, also while nobody
//!   followed the session, or
//! - nothing the surface's root reaches shows it any more.
//!
//! These are the rules of rho's terminal UI (`tui/surface/unsent.rs` there).
//! Only one differs, as this client opens a window of a session: the first
//! call there that shows a surface carries it whole, as if it made it. When
//! the call a value was last seen under isn't loaded, nothing tells whether
//! the surface was made again since. The value then goes back only under the
//! same question ([`Controls::asked`]).
//!
//! In a list that a template repeats for, a row may stand for another item by
//! then: any change the agent makes to the list drops what its rows hold. A
//! password is never kept, nor is anything on a surface too large to read
//! whole, whose rest may hide a password field.

use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write as _,
};

use a2ui::{DataModel, MessageProcessor, Pointer};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use super::{
    field::FieldKind,
    store::Sent,
    tree::{overlap, Input, Node, Placeholder, SurfaceTree},
};

/// A value the user entered on a surface and hasn't sent, for an app to save
/// and put back ([`super::SurfaceStore::put_back`]).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entered {
    surface: String,
    #[serde(with = "place")]
    place: Pointer,
    value: Value,
    /// The latest call that showed the surface with the value on it.
    call: String,
    /// What the agent had written there.
    replaced: Fingerprint,
    /// What was asked there; `None` where the agent alone showed no control.
    asked: Option<Fingerprint>,
    #[serde(skip)]
    taken: bool,
}

impl std::fmt::Debug for Entered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entered").finish_non_exhaustive()
    }
}

impl Entered {
    /// The ID of the surface it was entered on.
    pub fn surface(&self) -> &str {
        &self.surface
    }

    /// Whether the session took it. It only shows then what was answered,
    /// until [`super::SurfaceStore::forget_taken`], and isn't to be saved.
    pub fn is_taken(&self) -> bool {
        self.taken
    }
}

mod place {
    use a2ui::Pointer;
    use serde::{de::Error as _, Deserialize as _, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(place: &Pointer, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(place)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Pointer, D::Error> {
        Pointer::parse(&String::deserialize(from)?).map_err(D::Error::custom)
    }
}

/// A SHA-256, in hex, whatever the order of an object's members: a surface
/// sent whole may have another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Fingerprint(String);

impl Fingerprint {
    fn of(mut value: Value) -> Self {
        value.sort_all_objects();
        let mut hex = String::with_capacity(64);
        for byte in Sha256::digest(value.to_string()) {
            // Writing to a string can't fail.
            let _ = write!(hex, "{byte:02x}");
        }
        Self(hex)
    }
}

/// An [`Entered`], and whether the surface as built now holds it.
#[derive(Debug)]
struct Kept {
    entered: Entered,
    is_shown: bool,
}

/// The calls that showed a surface, from the latest that started it.
#[derive(Debug)]
struct Calls {
    /// Whether the first made the surface in place of an earlier one, rather
    /// than bringing whole one that was there.
    replaces: bool,
    seen: Vec<String>,
}

/// What the calls say of the surface a value was entered on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Same,
    /// The value's call isn't loaded.
    Unknown,
    Another,
}

#[derive(Debug, Default)]
pub(super) struct Unsent {
    kept: BTreeMap<(String, Pointer), Kept>,
    calls: HashMap<String, Calls>,
}

impl Unsent {
    pub(super) fn all(&self) -> impl Iterator<Item = &Entered> {
        self.kept.values().map(|kept| &kept.entered)
    }

    pub(super) fn keeps(&self, surface: &str, place: &Pointer) -> bool {
        self.of(surface)
            .any(|kept| kept.entered.place == *place && !kept.entered.taken)
    }

    fn of<'a>(&'a self, surface: &'a str) -> impl Iterator<Item = &'a Kept> {
        (self.kept.values()).filter(move |kept| kept.entered.surface == surface)
    }

    /// Takes `entered`, for a surface yet to be built. Returns its surface.
    pub(super) fn put_back(&mut self, entered: Entered) -> String {
        let surface = entered.surface.clone();
        let key = (surface.clone(), entered.place.clone());
        self.kept.entry(key).or_insert(Kept {
            entered,
            is_shown: false,
        });
        surface
    }

    /// `call` showed `surface` with `messages`.
    pub(super) fn shown(&mut self, surface: &str, call: &str, messages: &[Value], sent: Sent) {
        let has = |kind: &str| messages.iter().any(|message| message.get(kind).is_some());
        let deletes = has("deleteSurface");
        let before = self.calls.get_mut(surface);
        let again =
            (before.as_ref()).is_some_and(|calls| calls.seen.iter().any(|seen| seen == call));
        let starts = deletes || has("createSurface");
        if !starts && before.is_none() {
            // It changes a surface that isn't here. The values still wait.
            return;
        }
        if starts || again {
            // It is built anew, or an older state of it is written over it.
            for ((of, _), kept) in &mut self.kept {
                kept.is_shown &= of != surface;
            }
        }
        match before {
            Some(calls) if !starts => {
                if !again {
                    calls.seen.push(call.to_owned());
                }
            }
            before => {
                let calls = Calls {
                    replaces: sent == Sent::AsCalled && (deletes || before.is_some()),
                    seen: vec![call.to_owned()],
                };
                self.calls.insert(surface.to_owned(), calls);
            }
        }
    }

    /// Whether it keeps values of `surface`, and a call showed that.
    pub(super) fn can_settle(&self, surface: &str) -> bool {
        self.calls.contains_key(surface) && self.of(surface).next().is_some()
    }

    /// The user entered `value` at `place`, in place of what they entered
    /// there, in it or around it, so that no two values are for the same part
    /// of the data. `before` is the surface they entered it on, and `after`
    /// the one with it.
    ///
    /// A password isn't kept. The value itself may take its field away, so
    /// both are asked, and it is kept only if `before` shows what it was
    /// entered in.
    pub(super) fn enter(
        &mut self,
        surface: &str,
        place: &Pointer,
        value: Value,
        agent: &Agent<'_>,
        [before, after]: [Option<&SurfaceTree>; 2],
    ) {
        self.forget(surface, |kept| overlap(place, &kept.entered.place));
        let (Some(before), Some(after)) = (
            before.and_then(Controls::read),
            after.and_then(Controls::read),
        ) else {
            return;
        };
        let has_password = before.has_password_at(place) || after.has_password_at(place);
        if has_password || before.at(place).next().is_none() {
            return;
        }
        let entered = Entered {
            surface: surface.to_owned(),
            place: place.clone(),
            value,
            call: self.latest(surface),
            replaced: agent.wrote(place),
            asked: agent.asked(place),
            taken: false,
        };
        let kept = Kept {
            entered,
            is_shown: true,
        };
        self.kept.insert((surface.to_owned(), place.clone()), kept);
    }

    fn latest(&self, surface: &str) -> String {
        let last = self.calls.get(surface).and_then(|calls| calls.seen.last());
        last.cloned().unwrap_or_default()
    }

    fn forget(&mut self, surface: &str, gone: impl Fn(&Kept) -> bool) {
        self.kept
            .retain(|(of, _), kept| of != surface || !gone(kept));
    }

    pub(super) fn forget_at(&mut self, surface: &str, place: &Pointer) {
        self.forget(surface, |kept| kept.entered.place == *place);
    }

    pub(super) fn forget_all(&mut self, surface: &str) {
        self.forget(surface, |_| true);
    }

    /// The places and values an event of `surface` carries that `carries`
    /// their places.
    pub(super) fn carried(
        &self,
        surface: &str,
        carries: impl Fn(&Pointer) -> bool,
    ) -> Vec<(Pointer, Value)> {
        self.of(surface)
            .filter(|kept| kept.is_shown && carries(&kept.entered.place))
            .map(|kept| (kept.entered.place.clone(), kept.entered.value.clone()))
            .collect()
    }

    /// The session took `carried`. What the user entered since stays unsent.
    pub(super) fn taken(&mut self, surface: &str, carried: &[(Pointer, Value)]) {
        for (place, value) in carried {
            let kept = self.kept.get_mut(&(surface.to_owned(), place.clone()));
            if let Some(kept) = kept.filter(|kept| kept.entered.value == *value) {
                kept.entered.taken = true;
            }
        }
    }

    pub(super) fn forget_taken(&mut self, held: impl Fn(&str, &Pointer) -> bool) {
        self.kept
            .retain(|(surface, place), kept| !kept.entered.taken || held(surface, place));
    }

    /// Drops what the agent wrote since it was entered on `surface`, which
    /// has `data`.
    pub(super) fn forget_rewritten(&mut self, surface: &str, agent: &Agent<'_>, data: &DataModel) {
        let latest = self.latest(surface);
        let Self { kept, calls } = self;
        let calls = calls.get(surface);
        kept.retain(|(of, place), kept| {
            let entered = &kept.entered;
            if of != surface {
                return true;
            }
            if kept.is_shown && data.get(place) != Some(&entered.value) {
                return false;
            }
            // No call came since it was last compared with the agent's.
            kept.is_shown && entered.call == latest
                || stands(calls, &entered.call) != Surface::Another
                    && agent.wrote(place) == entered.replaced
        });
    }

    /// The first value kept for `surface` that its controls can show and
    /// don't, by place. One that another question took the place of is
    /// dropped.
    pub(super) fn missing(
        &mut self,
        surface: &str,
        controls: &Controls<'_>,
        agent: &Agent<'_>,
        data: &DataModel,
    ) -> Option<(Pointer, Value)> {
        let Self { kept, calls } = self;
        let calls = calls.get(surface);
        kept.retain(|(of, place), kept| {
            let entered = &kept.entered;
            of != surface
                || kept.is_shown
                || stands(calls, &entered.call) != Surface::Unknown
                || controls.shown(place, &entered.value).is_none()
                || entered.asked.is_some() && agent.asked(place) == entered.asked
        });
        self.of(surface).find_map(|kept| {
            let place = &kept.entered.place;
            let value = controls.shown(place, &kept.entered.value)?;
            (data.get(place) != Some(&value)).then(|| (place.clone(), value))
        })
    }

    /// Drops what no control of `surface` shows, and choices no longer
    /// offered. What stays is on the surface as the latest call left it.
    pub(super) fn settle(&mut self, surface: &str, controls: &Controls<'_>, agent: &Agent<'_>) {
        let latest = self.latest(surface);
        self.kept.retain(|(of, place), kept| {
            if of != surface {
                return true;
            }
            let Some(value) = controls.shown(place, &kept.entered.value) else {
                return false;
            };
            kept.is_shown = true;
            kept.entered.value = value;
            if kept.entered.call != latest {
                kept.entered.call.clone_from(&latest);
                kept.entered.asked = agent.asked(place);
            }
            true
        });
    }
}

/// Whether the surface that `calls` showed is the one `call` did.
fn stands(calls: Option<&Calls>, call: &str) -> Surface {
    match calls {
        Some(calls) if calls.seen.iter().any(|seen| seen == call) => Surface::Same,
        Some(calls) if calls.replaces => Surface::Another,
        _ => Surface::Unknown,
    }
}

/// A surface as the agent alone made it, without what the user entered.
pub(super) struct Agent<'a> {
    data: &'a DataModel,
    /// `None` for a surface too large to read whole.
    controls: Option<Controls<'a>>,
}

impl<'a> Agent<'a> {
    /// `surface` of `agent`, which has only the agent's messages; `tree` is
    /// that surface read out of it.
    pub(super) fn of(
        agent: &'a MessageProcessor,
        surface: &str,
        tree: Option<&'a SurfaceTree>,
    ) -> Option<Self> {
        Some(Self {
            data: agent.surface(surface)?.data(),
            controls: tree.and_then(Controls::read),
        })
    }

    /// What it wrote at `place`: in a list, the whole outermost one, which
    /// says what each row stands for.
    fn wrote(&self, place: &Pointer) -> Fingerprint {
        let value = std::iter::successors(place.parent(), Pointer::parent)
            .filter_map(|above| self.data.get(&above).filter(|value| value.is_array()))
            .last()
            .or_else(|| self.data.get(place));
        Fingerprint::of(json!([value]))
    }

    /// What it asks at `place`: its words alone, as a text can repeat what
    /// the user entered.
    fn asked(&self, place: &Pointer) -> Option<Fingerprint> {
        self.controls.as_ref()?.asked(place)
    }
}

/// The inputs a surface's root reaches, those in closed parts included.
pub(super) struct Controls<'a> {
    inputs: Vec<Control<'a>>,
    /// The first is what is in none.
    sections: Vec<Section<'a>>,
}

#[derive(Clone, Default)]
struct Section<'a> {
    /// Its title, after those of the sections it is in.
    titles: Vec<&'a str>,
    /// What it says, but for the sections in it.
    texts: Vec<&'a str>,
}

struct Control<'a> {
    node: &'a Node,
    input: &'a Input,
    section: usize,
}

impl<'a> Controls<'a> {
    /// `None` for a surface too large to read whole.
    pub(super) fn read(tree: &'a SurfaceTree) -> Option<Self> {
        let mut read = Self {
            inputs: Vec::new(),
            sections: vec![Section::default()],
        };
        let mut pending = vec![(&tree.root, 0)];
        while let Some((node, mut section)) = pending.pop() {
            let input = match node {
                Node::Placeholder(Placeholder::Truncated) => return None,
                Node::Collapsible(details) => {
                    let mut titles = read.sections[section].titles.clone();
                    titles.push(&details.title);
                    section = read.sections.len();
                    read.sections.push(Section {
                        titles,
                        texts: Vec::new(),
                    });
                    None
                }
                Node::Text(text) => {
                    read.sections[section].texts.push(&text.text);
                    None
                }
                Node::Tabs(tabs) => {
                    let titles = tabs.tabs.iter().map(|tab| tab.title.as_str());
                    read.sections[section].texts.extend(titles);
                    None
                }
                Node::Modal(modal) => {
                    read.sections[section].texts.push(&modal.trigger.text);
                    None
                }
                Node::CheckBox(checkbox) => Some(&checkbox.input),
                Node::Field(field) => Some(&field.input),
                Node::Choices(choices) => Some(&choices.input),
                Node::Slider(slider) => Some(&slider.input),
                Node::Icon(_)
                | Node::Media(_)
                | Node::Divider(_)
                | Node::Stack(_)
                | Node::Card(_)
                | Node::Button(_)
                | Node::Placeholder(_) => None,
            };
            read.inputs.extend(input.map(|input| Control {
                node,
                input,
                section,
            }));
            let children = node.children().into_iter().rev();
            pending.extend(children.map(|child| (child, section)));
        }
        Some(read)
    }

    fn at<'b>(&'b self, place: &'b Pointer) -> impl Iterator<Item = &'b Control<'a>> {
        (self.inputs.iter()).filter(move |control| control.input.binding.as_ref() == Some(place))
    }

    /// Whether `place` is that of a password field, or holds it or is in it.
    fn has_password_at(&self, place: &Pointer) -> bool {
        self.inputs.iter().any(|control| {
            matches!(control.node, Node::Field(field) if field.kind == FieldKind::Obscured)
                && (control.input.binding.as_ref()).is_some_and(|at| overlap(at, place))
        })
    }

    /// What the controls at `place` show of `value`: of choices, those that
    /// one of them offers. `None` if they show nothing of it, or a password
    /// is there.
    fn shown(&self, place: &Pointer, value: &Value) -> Option<Value> {
        if self.has_password_at(place) {
            return None;
        }
        let mut pickers = Vec::new();
        for control in self.at(place) {
            match control.node {
                Node::Choices(choices) => pickers.push(choices),
                _ => return Some(value.clone()),
            }
        }
        let is_offered = |value: &&Value| {
            let mut options = pickers.iter().flat_map(|picker| &picker.options);
            options.any(|option| value.as_str() == Some(&option.value))
        };
        if pickers.is_empty() {
            return None;
        }
        let chosen = value.as_array()?;
        let offered: Vec<_> = chosen.iter().filter(is_offered).cloned().collect();
        (chosen.is_empty() || !offered.is_empty()).then_some(Value::Array(offered))
    }

    /// What the reader is asked at `place`: the controls there with their
    /// choices, the texts of the section each is in, and its titles.
    fn asked(&self, place: &Pointer) -> Option<Fingerprint> {
        let asked = self.at(place).map(|control| {
            let options: Vec<_> = match control.node {
                Node::Choices(choices) => (choices.options.iter())
                    .map(|option| [&option.label, &option.value])
                    .collect(),
                _ => Vec::new(),
            };
            let section = &self.sections[control.section];
            json!([
                section.titles,
                section.texts,
                control.input.label,
                control.input.accessible_name,
                options
            ])
        });
        let asked: Vec<_> = asked.collect();
        (!asked.is_empty()).then(|| Fingerprint::of(asked.into()))
    }
}
