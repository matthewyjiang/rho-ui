//! What is particular to signing a machine in to AWS Bedrock: rho can't
//! tell that the AWS CLI's session expired.

use rho_ui_core::{ModelListRefresh, ModelRefreshOutcome, BEDROCK};

use super::{Auths, MachineAuths, Note, Profiles, Providers};
use crate::machines::MachineId;

/// How often a machine's AWS login was made from here. A turn that failed for
/// want of it needs it made while this is what it was then: rho can't tell
/// that the AWS CLI's session expired.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AwsSignIns(pub(super) usize);

/// What to say of a login to Bedrock whose model list didn't come, as with
/// a region that isn't one.
pub(super) fn unlisted(refreshed: &[ModelListRefresh]) -> Option<Note> {
    refreshed.iter().find_map(|list| match &list.outcome {
        ModelRefreshOutcome::Failed { message } if list.provider == BEDROCK => {
            Some(Note::Unchecked(
                format!("Signed in, but Rho couldn't list its models: {message}").into(),
            ))
        }
        _ => None,
    })
}

impl MachineAuths {
    /// Whether `auth` is one of Bedrock's profiles, by either list: the
    /// other may not be read.
    pub(super) fn is_bedrock(&self, auth: &str) -> bool {
        let listed = matches!(&self.profiles, Profiles::Ready(profiles) if profiles
            .iter()
            .any(|profile| profile.auth == auth && profile.provider == BEDROCK));
        listed
            || matches!(&self.providers, Providers::Ready(providers) if providers
            .iter()
            .flat_map(|provider| &provider.setup.methods)
            .any(|method| {
                method.auth.as_deref() == Some(auth)
                    && method.provider.as_deref() == Some(BEDROCK)
            }))
    }
}

impl Auths {
    /// How often `machine`'s AWS login was made from here.
    pub(crate) fn aws_sign_ins(&self, machine: &MachineId) -> AwsSignIns {
        self.aws_sign_ins.get(machine).copied().unwrap_or_default()
    }
}
