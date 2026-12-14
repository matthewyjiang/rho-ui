//! Local-only, after inference. Never reuse a validation on retry.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Association {
    Off,
    ThisProfile,
    Other,
}

pub(crate) type Inspection = (String, Association);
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
}

impl Diagnosis {
    fn guidance(&self) -> String {
        match self {
            Self::Address => "Use the dashboard or v8 management URL. HTTP requires a literal loopback address.",
            Self::Trust => "Certificate not trusted. Check the hostname, validity, full certificate chain and issuing CA trust on this machine.",
            Self::Network => "Can’t reach the proxy. Check the address, port, service and network from this machine.",
            Self::Refused => "Access denied. Check the management key and server access rules.",
            Self::Plugin => "Check the v8 management URL and that an eligible account advertises a quota plugin.",
            Self::Redirect => "Use the final management URL. Redirects aren’t followed.",
            Self::Throttled => "Too many requests. Try again later.",
            Self::Timeout(seconds) => return format!("Test timed out after {seconds} seconds. Check the service and network."),
            Self::Budget { name, limit, observed } => return format!("{name}: received {observed} bytes, limit {limit} bytes. Check the server’s inventory."),
            Self::Inventory => "Couldn’t verify coverage. Check the service and credential inventory.",
        }.into()
    }
}

struct Discard(Option<Dispatch>);
impl Drop for Discard {
    fn drop(&mut self) {
        if let Some(send) = self.0.take() {
            send(Intent::Discard);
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
        let Some(initial) = self
            .request(cx, "Checking quota setup…", Intent::Inspect)
            .await?
        else {
            self.message(cx, &summary).await;
            return None;
        };
        if initial.0 != base {
            self.message(
                cx,
                "Provider changed. Reopen Providers before setting up quotas.",
            )
            .await;
            return None;
        }
        self.ask(cx, Prompt::Offer(summary, initial.1)).await?;
        let mut url = String::new();
        loop {
            let ChoiceMade::Text(input) = self.ask(cx, Prompt::Url(url)).await? else {
                return None;
            };
            url = input;
            let discard = Discard(Some(Rc::clone(&self.send)));
            let result = self
                .request(cx, "Checking destination…", |tx| {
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
            if initial != current {
                self.message(
                    cx,
                    "Provider or monitoring changed. Reopen Providers and check the current setup.",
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
                .request(cx, "Checking the credential inventory…", |tx| {
                    Intent::Test(key, tx)
                })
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
            return self.enable(discard, cx).await;
        }
    }

    async fn enable(&self, mut discard: Discard, cx: &mut AsyncWindowContext) -> Option<()> {
        let enabled = self
            .request(cx, "Enabling monitoring…", Intent::Enable)
            .await?;
        discard.0 = None;
        match enabled {
            Ok(cleanup) => {
                let _ = self.view.update_in(cx, |this, _, cx| {
                    if self.current(this, cx).is_some() {
                        this.providers.quota = None;
                        this.sync_quota(&self.machine, cx);
                    }
                });
                if cleanup {
                    self.message(
                        cx,
                        "Monitoring enabled. Check the credential store for incomplete cleanup.",
                    )
                    .await;
                }
            }
            Err(problem) => {
                let state = self
                    .request(cx, "Checking current monitoring…", Intent::Inspect)
                    .await?;
                let status=match state {
                    Some((_,Association::ThisProfile)) => "Monitoring is associated with this profile. The active key and address can’t be confirmed.",
                    Some((_,Association::Other)) => "A different monitor is active.",
                    Some((_,Association::Off)) => "Monitoring is off.",
                    None => "Check the current monitor before trying again.",
                };
                self.message(cx, &format!("{problem} {status}")).await;
            }
        }
        Some(())
    }
}
