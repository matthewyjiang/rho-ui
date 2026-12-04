//! GitHub's CLI, `gh`, as a machine's daemon finds it
//! ([`rho_ui_core::Host::gh_status`]): where it is, its version, and its
//! accounts.

use std::path::PathBuf;

use gpui_kit::SharedString;
use rho_ui_core::{GhAccount, GhAuth, GhState, GhStatus, GhTokenSource, HostError};

use super::{Account, AuthState, CliProbe, CliStatus, TokenSource};

/// What checking `gh` found, as the daemon says it.
///
/// # Errors
///
/// [`HostError::Unknown`] for an answer this rho-ui doesn't know.
pub(super) fn probe(status: GhStatus) -> Result<CliProbe, HostError> {
    let (path, state) = match status {
        GhStatus::Missing => return Ok(CliProbe::Missing),
        GhStatus::Found { path, state, .. } => (PathBuf::from(path.as_str()), state),
        _ => return Err(HostError::Unknown),
    };
    Ok(match state {
        GhState::Broken { why, .. } => CliProbe::Broken {
            path,
            why: why.into(),
        },
        GhState::Ready {
            version, accounts, ..
        } => CliProbe::Found(CliStatus {
            path,
            version: version.into(),
            accounts: accounts.into_iter().map(Account::from).collect(),
        }),
        _ => CliProbe::Broken {
            path,
            why: HostError::Unknown.to_string().into(),
        },
    })
}

impl From<GhAccount> for Account {
    fn from(account: GhAccount) -> Self {
        let auth = match account.auth {
            GhAuth::SignedIn => AuthState::SignedIn,
            GhAuth::Refused { why, .. } => AuthState::Refused(why.into()),
            GhAuth::Unreachable { why, .. } => AuthState::Unreachable(why.into()),
            _ => AuthState::Unreachable(HostError::Unknown.to_string().into()),
        };
        let token_source = account.token_source.and_then(|source| match source {
            GhTokenSource::Keyring => Some(TokenSource::Keyring),
            GhTokenSource::Variable { name, .. } => Some(TokenSource::Variable(name.into())),
            GhTokenSource::File { path, .. } => Some(TokenSource::File(SharedString::from(
                path.as_str().to_owned(),
            ))),
            _ => None,
        });
        Self {
            host: account.host.into(),
            login: account.login.into(),
            active: account.active,
            auth,
            git_protocol: account.git_protocol.map(SharedString::from),
            token_source,
            scopes: account.scopes.map(SharedString::from),
        }
    }
}
