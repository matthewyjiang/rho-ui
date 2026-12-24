//! The settings file's text when more than one app changes it: the desktop
//! app and every open page keep a copy, and each writes only what changed
//! in its own.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::BridgeAddress;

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

/// Whether the change from `was` to `now`, a page's, is one of a linked
/// machine that a page can't make to `file`. Where such a machine is says
/// where the server sends its key, so only the server lists, moves and
/// removes one ([`super::wire::LINKED`]). A page may change its other
/// settings, such as its name, while its copy of where it is still holds.
pub fn changes_linked(file: &str, was: &str, now: &str) -> bool {
    let (there, old, new) = (by_key(file), by_key(was), by_key(now));
    let all = [&there, &old, &new];
    let linked = |id: &str| {
        let key = format!("machine.{id}.bridge");
        all.iter().any(|lines| lines.contains_key(key.as_str()))
    };
    let of = |lines: &HashMap<&str, &str>, id: &str| -> BTreeSet<String> {
        let own = lines.iter().filter(|(key, _)| machine(key) == Some(id));
        own.map(|(_, line)| (*line).to_owned()).collect()
    };
    let reach = |lines: &HashMap<&str, &str>, id: &str| {
        let fields = ["bridge", "trusted", "ssh", "rho"];
        fields.map(|field| {
            let line = lines.get(format!("machine.{id}.{field}").as_str());
            line.map(|line| (*line).to_owned())
        })
    };
    let (known, had, has) = (machines(&there), machines(&old), machines(&new));
    let ids: HashSet<&str> = known.iter().chain(&had).chain(&has).copied().collect();
    ids.into_iter()
        .filter(|id| linked(id) && of(&old, id) != of(&new, id))
        .any(|id| {
            !(known.contains(id) && had.contains(id) && has.contains(id))
                || reach(&old, id) != reach(&new, id)
                || address(&there, id) != address(&old, id)
        })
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
    use super::{changes_linked, with_changes};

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

    /// A page that could move a linked machine would have its key sent
    /// elsewhere. One with an older list learns that its change isn't kept.
    #[test]
    fn a_page_changes_only_what_a_linked_machine_is_called_here() {
        let file = "ui_scale = 90\nmachine.a.label = A\nmachine.a.bridge = a:80\n\
                    machine.a.trusted = \nmachine.s.ssh = s\n";
        // As a page writes it.
        let known = file.replace("a:80", "ws://a:80/ws");
        let without = "ui_scale = 90\nmachine.s.ssh = s\n";
        for (was, now, refused) in [
            (known.as_str(), known.replace("90", "100"), false),
            (&known, known.replace("label = A", "label = B"), false),
            (&known, known.replace("ssh = s", "ssh = t"), false),
            (&known, known.replace("//a", "//b"), true),
            (
                &known,
                known.replace("trusted = ", "trusted = 10.0.0.0/8"),
                true,
            ),
            (
                &known,
                known.replace("bridge = ws://a:80/ws", "ssh = a"),
                true,
            ),
            (&known, without.to_owned(), true),
            (
                without,
                format!("{without}machine.b.bridge = ws://b\n"),
                true,
            ),
            (without, format!("{without}machine.a.ssh = a\n"), true),
            // Its list is older than a move, or than a removal.
            (
                &known.replace("//a", "//old"),
                known
                    .replace("//a", "//old")
                    .replace("label = A", "label = B"),
                true,
            ),
            (
                "machine.gone.label = A\nmachine.gone.bridge = ws://g\n",
                "machine.gone.label = B\nmachine.gone.bridge = ws://g\n".to_owned(),
                true,
            ),
        ] {
            assert_eq!(changes_linked(file, was, &now), refused, "{was}\n{now}");
        }
    }
}
