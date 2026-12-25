//! Why a turn failed, in the turn's line and whole.

use std::borrow::Cow;

use gpui_kit::component::{tooltip::Tooltip, v_flex};
use gpui_kit::{div, rems, AnyView, App, ParentElement as _, SharedString, Styled as _, Window};

/// `reason` for one line: its first with text in it, from what went wrong on
/// ([`without_lead`]), without the JSON body a provider answered with. With
/// no words before the body, the message in it.
pub(super) fn in_short(reason: &str) -> Cow<'_, str> {
    let reason = without_lead(reason.trim_start());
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

/// `reason` without what rho puts before what went wrong: the provider, with
/// its address if it has one, as in `anthropic at https://api.anthropic.com: `,
/// and a `provider failed: `, as the line says `Failed` itself.
fn without_lead(reason: &str) -> &str {
    const FAILED: [&str; 2] = ["provider failed: ", "request failed: "];
    let after_provider = reason.split_once(": ").and_then(|(lead, rest)| {
        let (name, is_lead) = match lead.split_once(" at ") {
            Some((name, address)) => {
                let is_url = address.starts_with("https://") || address.starts_with("http://");
                (name, is_url && !address.contains(char::is_whitespace))
            }
            None => (lead, FAILED.iter().any(|failed| rest.starts_with(failed))),
        };
        // rho's rule for a provider's name.
        let is_name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        let rest = rest.trim_start();
        (is_lead && name.chars().all(is_name) && !rest.is_empty()).then_some(rest)
    });
    let reason = after_provider.unwrap_or(reason);
    (FAILED.iter().find_map(|failed| reason.strip_prefix(failed)))
        .map(str::trim_start)
        .filter(|cause| !cause.is_empty())
        .unwrap_or(reason)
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
        let words = "could not compact context: HTTP 529";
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

    #[test]
    fn a_line_starts_with_what_went_wrong() {
        for (reason, short) in [
            // As rho words them.
            (
                "anthropic at https://api.anthropic.com: provider failed: HTTP 529",
                "HTTP 529",
            ),
            (
                "gateway-2 at http://127.0.0.1:8080/v1: provider failed: HTTP 429; retry in 12s; \
                 run /limits for usage windows",
                "HTTP 429; retry in 12s; run /limits for usage windows",
            ),
            (
                r#"openai at https://api.openai.com/v1: request failed: HTTP 500: {"error":{}}"#,
                "HTTP 500",
            ),
            ("xai: provider failed: HTTP 400", "HTTP 400"),
            (
                "xai at https://api.x.ai/v1: provider failed: provider request failed to \
                 connect: Connection refused (os error 111)",
                "provider request failed to connect: Connection refused (os error 111)",
            ),
            ("request failed: connection reset", "connection reset"),
            // A body right after the lead.
            (
                r#"openai at https://api.openai.com/v1: {"error":{"message":"Overloaded"}}"#,
                "Overloaded",
            ),
            // Nothing but the lead.
            ("xai: provider failed: ", "provider failed"),
            // Not rho's lead.
            (
                "Internal error: API Error: 529 Overloaded",
                "Internal error: API Error: 529 Overloaded",
            ),
            (
                "no answer at https://api.x.ai/v1: timed out",
                "no answer at https://api.x.ai/v1: timed out",
            ),
            ("xai at https://api.x.ai/v1: ", "xai at https://api.x.ai/v1"),
        ] {
            assert_eq!(in_short(reason), short, "{reason}");
        }
    }
}
