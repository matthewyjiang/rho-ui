//! The session the bot may hand a channel's work to, its designated lead.
//! It is one choice, apart from the folders the bot may read, though those
//! can be leads' too.

use super::*;

use crate::{machines::SessionKey, workspaces::tilde};
use rho_ui_core::{Kind, Runtime, SessionId};

impl ChannelRow {
    /// The lead, or that there is none, with what changes it. `None` for a
    /// Rho from before designated leads: 3.36 brought them together with
    /// the work approval setting, which the channel itself reports.
    pub(super) fn lead(&self, options: &RenderOptions, cx: &App) -> Option<Div> {
        self.key.id.as_ref()?;
        self.channel.work_approval.as_ref()?;
        let bots = self.bots.read(cx);
        let asked = bots.asked_lead(&self.key, &self.channel.id);
        let read = bots.lead(&self.key, &self.channel.id);
        let lead = match (asked, read) {
            (Some(asked), _) => Ok(asked.as_ref()),
            (None, Some(Ok(lead))) => Ok(lead.as_ref()),
            (None, Some(Err(why))) => Err(format!("Couldn't read: {why}").into()),
            (None, None) => Err(SharedString::from("Loading…")),
        };
        let (said, row, help) = match lead {
            Ok(Some(lead)) => {
                let (name, line) = self.lead_line(lead, options, cx);
                let help = "Changing or removing the lead cancels requests waiting for it.";
                (name, line, Some(help))
            }
            Ok(None) => {
                let help = "The bot can hand work to one lead. \
                            Sharing a lead's notes below doesn't choose it.";
                let said = SharedString::from("No designated lead");
                (said.clone(), self.no_lead(said, cx), Some(help))
            }
            Err(said) => (said.clone(), self.no_lead(said, cx), None),
        };
        let row = div()
            .id(self.id("lead"))
            .test_support()
            .aria_label(said)
            .w_full()
            .child(row);
        let content = v_flex()
            .gap(space::PART)
            .child(row)
            .children(help.map(|help| hint(help, cx)));
        Some(part("Lead", content, options, cx))
    }

    /// Whether the lead is still being read or changed.
    fn lead_waits(&self, cx: &App) -> bool {
        let bots = self.bots.read(cx);
        let asked = bots.asked_lead(&self.key, &self.channel.id);
        asked.is_some() || bots.lead(&self.key, &self.channel.id).is_none()
    }

    /// What it says without a lead to show, and the button to choose one.
    fn no_lead(&self, said: SharedString, cx: &App) -> AnyElement {
        h_flex()
            .min_h(LIST_ROW)
            .gap(space::GROUP)
            .child(div().min_w_0().child(said))
            .child(self.choose_lead("Choose…", cx))
            .into_any_element()
    }

    /// `lead`'s name, and its row.
    fn lead_line(
        &self,
        lead: &SessionId,
        options: &RenderOptions,
        cx: &App,
    ) -> (SharedString, AnyElement) {
        let key = SessionKey::new(self.key.machine.clone(), lead.clone());
        let title = self.sidebar.read(cx).list().row(&key);
        let title = title.map(|row| row.display_title().to_string());
        // Rho keeps a lead that was deleted since.
        let unusable = title.is_none().then_some("Not in your sessions");
        let name = title.unwrap_or_else(|| lead.to_string());
        let remove = self.changes(
            BotChannelChange::Lead(None),
            format!("Couldn't remove the lead of {}", self.name),
        );
        let remove = Button::new(self.id("remove-lead"))
            .ghost()
            .with_size(TOOL)
            .icon(Lucide::X)
            .accessibility_label(format!("Remove {name} as the lead of {}", self.name))
            .disabled(self.lead_waits(cx))
            .on_click(move |_, window, cx| remove(window, cx));
        let control = h_flex()
            .flex_shrink_0()
            .gap(space::PART)
            .child(self.choose_lead("Change…", cx))
            .child(remove);
        let line = Line {
            id: self.id("lead-line").to_string(),
            icon: Lucide::Network,
            name: name.clone(),
            told_by: None,
            tag: None,
            machine: None,
            unusable,
        };
        let row = line.render(control, options, cx);
        let row = table([row].into_iter(), cx).into_any_element();
        (name.into(), row)
    }

    fn choose_lead(&self, label: &'static str, cx: &App) -> Button {
        let row = self.clone();
        Button::new(self.id("choose-lead"))
            .outline()
            .with_size(TOOL)
            .label(label)
            .accessibility_label(format!("Choose the lead of {}", self.name))
            .disabled(self.lead_waits(cx))
            .on_click(move |_, window, cx| {
                let choices = row.leads(cx);
                pick::open(
                    &row.bots,
                    &row.key,
                    "Search leads",
                    "No leads to choose on the bot's machine",
                    window,
                    cx,
                    async move |_, _| Ok(choices),
                );
            })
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
