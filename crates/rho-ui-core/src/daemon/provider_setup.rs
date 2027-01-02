//! Setting a provider up through the form rho describes: its providers each
//! come with the fields a sign-in asks for, and saving one hands back what
//! was typed, for rho to check and keep whole or refuse.

use rho_protocol::{
    methods, ClientEnvironment, LoginFlow, ProviderEntry, ProviderListParams, ProviderSetupParams,
    ProviderSetupResponse, SetupMethod, SetupValues,
};

use super::{Daemon, DaemonError};

/// What a person submits of a [`SetupMethod`]'s form. Its `Debug` leaves
/// the key out.
#[derive(Clone)]
pub struct SetupSubmit {
    /// The method as it was shown, whose revision rho compares.
    pub method: SetupMethod,
    /// What the fields hold, by their IDs, the key's left out.
    pub values: SetupValues,
    /// A new key, blank to remove the saved one; `None` keeps it.
    pub key: Option<String>,
    /// The model the person named, where the provider lists none.
    pub model: Option<String>,
}

impl std::fmt::Debug for SetupSubmit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetupSubmit")
            .field("method", &self.method.id)
            .finish_non_exhaustive()
    }
}

impl Daemon {
    /// The providers a setup screen offers to sign in to, popular first,
    /// each with its forms. It asks no provider anything.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't read its config, or the connection is gone.
    pub async fn providers(&self) -> Result<Vec<ProviderEntry>, DaemonError> {
        let params = ProviderListParams::new(ClientEnvironment::clone(&self.environment));
        let list = self
            .client
            .request::<methods::ProviderList>(&params)
            .await?;
        Ok(list.providers)
    }

    /// Checks what `submit` holds with its provider and saves it, or starts
    /// the login it asks for, which then goes as [`Daemon::login`]'s does.
    /// An answer that refuses it saved nothing.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't read or write its config, or the connection
    /// is gone, after which it may have been saved.
    pub async fn set_up_provider(
        &self,
        submit: SetupSubmit,
    ) -> Result<ProviderSetupResponse, DaemonError> {
        let environment = ClientEnvironment::clone(&self.environment);
        let mut params = ProviderSetupParams::new(&submit.method, submit.values, environment);
        params.key = submit.key;
        params.model = submit.model;
        params.flow = Some(self.login_flow());
        Ok(self
            .client
            .request::<methods::ProviderSetup>(&params)
            .await?)
    }

    /// The browser for a daemon on this machine, whose page comes back to a
    /// port the daemon listens on here, else a device code.
    pub(super) fn login_flow(&self) -> LoginFlow {
        match self.link {
            None => LoginFlow::Browser,
            Some(_) => LoginFlow::DeviceCode,
        }
    }
}
