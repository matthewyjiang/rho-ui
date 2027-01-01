//! The fake daemon's sign-ins: three auth profiles, [`KEY_AUTH`], which
//! every session runs on, [`LOGIN_AUTH`] and [`OTHER_KEY_AUTH`], the
//! credential store, and the providers a setup offers.

use std::collections::{BTreeMap, BTreeSet};

use rho_protocol::{
    login_relay, AuthKeyParams, AuthKeyResponse, AuthKind, AuthLoginCancelParams,
    AuthLoginCancelResponse, AuthLoginParams, AuthLoginResponse, AuthLogoutParams,
    AuthLogoutResponse, AuthStatus, AuthSummary, CredentialStoreKind, CredentialStoreStatus,
    ErrorCode, LoginFlow, LoginId, LoginOutcome, LoginPrompt, LoginRelay, LoginStream,
    ProviderEntry, RpcError, SignInMethod, StoreSelectedBy, UncheckedKey, UncheckedReason,
};

use super::{models::OLLAMA_ADDRESS, Script};

/// The auth profile every session runs on, which takes an API key. It
/// starts signed in, unless [`Script::signed_out`].
pub const KEY_AUTH: &str = "fake-api-key";

/// An auth profile that takes an interactive login, signed out at first.
pub const LOGIN_AUTH: &str = "fake-login";

/// A second auth profile that takes an API key, signed out at first,
/// which `rho/provider/list` offers behind "More".
pub const OTHER_KEY_AUTH: &str = "fake-other-key";

/// The key [`KEY_AUTH`]'s provider refuses.
pub const REFUSED_KEY: &str = "refuse";

/// A key [`KEY_AUTH`]'s provider can't be asked about, saved unchecked.
pub const UNCHECKED_KEY: &str = "unchecked";

/// The page a login's prompt opens.
pub const LOGIN_URL: &str = "https://fake.example/login";

/// The code a device-code login's prompt asks for.
pub const LOGIN_CODE: &str = "FAKE-CODE";

/// The key [`KEY_AUTH`] has saved when it starts signed in.
pub const SAVED_KEY: &str = "fake-key-0";

/// The providers listed after Ollama, as `(id, name)`: with them, the
/// list is longer than a window shows at once, as rho's is.
const MORE_PROVIDERS: [(&str, &str); 10] = [
    ("anthropic", "Anthropic"),
    ("google", "Google"),
    ("github-copilot", "GitHub Copilot"),
    ("kimi-code", "Kimi Code"),
    ("minimax", "MiniMax"),
    ("moonshot", "Moonshot AI"),
    ("opencode-go", "OpenCode Go"),
    ("openrouter", "OpenRouter"),
    ("qwen-token-plan", "Qwen Token Plan"),
    ("xai", "xAI"),
];

/// Provider `id`, behind "More", signing in to `fake` with
/// [`OTHER_KEY_AUTH`].
fn other_key(id: &str, name: &str) -> ProviderEntry {
    let key = SignInMethod::new(OTHER_KEY_AUTH, "fake", "API key", AuthKind::ApiKey);
    ProviderEntry::new(id, name, vec![key])
}

/// The fake's credentials, and the login under way, if any.
#[derive(Debug)]
pub(super) struct FakeAuth {
    /// The profiles signed in, by ID, each with what signs it in.
    credentials: BTreeMap<String, Credential>,
    /// The profiles it doesn't list, as their provider isn't set up.
    lacks: BTreeSet<String>,
    store: CredentialStoreStatus,
    login: Option<Login>,
    logins: u64,
}

/// What signs a profile in.
#[derive(Debug)]
enum Credential {
    /// An API key saved in the credential store.
    Key(String),
    /// An API key in the daemon's environment, which isn't saved.
    FromEnv,
    /// An interactive login's tokens.
    Login,
}

#[derive(Debug)]
struct Login {
    id: LoginId,
    auth: &'static str,
    relay: LoginRelay,
}

/// The profiles, in the daemon's order: ID, label, kind.
const PROFILES: [(&str, &str, AuthKind); 3] = [
    (KEY_AUTH, "Fake (API key)", AuthKind::ApiKey),
    (LOGIN_AUTH, "Fake Pro (login)", AuthKind::Login),
    (OTHER_KEY_AUTH, "Fake Other (API key)", AuthKind::ApiKey),
];

impl FakeAuth {
    pub(super) fn new(script: &Script) -> Self {
        let store = CredentialStoreStatus {
            store: CredentialStoreKind::File,
            selected_by: StoreSelectedBy::Config,
            unreachable: None,
        };
        Self {
            credentials: (!script.signed_out)
                .then(|| (KEY_AUTH.to_owned(), Credential::Key(SAVED_KEY.to_owned())))
                .into_iter()
                .collect(),
            lacks: BTreeSet::new(),
            store,
            login: None,
            logins: 0,
        }
    }

