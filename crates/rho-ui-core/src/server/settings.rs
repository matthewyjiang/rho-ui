//! The settings file's text when more than one app changes it: the desktop
//! app and every open page keep a copy, and each writes only what changed
//! in its own.
//!
//! One setting is guarded: that a machine's Rho trusts projects' hooks
//! ([`TRUST`]), which lets a project run programs. Once a person turned it
//! off, no app's old copy or late change may turn it on again.

use std::collections::{HashMap, HashSet};

use crate::BridgeAddress;

/// What the key of the guarded setting ends with, `local.` or `machine.ID.`
/// before it. The setting is off where it has no line.
const TRUST: &str = ".trust_project_hooks";

/// The settings file `file` with only what an app changed in its own copy,
/// from `was` to `now`: `key = value` lines, of which the last with a key
/// counts. Every other line stays, also one this version can't read. A
/// machine (`machine.ID.` lines) is there whole or not at all: one the app
/// removed goes with all its lines, and a change to one removed from the
/// file meanwhile doesn't bring it back, and one it added takes nothing
/// over from another of the same ID. What didn't change isn't written
/// even to a file that lost it, as one deleted to start over: an old copy
/// never turns a setting on again.
pub fn with_changes(file: &str, was: &str, now: &str) -> String {
    let mut lines: Vec<&str> = file.lines().collect();
    let (old, new) = (by_key(was), by_key(now));
    let (had, has) = (machines(&old), machines(&new));
    // One the app knows by another address, as one of the same ID took its
    // place: trust in the one is none in the other.
    let there = by_key(file);
    let another = |id: &str| had.contains(id) && address(&there, id) != address(&old, id);
    let in_file: HashSet<&str> = lines.iter().filter_map(|line| machine(key(line))).collect();
    lines.retain(|line| {
        let key = key(line);
        let gone = old.contains_key(key) && !new.contains_key(key);
        // Removed, or added, and so in the file only if another app added
        // one of that ID.
        let machine_gone = machine(key).is_some_and(|id| had.contains(id) != has.contains(id));
        // Trust the app doesn't know of was for the address it had.
        let moved = key.ends_with(TRUST)
            && machine(key).is_some_and(|id| {
                (another(id) || !old.contains_key(key)) && address(&old, id) != address(&new, id)
            });
        !gone && !machine_gone && !moved
    });
    for line in now.lines() {
        let key = key(line);
        // An earlier line with the same key doesn't count.
        let changed = old.get(key) != Some(&line) && new.get(key) == Some(&line);
        let id = machine(key);
        let removed = id.is_some_and(|id| had.contains(id) && !in_file.contains(id));
        let misplaced = key.ends_with(TRUST) && id.is_some_and(another);
        if !changed || removed || misplaced {
            continue;
        }
        if let Some(at) = lines.iter().rposition(|line| self::key(line) == key) {
            lines[at] = line;
        } else {
            // Beside its machine's other lines.
            let last = lines
                .iter()
                .rposition(|line| id.is_some() && machine(self::key(line)) == id);
            lines.insert(last.map_or(lines.len(), |last| last + 1), line);
        }
    }
    lines.iter().flat_map(|line| [*line, "\n"]).collect()
}

/// The key of a `key = value` line; of any other, the line.
fn key(line: &str) -> &str {
    line.split('=').next().unwrap_or_default().trim()
}

/// The ID in a `machine.ID.FIELD` key. An ID may have dots.
fn machine(key: &str) -> Option<&str> {
    let (id, _) = key.strip_prefix("machine.")?.rsplit_once('.')?;
    Some(id)
}

/// Where the machine `id` is reached, by `lines`: over ssh at its ID unless
/// they say otherwise.
fn address(lines: &HashMap<&str, &str>, id: &str) -> String {
    let value = |field: &str| {
        let line = lines.get(format!("machine.{id}.{field}").as_str())?;
        let (_, value) = line.split_once('=')?;
        Some(value.trim()).filter(|value| !value.is_empty())
    };
    let ssh = || value("ssh").unwrap_or(id).to_owned();
    // One written by hand may leave out what the app adds.
    value("bridge").map_or_else(ssh, |bridge| {
        BridgeAddress::parse(bridge).map_or_else(|_| bridge.to_owned(), |known| known.to_string())
    })
}

