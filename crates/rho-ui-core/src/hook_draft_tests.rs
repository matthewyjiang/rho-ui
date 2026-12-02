use std::path::PathBuf;

use rho_protocol::{HookConfigEntry, HookEvent};
use serde_json::json;

use super::{suggested_id, HookDraft, HookFile, HookProblem, TimeUnit};

fn project() -> HookFile {
    HookFile::Project(PathBuf::from("/w/a"))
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
    let cases: Vec<(&str, HookDraft, HookFile, Vec<HookProblem>)> = vec![
        ("complete", base(), project(), vec![]),
        (
            "no name",
            HookDraft {
                id: " ".into(),
                ..base()
            },
            HookFile::User,
            vec![HookProblem::IdMissing],
        ),
        (
            "a name with a space",
            HookDraft {
                id: "my lint".into(),
                ..base()
            },
            HookFile::User,
            vec![HookProblem::IdInvalid],
        ),
        (
            "taken",
            HookDraft {
                id: "fmt".into(),
                ..base()
            },
            HookFile::User,
            vec![HookProblem::IdTaken],
        ),
        (
            "a star inside a tool",
            HookDraft {
                tools: "edit, mcp/*/x".into(),
                ..base()
            },
            HookFile::User,
            vec![HookProblem::ToolInvalid("mcp/*/x".into())],
        ),
        (
            "tools on an event without one are dropped, not checked",
            HookDraft {
                event: HookEvent::RunCompleted,
                tools: "mcp/*/x".into(),
                ..base()
            },
            HookFile::User,
            vec![],
        ),
        (
            "no command",
            HookDraft {
                command: String::new(),
                ..base()
            },
            HookFile::User,
            vec![HookProblem::CommandMissing],
        ),
        (
            "an unclosed quote",
            HookDraft {
                command: "./lint.sh 'x".into(),
                ..base()
            },
            HookFile::User,
            vec![HookProblem::CommandUnsplit("missing closing quote".into())],
        ),
        (
            "a bare name is fine for the user's",
            HookDraft {
                command: "cargo fmt".into(),
                ..base()
            },
            HookFile::User,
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
            HookFile::User,
            vec![HookProblem::TimeoutInvalid],
        ),
        (
            "past ten minutes",
            HookDraft {
                timeout: "11".into(),
                unit: TimeUnit::Minutes,
                ..base()
            },
            HookFile::User,
            vec![HookProblem::TimeoutTooLong],
        ),
        (
            "a variable with a value",
            HookDraft {
                env: "CARGO_HOME, TOKEN=x".into(),
                ..base()
            },
            HookFile::User,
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