    pub(super) fn is_signed_in(&self, auth: &str) -> bool {
        self.credentials.contains_key(auth)
    }

    /// The kind of profile `auth`, if the daemon has it.
    pub(super) fn kind(auth: &str) -> Option<AuthKind> {
        PROFILES
            .iter()
            .find(|&&(id, _, _)| id == auth)
            .map(|&(_, _, kind)| kind)
    }

    /// The API key saved for `auth`: none for a key from the environment
    /// or a login.
    pub(super) fn saved_key(&self, auth: &str) -> Option<&str> {
        match self.credentials.get(auth)? {
            Credential::Key(key) => Some(key.as_str()),
            Credential::FromEnv | Credential::Login => None,
        }
    }

    /// Saves `key` for `auth`, signing it in, or with `None` deletes its
    /// credential, signing it out. Nothing checks the key.
    pub(super) fn set_key(&mut self, auth: &str, key: Option<String>) {
        match key {
            Some(key) => {
                self.credentials
                    .insert(auth.to_owned(), Credential::Key(key));
            }
            None => {
                self.credentials.remove(auth);
            }
        }
    }

    /// `auth`'s key comes from the daemon's environment from now on: it
    /// is signed in, with no key saved.
    pub(super) fn key_from_env(&mut self, auth: &str) {
        self.credentials
            .insert(auth.to_owned(), Credential::FromEnv);
    }

    /// Starts a login of [`LOGIN_AUTH`] for a client elsewhere, as rho's
    /// terminal UI does: the next login is refused as busy until
    /// [`Self::end_login_elsewhere`].
    pub(super) fn login_elsewhere(&mut self) {
        self.logins += 1;
        let (relay, _stream) = login_relay();
        self.login = Some(Login {
            id: LoginId::new(format!("login-{}", self.logins)),
            auth: LOGIN_AUTH,
            relay,
        });
    }

    /// The login under way elsewhere is cancelled there.
    pub(super) fn end_login_elsewhere(&mut self) {
        if let Some(login) = self.login.take() {
            login.relay.finish(LoginOutcome::Cancelled);
        }
    }

    /// Signs [`LOGIN_AUTH`] in, as a finished login does.
    pub(super) fn sign_in_login(&mut self) {
        self.credentials
            .insert(LOGIN_AUTH.to_owned(), Credential::Login);
    }

    pub(super) fn store(&self) -> CredentialStoreStatus {
        self.store.clone()
    }

    /// The providers a setup screen offers, as `rho/provider/list` lists
    /// them, under real providers' IDs, which name their logos: `OpenAI`,
    /// popular, with an account first and an API key, then Mistral, behind
    /// "More", with [`OTHER_KEY_AUTH`], both signing in to provider `fake`,
    /// Ollama, whose every method needs its address first, as rho's does,
    /// and [`MORE_PROVIDERS`], like Mistral.
    pub(super) fn providers() -> Vec<ProviderEntry> {
        let mut providers = vec![
            ProviderEntry::new(
                "openai",
                "OpenAI",
                vec![
                    SignInMethod::new(LOGIN_AUTH, "fake", "Account", AuthKind::Login),
                    SignInMethod::new(KEY_AUTH, "fake", "API key", AuthKind::ApiKey),
                ],
            )
            .with_popular(),
            other_key("mistral", "Mistral"),
            ProviderEntry::new(
                "ollama",
                "Ollama",
                vec![
                    SignInMethod::new("none", "ollama", "No sign-in", AuthKind::Keyless)
                        .with_needs_endpoint()
                        .with_default_endpoint(OLLAMA_ADDRESS),
                    SignInMethod::new(KEY_AUTH, "ollama", "API key", AuthKind::ApiKey)
                        .with_needs_endpoint()
                        .with_default_endpoint(OLLAMA_ADDRESS),
                ],
            ),
        ];
        providers.extend(MORE_PROVIDERS.iter().map(|&(id, name)| other_key(id, name)));
        providers
    }

    pub(super) fn list(&self) -> Vec<AuthSummary> {
        PROFILES
            .iter()
            .filter(|(auth, ..)| !self.lacks.contains(*auth))
            .map(|&(auth, label, kind)| AuthSummary {
                auth: auth.to_owned(),
                provider: "fake".to_owned(),
                label: label.to_owned(),
                kind,
                status: if self.is_signed_in(auth) {
                    AuthStatus::SignedIn
                } else {
                    AuthStatus::SignedOut
                },
            })
            .collect()
    }

