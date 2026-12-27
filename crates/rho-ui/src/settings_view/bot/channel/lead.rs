//! The session the bot may hand a channel's work to, its designated lead.
//! It is one choice, apart from the folders the bot may read, though those
//! can be leads' too.

use super::*;

use gpui_kit::relative;

use crate::{design::problem_line, machines::SessionKey, workspaces::tilde};
use rho_ui_core::{Kind, Runtime};

/// The most of its row that the lead takes, which leaves the label whole.
const LEAD_SHARE: f32 = 0.6;

impl ChannelRow {
    /// The lead, or that there is none, in the button that changes it.
    /// `None` for a Rho from before designated leads: 3.36 brought them
    /// together with the work approval setting, which the channel itself
    /// reports.
    pub(super) fn lead(&self, cx: &App) -> Option<Div> {
        const LABEL: &str = "Lead";
        self.key.id.as_ref()?;
        self.channel.work_approval.as_ref()?;
        let bots = self.bots.read(cx);
        let asked = bots.asked_lead(&self.key, &self.channel.id);
        let read = bots.lead(&self.key, &self.channel.id);
        let waits = asked.is_some() || read.is_none();
        let lead = match (asked, read) {
            (Some(asked), _) => Ok(asked.as_ref()),
            (None, Some(Ok(lead))) => Ok(lead.as_ref()),
            (None, Some(Err(why))) => Err(("Choose a lead", Some(format!("Couldn't read: {why}")))),
            (None, None) => Err(("Loading…", None)),
        };
        let (shown, trouble) = match lead {
            Ok(None) => ("None".into(), None),
            Ok(Some(lead)) => {
                let key = SessionKey::new(self.key.machine.clone(), lead.clone());
                let row = self.sidebar.read(cx).list().row(&key);
                let title = row.map(|row| SharedString::from(row.display_title().to_string()));
                // Rho keeps a lead that was deleted since.
                let gone = title.is_none().then(|| "Not in your sessions".to_owned());
                (title.unwrap_or_else(|| lead.to_string().into()), gone)
            }
            Err((shown, trouble)) => (shown.into(), trouble),
        };
        let row = self.clone();
        let button = Button::new(self.id("lead"))
            .outline()
            .with_size(TOOL)
            .min_w(LEVEL_WIDTH)
            .max_w(relative(LEAD_SHARE))
            .justify_between()
            .accessibility_label(format!("{LABEL} in {}: {shown}", self.name))
            .child(whole_on_hover(div().id(self.id("lead-name")), shown))
            .dropdown_caret(true)
            .disabled(waits)
            .on_click(move |_, window, cx| row.choose_lead(window, cx));
        let trouble =
            trouble.map(|trouble| problem_line(self.id("lead-trouble"), trouble.into(), cx));
        Some(setting(LABEL, button, None, cx).children(trouble))
    }

    fn choose_lead(&self, window: &mut Window, cx: &mut App) {
        let read = self.bots.read(cx).lead(&self.key, &self.channel.id);
        // Last, so that Enter alone doesn't take the lead away.
        // It may have one also where that couldn't be read.
        let has_one = !matches!(read, Some(Ok(None)));
        let none = has_one.then(|| Choice {
            icon: Lucide::Ban,
            label: "None".into(),
            detail: None,
            tag: None,
            machine: None,
            id: "none".to_owned(),
            channel: self.channel.id.clone(),
            change: BotChannelChange::Lead(None),
        });
        let choices: Vec<_> = self.leads(cx).into_iter().chain(none).collect();
        pick::open(
            &self.bots,
            &self.key,
            pick::Words {
                placeholder: "Search leads",
                nothing: "No leads to choose on the bot's machine",
                note: has_one.then_some("A change cancels requests waiting for the lead."),
            },
            window,
            cx,
            async move |_, _| Ok(choices),
        );
    }

    /// The leads to pick from. Rho hands work only to those of the bot's own
    /// machine that run on Rho itself.
    fn leads(&self, cx: &App) -> Vec<Choice> {
        let machine = &self.key.machine;
        let home = self.workspaces.read(cx).home(machine);
        let now = self.bots.read(cx).lead(&self.key, &self.channel.id);
        let now = now.and_then(|read| read.as_ref().ok()?.as_ref());
        let rows = self.sidebar.read(cx).rows().filter(|row| {
            row.kind == Kind::Lead
                && row.id.machine == *machine
                && row.runtime.and_then(Runtime::external).is_none()
                && Some(&row.id.id) != now
        });
        rows.map(|row| Choice {
            icon: Lucide::Network,
            label: row.display_title().to_string().into(),
            detail: Some(tilde(&row.cwd, home.as_deref()).into()),
            tag: None,
            machine: None,
            id: row.id.id.to_string(),
            channel: self.channel.id.clone(),
            change: BotChannelChange::Lead(Some(row.id.id.clone())),
        })
        .collect()
    }
}
