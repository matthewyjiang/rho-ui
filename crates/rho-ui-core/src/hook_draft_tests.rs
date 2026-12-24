use std::path::PathBuf;

use rho_protocol::{HookConfigEntry, HookEvent, HooksConfigScope};
use serde_json::json;

use crate::{Became, HookEditError};

use super::{suggested_id, HookDraft, HookProblem, TimeUnit};

const USER: HooksConfigScope = HooksConfigScope::User;

fn project() -> HooksConfigScope {
    HooksConfigScope::Project {
        workspace: PathBuf::from("/w/a"),
    }
}

/// Each problem names its field, so the form puts it there; a draft
/// without one saves.
#[test]
fn a_draft_says_what_it_lacks() {
    let base = || HookDraft {
        id: "lint".to_owned(),
        command: "./lint.sh --changed".to_owned(),
        ..HookDraft::default()
    };
    let cases: Vec<(&str, HookDraft, HooksConfigScope, Vec<HookProblem>)> = vec![
        ("complete", base(), project(), vec![]),
        (
            "no name",
            HookDraft {
                id: " ".into(),
                ..base()
            },
            USER,
            vec![HookProblem::IdMissing],
        ),
        (
            "a name with a space",
            HookDraft {
                id: "my lint".into(),
                ..base()
            },
            USER,
            vec![HookProblem::IdInvalid],
        ),
        (
            "taken",
            HookDraft {
                id: "fmt".into(),
                ..base()
            },
            USER,
            vec![HookProblem::IdTaken],
        ),
        (
            "a star inside a tool",
            HookDraft {
                tools: "edit, mcp/*/x".into(),
                ..base()
            },
            USER,
            vec![HookProblem::ToolInvalid("mcp/*/x".into())],
        ),
        (
            "tools on an event without one are dropped, not checked",
            HookDraft {
                event: HookEvent::RunCompleted,
                tools: "mcp/*/x".into(),
                ..base()
            },
            USER,
            vec![],
        ),
        (
            "no command",
            HookDraft {
                command: String::new(),
                ..base()
            },
            USER,
            vec![HookProblem::CommandMissing],
        ),
        (
            "an unclosed quote",
            HookDraft {
                command: "./lint.sh 'x".into(),
                ..base()
            },
            USER,
            vec![HookProblem::CommandUnsplit("missing closing quote".into())],
        ),
        (
            "a bare name is fine for the user's",
            HookDraft {
                command: "cargo fmt".into(),
                ..base()
            },
            USER,
            vec![],
        ),
        (
            "an unquoted Windows path, whose split drops its backslashes",
            HookDraft {
                command: r"C:\Tools\hook.exe --all".into(),
                ..base()
            },
            USER,
            vec![HookProblem::CommandBackslash],
        ),
        (
            "a quoted one",
            HookDraft {
                command: r#""C:\Tools\hook.exe" --all"#.into(),
                ..base()
            },
            USER,
            vec![],
        ),
        (
            "an unquoted path with its backslashes escaped",
            HookDraft {
                command: r"C:\\Tools\\hook.exe --all".into(),
                ..base()
            },
            USER,
            vec![],
        ),
        (
            "a bare name in a project's",
            HookDraft {
                command: "lint.sh".into(),
                ..base()
            },
            project(),
            vec![HookProblem::CommandNotByPath],
        ),
        (
            "zero",
            HookDraft {
                timeout: "0".into(),
                ..base()
            },
            USER,
            vec![HookProblem::TimeoutInvalid],
        ),
        (
            "past ten minutes",
            HookDraft {
                timeout: "11".into(),
                unit: TimeUnit::Minutes,
                ..base()
            },
            USER,
            vec![HookProblem::TimeoutTooLong],
        ),
        (
            "a variable with a value",
            HookDraft {
                env: "CARGO_HOME, TOKEN=x".into(),
                ..base()
            },
            USER,
            vec![HookProblem::VariableInvalid("TOKEN=x".into())],
        ),
    ];
    for (case, draft, file, want) in cases {
        assert_eq!(draft.problems(&file, |id| id == "fmt"), want, "{case}");
    }
}

/// An edit writes the fields the form owns and keeps every other key as it
/// was: `enabled`, and one a newer rho reads.
#[test]
fn an_edit_keeps_what_the_form_does_not_show() {
    let entry = HookConfigEntry::new(
        "fmt".to_owned(),
        json!({
            "on": "after_tool_use", "tools": ["edit", "write"],
            "command": ["cargo", "fmt", "--all"], "timeout": "1m 30s",
            "env": ["CARGO_HOME"], "enabled": false, "retries": 2,
        }),
    );
    let mut draft = HookDraft::from_entry(&entry);
    assert_eq!(
        (draft.command.as_str(), draft.timeout.as_str(), draft.unit),
        ("cargo fmt --all", "90", TimeUnit::Seconds)
    );
    draft.event = HookEvent::RunCompleted;
    draft.command = "./fmt.sh 'all files'".to_owned();
    let value = draft.write(&project()).expect("it writes");
    assert_eq!(
        value,
        json!({
            "on": "run_completed", "command": ["./fmt.sh", "all files"],
            "timeout": "90s", "env": ["CARGO_HOME"], "enabled": false, "retries": 2,
        })
    );
}

