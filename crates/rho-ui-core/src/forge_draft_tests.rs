use rho_protocol::TableEntry;
use serde_json::json;

use crate::{Became, ForgeEditError};

use super::{forge_host, ForgeDraft, ForgeProblem, ForgeServer, ForgeVariable};

fn adapter(command: &str) -> ForgeDraft {
    ForgeDraft {
        server: ForgeServer::Adapter,
        command: command.to_owned(),
        ..ForgeDraft::for_host("git.example.com")
    }
}

fn gh(program: &str) -> ForgeDraft {
    ForgeDraft {
        gh: program.to_owned(),
        ..ForgeDraft::for_host("ghe.example.com")
    }
}

fn variable(name: &str, source: &str) -> ForgeVariable {
    ForgeVariable {
        name: name.to_owned(),
        source: source.to_owned(),
    }
}

/// What a person can get wrong is said by its field, before a save that
/// rho would refuse; a program is judged for either system, as the machine
/// may be the other one.
#[test]
fn a_draft_says_what_it_lacks() {
    use ForgeProblem as P;
    let host = |host: &str| ForgeDraft::for_host(host);
    let with = |variables: Vec<ForgeVariable>| ForgeDraft {
        variables,
        ..adapter("rho-forge-gitea")
    };
    let cases = [
        (host("ghe.example.com"), vec![]),
        (host(" "), vec![P::HostMissing]),
        (host("ghe.example.com:8443"), vec![P::HostInvalid]),
        (host("ghe.example.com/acme"), vec![P::HostInvalid]),
        (host("-ghe.example.com"), vec![P::HostInvalid]),
        (host("taken.example.com"), vec![P::HostTaken]),
        (gh(""), vec![P::GhMissing]),
        (gh("./gh"), vec![P::GhInvalid]),
        (gh("bin/gh"), vec![P::GhInvalid]),
        (gh("gh --verbose"), vec![P::GhInvalid]),
        (gh("~/bin/gh"), vec![]),
        (gh("~/"), vec![P::GhInvalid]),
        (gh(r"C:\Program Files\gh.exe"), vec![]),
        (adapter(""), vec![P::CommandMissing]),
        // github.com takes no adapter, so what is wrong with one is no matter.
        (
            ForgeDraft {
                host: "github.com".to_owned(),
                ..adapter("")
            },
            vec![],
        ),
        (adapter("tools/forge --x"), vec![P::CommandRelative]),
        (adapter(r"C:\Tools\forge.exe"), vec![P::CommandBackslash]),
        (adapter(r"'C:\Tools\forge.exe' --x"), vec![]),
        (
            adapter("rho-forge-gitea 'x"),
            vec![P::CommandUnsplit("missing closing quote".to_owned())],
        ),
        (with(vec![variable("", "")]), vec![P::VariableUnnamed(0)]),
        (
            with(vec![variable("TOKEN=abc", "")]),
            vec![P::VariableInvalid(0)],
        ),
        (
            with(vec![variable("TOKEN", "MY TOKEN")]),
            vec![P::VariableInvalid(0)],
        ),
        (
            with(vec![variable("TOKEN", ""), variable("TOKEN", "OTHER")]),
            vec![P::VariableRepeated(1)],
        ),
    ];
    for (draft, problems) in cases {
        assert_eq!(
            draft.problems(|host| host == "taken.example.com"),
            problems,
            "{:?}, gh {:?}, command {:?}",
            draft.host,
            draft.gh,
            draft.command
        );
    }
}

#[test]
fn a_pasted_url_gives_its_host() {
    let cases = [
        ("git.example.com", "git.example.com"),
        (" Git.Example.com ", "git.example.com"),
        (
            "https://git.example.com/team/app/pulls/3",
            "git.example.com",
        ),
        ("https://git.example.com:3000", "git.example.com"),
        ("ssh://git@git.example.com/team/app", "git.example.com"),
        // Not a URL: left for the form to refuse.
        ("git.example.com/team", "git.example.com/team"),
    ];
    for (text, host) in cases {
        assert_eq!(forge_host(text), host, "{text}");
    }
}

