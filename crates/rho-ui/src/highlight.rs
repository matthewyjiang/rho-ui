//! Colors code: in texts ([`init`]), in diffs ([`diff`]) and in a file
//! as it is edited ([`editor`]).
//!
//! Kit has a highlighter of its own, which `Cargo.toml` leaves out. With the
//! syntaxes that GPUI Kit 1.1.0 uses, a line such as `i++ /* next */` in
//! JavaScript never ends, and the window that draws it freezes for good.
//!
//! In an editor this keeps the parser's state after each line, so a change is
//! parsed from its own line until a line ends in the state it ended in
//! before; the rest keeps its colors. What takes longer than [`SLICE`] goes
//! on in slices on the same thread, between which the window draws and takes
//! input.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
    sync::{Arc, LazyLock},
    time::Duration,
};

use gpui_kit::base::input::{EditorState, FoldRange, InputHighlighter};
use gpui_kit::base::text::TextViewDefaults;
use gpui_kit::component::{
    diff::{DiffFile, DiffState},
    highlighter::HighlightTheme,
    input::{HighlightStyleResolver, InputEdit, InputHighlighterFactory, Rope, RopeExt as _},
    ActiveTheme as _, Theme,
};
use gpui_kit::{App, Context, HighlightStyle, Hsla, SharedString, Task, Window};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use web_time::Instant;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// How long to parse before letting the window draw and take input.
const SLICE: Duration = Duration::from_millis(4);

/// How long the window has between two slices.
const REST: Duration = Duration::from_millis(4);

/// The longest line Kit draws with colors, in bytes.
const LONGEST_LINE: usize = 10_000;

/// What the parser carries from one line to the next.
#[derive(Clone, PartialEq, Eq)]
struct State {
    parser: ParseState,
    scopes: ScopeStack,
}

