//! A call of one of rho's browser tools as rho-ui shows it: one line saying
//! what it did, the tab it acted in once it finished well, and where on the
//! page it acted, for the panel to mark.
//!
//! rho marks a browser call's card with `ToolFamily::Browser`, and its
//! header is the bare tool name (it has no browser presenter), so the line
//! is read from the call's input, whose shapes are rho's
//! (`tools/browser/schema.rs`, `Action::input_schema`).

use rho_protocol::{BrowserElement, SessionBrowser};
use serde_json::Value;

/// What a browser tool call did, as far as rho said.
#[derive(Clone, Debug, PartialEq)]
pub struct BrowserStep {
    /// The tool, if it is one rho-ui knows how to read.
    tool: Option<Tool>,
    /// The call in one line, such as `Click ref_12`.
    line: String,
    /// The tab its input names (`tab_id`), if it names one.
    named_tab: Option<String>,
    /// The point a click or hover by coordinate acted on, in the
    /// viewport's CSS pixels.
    point: Option<(f64, f64)>,
    /// The tab it acted in, once it finished well
    /// (`ToolContent::Browser`).
    tab: Option<String>,
    /// The element a finished click or hover by ref acted on, and where it
    /// was (`ToolContent::BrowserElement`).
    element: Option<BrowserElement>,
}

/// Where on a tab's page a browser call acted, for the panel to mark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrowserMark<'a> {
    /// The tab it acted on.
    pub tab: &'a str,
    /// Where on its page.
    pub at: MarkAt<'a>,
}

/// Where on its page a [`BrowserMark`] is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkAt<'a> {
    /// A point in the viewport, in CSS pixels, from its top left corner.
    Point(f64, f64),
    /// An element's box, as rho measured it just before the call acted.
    Element(&'a BrowserElement),
}

impl BrowserStep {
    /// The step of a call of browser tool `name`, before its input comes.
    /// A tool rho-ui doesn't know reads as its name alone.
    pub(crate) fn new(name: &str) -> Self {
        let tool = Tool::parse(name);
        Self {
            tool,
            line: tool.map_or_else(|| name.to_owned(), |tool| tool.verb().to_owned()),
            named_tab: None,
            point: None,
            tab: None,
            element: None,
        }
    }

    /// Reads the call's input: what the line says it acted on, the tab it
    /// names, and the point it clicks or hovers by coordinate.
    pub(crate) fn read_input(&mut self, input: &Value) {
        let text = |key: &str| input.get(key).and_then(Value::as_str).map(str::to_owned);
        self.named_tab = text("tab_id");
        let Some(tool) = self.tool else {
            return;
        };
        let target = input.get("target").and_then(Target::parse);
        let at = target.as_ref().map(|target| match target {
            Target::Ref(element) => element.clone(),
            Target::Point(x, y) => format!("({x}, {y})"),
        });
        let detail = match tool {
            Tool::Navigate => text("url"),
            Tool::ReadPage => text("filter"),
            Tool::Find => text("query"),
            // Quoted and escaped: "A line break presses Enter" (rho's schema).
            Tool::Type => text("text").map(|typed| format!("{typed:?}")),
            Tool::Key => text("text"),
            Tool::Scroll => text("scroll_direction"),
            Tool::FormInput => {
                let value = input.get("value").map(|value| match value {
                    Value::String(text) => format!("{text:?}"),
                    other => other.to_string(),
                });
                match (at, value) {
                    (Some(at), Some(value)) => Some(format!("{at} = {value}")),
                    (at, _) => at,
                }
            }
            Tool::Wait => input
                .get("duration")
                .and_then(Value::as_f64)
                .map(|seconds| format!("{seconds} s")),
            Tool::Zoom => input.get("region").map(Value::to_string),
            Tool::SwitchTab | Tool::CloseTab => text("tab_id"),
            Tool::ScrollTo
            | Tool::LeftClick
            | Tool::RightClick
            | Tool::MiddleClick
            | Tool::DoubleClick
            | Tool::TripleClick
            | Tool::Hover
            | Tool::FileUpload => at,
            Tool::GetPageText
            | Tool::Screenshot
            | Tool::NewTab
            | Tool::ListTabs
            | Tool::JavascriptExec => None,
        };
        let verb = tool.verb();
        self.line = detail.map_or_else(|| verb.to_owned(), |detail| format!("{verb} {detail}"));
        self.point = match target {
            Some(Target::Point(x, y)) if tool.acts_at_point() => Some((x, y)),
            _ => None,
        };
    }

