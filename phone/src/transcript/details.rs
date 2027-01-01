//! What opens under a step of work, as rho-ui's `work.rs` draws it.

use nsh_core::prelude::*;
use rho_mobile_core::{SearchLine, TextRange, ToolBody, ToolFact, ToolStep, WorkStep};

use crate::design::{PART, SIBLING, SMALL, ink, quiet, selection};

/// One part of it.
#[derive(Clone)]
pub(super) enum Detail {
    /// Words to show as they are, such as a command's output.
    Verbatim(String),
    /// Markdown, which code and patches are too: NSH colors its code blocks.
    Markdown(String),
    /// What a search found.
    Search(Vec<SearchLine>),
}

impl Detail {
    /// Everything `step` opens to, and nothing where its line says it all.
    pub fn of(step: &WorkStep) -> Vec<Self> {
        let tool = match step {
            WorkStep::Thought { text, .. } if text.is_empty() => return Vec::new(),
            WorkStep::Thought { text, .. } => return vec![Self::Markdown(text.clone())],
            WorkStep::Tool(tool) => tool,
        };
        let ToolStep {
            title,
            facts,
            body,
            diffs,
            ..
        } = tool;
        let notes = facts.iter().filter_map(|fact| match fact {
            ToolFact::Error(note) | ToolFact::Note(note) => Some(note),
            ToolFact::Changed { .. } | ToolFact::Stat(_) => None,
        });
        let mut details: Vec<_> = title
            .iter()
            .chain(notes)
            .map(|words| Self::Verbatim(words.clone()))
            .collect();
        details.extend(match body {
            ToolBody::None => None,
            ToolBody::Text { text } => Some(Self::Verbatim(text.clone())),
            ToolBody::Markdown { text } => Some(Self::Markdown(text.clone())),
            ToolBody::Code { language, text } => Some(Self::Markdown(fenced(language, text))),
            ToolBody::Search { lines } => Some(Self::Search(lines.clone())),
        });
        for diff in diffs {
            details.push(Self::Verbatim(diff.path.clone()));
            details.push(Self::Markdown(fenced("diff", &diff.patch)));
        }
        details
    }

    pub fn draw(self) -> AnyElement {
        match self {
            Self::Verbatim(words) => mono(words).select_text().into_element(),
            Self::Markdown(markdown) => super::detail(markdown).into_element(),
            Self::Search(lines) => {
                let digits = lines.iter().map(|line| match line {
                    SearchLine::Hit { line, .. } => line.to_string().len(),
                    SearchLine::File { .. } | SearchLine::Note { .. } => 0,
                });
                let digits = digits.max().unwrap_or(0);
                let found = lines.into_iter().enumerate();
                view()
                    .gap(PART)
                    .children(found.map(|(i, line)| found_line(line, digits, i == 0)))
                    .into_element()
            }
        }
    }
}

/// `code` as a code block, in a fence longer than any it holds.
fn fenced(language: &str, code: &str) -> String {
    let ticks = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(ticks.max(2) + 1);
    format!(
        "{fence}{language}\n{}\n{fence}",
        code.strip_suffix('\n').unwrap_or(code)
    )
}

fn mono(words: impl Into<SharedString>) -> Text {
    text(words.into())
        .font_family("monospace")
        .text_size(SMALL)
        .text_color(ink)
}

/// A line of a search, its number right-aligned in a column of `digits`.
fn found_line(line: SearchLine, digits: usize, first: bool) -> AnyElement {
    match line {
        SearchLine::File { path } => mono(path)
            .font_weight(FontWeight::SEMIBOLD)
            .mt(if first { px(0.) } else { SIBLING })
            .select_text()
            .into_element(),
        SearchLine::Hit {
            line,
            text,
            matches,
        } => view()
            .flex_row()
            .gap(SIBLING)
            .child(
                mono(format!("{line:>digits$}"))
                    .text_color(quiet)
                    .flex_shrink_0(),
            )
            .child(marked(&text, &matches).flex_1().select_text())
            .into_element(),
        SearchLine::Note { text: note } => {
            text(note).text_size(SMALL).text_color(quiet).into_element()
        }
    }
}

/// `words` with what the search looked for marked.
fn marked(words: &str, matches: &[TextRange]) -> Text {
    let mut line = mono("");
    let mut at = 0;
    for range in matches {
        let (start, end) = (range.start as usize, range.end as usize);
        let (Some(before), Some(hit)) = (words.get(at..start), words.get(start..end)) else {
            break;
        };
        line = line
            .child(text(before.to_owned()))
            .child(text(hit.to_owned()).bg(selection));
        at = end;
    }
    line.child(text(words[at..].to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use rho_mobile_core::{FileDiff, Lead, ToolKind, ToolState};

    fn tool(line: &str, body: ToolBody) -> ToolStep {
        ToolStep {
            recipient: None,
            entry: 1,
            line: line.into(),
            title: None,
            lead: Lead::Tool(ToolKind::Other),
            status: ToolState::Done,
            facts: Vec::new(),
            body,
            diffs: Vec::new(),
            images: Vec::new(),
            deferred: Vec::new(),
            has_details: true,
        }
    }

    #[component]
    fn Steps() -> impl IntoElement {
        crate::palette::install();
        let found = tool(
            "Find lakes",
            ToolBody::Search {
                lines: vec![
                    SearchLine::File {
                        path: "src/map.rs".into(),
                    },
                    SearchLine::Hit {
                        line: 12,
                        text: "let lake = 2;".into(),
                        matches: vec![TextRange { start: 4, end: 8 }],
                    },
                    SearchLine::Hit {
                        line: 148,
                        text: "draw(lake);".into(),
                        matches: vec![TextRange { start: 5, end: 9 }],
                    },
                    SearchLine::Note {
                        text: "4 more in this file".into(),
                    },
                ],
            },
        );
        let mut edited = tool(
            "Edit notes",
            ToolBody::Markdown {
                text: "Two **lakes**".into(),
            },
        );
        edited.diffs.push(FileDiff {
            path: "notes.md".into(),
            patch: "@@ -1 +1 @@\n-```old\n+```new\n".into(),
        });
        view().children([found, edited].map(|tool| super::super::step(&WorkStep::Tool(tool))))
    }

    /// A patch can end in a blank line of context, which Copy must give too.
    #[test]
    fn code_keeps_its_last_blank_line() {
        assert_eq!(fenced("diff", "+a\n \n"), "```diff\n+a\n \n```");
    }

    /// A search opened to nothing, and Markdown to its source.
    #[test]
    fn a_step_opens_to_what_its_tool_found_and_wrote() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<Steps>())).unwrap();
        app.wait_for("label:Find lakes")?;
        app.press("label:Find lakes")?;
        app.wait_for("text:src/map.rs")?;
        // One column of numbers, and one left edge for the code.
        let left = |text: &str| -> Result<_, String> {
            let layout = app.screen().layout(text)?.ok_or("not laid out")?;
            Ok(layout.bounds.origin.x)
        };
        assert_eq!(left("text: 12")?, left("text:148")?);
        assert_eq!(left("text:let lake = 2;")?, left("text:draw(lake);")?);
        assert!(app.screen().matches("text:let lake = 2;")?);
        assert!(app.screen().matches("text:4 more in this file")?);
        app.press("label:Edit notes")?;
        app.wait_for("text:Two lakes")?;
        assert!(app.screen().matches("text:notes.md")?);
        // Ticks in a patch don't end its block.
        assert!(app.screen().texts().iter().any(|t| t.contains("+```new")));
        Ok(())
    }
}
