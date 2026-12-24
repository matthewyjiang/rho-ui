//! Settings → Experimental: a switch for each of [`FEATURES`], which says
//! whether rho-ui offers it for something new. A setting of rho-ui's own, so
//! the page has no machine.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    group_box::GroupBoxVariant,
    h_flex,
    setting::{SettingField, SettingItem, SettingPage},
    switch::Switch,
    ActiveTheme as _, Sizable as _, Size,
};
use gpui_kit::{div, App, Div, ParentElement as _, SharedString, Styled as _};

use super::{narrow::Front, page_header};
use crate::design::space;
use crate::experimental::{Feature, FEATURES, SYNC_SETTINGS};
use crate::settings::{update, Settings};

/// The page, whose entry for Sync settings is `sync`.
pub(super) fn page(front: Front, sync: Vec<SettingItem>) -> SettingPage {
    let page = "Experimental";
    SettingPage::new(page)
        .icon(Lucide::FlaskConical)
        .header_style(&page_header())
        // Unboxed, over the switches. Kit draws a page's own description in
        // its title's weight.
        .group(
            front
                .group(page, [SettingItem::render(|_, _, cx| intro(cx))])
                .variant(GroupBoxVariant::Normal),
        )
        .group({
            let previews = FEATURES
                .into_iter()
                .filter(|feature| feature.key != SYNC_SETTINGS.key);
            front.group(page, previews.map(item).chain(sync))
        })
}

/// What the page lists.
fn intro(cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child("Features still being tested.")
}

/// Opens `feature`'s page of the guide.
pub(super) fn guide(feature: &'static Feature, size: Size) -> Button {
    Button::new(format!("experimental-guide-{}", feature.key))
        .link()
        .with_size(size)
        .label("Guide")
        .accessibility_label(format!("{} guide", feature.name))
        .on_click(|_, _, cx| cx.open_url(feature.guide))
}

fn item(feature: &'static Feature) -> SettingItem {
    let name = feature.name;
    let field = SettingField::<SharedString>::render(move |options, _, cx| {
        let on = cx.global::<Settings>().is_on(feature);
        h_flex()
            .gap(space::SIBLING)
            .child(guide(feature, options.size()))
            .child(
                Switch::new(format!("experimental-{}", feature.key))
                    .accessibility_label(name)
                    .checked(on)
                    .with_size(options.size())
                    .on_click(move |on: &bool, _, cx| {
                        update(cx, |settings| match on {
                            true => settings.switch_on(feature),
                            false => settings.switch_off(feature),
                        });
                    }),
            )
    });
    SettingItem::new(name, field)
        .description(feature.about)
        .keywords(["preview"])
}
