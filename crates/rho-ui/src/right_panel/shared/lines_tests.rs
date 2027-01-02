use chrono::{DateTime, TimeZone as _, Utc};
use rho_ui_core::{text_links::pull_request_at, Location};

use super::*;

/// `what`, sent at noon here on day `day` of March.
fn item(what: Shared, day: u32) -> Item {
    let at = Local.with_ymd_and_hms(2026, 3, day, 12, 0, 0).unwrap();
    Item {
        key: what.key(),
        shared: Rc::new(SharedItem {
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

/// Up and down keep the column among pictures, which a shorter line or a row
/// doesn't have; left and right stay in the line.
#[test]
fn the_arrows_walk_pictures_as_they_stand() {
    let names = ["a", "b", "c", "d", "e"];
    let mut items: Vec<Item> = names.map(|name| item(picture(name), 1)).into();
    items.push(item(page("x"), 1));
    let open = HashSet::new();
    let shown = Shown {
        kind: Kind::All,
        query: "",
        columns: 3,
        open: &open,
    };
    let lines = lines(&items, &shown);
    let row = |ix: usize| RowId::Item(items[ix].key.clone());
    let steps = [
        (1, Way::Down, Some(4)),
        (2, Way::Down, Some(4)),
        (4, Way::Down, Some(5)),
        (5, Way::Down, None),
        (5, Way::Up, Some(3)),
        (4, Way::Up, Some(1)),
        (0, Way::Up, None),
        (2, Way::Right, None),
        (1, Way::Right, Some(2)),
        (3, Way::Left, None),
    ];
    for (from, way, to) in steps {
        assert_eq!(step(&lines, &row(from), way), to.map(row), "{from} {way:?}");
    }
}
