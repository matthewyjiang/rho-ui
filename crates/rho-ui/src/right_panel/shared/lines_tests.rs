use rho_ui_core::shared::lines::{Above, Item, Line};
use rho_ui_core::{
    shared::{Shared, SharedItem},
    Location,
};

use super::*;

/// The picture or page `name`.
fn item(name: &str) -> Item {
    let what = Shared::Picture { src: name.into() };
    Item {
        key: what.key(),
        shared: SharedItem {
            what,
            title: None,
            around: String::new(),
            paragraph: "".into(),
            at: None,
            message: Location::Message("m".into()),
        }
        .into(),
        pull_request: None,
    }
}

/// Up and down keep the column among pictures, which a shorter line or a row
/// doesn't have; left and right stay in the line.
#[test]
fn the_arrows_walk_pictures_as_they_stand() {
    let names = ["a", "b", "c", "d", "e", "x"];
    let items = names.map(item);
    let lines = [
        Line::Tiles(Above::Heading, items[..3].to_vec()),
        Line::Tiles(Above::Same, items[3..5].to_vec()),
        Line::Row(Above::Kind, items[5].clone()),
    ];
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
