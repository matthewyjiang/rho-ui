use super::*;
use crate::SessionId;
use rho_protocol::methods::HistoryEvent;
use rho_protocol::{ContentBlock, MessageId, SessionEvent};

/// What `text`, a reply, shares: each thing's name, title and what is said around it.
fn shared(text: &str) -> Vec<(String, Option<String>, String)> {
    let said = Said {
        id: "m",
        message: Location::Message("m".into()),
        text,
        attachments: &[],
        at: None,
    };
    let items = said.items(None).into_iter();
    items
        .map(|item| {
            let what = match item.what {
                Shared::Page { url } => format!("page {url}"),
                Shared::PullRequest { id, .. } => format!("pr {id}"),
                Shared::Picture { src } => format!("picture {src}"),
                Shared::Pasted(pasted) => format!("pasted {}", pasted.nth),
                Shared::Video { path } => format!("video {path}"),
                Shared::File { name, .. } => format!("file {name}"),
            };
            (what, item.title, item.around)
        })
        .collect()
}

/// A message's links are named by their text;
/// what is in code is no link. A list that read them otherwise than the chat
/// draws them would miss what was sent, or show what wasn't.
#[test]
fn a_message_shares_what_it_links_and_shows() {
    let row = |what: &str, title: Option<&str>, around: &str| {
        (what.to_owned(), title.map(str::to_owned), around.to_owned())
    };
    let cases = [
        (
            "Done. The [guide](https://a.dev/x?v=1#top) is live, have a look. Bye.",
            vec![row(
                "page https://a.dev/x?v=1#top",
                Some("guide"),
                "",
            )],
        ),
        (
            "See https://a.dev/long/page for more.",
            vec![row(
                "page https://a.dev/long/page",
                None,
                "",
            )],
        ),
        ("https://a.dev", vec![row("page https://a.dev", None, "")]),
        (
            "Merged [#12](https://github.com/o/r/pull/12/files).",
            vec![row("pr o/r#12", Some("#12"), "")],
        ),
        (
            "[notes][n] and `https://in.code`\n\n[n]: docs/my%20notes.md",
            vec![row(
                "file my notes.md",
                Some("notes"),
                "",
            )],
        ),
        (
            "![A plot](out/plot.png)\n\n```video\nclips/a.mp4\n```\n\n```sh\ncurl https://in.code\n```",
            vec![
                row("picture out/plot.png", Some("A plot"), ""),
                row("video clips/a.mp4", None, ""),
            ],
        ),
        (
            "Here is ![a plot](out/plot.png), and ![CI](https://a.dev/badge.svg) is green.",
            vec![row("picture out/plot.png", Some("a plot"), "")],
        ),
        ("[top](#top) and [mail](mailto:a@b.c)", vec![]),
    ];
    for (text, want) in cases {
        assert_eq!(shared(text), want, "{text}");
    }
}

/// A row says what else was said, never its own name again, and no sentence
/// with a hole where the link was.
#[test]
fn a_link_tells_what_was_said_around_it() {
    let cases = [
        (
            "Up on the tailnet: [Guard](https://a.dev). The code is in #8, checks are green.",
            "Up on the tailnet. The code is in #8, checks are green.",
        ),
        (
            "Three small ones are in: [A](https://a.dev), [B](https://b.dev) and C.",
            "Three small ones are in.",
        ),
        (
            "The row settles in place now (see [A](https://a.dev)).",
            "The row settles in place now.",
        ),
        (
            "The list is fast again. The cause is in [A](https://a.dev), with a fix. Bye.",
            "The list is fast again. Bye.",
        ),
        (
            "what about https://a.dev/x ? section 4 has the contact model",
            "section 4 has the contact model",
        ),
        ("The numbers from tonight are in [A](https://a.dev).", ""),
        (
            "The last one was built at 12:30 from [A](https://a.dev).",
            "",
        ),
        ("See also: [A](https://a.dev)", ""),
        ("Done. Look at https://a.dev. Bye.", ""),
    ];
    for (text, want) in cases {
        assert_eq!(shared(text)[0].2, want, "{text}");
    }
}

fn user(id: &str, content: Vec<ContentBlock>) -> HistoryEvent {
    HistoryEvent::new(SessionEvent::UserMessage {
        message: MessageId::new(id),
        content,
        steer: None,
        origin: None,
        about: None,
    })
}

fn text(text: &str) -> ContentBlock {
    ContentBlock::Text { text: text.into() }
}

/// An item sent twice shows once, where it was sent last, over the pages and
/// what the session shows; a page asked for before the list started over
/// adds nothing.
#[test]
fn an_item_sent_twice_shows_once_at_its_latest() {
    let id = SessionId::from("s");
    let page = |through: &str, earlier: Option<&str>, messages: &[(&str, &str)]| {
        let events = messages
            .iter()
            .map(|(id, said)| user(id, vec![text(said)]))
            .collect();
        SharedPage::of(
            Earlier::new(EntryId::new(through)),
            &Session::of_page(id.clone(), events),
            &HashMap::new(),
            Voice::Replies,
            earlier.map(|entry| Earlier::new(EntryId::new(entry))),
        )
    };
    let mut list = SharedList::new(Voice::Replies);
    list.earlier = Some(Earlier::new(EntryId::new("e2")));
    list.add(page(
        "e2",
        Some("e1"),
        &[
            ("3", "https://a.dev/ and https://b.dev"),
            ("4", "https://c.dev"),
        ],
    ));
    list.add(page("e2", None, &[("9", "https://late.dev")]));
    list.add(page(
        "e1",
        None,
        &[("1", "https://a.dev"), ("2", "https://d.dev")],
    ));
    let shown: Vec<_> = list
        .items()
        .into_iter()
        .map(|item| (item.what.key(), item.message.clone()))
        .collect();
    let row = |url: &str, message: &str| {
        (
            SharedKey::Page(url.to_owned()),
            Location::Message(message.to_owned()),
        )
    };
    assert_eq!(
        shown,
        [
            row("https://c.dev", "4"),
            row("https://a.dev", "3"),
            row("https://b.dev", "3"),
            row("https://d.dev", "2"),
        ]
    );
    assert!(list.earlier().is_none(), "the beginning is read");
}