    /// Takes what the call's finished content says: the tab it acted in
    /// and the element it acted on, replacing what it said before, as
    /// content replaces a call's whole content.
    pub(crate) fn finished(&mut self, tab: Option<String>, element: Option<BrowserElement>) {
        self.tab = tab;
        self.element = element;
    }

    /// The call in one line, such as `Click ref_12` or `Navigate
    /// https://example.com`.
    pub fn line(&self) -> &str {
        &self.line
    }

    /// The tab it acted in, once it finished well: failed calls, `list_tabs`,
    /// `close_tab` and replays of saved calls have none.
    pub fn tab(&self) -> Option<&str> {
        self.tab.as_deref()
    }

    /// Where on the page of `browser` it acted, if rho says: a click or
    /// hover by coordinate from as soon as its input comes, on the tab it
    /// acted in or named, else the browser's current one; one by ref once
    /// it finished.
    pub(crate) fn mark<'a>(&'a self, browser: &'a SessionBrowser) -> Option<BrowserMark<'a>> {
        if let Some(element) = &self.element {
            return Some(BrowserMark {
                tab: &element.tab,
                at: MarkAt::Element(element),
            });
        }
        let (x, y) = self.point?;
        let tab = self.tab.as_ref().or(self.named_tab.as_ref());
        let tab = tab.or(browser.current.as_ref())?;
        Some(BrowserMark {
            tab,
            at: MarkAt::Point(x, y),
        })
    }
}

/// What a browser call's input targets (its `target`).
enum Target {
    /// An element, by the ref a snapshot gave it.
    Ref(String),
    /// A point in the viewport, in CSS pixels.
    Point(f64, f64),
}

impl Target {
    fn parse(target: &Value) -> Option<Self> {
        match target.get("type")?.as_str()? {
            "ref" => Some(Self::Ref(target.get("ref")?.as_str()?.to_owned())),
            "coordinate" => Some(Self::Point(
                target.get("x")?.as_f64()?,
                target.get("y")?.as_f64()?,
            )),
            _ => None,
        }
    }
}

/// One of rho's browser tools (`Action::name`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Navigate,
    ReadPage,
    Find,
    GetPageText,
    Screenshot,
    Zoom,
    Scroll,
    ScrollTo,
    LeftClick,
    RightClick,
    MiddleClick,
    DoubleClick,
    TripleClick,
    Hover,
    Type,
    Key,
    FormInput,
    Wait,
    NewTab,
    ListTabs,
    SwitchTab,
    CloseTab,
    JavascriptExec,
    FileUpload,
}

