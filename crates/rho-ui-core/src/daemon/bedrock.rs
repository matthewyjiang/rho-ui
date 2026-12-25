//! What rho's provider `aws-bedrock` needs before a sign-in to it: the AWS
//! region its requests go to and, for an AWS login, the AWS CLI profile
//! that signs them. Both are in its entry of the `providers` table, which
//! also turns the provider on.

use rho_protocol::{AuthKind, AuthSummary};
use serde_json::Value;

use super::{config_files::ProviderChange, Daemon, DaemonError};

/// The rho provider that runs models over AWS Bedrock.
pub const BEDROCK: &str = "aws-bedrock";

/// Whether `profile` is Bedrock's AWS login. rho counts it as signed in
/// once Bedrock is set up, also when the AWS CLI's session expired, which
/// only a turn that fails tells.
pub fn is_aws_login(profile: &AuthSummary) -> bool {
    profile.provider == BEDROCK && profile.kind == AuthKind::Login
}

/// Bedrock's region and profile, as its entry names them. Either can be
/// blank, which leaves it to the AWS CLI and its environment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BedrockEntry {
    /// The AWS region, such as `us-east-1`.
    pub region: String,
    /// The AWS CLI profile.
    pub profile: String,
}

/// What a sign-in to Bedrock sets first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BedrockSetup {
    /// The AWS region.
    pub region: String,
    /// The AWS CLI profile an AWS login signs with, blank for the CLI's
    /// default; `None` for an API key, which needs none and leaves it.
    pub profile: Option<String>,
}

impl Daemon {
    /// Bedrock's region and profile, blank while it isn't set up.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't read `config.toml` or is too old for its
    /// tables, or the connection is gone.
    pub async fn bedrock(&self) -> Result<BedrockEntry, DaemonError> {
        let (_, entry) = self.provider_entry(BEDROCK).await?;
        let field = |name| {
            let value = entry.as_ref()?.get(name).and_then(Value::as_str)?;
            Some(value.to_owned())
        };
        Ok(BedrockEntry {
            region: field("region").unwrap_or_default(),
            profile: field("profile").unwrap_or_default(),
        })
    }

    /// The change that makes Bedrock's entry as `setup` says, keeping its
    /// other fields; `None` if it is so already.
    ///
    /// # Errors
    ///
    /// As [`Self::bedrock`].
    pub async fn plan_bedrock(
        &self,
        setup: &BedrockSetup,
    ) -> Result<Option<ProviderChange>, DaemonError> {
        self.plan_provider_change(BEDROCK, |entry| {
            entry.insert("region".to_owned(), setup.region.as_str().into());
            match setup.profile.as_deref() {
                // rho refuses a blank one.
                Some("") => {
                    entry.remove("profile");
                }
                Some(profile) => {
                    entry.insert("profile".to_owned(), profile.into());
                }
                None => {}
            }
        })
        .await
    }
}
