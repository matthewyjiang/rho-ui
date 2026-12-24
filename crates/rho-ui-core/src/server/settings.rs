//! The settings file's text when more than one app changes it: the desktop
//! app and every open page keep a copy, and each writes only what changed
//! in its own.

use std::collections::{HashMap, HashSet};

/// The settings file `file` with only what an app changed in its own copy,
/// from `was` to `now`: `key = value` lines, of which the last with a key
/// counts. Every other line stays, also one this version can't read. A
/// machine (`machine.ID.` lines) is there whole or not at all: one the app
/// removed goes with all its lines, and a change to one removed from the
/// file meanwhile doesn't bring it back, and one it added takes nothing
/// over from another of the same ID. What didn't change isn't written
/// even to a file that lost it, as one deleted to start over.
pub fn with_changes(file: &str, was: &str, now: &str) -> String {
    let mut lines: Vec<&str> = file.lines().collect();
    let (old, new) = (by_key(was), by_key(now));
    let (had, has) = (machines(&old), machines(&new));
    let in_file: HashSet<&str> = lines.iter().filter_map(|line| machine(key(line))).collect();
    lines.retain(|line| {
        let key = key(line);
        let gone = old.contains_key(key) && !new.contains_key(key);
        // Removed, or added, and so in the file only if another app added
        // one of that ID.
        let machine_gone = machine(key).is_some_and(|id| had.contains(id) != has.contains(id));
        !gone && !machine_gone
    });
    for line in now.lines() {
        let key = key(line);
        // An earlier line with the same key doesn't count.
        let changed = old.get(key) != Some(&line) && new.get(key) == Some(&line);
        let id = machine(key);
        let removed = id.is_some_and(|id| had.contains(id) && !in_file.contains(id));
        if !changed || removed {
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

/// The line that counts for each key of `text`.
fn by_key(text: &str) -> HashMap<&str, &str> {
    text.lines().map(|line| (key(line), line)).collect()
}

/// The machines `lines` name.
fn machines<'a>(lines: &HashMap<&'a str, &'a str>) -> HashSet<&'a str> {
    lines.keys().filter_map(|key| machine(key)).collect()
}

#[cfg(test)]
mod tests {
    use super::with_changes;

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

    /// A machine two apps added under one ID is the one added last, whole.
    #[test]
    fn an_added_machine_takes_over_nothing_from_another_of_its_id() {
        let other = "machine.a.ssh = a\nmachine.a.icon = gpu\nui_scale = 90\n";
        let added = format!("{LOADED}machine.a.bridge = ws://b\n");
        assert_eq!(
            with_changes(other, LOADED, &added),
            "ui_scale = 90\nmachine.a.bridge = ws://b\n"
        );
    }
}