impl Tool {
    /// The tool called `name`; `None` for one rho-ui doesn't know.
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "navigate" => Self::Navigate,
            "read_page" => Self::ReadPage,
            "find" => Self::Find,
            "get_page_text" => Self::GetPageText,
            "screenshot" => Self::Screenshot,
            "zoom" => Self::Zoom,
            "scroll" => Self::Scroll,
            "scroll_to" => Self::ScrollTo,
            "left_click" => Self::LeftClick,
            "right_click" => Self::RightClick,
            "middle_click" => Self::MiddleClick,
            "double_click" => Self::DoubleClick,
            "triple_click" => Self::TripleClick,
            "hover" => Self::Hover,
            "type" => Self::Type,
            "key" => Self::Key,
            "form_input" => Self::FormInput,
            "wait" => Self::Wait,
            "new_tab" => Self::NewTab,
            "list_tabs" => Self::ListTabs,
            "switch_tab" => Self::SwitchTab,
            "close_tab" => Self::CloseTab,
            "javascript_exec" => Self::JavascriptExec,
            "file_upload" => Self::FileUpload,
            _ => return None,
        })
    }

    /// The word its line starts with.
    const fn verb(self) -> &'static str {
        match self {
            Self::Navigate => "Navigate",
            Self::ReadPage => "Read page",
            Self::Find => "Find",
            Self::GetPageText => "Page text",
            Self::Screenshot => "Screenshot",
            Self::Zoom => "Zoom",
            Self::Scroll => "Scroll",
            Self::ScrollTo => "Scroll to",
            Self::LeftClick => "Click",
            Self::RightClick => "Right-click",
            Self::MiddleClick => "Middle-click",
            Self::DoubleClick => "Double-click",
            Self::TripleClick => "Triple-click",
            Self::Hover => "Hover",
            Self::Type => "Type",
            Self::Key => "Key",
            Self::FormInput => "Fill",
            Self::Wait => "Wait",
            Self::NewTab => "New tab",
            Self::ListTabs => "List tabs",
            Self::SwitchTab => "Switch tab",
            Self::CloseTab => "Close tab",
            Self::JavascriptExec => "Run JavaScript",
            Self::FileUpload => "Upload",
        }
    }

    /// Whether it acts on the point its target names: clicks and hovers
    /// do, a scroll's point only says where the wheel turns.
    const fn acts_at_point(self) -> bool {
        matches!(
            self,
            Self::LeftClick
                | Self::RightClick
                | Self::MiddleClick
                | Self::DoubleClick
                | Self::TripleClick
                | Self::Hover
        )
    }
}

#[cfg(test)]
mod tests {
    use rho_protocol::{BrowserDriver, BrowserState, SessionBrowser};
    use serde_json::json;

    use super::{BrowserMark, BrowserStep, MarkAt};

    /// Each input shape reads as rho's schema writes it: a ref, a
    /// coordinate, which a click marks and a scroll doesn't, and a value.
    #[test]
    fn a_calls_input_says_what_it_acted_on() {
        let browser = SessionBrowser::new(
            BrowserState::Running,
            Vec::new(),
            Some("tab-1".to_owned()),
            BrowserDriver::Agent,
        );
        let read = |name: &str, input| {
            let mut step = BrowserStep::new(name);
            step.read_input(&input);
            step
        };
        let by_ref = read(
            "left_click",
            json!({"target": {"type": "ref", "ref": "ref_12"}}),
        );
        assert_eq!(by_ref.line(), "Click ref_12");
        assert_eq!(
            by_ref.mark(&browser),
            None,
            "a ref's box comes once it finished"
        );
        let by_point = read(
            "left_click",
            json!({"target": {"type": "coordinate", "x": 320, "y": 145}, "tab_id": "tab-2"}),
        );
        assert_eq!(by_point.line(), "Click (320, 145)");
        assert_eq!(
            by_point.mark(&browser),
            Some(BrowserMark {
                tab: "tab-2",
                at: MarkAt::Point(320., 145.)
            })
        );
        let scroll = read(
            "scroll",
            json!({"target": {"type": "coordinate", "x": 1, "y": 2}, "scroll_direction": "down"}),
        );
        assert_eq!(
            (scroll.line(), scroll.mark(&browser)),
            ("Scroll down", None)
        );
        let fill = read(
            "form_input",
            json!({"target": {"type": "ref", "ref": "ref_3"}, "value": "servo"}),
        );
        assert_eq!(fill.line(), "Fill ref_3 = \"servo\"");
        let typed = read("type", json!({"text": "servo issues\n"}));
        assert_eq!(typed.line(), r#"Type "servo issues\n""#, "on one line");
        let newer = read("drag", json!({"target": {"type": "ref", "ref": "ref_3"}}));
        assert_eq!(
            (newer.line(), newer.mark(&browser)),
            ("drag", None),
            "a tool rho-ui doesn't know reads as its name"
        );
    }
}