/// A put replaces the whole entry, so an edit writes back what the form
/// doesn't show, and drops what the server it switched from had.
#[test]
fn an_edit_keeps_fields_the_form_doesnt_know() {
    let entry = TableEntry::new(
        "git.example.com".to_owned(),
        json!({
            "command": ["rho-forge-gitea", "--name", "Our Gitea"],
            "env_from_env": {"GITEA_TOKEN": "WORK_TOKEN"},
            "timeout": "90s",
        }),
    );
    let draft = ForgeDraft::from_entry(&entry).expect("the form shows it");
    assert_eq!(draft.variables, [variable("GITEA_TOKEN", "WORK_TOKEN")]);
    assert_eq!(draft.write().expect("complete"), entry, "unchanged");

    let same_name = ForgeDraft {
        variables: vec![variable("GITEA_TOKEN", "")],
        ..draft.clone()
    };
    assert_eq!(
        same_name.write().expect("complete").value["env_from_env"],
        json!({"GITEA_TOKEN": "GITEA_TOKEN"})
    );

    let switched = ForgeDraft {
        server: ForgeServer::Gh,
        ..draft
    };
    assert_eq!(
        switched.write().expect("complete").value,
        json!({"gh": "gh", "timeout": "90s"})
    );
}

/// An entry the form would show wrong, and so write back wrong, isn't
/// shown.
#[test]
fn an_entry_of_another_shape_makes_no_draft() {
    const HOST: &str = "git.example.com";
    let shapes = [
        (HOST, json!("gh")),
        (HOST, json!({})),
        (HOST, json!({"gh": "gh", "command": ["x"]})),
        (HOST, json!({"command": "rho-forge-gitea"})),
        (HOST, json!({"command": ["rho-forge-gitea", 3]})),
        // A one-line field would drop the tab.
        (HOST, json!({"command": ["rho-forge-gitea", "a\tb"]})),
        (
            HOST,
            json!({"command": ["rho-forge-gitea"], "env_from_env": ["TOKEN"]}),
        ),
        (
            HOST,
            json!({"command": ["rho-forge-gitea"], "env_from_env": {"TOKEN": {"secret": "x"}}}),
        ),
        (
            HOST,
            json!({"command": ["rho-forge-gitea"], "env_from_env": {"TO\tKEN": "TOKEN"}}),
        ),
        // The form would drop what it doesn't show.
        (
            HOST,
            json!({"gh": "gh", "env_from_env": {"TOKEN": "TOKEN"}}),
        ),
        ("github.com", json!({"command": ["rho-forge-gitea"]})),
        ("GitHub.com", json!({"command": ["rho-forge-gitea"]})),
    ];
    for (host, shape) in shapes {
        let entry = TableEntry::new(host.to_owned(), shape);
        assert!(ForgeDraft::from_entry(&entry).is_none(), "{}", entry.value);
    }
}

/// A renamed forge landed only once its new host has what was sent and the
/// old one is gone.
#[test]
fn a_rename_landed_only_with_its_old_host_gone() {
    let entry =
        |host: &str| TableEntry::new(host.to_owned(), json!({"gh": "gh", "timeout": "30s"}));
    let (old, new) = (entry("ghe.example.com"), entry("new.example.com"));
    let mut draft = ForgeDraft::from_entry(&old).expect("the form shows it");
    draft.host = "New.example.com".to_owned();
    let landed = draft.became(std::slice::from_ref(&new));
    assert!(
        matches!(&landed, Became::Landed(now) if now.origin() == Some(&new)),
        "{landed:?}"
    );
    assert!(matches!(
        draft.became(std::slice::from_ref(&old)),
        Became::Untouched
    ));
    assert!(matches!(
        draft.became(&[old, new]),
        Became::Conflict(ForgeEditError::Taken(_))
    ));
    assert!(matches!(
        draft.became(&[]),
        Became::Conflict(ForgeEditError::Missing(_))
    ));
}