/// The line that counts for each key of `text`.
fn by_key(text: &str) -> HashMap<&str, &str> {
    text.lines().map(|line| (key(line), line)).collect()
}

/// The machines `lines` name. The guarded setting alone names none.
fn machines<'a>(lines: &HashMap<&'a str, &'a str>) -> HashSet<&'a str> {
    let keys = lines.keys().filter(|key| !key.ends_with(TRUST));
    keys.filter_map(|key| machine(key)).collect()
}

/// `was` as if it had what `now` turned on of the guarded setting, so that
/// [`with_changes`] doesn't: for a change that comes late, as a person may
/// have turned it off elsewhere since.
pub fn without_late_trust(was: &str, now: &str) -> String {
    let old = by_key(was);
    let late = now
        .lines()
        .filter(|line| key(line).ends_with(TRUST) && old.get(key(line)) != Some(line));
    was.lines()
        .chain(late)
        .flat_map(|line| [line, "\n"])
        .collect()
}

/// `saved` without what the change from `was` to `now` turns on of the
/// guarded setting: a person's new choice, though an earlier one came too
/// late ([`without_late_trust`]).
pub(super) fn with_new_trust(saved: &str, was: &str, now: &str) -> String {
    let (old, new) = (by_key(was), by_key(now));
    let chosen = |key: &str| {
        let line = new.get(key).filter(|_| key.ends_with(TRUST));
        line.is_some_and(|line| old.get(key) != Some(line))
    };
    let lines = saved.lines().filter(|line| !chosen(key(line)));
    lines.flat_map(|line| [line, "\n"]).collect()
}

/// The lines of `text` that say which machines' Rho trusts projects' hooks,
/// and where those machines are; none if it trusts on none.
pub fn trust_lines(text: &str) -> String {
    let lines = || text.lines().map(|line| (key(line), line));
    if !lines().any(|(key, _)| key.ends_with(TRUST)) {
        return String::new();
    }
    let fields = [TRUST, ".ssh", ".bridge"];
    lines()
        .filter(|(key, _)| fields.iter().any(|field| key.ends_with(field)))
        .flat_map(|(_, line)| [line, "\n"])
        .collect()
}

/// Whether `now` lacks some of the guarded setting that `before` has.
pub fn turns_trust_off(before: &str, now: &str) -> bool {
    let (before, now) = (by_key(before), by_key(now));
    let mut given = before.iter().filter(|(key, _)| key.ends_with(TRUST));
    given.any(|(key, line)| now.get(key) != Some(line))
}

/// `text` without the guarded setting, where a page or its server is from
/// before 0.27 and `text` is written over the whole file, whatever was
/// turned off there meanwhile.
pub fn without_trust(text: &str) -> String {
    let lines = text.lines().filter(|line| !key(line).ends_with(TRUST));
    lines.flat_map(|line| [line, "\n"]).collect()
}

#[cfg(test)]
mod tests {
    use super::{turns_trust_off, with_changes, without_late_trust};

    /// As an app that knows every setting writes them, with one machine.
    const LOADED: &str =
        "appearance = dark\nui_scale = 100\nmachine.a.b.label = A\nmachine.a.b.ssh = a.b\n";

    #[test]
    fn only_what_changed_is_written() {
        let elsewhere = "appearance = light\nui_scale = 100\nsend_key = later\n# mine\n\
                         machine.a.b.label = A\nmachine.a.b.ssh = a.b\nmachine.new.ssh = new\n";
        assert_eq!(with_changes(elsewhere, LOADED, LOADED), elsewhere);
        assert_eq!(
            with_changes(elsewhere, LOADED, &LOADED.replace("100", "125")),
            elsewhere.replace("100", "125")
        );
        // A setting the file didn't name, and one that is set no more.
        let with_icon = format!("{LOADED}local.icon = server\n");
        let added = with_changes(elsewhere, LOADED, &with_icon);
        assert_eq!(added, format!("{elsewhere}local.icon = server\n"));
        assert_eq!(with_changes(&added, &with_icon, LOADED), elsewhere);
        assert_eq!(
            with_changes("", LOADED, &with_icon),
            "local.icon = server\n"
        );
        // The last line of a key is the one that counts.
        assert_eq!(
            with_changes(
                "ui_scale = 90\nui_scale = 100\n",
                LOADED,
                &LOADED.replace("100", "125")
            ),
            "ui_scale = 90\nui_scale = 125\n"
        );
    }

