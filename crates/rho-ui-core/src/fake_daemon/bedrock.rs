//! The fake daemon's AWS Bedrock ([`FakeDaemon::offer_bedrock`]), which it
//! lacks until then, as an older rho does. As with rho, [`AWS_LOGIN`]
//! counts as signed in while `config.toml` has Bedrock's entry, even with
//! the AWS CLI's session expired ([`FakeDaemon::expire_aws`]): then its
//! login prompts, else it succeeds at once, and a turn on a Bedrock model
//! ([`FakeDaemon::run_on_bedrock`]) fails. [`AWS_KEY`] saves no key before
//! the region is set. Signing out of either takes the entry away. In
//! [`NOWHERE`], a region that doesn't exist, no model list comes.

use rho_protocol::{
    login_relay, AgentRuntime, AuthKind, AuthLoginResponse, AuthStatus, AuthSummary, ConfigTable,
    ErrorCode, JobState, LoginFlow, LoginId, LoginOutcome, LoginStream, ModelListKind,
    ModelListRefresh, ModelRef, ModelRefreshOutcome, RpcError, SessionId, TurnError, TurnErrorKind,
    TurnOutcome,
};
use serde_json::Value;

use super::{FakeDaemon, State, REFUSED_KEY};
use crate::{SessionId as UiSessionId, BEDROCK};

/// Bedrock's auth profile that signs in with the AWS CLI.
pub const AWS_LOGIN: &str = "aws-login";

/// Bedrock's auth profile that takes an API key.
pub const AWS_KEY: &str = "aws-bedrock-api-key";

/// A region of the right form that AWS doesn't have.
pub const NOWHERE: &str = "xx-nowhere-9";

/// Why a turn fails while the AWS CLI's session is expired.
pub const AWS_EXPIRED: &str = "AWS credentials have expired; run /login aws-bedrock";

/// The profiles, as `rho/auth/list` lists them: ID, label, kind.
const PROFILES: [(&str, &str, AuthKind); 2] = [
    (AWS_KEY, "Bedrock API key", AuthKind::ApiKey),
    (AWS_LOGIN, "AWS login", AuthKind::Login),
];

/// The machine's Bedrock.
#[derive(Debug, Default)]
pub(super) struct FakeBedrock {
    offered: bool,
    expired: bool,
    /// The entry its login under way saves.
    staged: Option<Value>,
}

/// Why rho refuses `entry` as Bedrock's, if it does.
pub(super) fn refuses(entry: &Value) -> Option<RpcError> {
    let text = |name| entry.get(name).map(|value| value.as_str().unwrap_or(""));
    let why = if text("region").is_some_and(|region| region.split('-').count() < 3) {
        "region must be an AWS region such as us-east-1"
    } else if text("profile").is_some_and(|profile| profile.trim().is_empty()) {
        "profile must be the name of an AWS CLI profile"
    } else {
        return None;
    };
    let why = format!("`providers`: providers.{BEDROCK}.{why}");
    Some(RpcError::new(ErrorCode::InvalidParams, why))
}

impl State {
    pub(super) fn bedrock_entry(&mut self) -> Option<Value> {
        self.config_files.entry(ConfigTable::Providers, BEDROCK)
    }

    fn bedrock_region(&mut self) -> Option<String> {
        Some(self.bedrock_entry()?.get("region")?.as_str()?.to_owned())
    }

    pub(super) fn offers_bedrock(&self) -> bool {
        self.bedrock.offered
    }

    /// Starts [`AWS_LOGIN`]'s login with Bedrock's entry as `entry`, which is
    /// saved once it signs in.
    pub(super) fn set_up_aws_login(
        &mut self,
        entry: Value,
        flow: Option<LoginFlow>,
    ) -> Result<(AuthLoginResponse, LoginStream), RpcError> {
        if self.bedrock.expired {
            let started = self.auth.start_login(AWS_LOGIN, flow)?;
            self.bedrock.staged = Some(entry);
            return Ok(started);
        }
        self.config_files
            .edit_table(ConfigTable::Providers, BEDROCK, Some(entry));
        self.log_in_to_bedrock(flow)
    }

    /// Bedrock's profiles, if it is offered.
    pub(super) fn bedrock_profiles(&mut self) -> Vec<AuthSummary> {
        if !self.bedrock.offered {
            return Vec::new();
        }
        let set_up = self.bedrock_entry().is_some();
        PROFILES
            .iter()
            .map(|&(auth, label, kind)| AuthSummary {
                auth: auth.to_owned(),
                provider: BEDROCK.to_owned(),
                label: label.to_owned(),
                kind,
                status: match kind {
                    AuthKind::Login if set_up => AuthStatus::SignedIn,
                    AuthKind::ApiKey if self.auth.is_signed_in(auth) => AuthStatus::SignedIn,
                    _ => AuthStatus::SignedOut,
                },
            })
            .collect()
    }

