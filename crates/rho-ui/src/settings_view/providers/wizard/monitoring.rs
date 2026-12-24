//! Local-only, after inference. Never reuse a validation on retry.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Association {
    Off,
    ThisProfile,
    Other,
}

pub(crate) type Inspection = (String, Association);

pub(crate) enum Availability {
    Available(Inspection),
    Inapplicable,
    UpdateRequired,
    Unavailable,
}
pub(crate) struct Coverage {
    pub eligible: usize,
    pub skipped: usize,
}

pub(crate) enum Diagnosis {
    Address,
    Trust,
    Network,
    Refused,
    Plugin,
    Redirect,
    Throttled,
    Timeout(u64),
    Budget {
        name: String,
        limit: usize,
        observed: usize,
    },
    Inventory,
    Lost,
}

impl Diagnosis {
    fn guidance(&self) -> String {
        match self {
            Self::Address => "Use the dashboard or v8 management URL. HTTP requires a literal loopback address.",
            Self::Trust => "Certificate not trusted. Check the hostname, validity, full certificate chain and issuing CA trust on the machine Rho runs on.",
            Self::Network => "Can’t reach the proxy. Check the address, port, service and network from the machine Rho runs on.",
            Self::Refused => "Access denied. Check the management key and server access rules.",
            Self::Plugin => "Check the v8 management URL and that an eligible account advertises a quota plugin.",
            Self::Redirect => "Use the final management URL. Redirects aren’t followed.",
            Self::Throttled => "Too many requests. Try again later.",
            Self::Timeout(seconds) => return format!("Test timed out after {}. Check the service and network.", crate::words::counted(*seconds, "second")),
            Self::Budget { name, limit, observed } => return format!("{name}: received {observed} bytes, limit {limit} bytes. Check the server’s inventory."),
            Self::Lost=>"No reply. Check the connection before trying again.",
            Self::Inventory => "Couldn’t verify coverage. Check the service and credential inventory.",
        }.into()
    }
}

struct Discard(Option<Rc<Session>>);
impl Drop for Discard {
    fn drop(&mut self) {
        if let Some(send) = self.0.take() {
            send.discard();
        }
    }
}

impl Visit {
    pub(super) async fn monitor(
        &self,
        base: String,
        summary: String,
        cx: &mut AsyncWindowContext,
    ) -> Option<()> {
        let mut initial = self.inspect(&base, &summary, cx).await?;
        self.ask(cx, Prompt::Offer(summary, initial.1)).await?;
        let mut url = String::new();
        loop {
            let ChoiceMade::Text(input) = self.ask(cx, Prompt::Url(url)).await? else {
                return None;
            };
            url = input;
            let discard = Discard(Some(Rc::clone(&self.send)));
            let result = self
                .request(cx, "Checking destination…", Err(Diagnosis::Lost), |tx| {
                    Intent::Destination(url.clone(), tx)
                })
                .await?;
            let (current, destination) = match result {
                Ok(preview) => preview,
                Err(problem) => {
                    self.ask(cx, Prompt::Problem(problem.guidance())).await?;
                    continue;
                }
            };
            if current.0 != base {
                self.profile_changed("Monitoring not changed.", cx).await;
                return None;
            }
            if initial.1 != current.1 {
                self.message(
                    cx,
                    "Monitoring changed. Check the current setup before replacing it.",
                )
                .await;
                return None;
            }
            let ChoiceMade::Text(key) = self
                .ask(
                    cx,
                    Prompt::Management {
                        destination: destination.clone(),
                        base: base.clone(),
                        association: initial.1,
                    },
                )
                .await?
            else {
                continue;
            };
            let tested = self
                .request(
                    cx,
                    "Checking the credential inventory…",
                    Err(Diagnosis::Lost),
                    |tx| Intent::Test(key, tx),
                )
                .await?;
            let coverage = match tested {
                Ok(coverage) => coverage,
                Err(problem) => {
                    self.ask(cx, Prompt::Problem(problem.guidance())).await?;
                    continue;
                }
            };
            if matches!(
                self.ask(cx, Prompt::Ready(destination, coverage, initial.1))
                    .await?,
                ChoiceMade::Back
            ) {
                continue;
            }
            initial = self.enable(&base, discard, cx).await?;
        }
    }

    /// Only a user-requested retry continues the loop, with a fresh inspection.
    async fn enable(
        &self,
        base: &str,
        mut discard: Discard,
        cx: &mut AsyncWindowContext,
    ) -> Option<Inspection> {
        let enabled = self
            .request(
                cx,
                "Enabling monitoring…",
                Err("The reply was lost."),
                Intent::Enable,
            )
            .await?;
        discard.0 = None;
        self.refresh_snapshot(cx);
        match enabled {
            Ok(cleanup) => {
                self.update(cx, |w, _, _| w.saved = None)?;
                if cleanup {
                    self.message(
                        cx,
                        "Monitoring enabled. Check the credential store for incomplete cleanup.",
                    )
                    .await;
                }
                None
            }
            Err(problem) => {
                let uncertain = format!(
                    "Enable not confirmed. {problem} The active key and address are unknown."
                );
                let initial = self.inspect(base, &uncertain, cx).await?;
                let status = match initial.1 {
                        Association::ThisProfile => "Monitoring is associated with this profile. The active key and address can’t be confirmed.",
                        Association::Other => "A different monitor is active.",
                        Association::Off => "Monitoring is off.",
                    };
                self.ask(cx, Prompt::Recovery(format!("{problem} {status}")))
                    .await?;
                Some(initial)
            }
        }
    }
    async fn profile_changed(&self, context: &str, cx: &mut AsyncWindowContext) {
        self.update(cx, |w, _, _| {
            w.saved = None;
            w.stale = true;
        });
        self.message(
            cx,
            &format!("{context} Provider changed. Reopen Providers before setting up quotas."),
        )
        .await;
    }

    async fn inspect(
        &self,
        base: &str,
        context: &str,
        cx: &mut AsyncWindowContext,
    ) -> Option<Inspection> {
        let inspected = self
            .request(
                cx,
                "Checking current monitoring…",
                Availability::Unavailable,
                Intent::Inspect,
            )
            .await?;
        let reason = match inspected {
            Availability::Available(current) if current.0 == base => return Some(current),
            Availability::Available(_) => {
                self.profile_changed(context, cx).await;
                return None;
            }
            Availability::Inapplicable => "Monitoring requires a current local inference profile.",
            Availability::UpdateRequired => "Update Rho there to set up quotas.",
            Availability::Unavailable => {
                "Can’t check monitoring. Check the connection and try again."
            }
        };
        self.update(cx, |w, _, _| {
            if !matches!(inspected, Availability::Unavailable) {
                w.saved = None;
            }
            if matches!(inspected, Availability::Inapplicable) {
                w.stale = true;
            }
        })?;
        let text = format!("{context} · {reason}");
        let prompt = match inspected {
            Availability::UpdateRequired => Prompt::OlderRho(text),
            _ => Prompt::Message(text),
        };
        self.ask(cx, prompt).await;
        None
    }

    fn refresh_snapshot(&self, cx: &mut AsyncWindowContext) {
        let _ = self.view.update_in(cx, |this, _, cx| {
            if self.current(this, cx).is_some() {
                this.providers.quota = None;
                this.sync_quota(&self.machine, cx);
            }
        });
    }
}