    #[test]
    fn a_machine_changes_without_the_others_and_never_comes_back_in_part() {
        let two = format!("{LOADED}machine.c.ssh = c\n");
        let renamed = LOADED.replace("label = A", "label = B");
        // Another app gave it an icon and moved the other one meanwhile.
        let elsewhere = "machine.a.b.label = A\nmachine.a.b.ssh = a.b\nmachine.a.b.icon = gpu\n\
                         machine.c.ssh = d\n";
        assert_eq!(
            with_changes(elsewhere, &two, &format!("{renamed}machine.c.ssh = c\n")),
            elsewhere.replace("label = A", "label = B")
        );
        let added = format!("{two}machine.a.b.rho = rho\n");
        assert_eq!(
            with_changes(elsewhere, &two, &added),
            elsewhere.replace("gpu\n", "gpu\nmachine.a.b.rho = rho\n"),
            "beside its own lines"
        );
        // Removed here: its new icon alone would keep it.
        assert_eq!(
            with_changes(elsewhere, &two, "ui_scale = 100\nmachine.c.ssh = c\n"),
            "machine.c.ssh = d\n"
        );
        // Removed there: a label alone would make another machine of it.
        assert_eq!(
            with_changes("ui_scale = 100\n", LOADED, &renamed),
            "ui_scale = 100\n"
        );
    }

    /// A machine two apps added under one ID is the one added last, whole:
    /// trust in the other isn't trust in it.
    #[test]
    fn an_added_machine_takes_over_nothing_from_another_of_its_id() {
        let other = "machine.a.ssh = a\nmachine.a.trust_project_hooks = true\nui_scale = 90\n";
        let added = format!("{LOADED}machine.a.bridge = ws://b\n");
        assert_eq!(
            with_changes(other, LOADED, &added),
            "ui_scale = 90\nmachine.a.bridge = ws://b\n"
        );
    }

    /// Another app replaced the machine `a` by one of the same ID that this
    /// one hasn't heard of.
    #[test]
    fn trust_stays_with_the_machine_it_was_given_to() {
        let known = "machine.a.bridge = ws://a\n";
        let trusted = format!("{known}machine.a.trust_project_hooks = true\n");
        let replaced = "machine.a.bridge = ws://b\n";
        assert_eq!(with_changes(replaced, known, &trusted), replaced);
        assert_eq!(
            with_changes(
                "machine.a.bridge = ws://b\nmachine.a.trust_project_hooks = true\n",
                known,
                "machine.a.bridge = ws://c\n"
            ),
            "machine.a.bridge = ws://c\n"
        );
        // Written by hand, it is the same one.
        let by_hand = "machine.a.bridge = a:80\n";
        assert_eq!(
            with_changes(
                by_hand,
                "machine.a.bridge = ws://a:80/ws\n",
                "machine.a.bridge = ws://a:80/ws\nmachine.a.trust_project_hooks = true\n"
            ),
            format!("{by_hand}machine.a.trust_project_hooks = true\n")
        );
        // Nor does trust this app hasn't heard of go along as it moves the
        // machine; trust it knows does.
        let moved = known.replace("//a", "//c");
        assert_eq!(with_changes(&trusted, known, &moved), moved);
        assert_eq!(
            with_changes(&trusted, &trusted, &trusted.replace("//a", "//c")),
            trusted.replace("//a", "//c")
        );
    }

    /// Of lines with one key only the last counts, as everywhere.
    #[test]
    fn trust_is_turned_off_only_by_the_line_that_counts() {
        let twice = "local.trust_project_hooks = false\nlocal.trust_project_hooks = true\n";
        assert!(!turns_trust_off(twice, twice));
        assert!(turns_trust_off(twice, "ui_scale = 100\n"));
    }

    #[test]
    fn a_late_change_turns_no_trust_on() {
        let added = format!(
            "{LOADED}local.trust_project_hooks = true\nmachine.a.ssh = a\n\
             machine.a.trust_project_hooks = true\n"
        );
        let late = without_late_trust(LOADED, &added);
        assert_eq!(
            with_changes(LOADED, &late, &added),
            format!("{LOADED}machine.a.ssh = a\n"),
            "all but trust"
        );
        assert_eq!(
            with_changes(&added, &added, LOADED),
            LOADED,
            "and off is off however late"
        );
    }
}
