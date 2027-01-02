use chrono::{DateTime, TimeZone as _, Utc};

use super::*;
use crate::{text_links::pull_request_at, Location};

/// `what`, sent at noon here on day `day` of March.
fn item(what: Shared, day: u32) -> Item {
    let at = Local.with_ymd_and_hms(2026, 3, day, 12, 0, 0).unwrap();
    Item {
        key: what.key(),
        shared: Arc::new(SharedItem {
            what,
            title: None,
            around: String::new(),
            paragraph: "Some words.".into(),
            at: Some(DateTime::<Utc>::from(at)),
            message: Location::Message("m".into()),
        }),
        pull_request: None,
    }
}

fn page(name: &str) -> Shared {
    let url = format!("https://a.dev/{name}");
    Shared::Page { url }
}

fn picture(name: &str) -> Shared {
    Shared::Picture { src: name.into() }
}

fn pull_request(number: u32) -> Shared {
    let url = format!("https://github.com/o/r/pull/{number}");
    let id = pull_request_at(&url).unwrap();
    Shared::PullRequest { id, url }
}

/// `lines` in short: a heading by its day, others by what they show.
fn told(lines: &[Line]) -> Vec<String> {
    let told = lines.iter().map(|line| match line {
        Line::Day(_, day) => day.format("%-d").to_string(),
        Line::Tiles(above, items) => {
            let names: Vec<_> = items.iter().map(Item::name).collect();
            format!("{above:?} {}", names.join(" "))
        }
        Line::Row(above, item) => format!("{above:?} {}", item.name()),
        Line::More(_, fold) => format!("more {fold:?}"),
        Line::Older => "older".to_owned(),
    });
    told.collect()
}

/// A day's pictures come first, then its links, then its pull requests, of
/// which a day among others shows two; choosing them or searching shows all.
#[test]
fn a_day_groups_its_kinds_and_folds_many_pull_requests() {
    let mut items: Vec<Item> = (1..=4).map(|n| item(pull_request(n), 2)).collect();
    items.push(item(page("x"), 2));
    items.extend(["a.png", "b.png", "c.png"].map(|name| item(picture(name), 2)));
    items.push(item(page("y"), 1));
    let mut open = HashSet::new();
    let of = |kind, query: &str, open: &HashSet<NaiveDate>| {
        let shown = Shown {
            kind,
            query,
            columns: 2,
            open,
        };
        told(&lines(&items, &shown))
    };
    let start = [
        "2",
        "Heading a.png b.png",
        "Same c.png",
        "Kind a.dev/x",
        "Kind o/r#1",
        "Same o/r#2",
    ];
    let end = ["1", "Heading a.dev/y"];
    assert_eq!(
        of(Kind::All, "", &open),
        [&start[..], &["more Folded"], &end].concat()
    );
    open.insert(NaiveDate::from_ymd_opt(2026, 3, 2).unwrap());
    assert_eq!(
        of(Kind::All, "", &open),
        [&start[..], &["more Open", "Same o/r#3", "Same o/r#4"], &end].concat()
    );
    let all = [
        "2",
        "Heading o/r#1",
        "Same o/r#2",
        "Same o/r#3",
        "Same o/r#4",
    ];
    open.clear();
    assert_eq!(of(Kind::PullRequests, "", &open), all);
    assert_eq!(of(Kind::All, "words pull/", &open), all);
    assert_eq!(of(Kind::Files, "", &open), [""; 0]);
}
