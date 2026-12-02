use rho_protocol::{McpSecretKind, McpSecretSlot, McpServerEntry, SecretSource};
use serde_json::json;

use super::{paste, DraftProblem, DraftSource, DraftValue, McpRuns, McpServerDraft, PasteError};

fn value(name: &str, source: DraftSource) -> DraftValue {
    DraftValue {
        name: name.to_owned(),
        source,
    }
}

fn secret(typed: &str) -> DraftSource {
    DraftSource::Secret(Some(typed.to_owned()))
}

fn env(var: &str) -> DraftSource {
    DraftSource::Env(var.to_owned())
}

/// What a test reads of a draft: its name, how it runs, its command or
/// URL, and the values it writes.
type Shape<'a> = (&'a str, McpRuns, &'a str, Vec<DraftValue>);

fn shape(draft: &McpServerDraft) -> Shape<'_> {
    let how = match draft.runs {
        McpRuns::Command => draft.command.as_str(),
        McpRuns::Url => draft.url.as_str(),
    };
    (&draft.identity, draft.runs, how, draft.values.clone())
}

/// Each tool's format reads as the same draft: a literal goes to the
/// store, a whole `${VAR}` reads the daemon's environment, and a value
/// that only stands for one waits for the user.
#[test]
fn a_paste_reads_each_format_as_a_draft() {
    let token = || vec![value("ACME_TOKEN", secret("t0k"))];
    let cases: Vec<(&str, &str, Shape<'_>)> = vec![
        (
            "Claude/Cursor",
            r#"{"mcpServers": {"docs": {"command": "npx", "args": ["-y", "@acme/docs mcp"],
                "env": {"ACME_TOKEN": "t0k"}}}}"#,
            ("docs", McpRuns::Command, "npx -y '@acme/docs mcp'", token()),
        ),
        (
            "VS Code",
            r#"{"servers": {"linear": {"type": "http", "url": "https://mcp.linear.app/mcp",
                "headers": {"Authorization": "Bearer ${input:key}", "X-Org": "${env:ORG}"}}}}"#,
            (
                "linear",
                McpRuns::Url,
                "https://mcp.linear.app/mcp",
                vec![
                    value("Authorization", DraftSource::Secret(None)),
                    value("X-Org", env("ORG")),
                ],
            ),
        ),
        (
            "VS Code settings",
            r#"{"mcp": {"servers": {"docs": {"command": "docs-mcp", "env": {"HOME_DIR": "${HOME}"}}}}}"#,
            (
                "docs",
                McpRuns::Command,
                "docs-mcp",
                vec![value("HOME_DIR", env("HOME"))],
            ),
        ),
        (
            "a README's placeholders",
            r#"{"mcpServers": {"gh": {"command": "gh-mcp", "env": {"A": "<YOUR_TOKEN>",
                "B": "your-api-key", "C": "$GH_TOKEN", "PORT": 3000}}}}"#,
            (
                "gh",
                McpRuns::Command,
                "gh-mcp",
                vec![
                    value("A", DraftSource::Secret(None)),
                    value("B", DraftSource::Secret(None)),
                    value("C", DraftSource::Secret(None)),
                    value("PORT", secret("3000")),
                ],
            ),
        ),
        (
            "one server, unnamed",
            r#"{"command": "uvx mcp-server-git --repo ."}"#,
            (
                "",
                McpRuns::Command,
                "uvx mcp-server-git --repo .",
                Vec::new(),
            ),
        ),
        (
            "rho's TOML",
            "[mcp.servers.notes]\ntransport = \"stdio\"\ncommand = \"notes-mcp\"\n\
             env_from_secret = [\"NOTES_TOKEN\"]\nenv_from_env = { REGION = \"AWS_REGION\" }\n",
            (
                "notes",
                McpRuns::Command,
                "notes-mcp",
                vec![
                    value("NOTES_TOKEN", DraftSource::Secret(None)),
                    value("REGION", env("AWS_REGION")),
                ],
            ),
        ),
    ];
    for (format, text, want) in cases {
        let drafts = paste(text).unwrap_or_else(|error| panic!("{format}: {error}"));
        assert_eq!(drafts.len(), 1, "{format}");
        let got = shape(&drafts[0]);
        assert_eq!((got.0, got.1, got.2, got.3), want, "{format}");
    }
    let refused = [
        ("  ", PasteError::Empty),
        (r#"{"theme": "dark"}"#, PasteError::NoServer),
    ];
    for (text, want) in refused {
        assert_eq!(paste(text), Err(want), "{text:?}");
    }
    assert!(matches!(
        paste("{ not json"),
        Err(PasteError::Unreadable(_))
    ));
}