/// A hook on an event this rho-ui doesn't know keeps its event and its
/// tools through an edit of what the form shows; picking a known event
/// writes that one instead.
#[test]
fn an_edit_keeps_an_unknown_event_and_its_tools() {
    let entry = HookConfigEntry::new(
        "gate".to_owned(),
        json!({
            "on": "before_plan_use", "tools": ["plan"],
            "command": ["./gate.sh"], "timeout": "5s",
        }),
    );
    let mut draft = HookDraft::from_entry(&entry);
    assert_eq!(draft.event, HookEvent::Unknown);
    draft.timeout = "9".to_owned();
    let kept = draft.write(&project()).expect("it writes");
    assert_eq!(
        kept,
        json!({
            "on": "before_plan_use", "tools": ["plan"],
            "command": ["./gate.sh"], "timeout": "9s",
        })
    );
    draft.event = HookEvent::RunCompleted;
    let picked = draft.write(&project()).expect("it writes");
    assert_eq!(
        picked,
        json!({"on": "run_completed", "command": ["./gate.sh"], "timeout": "9s"})
    );
}

/// A timeout reads in the largest unit that holds it whole, so saving an
/// untouched hook doesn't change it; one this doesn't read shows as
/// written, and the form flags it.
#[test]
fn a_timeout_reads_as_written() {
    let cases = [
        ("30s", ("30", TimeUnit::Seconds)),
        ("2m", ("2", TimeUnit::Minutes)),
        ("1m 30s", ("90", TimeUnit::Seconds)),
        ("1500ms", ("1500", TimeUnit::Milliseconds)),
        ("10 minutes", ("10", TimeUnit::Minutes)),
        ("1h", ("1h", TimeUnit::Seconds)),
    ];
    for (raw, (amount, unit)) in cases {
        let entry = HookConfigEntry::new(
            "x".to_owned(),
            json!({"on": "run_completed", "command": ["x"], "timeout": raw}),
        );
        let draft = HookDraft::from_entry(&entry);
        assert_eq!(
            (draft.timeout.as_str(), draft.unit),
            (amount, unit),
            "{raw}"
        );
    }
}

/// A new hook's name comes from its program.
#[test]
fn a_name_is_suggested_from_the_program() {
    let cases = [
        ("./scripts/lint.sh --changed", "lint"),
        ("cargo fmt", "cargo"),
        ("'/opt/my tools/notify send.py'", "notify-send"),
        ("", ""),
    ];
    for (command, want) in cases {
        assert_eq!(suggested_id(command), want, "{command}");
    }
}

/// A hook read from its file splits back to what it was, so an edit that
/// leaves the command be saves it, quotes and backslashes and all.
#[test]
fn a_read_command_saves_as_it_was() {
    let commands = [
        json!(["sh", "-c", "printf 'done\\n'"]),
        json!(["grep", "-q", "a\\.b", "it's done"]),
        json!(["C:\\Tools\\hook.exe", "--all"]),
    ];
    for command in commands {
        let entry = HookConfigEntry::new(
            "x".to_owned(),
            json!({"on": "run_completed", "command": command, "timeout": "5s"}),
        );
        let draft = HookDraft::from_entry(&entry);
        let value = draft.write(&USER).expect("it writes");
        assert_eq!(value["command"], command, "{}", draft.command);
    }
}

/// A save landed when its file holds the hook sent, however rho spells it;
/// else it is as before, or someone else's.
#[test]
fn the_file_says_what_became_of_a_save() {
    let entry = |value: serde_json::Value| HookConfigEntry::new("lint".to_owned(), value);
    let held = |timeout: &str| {
        entry(json!({"on": "before_tool_use", "command": ["lint"], "timeout": timeout}))
    };
    let new = HookDraft {
        id: "lint".to_owned(),
        command: "lint".to_owned(),
        timeout: "60".to_owned(),
        ..HookDraft::default()
    };
    for spelled in ["60s", "1m"] {
        let became = new.became(&USER, &[held(spelled)]);
        assert!(
            matches!(&became, Became::Landed(now) if !now.is_new()),
            "{spelled}: {became:?}"
        );
    }
    assert!(matches!(new.became(&USER, &[]), Became::Untouched));
    assert!(matches!(
        new.became(&USER, &[held("5s")]),
        Became::Conflict(HookEditError::Taken(_))
    ));

    let mut edited = HookDraft::from_entry(&held("5s"));
    edited.timeout = "60".to_owned();
    assert!(matches!(
        edited.became(&USER, &[held("1m")]),
        Became::Landed(_)
    ));
    assert!(matches!(
        edited.became(&USER, &[held("5s")]),
        Became::Untouched
    ));
    assert!(matches!(
        edited.became(&USER, &[held("7s")]),
        Became::Conflict(HookEditError::Changed(_))
    ));
    assert!(matches!(
        edited.became(&USER, &[]),
        Became::Conflict(HookEditError::Missing(_))
    ));

    // rho leaves out `enabled = true`.
    let mut on = held("5s");
    on.value["enabled"] = json!(true);
    let mut on = HookDraft::from_entry(&on);
    on.timeout = "60".to_owned();
    assert!(matches!(
        on.became(&USER, &[held("60s")]),
        Became::Landed(_)
    ));
}