    /// Saves `key` for [`AWS_KEY`], once the region is set, unless it is
    /// [`REFUSED_KEY`].
    pub(super) fn save_bedrock_key(&mut self, key: &str) -> Result<(), RpcError> {
        if self.bedrock_region().is_none() {
            return Err(RpcError::new(
                ErrorCode::InvalidParams,
                "Bedrock needs an AWS region with the key: set AWS_REGION, or region in \
                 [providers.aws-bedrock] of config.toml, then save the key again",
            ));
        }
        if key == REFUSED_KEY {
            return Err(RpcError::new(
                ErrorCode::KeyRefused,
                "the provider refused the key",
            ));
        }
        self.auth.set_key(AWS_KEY, Some(key.to_owned()));
        Ok(())
    }

    /// Signs out of Bedrock, which `auth` is a profile of.
    pub(super) fn log_out_of_bedrock(&mut self) {
        self.auth.set_key(AWS_KEY, None);
        self.config_files
            .edit_table(ConfigTable::Providers, BEDROCK, None);
    }

    /// Starts [`AWS_LOGIN`]'s login.
    pub(super) fn log_in_to_bedrock(
        &mut self,
        flow: Option<LoginFlow>,
    ) -> Result<(AuthLoginResponse, LoginStream), RpcError> {
        let region = self.bedrock_region();
        if self.bedrock.expired {
            self.bedrock.staged = None;
            return self.auth.start_login(AWS_LOGIN, flow);
        }
        let outcome = if region.as_deref() == Some(NOWHERE) {
            ModelRefreshOutcome::Failed {
                message: "could not reach the provider".to_owned(),
            }
        } else {
            ModelRefreshOutcome::Refreshed { models: 2 }
        };
        let (relay, stream) = login_relay();
        let refreshed = ModelListRefresh {
            provider: BEDROCK.to_owned(),
            list: ModelListKind::Chat,
            outcome,
        };
        relay.finish(LoginOutcome::Succeeded {
            refreshed: vec![refreshed],
        });
        let login = LoginId::new("aws-session-valid");
        Ok((AuthLoginResponse { login }, stream))
    }

    /// The AWS CLI signed in.
    pub(super) fn aws_signed_in(&mut self) {
        self.bedrock.expired = false;
        if let Some(entry) = self.bedrock.staged.take() {
            self.config_files
                .edit_table(ConfigTable::Providers, BEDROCK, Some(entry));
        }
    }

    /// What a turn of `session`, on `engine`, fails with while what it runs
    /// on is signed out: an agent, or Bedrock with the AWS CLI's session
    /// expired.
    pub(super) fn fails_signed_out(
        &mut self,
        session: &SessionId,
        engine: AgentRuntime,
    ) -> Option<TurnOutcome> {
        if let Some(failed) = self.agent_logins.fails_turn(engine) {
            return Some(failed);
        }
        let provider = &self.session(session).ok()?.settings.model.provider;
        let on_bedrock = provider == BEDROCK;
        (on_bedrock && self.bedrock.expired).then(expired)
    }
}

fn expired() -> TurnOutcome {
    TurnOutcome::Failed {
        error: TurnError {
            kind: TurnErrorKind::Authentication,
            message: AWS_EXPIRED.to_owned(),
        },
    }
}

impl FakeDaemon {
    /// Offers Bedrock to clients that read the providers from now on.
    pub fn offer_bedrock(&self) {
        self.service.lock().bedrock.offered = true;
    }

    /// The AWS CLI's session expires, as they do every few hours, until its
    /// next login.
    pub fn expire_aws(&self) {
        self.service.lock().bedrock.expired = true;
    }

    /// Has session `id` run on a model of Bedrock's.
    ///
    /// # Panics
    ///
    /// If the daemon has no such session.
    pub fn run_on_bedrock(&self, id: &UiSessionId) {
        self.service.lock().session_mut(id).settings.model = ModelRef {
            provider: BEDROCK.to_owned(),
            model: "claude".to_owned(),
        };
    }

    /// The AWS CLI's session expires in the middle of session `id`'s turn,
    /// which fails.
    ///
    /// # Panics
    ///
    /// If the daemon has no such session.
    pub fn expire_aws_in_turn(&self, id: &UiSessionId) {
        self.expire_aws();
        let mut state = self.service.lock();
        (state.session_mut(id)).end_turn(expired(), JobState::Failed);
    }

    /// Bedrock's entry in `config.toml`.
    pub fn bedrock_entry(&self) -> Option<Value> {
        self.service.lock().bedrock_entry()
    }
}