/// An edit writes the whole entry: typed values to the store and named
/// in `*_from_secret`, literals kept by name only, environment reads in
/// `*_from_env`, the fields the form doesn't show as they were, and the
/// stored secrets it stops reading deleted.
#[test]
fn an_edit_writes_values_to_the_store_and_keeps_the_rest() {
    let entry = McpServerEntry::new(
        "docs".to_owned(),
        json!({
            "transport": "stdio", "command": "docs-mcp", "args": ["--stdio"],
            "enabled": false, "tools": {"deny": ["write"]},
            "env_from_secret": ["OLD", "SAME"], "env_from_env": {"REGION": "AWS_REGION"},
        }),
        vec![McpSecretSlot::new(McpSecretKind::Env, "LITERAL")],
        None,
    );
    let mut draft = McpServerDraft::from_entry(&entry);
    assert_eq!(
        shape(&draft),
        (
            "docs",
            McpRuns::Command,
            "docs-mcp --stdio",
            vec![
                value("OLD", DraftSource::Secret(None)),
                value("SAME", DraftSource::Secret(None)),
                value("REGION", env("AWS_REGION")),
                value("LITERAL", DraftSource::Kept),
            ],
        )
    );
    draft.values.remove(0);
    draft.values[0].source = secret("new value");
    draft.values.push(value("NEW", secret("fresh")));
    let write = draft.write().expect("it writes");
    assert_eq!(
        write.value,
        json!({
            "transport": "stdio", "command": "docs-mcp", "args": ["--stdio"],
            "enabled": false, "tools": {"deny": ["write"]},
            "env_from_secret": ["SAME", "NEW"], "env_from_env": {"REGION": "AWS_REGION"},
        })
    );
    let kept: Vec<_> = write
        .secrets
        .iter()
        .map(|it| (it.slot.name.as_str(), it.source))
        .collect();
    assert_eq!(kept, [("LITERAL", SecretSource::Keep)]);
    let stored: Vec<_> = write.store.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(stored, ["SAME", "NEW"]);
    assert_eq!(write.delete, ["OLD"]);

    // Run by URL instead, with no headers: the command's values are not
    // written, and their stored secrets go.
    draft.runs = McpRuns::Url;
    draft.url = "https://docs.example/mcp".to_owned();
    draft.values.clear();
    let write = draft.write().expect("it writes");
    assert_eq!(write.value["transport"], "streamable_http");
    assert!(write.value.get("command").is_none() && write.value.get("env_from_env").is_none());
    assert_eq!(write.delete, ["OLD", "SAME"]);
}

/// Each problem names its field, so the form puts it there; a draft
/// without one saves.
#[test]
fn a_draft_says_what_it_lacks() {
    let base = || McpServerDraft {
        identity: "docs".to_owned(),
        command: "docs-mcp".to_owned(),
        ..McpServerDraft::default()
    };
    let url = |url: &str| McpServerDraft {
        runs: McpRuns::Url,
        url: url.to_owned(),
        ..base()
    };
    let with = |values: Vec<DraftValue>| McpServerDraft { values, ..base() };
    let cases: Vec<(&str, McpServerDraft, Vec<DraftProblem>)> = vec![
        ("complete", base(), vec![]),
        (
            "taken",
            McpServerDraft {
                identity: "github".into(),
                ..base()
            },
            vec![DraftProblem::NameTaken],
        ),
        (
            "unnamed",
            McpServerDraft {
                identity: " ".into(),
                ..base()
            },
            vec![DraftProblem::NameMissing],
        ),
        (
            "a slash",
            McpServerDraft {
                identity: "a/b".into(),
                ..base()
            },
            vec![DraftProblem::NameInvalid],
        ),
        (
            "no command",
            McpServerDraft {
                command: String::new(),
                ..base()
            },
            vec![DraftProblem::CommandMissing],
        ),
        (
            "open quote",
            McpServerDraft {
                command: "docs 'mcp".into(),
                ..base()
            },
            vec![DraftProblem::CommandUnsplit("missing closing quote".into())],
        ),
        ("no URL", url(""), vec![DraftProblem::UrlMissing]),
        ("not http", url("ftp://x"), vec![DraftProblem::UrlNotHttp]),
        (
            "values",
            with(vec![
                value("", secret("x")),
                value("A.B", secret("x")),
                value("TOKEN", secret("x")),
                value("TOKEN", env("T")),
                value("REGION", env(" ")),
            ]),
            vec![
                DraftProblem::ValueNameMissing(0),
                DraftProblem::ValueNameInvalid(1),
                DraftProblem::ValueNameRepeated(3),
                DraftProblem::EnvVarMissing(4),
            ],
        ),
    ];
    for (case, draft, want) in cases {
        assert_eq!(draft.problems(|name| name == "github"), want, "{case}");
    }
}