/// A line's highlight names by where they are in it.
type Spans = Box<[(Range<usize>, &'static str)]>;

#[derive(Clone, Default)]
struct Line {
    spans: Spans,
    /// The state after it, once it was parsed.
    end: Option<Rc<State>>,
}

/// The parsed lines of a text.
struct Parsed {
    text: Rope,
    lines: Vec<Line>,
    /// Lines to parse from, in order: every other line was parsed from the
    /// state the line before it ends in.
    stale: Vec<usize>,
    start: Rc<State>,
    names: HashMap<Scope, Option<&'static str>>,
}

impl Parsed {
    fn new(syntax: &SyntaxReference) -> Self {
        Self {
            text: Rope::new(),
            lines: Vec::new(),
            stale: Vec::new(),
            start: Rc::new(State {
                parser: ParseState::new(syntax),
                scopes: ScopeStack::new(),
            }),
            names: HashMap::new(),
        }
    }

    /// Takes `text`, as `edit` left it, and says which line to parse from.
    fn edit(&mut self, edit: Option<InputEdit>, text: &Rope) -> usize {
        self.text = text.clone();
        let count = text.lines_len();
        let rows = edit
            .filter(|_| !self.lines.is_empty())
            .map_or(0..count, |edit| {
                let row = |byte| text.offset_to_point(byte).row;
                row(edit.start_byte)..row(edit.new_end_byte) + 1
            });
        let old_end = (rows.end + self.lines.len())
            .saturating_sub(count)
            .clamp(rows.start.min(self.lines.len()), self.lines.len());
        if rows.len() == 1 && old_end == rows.end {
            // Its old end state stays, to tell when the parser meets it.
        } else {
            // The last line's old end state still tells whether what
            // follows needs parsing.
            let last = old_end
                .checked_sub(1)
                .filter(|_| old_end < self.lines.len())
                .map(|last| std::mem::take(&mut self.lines[last]));
            let kept = usize::from(last.is_some());
            self.lines.splice(
                rows.start.min(old_end)..old_end,
                std::iter::repeat_with(Line::default)
                    .take(rows.len() - kept)
                    .chain(last),
            );
        }
        self.stale.retain_mut(|row| {
            if *row >= old_end {
                *row = *row - old_end + rows.end;
                true
            } else {
                *row < rows.start
            }
        });
        self.mark(rows.start);
        // Lines never parsed can't tell the parser to stop, so one mark
        // does for all that were put in. A line whose mark was dropped
        // above may have ended wrong, as may the one after: parse on.
        if rows.end < self.lines.len() && self.lines[rows.end - 1].end.is_none() {
            self.mark(rows.end);
        }
        rows.start
    }

    fn mark(&mut self, row: usize) {
        if let Err(at) = self.stale.binary_search(&row) {
            self.stale.insert(at, row);
        }
    }

    /// Parses from the stale line `row` until the rest is known to be right,
    /// or `until`. Returns the lines it parsed.
    fn parse(&mut self, row: usize, until: Instant) -> Range<usize> {
        let mut at = row;
        while let Ok(mark) = self.stale.binary_search(&at) {
            let met = self.parse_line(at);
            self.stale.remove(mark);
            at += 1;
            if at < self.lines.len() && !met {
                self.mark(at);
            }
            if Instant::now() >= until {
                break;
            }
        }
        row..at
    }

    /// Parses line `row`, and says whether it ends as it did before.
    fn parse_line(&mut self, row: usize) -> bool {
        let above = (row.checked_sub(1)).and_then(|above| self.lines[above].end.as_ref());
        let before = Rc::clone(above.unwrap_or(&self.start));
        let start = self.text.line_start_offset(row);
        let end = self.text.line_start_offset(row + 1);
        let mut spans = Vec::new();
        let mut after = State::clone(&before);
        if end - start <= LONGEST_LINE {
            let line = self.text.slice(start..end).to_string();
            if let Ok(operations) = after.parser.parse_line(&line, &SYNTAXES) {
                let mut cursor = 0;
                for (index, operation) in operations {
                    push(&mut self.names, &mut spans, cursor..index, &after.scopes);
                    // As Kit's: a scope that can't be popped changes nothing.
                    let _ = after.scopes.apply(&operation);
                    cursor = index;
                }
                push(
                    &mut self.names,
                    &mut spans,
                    cursor..line.len(),
                    &after.scopes,
                );
            }
        }
        let line = &mut self.lines[row];
        line.spans = spans.into();
        match &line.end {
            Some(end) if **end == after => true,
            _ => {
                // Most lines end as they start, and share that state.
                line.end = Some(if *before == after {
                    before
                } else {
                    Rc::new(after)
                });
                false
            }
        }
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut runs = Vec::new();
        let mut cursor = range.start;
        let mut row = self.text.offset_to_point(range.start).row;
        while let Some(line) = self.lines.get(row) {
            let start = self.text.line_start_offset(row);
            if start >= range.end {
                break;
            }
            for (span, name) in &line.spans {
                let from = (start + span.start).max(cursor);
                let to = (start + span.end).min(range.end);
                if from >= to {
                    continue;
                }
                if cursor < from {
                    runs.push((cursor..from, HighlightStyle::default()));
                }
                runs.push((from..to, resolver.style(name).unwrap_or_default()));
                cursor = to;
            }
            row += 1;
        }
        if cursor < range.end {
            runs.push((cursor..range.end, HighlightStyle::default()));
        }
        runs
    }
}

/// Adds `range`, in `scopes`, to a line's `spans`.
fn push(
    names: &mut HashMap<Scope, Option<&'static str>>,
    spans: &mut Vec<(Range<usize>, &'static str)>,
    range: Range<usize>,
    scopes: &ScopeStack,
) {
    if range.is_empty() {
        return;
    }
    let name = scopes
        .scopes
        .iter()
        .rev()
        .find_map(|scope| *names.entry(*scope).or_insert_with(|| semantic_name(*scope)));
    if let Some(name) = name {
        match spans.last_mut() {
            Some((last, last_name)) if last.end == range.start && *last_name == name => {
                last.end = range.end;
            }
            _ => spans.push((range, name)),
        }
    }
}

/// Has code blocks colored in the theme showing, from now on.
pub(crate) fn init(cx: &mut App) {
    color_texts(cx);
    // Kit sets what its texts start from anew with every change of its theme.
    cx.observe_global::<Theme>(color_texts).detach();
}

fn color_texts(cx: &mut App) {
    let theme = Arc::clone(&cx.theme().highlight_theme);
    TextViewDefaults::global(cx)
        .with_code_block_highlighter(move |block| {
            (block.lang()).map_or_default(|language| color(&language, &block.code(), &*theme))
        })
        .install(cx);
}

/// The state of a diff of `files`, colored in the theme showing.
pub(crate) fn diff(
    files: impl IntoIterator<Item = DiffFile>,
    cx: &mut Context<'_, DiffState>,
) -> DiffState {
    let in_theme = |theme: Arc<HighlightTheme>| {
        move |language: &str, code: &str| color(language, code, &*theme)
    };
    let mut shown = Arc::clone(&cx.theme().highlight_theme);
    #[expect(clippy::disallowed_methods, reason = "the one place that makes them")]
    let state = DiffState::new(files, cx).with_syntax_highlighter(in_theme(Arc::clone(&shown)));
    cx.observe_global::<Theme>(move |state, cx| {
        let theme = &cx.theme().highlight_theme;
        if *theme != shown {
            shown = Arc::clone(theme);
            state.set_syntax_highlighter(in_theme(Arc::clone(&shown)), cx);
        }
    })
    .detach();
    state
}

/// The styles of `code`, all of it, in `language`: a name that a code block
/// or Kit's diff gives. None if it is no language known here.
fn color(
    language: &str,
    code: &str,
    resolver: &dyn HighlightStyleResolver,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some(syntax) = find_syntax(language) else {
        return Vec::new();
    };
    let mut parsed = Parsed::new(syntax);
    parsed.edit(None, &Rope::from(code));
    for row in 0..parsed.lines.len() {
        parsed.parse_line(row);
    }
    parsed.styles(&(0..code.len()), resolver)
}

/// The pieces of `code`, in order, each with its color in the theme showing if
/// it has one, for a custom panel's text.
pub(crate) fn pieces(language: &str, code: &str, cx: &App) -> Vec<(String, Option<Hsla>)> {
    let styles = color(language, code, &*cx.theme().highlight_theme);
    let mut pieces: Vec<_> = styles
        .into_iter()
        .map(|(at, style)| (code[at].to_owned(), style.color))
        .collect();
    if pieces.is_empty() {
        pieces.push((code.to_owned(), None));
    }
    pieces
}

/// Colors files with [`Parsed`], for [`EditorState::set_highlighter_factory`].
pub(crate) fn editor() -> InputHighlighterFactory {
    Rc::new(|language| {
        let syntax = find_syntax(language)?;
        Some(Box::new(Highlighter {
            language: language.to_owned().into(),
            parsed: Rc::new(RefCell::new(Parsed::new(syntax))),
            drawn: Rc::default(),
            rest: None,
        }))
    })
}

struct Highlighter {
    language: SharedString,
    parsed: Rc<RefCell<Parsed>>,
    /// The lines last drawn.
    drawn: Rc<Cell<(usize, usize)>>,
    /// Parses what is left.
    rest: Option<Task<()>>,
}

impl InputHighlighter for Highlighter {
    fn language(&self) -> SharedString {
        self.language.clone()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        cx: &mut Context<'_, EditorState>,
    ) {
        let mut parsed = self.parsed.borrow_mut();
        let row = parsed.edit(edit, text);
        parsed.parse(row, Instant::now() + SLICE);
        if parsed.stale.is_empty() {
            self.rest = None;
            return;
        }
        let (parsed, drawn) = (Rc::clone(&self.parsed), Rc::clone(&self.drawn));
        self.rest = Some(cx.spawn(async move |editor, cx| loop {
            cx.background_executor().timer(REST).await;
            let more = editor.update(cx, |_, cx| {
                let mut parsed = parsed.borrow_mut();
                let until = Instant::now() + SLICE;
                while let Some(row) = parsed.stale.first().copied() {
                    let done = parsed.parse(row, until);
                    let (first, last) = drawn.get();
                    if done.start <= last && first < done.end {
                        cx.notify();
                    }
                    if Instant::now() >= until {
                        break;
                    }
                }
                !parsed.stale.is_empty()
            });
            if !matches!(more, Ok(true)) {
                break;
            }
        }));
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let parsed = self.parsed.borrow();
        let row = |byte| parsed.text.offset_to_point(byte).row;
        self.drawn.set((row(range.start), row(range.end)));
        parsed.styles(range, resolver)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

/// The syntaxes of two-face 0.5.3 whose lines may never end, so their code
/// stays plain: Scala, as in `class a@&`, and the two that color Scala inside
/// their own code. Of random texts in each of the 221, over 24 seconds a
/// syntax, only Scala's never ended.
const NEVER_END: [&str; 3] = ["Scala", "MediaWiki", "Typst"];

/// The syntax for a file's extension or name, or for the name of a language.
fn find_syntax(language: &str) -> Option<&'static SyntaxReference> {
    // Names that the syntaxes lack, and Kit gives for a diff or people write.
    let token = match language.to_lowercase().as_str() {
        "csharp" => "cs",
        "ejs" => "erb",
        "jsonc" => "json",
        "ktm" => "kt",
        "mdx" => "md",
        _ => language,
    };
    SYNTAXES
        .find_syntax_by_token(token)
        .filter(|syntax| syntax.name != "Plain Text" && !NEVER_END.contains(&&*syntax.name))
}

/// The theme's highlight name for each kind of `TextMate` scope, the first
/// that fits deciding, as Kit's own highlighter has them. `None` leaves it to
/// an enclosing scope: delimiters belong to what they delimit, and the rest
/// are containers with no color of their own.
const NAMES: &[(&str, Option<&str>)] = &[
    ("punctuation.definition.string", None),
    ("punctuation.definition.comment", None),
    ("invalid", None),
    ("meta", None),
    ("source", None),
    ("text", None),
    ("comment.block.documentation", Some("comment.doc")),
    ("comment.line.documentation", Some("comment.doc")),
    ("comment", Some("comment")),
    ("constant.character.escape", Some("string.escape")),
    ("string.regexp", Some("string.regex")),
    ("string", Some("string")),
    ("constant.numeric", Some("number")),
    ("constant.language.boolean", Some("boolean")),
    ("constant", Some("constant")),
    ("support.constant", Some("constant")),
    ("entity.name.constant", Some("constant")),
    ("keyword.operator", Some("operator")),
    ("keyword.control.import", Some("preproc")),
    ("keyword", Some("keyword")),
    ("storage.modifier", Some("keyword")),
    ("storage.type", Some("type")),
    ("entity.name.function", Some("function")),
    ("support.function", Some("function")),
    ("variable.function", Some("function")),
    ("entity.name.type", Some("type")),
    ("entity.name.class", Some("type")),
    ("entity.name.struct", Some("type")),
    ("entity.name.enum", Some("type")),
    ("entity.name.trait", Some("type")),
    ("entity.name.interface", Some("type")),
    ("entity.other.inherited-class", Some("type")),
    ("support.type", Some("type")),
    ("support.class", Some("type")),
    ("entity.name.tag", Some("tag")),
    ("entity.other.attribute-name", Some("attribute")),
    ("entity.name.label", Some("label")),
    ("entity.name.section", Some("title")),
    ("markup.heading", Some("title")),
    ("variable.language", Some("variable.special")),
    ("variable.other.member", Some("property")),
    ("variable.other.property", Some("property")),
    ("support.variable.property", Some("property")),
    ("variable", Some("variable")),
    ("markup.bold", Some("emphasis.strong")),
    ("markup.italic", Some("emphasis")),
    ("markup.underline.link", Some("link_uri")),
    ("markup.raw", Some("text.literal")),
    ("markup.list", Some("punctuation.list_marker")),
    ("punctuation.section", Some("punctuation.bracket")),
    ("punctuation.definition.block", Some("punctuation.bracket")),
    ("punctuation.separator", Some("punctuation.delimiter")),
    ("punctuation.terminator", Some("punctuation.delimiter")),
    ("punctuation", Some("punctuation")),
];

#[cfg(test)]
pub(crate) fn token_names() -> std::collections::BTreeSet<&'static str> {
    NAMES.iter().filter_map(|(_, name)| *name).collect()
}

/// What a `storage.type` scope names when it declares something, as `fn` and
/// `let` do, rather than a type, as `int`.
const DECLARES: [&str; 13] = [
    "class",
    "enum",
    "function",
    "impl",
    "interface",
    "module",
    "namespace",
    "struct",
    "trait",
    "type",
    "let",
    "var",
    "const",
];

/// The highlight name of `scope`, or `None` to let an enclosing one decide.
fn semantic_name(scope: Scope) -> Option<&'static str> {
    let scope = scope.build_string();
    let (kind, name) = NAMES.iter().find(|(kind, _)| {
        (scope.strip_prefix(kind)).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    })?;
    if *kind == "storage.type" && DECLARES.iter().any(|word| scope.contains(word)) {
        return Some("keyword");
    }
    *name
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn parse_all(parsed: &mut Parsed) {
        let far = Instant::now() + Duration::from_secs(60);
        while let Some(row) = parsed.stale.first().copied() {
            parsed.parse(row, far);
        }
    }

    fn spans(parsed: &Parsed) -> Vec<Spans> {
        parsed.lines.iter().map(|line| line.spans.clone()).collect()
    }

    /// The parser goes round and round in such code, with syntaxes from
    /// before two-face 0.5 or with Scala's, and so froze the window.
    #[test]
    fn code_the_parser_could_loop_in_ends() {
        let (tell, told) = mpsc::channel();
        std::thread::spawn(move || {
            let theme = HighlightTheme::default_light();
            for (language, code) in [
                ("js", "i++ /* next */"),
                ("scala", "class a@&"),
                ("typ", "```scala\nclass a@&\n```"),
                ("wiki", "<source lang=\"scala\">\nclass a@&\n</source>"),
            ] {
                tell.send((language, color(language, code, &*theme)))
                    .unwrap();
            }
        });
        let next = || {
            told.recv_timeout(Duration::from_secs(60))
                .expect("the code ends")
        };
        let theme = HighlightTheme::default_light();
        let comment = HighlightStyleResolver::style(&*theme, "comment");
        let (_, js) = next();
        assert_eq!(js.last().map(|(_, style)| *style), comment);
        for _ in 0..3 {
            let (language, styles) = next();
            assert!(styles.is_empty(), "{language} stays plain");
        }
    }

    /// Edits anywhere, with parses cut short between them, leave the colors
    /// a parse of the whole text gives.
    #[test]
    fn edits_color_as_the_whole_text_does() {
        let syntax = find_syntax("rs").unwrap();
        let source = include_str!("line_ends.rs");
        let mut parsed = Parsed::new(syntax);
        let mut text = Rope::from(source);
        parsed.edit(None, &text);
        let pieces = [
            "/*",
            "*/",
            "\"",
            "\n",
            "r#\"",
            "x",
            "",
            "fn a() {\n}\n",
            "\n\n/*\n",
        ];
        let mut seed = 7_usize;
        let mut random = |below: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % below.max(1)
        };
        for step in 0..600 {
            let start = text.offset_to_point(random(text.len() + 1));
            let start = text.point_to_offset(start);
            let end = (start + random(60)).min(text.len());
            let end = text.point_to_offset(text.offset_to_point(end)).max(start);
            let piece = pieces[random(pieces.len())];
            let old = text.clone();
            text.replace(start..end, piece);
            let new_end = start + piece.len();
            let row = parsed.edit(
                Some(InputEdit {
                    start_byte: start,
                    old_end_byte: end,
                    new_end_byte: new_end,
                    start_position: old.offset_to_point(start),
                    old_end_position: old.offset_to_point(end),
                    new_end_position: text.offset_to_point(new_end),
                }),
                &text,
            );
            assert_eq!(parsed.lines.len(), text.lines_len(), "step {step}");
            // Cut short after a line.
            parsed.parse(row, Instant::now());
            if random(4) == 0 {
                parse_all(&mut parsed);
                let mut whole = Parsed::new(syntax);
                whole.edit(None, &text);
                parse_all(&mut whole);
                assert_eq!(spans(&parsed), spans(&whole), "step {step}");
            }
        }
    }
}
