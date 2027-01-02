//! rho-ui's design tokens (its `design.rs`), in points, and its icons.

use nsh_core::prelude::*;

pub(crate) fn clock(at: chrono::DateTime<chrono::Local>) -> String {
    at.format("%-I:%M %p").to_string()
}

pub(crate) const SWAP_MS: f32 = 160.0;
pub(crate) const SEND_RISE: f32 = 36.0;
pub(crate) const REPLY_RISE: f32 = 8.0;
pub(crate) const SETTLE: Spring = Spring {
    stiffness: 560.0,
    damping: 34.0,
    mass: 1.0,
    velocity: None,
    frame_rate: None,
};

/// Between the parts of one thing, rho-ui's `space::PART`.
pub(crate) const PART: Points = px(4.0);
/// Between separate controls side by side, rho-ui's `space::SIBLING`.
pub(crate) const SIBLING: Points = px(8.0);
/// Between a row's text and its trailing actions, rho-ui's `space::GROUP`.
pub(crate) const GROUP: Points = px(12.0);
/// Between the rows of a form or a request: answers, fields, buttons.
pub(crate) const ROW: Points = px(16.0);
/// Between its blocks: one question and the next, or the last row and the
/// buttons that end it.
pub(crate) const BLOCK: Points = px(24.0);
/// A work line's icon column and least height, rho-ui's `ICON_REMS`.
pub(crate) const ICON_COLUMN: Points = px(24.0);
/// The session column's greatest width, rho-ui's `CONTENT_WIDTH`.
pub(crate) const CONTENT_WIDTH: Points = px(768.0);
/// Text and its line.
pub(crate) const BODY: Points = px(16.0);
pub(crate) const BODY_LINE: Points = px(22.0);
/// Bubbles and work lines, rho-ui's `text_sm`.
pub(crate) const SMALL: Points = px(14.0);
pub(crate) const SMALL_LINE: Points = px(20.0);
/// Commands and facts, rho-ui's `text_xs`.
pub(crate) const XSMALL: Points = px(12.0);

/// Text at full strength.
pub(crate) fn ink() -> AdaptiveColor {
    nsh_base::theme().foreground
}

/// Secondary text and icons.
pub(crate) fn quiet() -> AdaptiveColor {
    nsh_base::theme().muted_foreground
}

/// One of rho's own colors in `catalog.json`: the destructive color, which
/// looks wrong in review, if the theme names no `name`.
fn token(name: &str) -> AdaptiveColor {
    let theme = nsh_base::theme();
    theme.color(name).unwrap_or(theme.destructive)
}

/// The bands of controls around the content, rho-ui's title bar.
pub(crate) fn chrome() -> AdaptiveColor {
    token("chrome")
}

pub(crate) fn backdrop() -> AdaptiveColor {
    AdaptiveColor::new(ink().opacity(0.32).light, token("overlay").dark)
}

/// Selected terminal cells.
pub(crate) fn selection() -> AdaptiveColor {
    token("selection")
}

/// Links.
pub(crate) fn link() -> AdaptiveColor {
    token("link")
}

pub(crate) fn chat_fill() -> AdaptiveColor {
    token("chat-fill")
}

pub(crate) fn bot_fill() -> AdaptiveColor {
    token("bot-fill")
}

/// Whether a block in `fill` can be told from the `page`.
pub(crate) fn shows_on(page: nsh_core::Hsla, fill: nsh_core::Hsla) -> bool {
    page.contrast_ratio(page.blend(fill)) >= 1.08
}

pub(crate) fn link_on(fill: AdaptiveColor) -> AdaptiveColor {
    let ground = color(nsh_base::theme().background).blend(color(fill));
    if ground.contrast_ratio(ground.blend(color(link()))) < 4.5 {
        ink()
    } else {
        link()
    }
}

