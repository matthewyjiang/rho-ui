//! rho's provider `aws-bedrock`, whose AWS login rho can't check.

use rho_protocol::{AuthKind, AuthSummary};

/// The rho provider that runs models over AWS Bedrock.
pub const BEDROCK: &str = "aws-bedrock";

/// Whether `profile` is Bedrock's AWS login. rho counts it as signed in
/// once Bedrock is set up, also when the AWS CLI's session expired, which
/// only a turn that fails tells.
pub fn is_aws_login(profile: &AuthSummary) -> bool {
    profile.provider == BEDROCK && profile.kind == AuthKind::Login
}