    /// The profile `auth` names, if it takes `kind`.
    fn profile(auth: &str, kind: AuthKind) -> Result<&'static str, RpcError> {
        PROFILES
            .iter()
            .find(|&&(id, _, of)| id == auth && of == kind)
            .map(|&(id, _, _)| id)
            .ok_or_else(|| {
                RpcError::new(ErrorCode::InvalidParams, format!("no such profile: {auth}"))
            })
    }

    pub(super) fn save_key(&mut self, params: &AuthKeyParams) -> Result<AuthKeyResponse, RpcError> {
        let auth = Self::profile(&params.auth, AuthKind::ApiKey)?;
        if params.key.trim() == REFUSED_KEY {
            return Err(RpcError::new(
                ErrorCode::KeyRefused,
                "the provider refused the key",
            ));
        }
        let unchecked = (params.key.trim() == UNCHECKED_KEY).then(|| UncheckedKey {
            reason: UncheckedReason::Unreachable,
            message: "HTTP 404".to_owned(),
        });
        self.set_key(auth, Some(params.key.trim().to_owned()));
        Ok(AuthKeyResponse {
            unchecked,
            ..AuthKeyResponse::default()
        })
    }

    pub(super) fn logout(&mut self, params: &AuthLogoutParams) -> AuthLogoutResponse {
        self.credentials.remove(params.auth.as_str());
        AuthLogoutResponse {}
    }

    /// Starts a login whose prompt follows at once: for a device code, the
    /// page and [`LOGIN_CODE`]. It waits for [`Self::approve`].
    pub(super) fn login(
        &mut self,
        params: &AuthLoginParams,
    ) -> Result<(AuthLoginResponse, LoginStream), RpcError> {
        let auth = Self::profile(&params.auth, AuthKind::Login)?;
        self.start_login(auth, params.flow)
    }

    /// [`Self::login`] to profile `auth`, one of these or Bedrock's.
    pub(super) fn start_login(
        &mut self,
        auth: &'static str,
        flow: Option<LoginFlow>,
    ) -> Result<(AuthLoginResponse, LoginStream), RpcError> {
        if self.login.is_some() {
            return Err(RpcError::new(ErrorCode::LoginBusy, "a login is under way"));
        }
        self.logins += 1;
        let id = LoginId::new(format!("login-{}", self.logins));
        let (relay, stream) = login_relay();
        let device = flow == Some(LoginFlow::DeviceCode);
        relay.prompt(LoginPrompt {
            url: LOGIN_URL.to_owned(),
            user_code: device.then(|| LOGIN_CODE.to_owned()),
            url_with_code: None,
            instruction: if device {
                format!("Enter the code {LOGIN_CODE} at {LOGIN_URL}")
            } else {
                format!("Sign in at {LOGIN_URL}")
            },
        });
        self.login = Some(Login {
            id: id.clone(),
            auth,
            relay,
        });
        Ok((AuthLoginResponse { login: id }, stream))
    }

    pub(super) fn cancel_login(
        &mut self,
        params: &AuthLoginCancelParams,
    ) -> Result<AuthLoginCancelResponse, RpcError> {
        match self.login.take_if(|login| login.id == params.login) {
            Some(login) => {
                login.relay.finish(LoginOutcome::Cancelled);
                Ok(AuthLoginCancelResponse {})
            }
            None => Err(RpcError::new(ErrorCode::LoginNotFound, "no such login")),
        }
    }

    /// The provider approves the login under way: its profile is signed
    /// in, and the login succeeds. Returns the profile.
    pub(super) fn approve(&mut self) -> &'static str {
        let login = self.login.take().expect("a login under way");
        self.credentials
            .insert(login.auth.to_owned(), Credential::Login);
        login.relay.finish(LoginOutcome::Succeeded);
        login.auth
    }

    pub(super) fn choose_store(&mut self, store: CredentialStoreKind) -> CredentialStoreStatus {
        self.store = CredentialStoreStatus {
            store,
            selected_by: StoreSelectedBy::Config,
            unreachable: None,
        };
        self.store()
    }
}

impl super::FakeDaemon {
    /// Leaves profile `auth` out of the list, as with its provider not set
    /// up.
    pub fn hide_auth(&self, auth: &str) {
        self.service.lock().auth.lacks.insert(auth.to_owned());
    }

    /// Lists profile `auth` again, as once its provider is set up.
    pub fn show_auth(&self, auth: &str) {
        self.service.lock().auth.lacks.remove(auth);
    }

    /// Make the OS store effective without an explicit choice in the config.
    pub fn use_default_store(&self) {
        self.service.lock().auth.store = CredentialStoreStatus {
            store: CredentialStoreKind::Os,
            selected_by: StoreSelectedBy::Default,
            unreachable: None,
        };
    }

    /// A fresh machine without a working OS keyring.
    pub fn miss_os_store(&self) {
        self.use_default_store();
        self.service.lock().auth.store.unreachable = Some("No Secret Service".to_owned());
    }

    /// Whether the daemon has saved the OS store as the user's choice.
    pub fn os_store_chosen(&self) -> bool {
        let store = self.service.lock().auth.store();
        store.store == CredentialStoreKind::Os && store.selected_by == StoreSelectedBy::Config
    }
}