pub(crate) fn on_primary() -> AdaptiveColor {
    let theme = nsh_base::theme();
    let ground = color(theme.background).blend(color(theme.primary));
    let contrast = |c| ground.contrast_ratio(ground.blend(color(c)));
    let mut best = theme.primary_foreground;
    if contrast(best) < 4.5 {
        for candidate in [theme.foreground, theme.background] {
            if contrast(candidate) > contrast(best) {
                best = candidate;
            }
        }
    }
    best
}

pub(crate) fn main_button(
    label: String,
    glyph: Option<nsh_core::element::ImageSrc>,
) -> nsh_base::ButtonElement {
    wide_button(label, glyph, || nsh_base::theme().primary, on_primary)
}

/// The size and corners of every button that shows words on a shape.
pub(crate) fn button_shape(button: nsh_base::ButtonElement) -> nsh_base::ButtonElement {
    button
        .min_h(px(48.))
        .py(px(13.))
        .justify_center()
        .rounded(px(14.))
        .active(|s| s.opacity(0.65))
}

/// The height of an [`outline_button`] whose words take one line.
pub(crate) fn outline_height() -> Points {
    px(48.).max(px(22.) * font_scale() + px(26.))
}

/// A button beside or below a [`main_button`]: the same shape, in outline.
pub(crate) fn outline_button(label: String) -> nsh_base::ButtonElement {
    button_shape(nsh_base::button())
        .accessibility_label(label.clone())
        .items_center()
        // The line around it takes the rest.
        .py(px(12.))
        .border_1()
        .border_color(|| quiet().opacity(0.6))
        .child(
            text(label)
                .text_size(BODY)
                .line_height(px(22.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink)
                .text_center(),
        )
}

/// The shape of [`main_button`], in other colors.
pub(crate) fn wide_button(
    label: String,
    glyph: Option<nsh_core::element::ImageSrc>,
    fill: fn() -> AdaptiveColor,
    words: fn() -> AdaptiveColor,
) -> nsh_base::ButtonElement {
    let mut action = button_shape(nsh_base::button())
        .accessibility_label(label.clone())
        .items_center()
        .bg(fill);
    let mut title = text(label)
        .text_size(BODY)
        .line_height(px(22.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(words);
    if let Some(src) = glyph {
        title = title.flex_shrink_1().text_center();
        action = action
            .px(px(16.))
            .flex_row()
            .gap(SIBLING)
            .child(image(src).size(px(20.)).tint_color(words));
    }
    action.child(title)
}

/// A thought's icon.
pub(crate) fn thought() -> AdaptiveColor {
    token("thought")
}

/// Lines a change added.
pub(crate) fn added() -> AdaptiveColor {
    token("added")
}

/// Lines a change removed.
pub(crate) fn removed() -> AdaptiveColor {
    token("removed")
}

/// The icons rho-ui draws, Lucide's, from the same files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Icon {
    Reply,
    Copy,
    Cursor,
    Hash,
    Plus,
    Folder,
    Branch,
    Laptop,
    Shield,
    ShieldOff,
    Check,
    Send,
    Open,
    Folded,
    Failed,
    Stopped,
    Back,
    Close,
    Paste,
    Sessions,
    Settings,
    Mark,
    Read,
    Edit,
    Search,
    Execute,
    Think,
    Fetch,
    Other,
    Dice,
    Pipette,
}

impl Icon {
    pub(crate) fn asset(self) -> ImageAsset {
        match self {
            Self::Reply => asset!("icons/reply.svg"),
            Self::Copy => asset!("icons/copy.svg"),
            Self::Cursor => asset!("icons/text-cursor.svg"),
            Self::Hash => asset!("icons/hash.svg"),
            Self::Plus => asset!("icons/plus.svg"),
            Self::Folder => asset!("icons/folder.svg"),
            Self::Branch => asset!("icons/git-branch.svg"),
            Self::Laptop => asset!("rows/laptop.svg"),
            Self::Shield => asset!("icons/shield.svg"),
            Self::ShieldOff => asset!("icons/shield-off.svg"),
            Self::Check => asset!("icons/check.svg"),
            Self::Send => asset!("icons/arrow-up.svg"),
            Self::Open => asset!("icons/chevron-down.svg"),
            Self::Folded => asset!("icons/chevron-right.svg"),
            Self::Failed => asset!("icons/circle-x.svg"),
            Self::Stopped => asset!("icons/circle-slash.svg"),
            Self::Back => asset!("icons/chevron-left.svg"),
            Self::Close => asset!("icons/x.svg"),
            Self::Paste => asset!("icons/clip.svg"),
            Self::Sessions => asset!("icons/messages-square.svg"),
            Self::Settings => asset!("icons/settings.svg"),
            Self::Mark => asset!("icons/icon-mark.svg"),
            Self::Read => asset!("icons/eye.svg"),
            Self::Edit => asset!("icons/square-pen.svg"),
            Self::Search => asset!("icons/search.svg"),
            Self::Execute => asset!("icons/terminal.svg"),
            Self::Think => asset!("icons/brain.svg"),
            Self::Fetch => asset!("icons/globe.svg"),
            Self::Other => asset!("icons/wrench.svg"),
            Self::Dice => asset!("icons/dices.svg"),
            Self::Pipette => asset!("icons/pipette.svg"),
        }
    }
}

/// `which` at `size` points, in `color`.
pub(crate) fn icon(
    which: Icon,
    size: f32,
    color: impl Fn() -> AdaptiveColor + 'static,
) -> impl IntoElement {
    image(which.asset())
        .size(px(size))
        .flex_shrink_0()
        .tint_color(color)
}

/// `size` at normal text, in a row of controls 48 high that grows with its text.
pub(crate) fn grown(size: f32) -> Points {
    // A phone on its side is at most 440 high, and its keyboard takes half.
    let around = if window().height < px(500.) {
        px(0.)
    } else {
        px(26.)
    };
    px(48.).max(px(22.) * font_scale() + around) * (size / 48.)
}

/// [`icon`], [`grown`].
pub(crate) fn grown_icon(
    which: Icon,
    size: f32,
    color: impl Fn() -> AdaptiveColor + 'static,
) -> impl IntoElement {
    image(which.asset())
        .size(move || grown(size))
        .flex_shrink_0()
        .tint_color(color)
}

/// A line that says what is going on or went wrong, its icon on the first line.
pub(crate) fn notice(
    glyph: nsh_core::element::ImageAsset,
    tone: impl Fn() -> AdaptiveColor + Copy + 'static,
    words: Text,
) -> View {
    view()
        .flex_row()
        .gap(|| SIBLING * font_scale().max(1.))
        .py(SIBLING)
        .child(
            view()
                .h(|| SMALL_LINE * font_scale())
                .flex_shrink_0()
                .justify_center()
                .child(
                    image(glyph)
                        .size(|| px(16.) * font_scale().max(1.))
                        .tint_color(tone),
                ),
        )
        .child(
            words
                .flex_1()
                .min_w(px(0.))
                .text_size(SMALL)
                .line_height(SMALL_LINE)
                .text_color(tone),
        )
}

/// One focus change, not a transition on every edit or transcript update.
pub(crate) const COMPOSER_FOCUS: nsh_core::LayoutTransition =
    nsh_core::LayoutTransition::new(nsh_core::LayoutCurve::EaseInEaseOut, SWAP_MS);

pub(crate) fn picked_emoji() -> AdaptiveColor {
    token("picked-emoji")
}

pub(crate) fn menu_shadow() -> nsh_core::BoxShadow {
    nsh_core::BoxShadow {
        offset_x: px(0.),
        offset_y: px(12.),
        blur: px(36.),
        spread: px(0.),
        inset: false,
        color: color(token("menu-shadow")).into(),
    }
}
