//! Why a turn failed, in the turn's line and whole.

use std::borrow::Cow;

use gpui_kit::component::{tooltip::Tooltip, v_flex};
use gpui_kit::{div, rems, AnyView, App, ParentElement as _, SharedString, Styled as _, Window};

/// `reason` for one line: its first with text in it, without the JSON body a
/// provider answered with. With no words before the body, the message in it.
pub(super) fn in_short(reason: &str) -> Cow<'_, str> {
    let reason = reason.trim_start();
    let line = reason.lines().next().unwrap_or_default().trim_end();
    let Some(body) = line.char_indices().map(|(at, _)| at).find(|&at| {
        // Not a brace among words. The body may be cut off, so needn't parse.
        let object = line[at..].strip_prefix('[').unwrap_or(&line[at..]);
        let key = object.trim_start().strip_prefix('{').map(str::trim_start);
        key.is_some_and(|key| {
            key.starts_with('"') || (key.is_empty() && (at == 0 || line[..at].ends_with(": ")))
        })
    }) else {
        return line.trim_end_matches(':').into();
    };
    let words = line[..body].trim_end_matches([' ', ':', '(']);
    if !words.is_empty() {
        return words.into();
    }
    message(reason).map_or(line.into(), Cow::Owned)
}

/// The message in the JSON `body` of a provider's error.
fn message(body: &str) -> Option<String> {
    let mut values = serde_json::Deserializer::from_str(body).into_iter::<serde_json::Value>();
    let body = values.next()?.ok()?;
    let body = body.get(0).unwrap_or(&body);
    let error = body.get("error").unwrap_or(body);
    let message = error.get("message").unwrap_or(error).as_str()?;
    let line = message.lines().find(|line| !line.trim().is_empty())?;
    Some(line.trim().to_owned())
}

/// The tooltip of a line that may show less than `reason`: as much of it as
/// fits a tooltip, as the line opens the rest.
pub(super) fn tooltip(reason: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let reason = reason.clone();
        Tooltip::element(move |_, _| {
            let reason = div().line_clamp(12).child(reason.clone());
            v_flex().max_w(rems(30.)).child(reason)
        })
        .build(window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_leaves_out_the_providers_body() {
        let overloaded =
            r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#;
        let words = "anthropic at https://api.anthropic.com: request failed: HTTP 529";
        for (reason, short) in [
            (format!("{words}: {overloaded}"), words),
            // rho keeps only so much of a body.
            (format!("{words}: {}", &overloaded[..40]), words),
            (format!("{words}:\n{overloaded}"), words),
            (format!("{words}: {{\n  \"error\": 1\n}}"), words),
            (overloaded.to_owned(), "Overloaded"),
            (
                "{\n  \"message\": \"No such model\"\n}".to_owned(),
                "No such model",
            ),
            (
                r#"[{"error":{"message":"Quota used up"}}]"#.to_owned(),
                "Quota used up",
            ),
            (r#"{"code":17}"#.to_owned(), r#"{"code":17}"#),
            (
                "the connection closed early".to_owned(),
                "the connection closed early",
            ),
            (
                "expected `{` after {name}: got }".to_owned(),
                "expected `{` after {name}: got }",
            ),
            (
                "\n  no route to host\ncaused by: timed out".to_owned(),
                "no route to host",
            ),
        ] {
            assert_eq!(in_short(&reason), short, "{reason}");
        }
    }
}
