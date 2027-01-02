//! The fake daemon's provider forms, as `rho/provider/list` describes them
//! and `rho/provider/setup` takes them. Setting one up keeps all it was
//! given or nothing, as with rho. Provider `fake` takes any key but
//! [`REFUSED_KEY`]; a server answers at [`OLLAMA_ADDRESS`] or
//! [`SERVER_ADDRESS`], or at [`BARE_ADDRESS`], which lists no models.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use rho_protocol::{
    methods::ModelChoice, ConfigTable, CredentialStoreStatus, ErrorCode, LoginStream, ModelRef,
    ProviderEntry, ProviderOffer, ProviderSetupParams, ProviderSetupResponse, RpcError,
    SetupChoice, SetupConnected, SetupField, SetupInput, SetupKey, SetupKeyInput, SetupKeyScope,
    SetupKind, SetupMethod, SetupPurpose, StoreSelectedBy,
};
use serde_json::{json, Map, Value};

use super::{
    bedrock::{refuses, AWS_KEY, AWS_LOGIN},
    models::{OLLAMA_ADDRESS, OLLAMA_MODELS},
    State, KEY_AUTH, LOGIN_AUTH, OTHER_KEY_AUTH, REFUSED_KEY,
};
use crate::BEDROCK;

/// Where a server with two models answers.
pub const SERVER_ADDRESS: &str = "http://127.0.0.1:8000/v1";

/// Where a server answers that lists no models.
pub const BARE_ADDRESS: &str = "http://127.0.0.1:8001/v1";

/// The provider of `CLIProxyAPI`'s models.
const PROXY: &str = "cliproxyapi";

/// The provider of a local Ollama server's.
const OLLAMA: &str = "ollama";

/// The method that adds a custom server.
const CREATE: &str = "custom";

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

/// A form of `entry` that signs `provider` in to profile `auth`.
fn method(
    entry: &str,
    provider: &str,
    auth: &str,
    label: &str,
    kind: SetupKind,
    fields: Vec<SetupField>,
) -> SetupMethod {
    let mut method = SetupMethod::new(format!("{entry}:{auth}"), label, kind, fields);
    method.provider = Some(provider.to_owned());
    method.auth = Some(auth.to_owned());
    method
}

fn entry(id: &str, name: &str, methods: Vec<SetupMethod>) -> ProviderEntry {
    let offer = ProviderOffer::new(SetupPurpose::Conversation, methods);
    ProviderEntry::new(id, name, offer)
}

fn with_help(mut field: SetupField, help: &str) -> SetupField {
    field.help = Some(help.to_owned());
    field
}

fn address(at: &str) -> SetupField {
    SetupField::new("address", "Address", SetupInput::address(at))
}

fn format(api: &str) -> SetupField {
    let options = vec![
        SetupChoice::new("chat-completions", "Chat Completions"),
        SetupChoice::new("responses", "Responses"),
    ];
    SetupField::new("format", "API format", SetupInput::choice(options, api))
}

fn text(value: &Value, name: &str) -> Option<String> {
    Some(value.get(name)?.as_str()?.to_owned())
}

/// Whether a form goes without a key.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Need {
    Required,
    Optional,
}

/// The profile of the key of the server that is provider `name`.
fn server_auth(name: &str) -> String {
    format!("{name}-api-key")
}

impl State {
    fn key_field(&self, auth: &str, scope: SetupKeyScope, need: Need) -> SetupField {
        let state = if self.auth.store().unreachable.is_some() {
            SetupKey::Unavailable
        } else if self.auth.saved_key(auth).is_some() {
            SetupKey::Stored
        } else if self.auth.is_signed_in(auth) {
            SetupKey::Environment
        } else {
            SetupKey::None
        };
        let key = SetupKeyInput::new("Paste a key from your account.", state, scope);
        let mut field = SetupField::new("key", "API key", SetupInput::Key(key));
        field.required = need == Need::Required;
        field.help = match state {
            SetupKey::Environment => {
                Some("Set by an environment variable; can't be changed here.".to_owned())
            }
            SetupKey::Stored if need == Need::Optional => {
                Some("Saved key kept unless you change or clear it.".to_owned())
            }
            SetupKey::Stored => Some("Leave blank to keep the saved key.".to_owned()),
            _ => None,
        };
        field
    }

    /// The form of the server that is provider `name`, saved as `saved`.
    fn server(&self, name: &str, saved: &Value) -> SetupMethod {
        let auth = server_auth(name);
        let at = text(saved, "base_url").unwrap_or_default();
        let api = text(saved, "api").unwrap_or_else(|| "chat-completions".to_owned());
        let fields = vec![
            address(&at),
            format(&api),
            self.key_field(&auth, SetupKeyScope::Server, Need::Optional),
        ];
        let label = format!("Edit {name}");
        let mut server = method(name, name, &auth, &label, SetupKind::Form, fields);
        server.edit = true;
        server
    }

    fn proxy(&mut self) -> SetupMethod {
        let saved = self.config_files.entry(ConfigTable::Providers, PROXY);
        let edit = saved.is_some();
        let saved = saved.unwrap_or_default();
        let mut at = address(
            text(&saved, "base_url")
                .as_deref()
                .unwrap_or("http://127.0.0.1:8317/v1"),
        );
        if !edit {
            at = with_help(at, "Use the API address (usually /v1), not the dashboard.");
        }
        let api = text(&saved, "api").unwrap_or_else(|| "responses".to_owned());
        let key = self.key_field(&server_auth(PROXY), SetupKeyScope::Address, Need::Optional);
        let fields = vec![
            at,
            format(&api),
            with_help(key, "Use an API key, not the management key."),
        ];
        let mut proxy = SetupMethod::new(PROXY, "API proxy server", SetupKind::Form, fields);
        proxy.provider = Some(PROXY.to_owned());
        proxy.edit = edit;
        proxy
    }

    /// Bedrock among the providers, if it is offered.
    fn bedrock_provider(&mut self) -> Option<ProviderEntry> {
        if !self.offers_bedrock() {
            return None;
        }
        let saved = self.bedrock_entry().unwrap_or_default();
        let region = text(&saved, "region").unwrap_or_else(|| "us-east-1".to_owned());
        let region = SetupField::new("region", "Region", SetupInput::region(region));
        let mut profile = SetupField::new(
            "profile",
            "Profile (optional)",
            SetupInput::text(text(&saved, "profile")),
        );
        profile.required = false;
        let profile = with_help(
            profile,
            "Leave blank to use AWS_PROFILE or your default profile.",
        );
        let key = self.key_field(AWS_KEY, SetupKeyScope::Server, Need::Required);
        let of = |auth, label, kind, fields| method(BEDROCK, BEDROCK, auth, label, kind, fields);
        let methods = vec![
            of(
                AWS_LOGIN,
                "AWS login",
                SetupKind::Login,
                vec![profile, region.clone()],
            ),
            of(AWS_KEY, "API key", SetupKind::Form, vec![region, key]),
        ];
        Some(entry(BEDROCK, "AWS Bedrock", methods))
    }

    /// The providers a setup screen offers, under real providers' IDs, which
    /// name their logos: `OpenAI`, popular, with an account first and an API
    /// key, then, behind "More", Bedrock if it is offered, Mistral with
    /// [`OTHER_KEY_AUTH`], both signing in to provider `fake`, Ollama at its
    /// address, and [`MORE_PROVIDERS`], like Mistral. Last, `CLIProxyAPI`, the
    /// servers in the config, and adding one.
    pub(super) fn providers(&mut self) -> Vec<ProviderEntry> {
        let account = method(
            "openai",
            "fake",
            LOGIN_AUTH,
            "Account",
            SetupKind::Login,
            Vec::new(),
        );
        let with_key = |id: &str, auth: &str| {
            let key = self.key_field(auth, SetupKeyScope::Server, Need::Required);
            method(id, "fake", auth, "API key", SetupKind::Form, vec![key])
        };
        let openai = vec![account, with_key("openai", KEY_AUTH)];
        let others: Vec<_> = MORE_PROVIDERS
            .iter()
            .map(|&(id, name)| entry(id, name, vec![with_key(id, OTHER_KEY_AUTH)]))
            .collect();
        let mistral = with_key("mistral", OTHER_KEY_AUTH);
        let mut providers = vec![entry("openai", "OpenAI", openai).with_popular()];
        providers.extend(self.bedrock_provider());
        providers.push(entry("mistral", "Mistral", vec![mistral]));
        let saved = self.config_files.entry(ConfigTable::Providers, OLLAMA);
        let at = saved.and_then(|saved| text(&saved, "base_url"));
        let auth = server_auth(OLLAMA);
        let fields = vec![
            address(at.as_deref().unwrap_or(OLLAMA_ADDRESS)),
            self.key_field(&auth, SetupKeyScope::Server, Need::Optional),
        ];
        let ollama = method(OLLAMA, OLLAMA, &auth, "Ollama", SetupKind::Form, fields);
        providers.push(entry(OLLAMA, "Ollama", vec![ollama]));
        providers.extend(others);
        providers.push(entry(PROXY, "CLIProxyAPI", vec![self.proxy()]));
        for saved in self.config_files.get_table(ConfigTable::Providers).entries {
            if ![OLLAMA, PROXY, BEDROCK].contains(&saved.key.as_str()) {
                let server = self.server(&saved.key, &saved.value);
                providers.push(entry(&saved.key, &saved.key, vec![server]));
            }
        }
        let create = vec![
            SetupField::new("name", "Name", SetupInput::text(None)),
            with_help(
                address(SERVER_ADDRESS),
                "Include /v1 if your server uses it.",
            ),
            format("chat-completions"),
            self.key_field(CREATE, SetupKeyScope::Server, Need::Optional),
        ];
        let create = SetupMethod::new(CREATE, "Add custom server", SetupKind::Form, create);
        providers.push(entry(CREATE, "Custom server", vec![create]));
        let store = self.auth.store();
        for method in providers
            .iter_mut()
            .flat_map(|entry| &mut entry.setup.methods)
        {
            complete(method, &store);
        }
        providers
    }

    /// Answers `rho/provider/setup`.
    pub(super) fn set_up_provider(
        &mut self,
        params: ProviderSetupParams,
    ) -> Result<(ProviderSetupResponse, Option<LoginStream>), RpcError> {
        let method = self
            .providers()
            .into_iter()
            .flat_map(|entry| entry.setup.methods)
            .find(|method| method.id == params.method);
        let Some(method) = method.filter(|method| method.revision == params.revision) else {
            return Ok((invalid(None, "Settings changed elsewhere."), None));
        };
        if let Some(refusal) = self.refuses_setup(&method, &params)? {
            return Ok((refusal, None));
        }
        let provider = method
            .provider
            .clone()
            .unwrap_or_else(|| typed(&params, "name").to_owned());
        let auth = method
            .auth
            .clone()
            .unwrap_or_else(|| server_auth(&provider));
        if provider == BEDROCK {
            let saved = self.bedrock_as(&params, &auth);
            if refuses(&saved).is_some() {
                return Ok((
                    invalid(Some("region"), "Enter an AWS region, such as us-east-1."),
                    None,
                ));
            }
            if auth == AWS_LOGIN {
                let (answer, stream) = self.set_up_aws_login(saved, params.flow)?;
                return Ok((
                    ProviderSetupResponse::login_started(answer.login),
                    Some(stream),
                ));
            }
            self.config_files
                .edit_table(ConfigTable::Providers, BEDROCK, Some(saved));
        } else if method.kind == SetupKind::Login {
            let (answer, stream) = self.auth.start_login(LOGIN_AUTH, params.flow)?;
            return Ok((
                ProviderSetupResponse::login_started(answer.login),
                Some(stream),
            ));
        }
        let mut models = Vec::new();
        if params.values.contains_key("address") {
            match self.connect_server(&provider, &params) {
                Ok(listed) => models = listed,
                Err(refusal) => return Ok((refusal, None)),
            }
        }
        if let Some(key) = params.key {
            self.auth.set_key(&auth, (!key.is_empty()).then_some(key));
        }
        if provider == "fake" {
            self.signed_in();
        }
        let connected = SetupConnected::new(provider, auth, models, true);
        Ok((ProviderSetupResponse::Connected(connected), None))
    }
    /// Why `method` isn't set up with what `params` holds, before any
    /// provider is asked.
    fn refuses_setup(
        &self,
        method: &SetupMethod,
        params: &ProviderSetupParams,
    ) -> Result<Option<ProviderSetupResponse>, RpcError> {
        for field in &method.fields {
            let is_key = matches!(field.input, SetupInput::Key(_));
            if field.required && !is_key && typed(params, &field.id).is_empty() {
                let why = format!("Enter {}.", field.label.to_lowercase());
                return Ok(Some(invalid(Some(&field.id), &why)));
            }
        }
        if let Some(key) = &params.key {
            let store = self.auth.store();
            if store.unreachable.is_some() {
                return Err(RpcError::new(
                    ErrorCode::CredentialStoreUnavailable,
                    "Couldn't save keys",
                ));
            }
            if store.selected_by == StoreSelectedBy::Default {
                return Ok(Some(invalid(None, "Choose where to keep keys first.")));
            }
            if key == REFUSED_KEY {
                return Ok(Some(invalid(Some("key"), "The provider refused the key.")));
            }
        }
        Ok(None)
    }

    /// Bedrock's entry with the region, and a login's profile, of `params`.
    fn bedrock_as(&mut self, params: &ProviderSetupParams, auth: &str) -> Value {
        let mut saved = self.bedrock_entry().unwrap_or_else(|| json!({}));
        let fields = saved.as_object_mut().expect("Bedrock's entry is a table");
        fields.insert("region".to_owned(), typed(params, "region").into());
        if auth == AWS_LOGIN {
            fields.remove("profile");
            if !typed(params, "profile").is_empty() {
                fields.insert("profile".to_owned(), typed(params, "profile").into());
            }
        }
        saved
    }

    /// Saves the server at the address of `params` as `provider`'s, and
    /// lists its models, or says why not.
    fn connect_server(
        &mut self,
        provider: &str,
        params: &ProviderSetupParams,
    ) -> Result<Vec<ModelChoice>, ProviderSetupResponse> {
        let at = typed(params, "address");
        if !at.starts_with("http://") && !at.starts_with("https://") {
            return Err(invalid(
                Some("address"),
                "Enter a full http:// or https:// address.",
            ));
        }
        let listed: Vec<&str> = match at {
            OLLAMA_ADDRESS if !self.model_refresh.ollama_stopped => OLLAMA_MODELS.to_vec(),
            SERVER_ADDRESS => vec!["qwen3-coder", "gpt-oss"],
            BARE_ADDRESS => vec![params.model.as_deref().ok_or_else(|| {
                ProviderSetupResponse::manual("The server lists no models. Enter one it serves.")
            })?],
            at => {
                let why = format!("Couldn't reach {at}: connection refused");
                return Err(invalid(Some("address"), &why));
            }
        };
        let models: Vec<_> = listed
            .into_iter()
            .map(|model| ModelChoice {
                model: ModelRef {
                    provider: provider.to_owned(),
                    model: model.to_owned(),
                },
                label: model.to_owned(),
                reasoning: None,
            })
            .collect();
        let mut saved = Map::new();
        saved.insert("base_url".to_owned(), at.into());
        if params.values.contains_key("format") {
            saved.insert("api".to_owned(), typed(params, "format").into());
        }
        self.config_files
            .edit_table(ConfigTable::Providers, provider, Some(Value::Object(saved)));
        self.list_models_of(provider, models.clone());
        Ok(models)
    }
}

/// What field `id` of `params` holds.
fn typed<'a>(params: &'a ProviderSetupParams, id: &str) -> &'a str {
    params.values.get(id).map_or("", String::as_str)
}

fn invalid(field: Option<&str>, why: &str) -> ProviderSetupResponse {
    ProviderSetupResponse::invalid(field, why)
}

/// Says where `method`'s key goes, and names all it shows.
fn complete(method: &mut SetupMethod, store: &CredentialStoreStatus) {
    method.store = method.key().is_some().then(|| store.clone());
    let mut shown = DefaultHasher::new();
    serde_json::to_string(method)
        .expect("a setup method serializes")
        .hash(&mut shown);
    method.revision = format!("{:x}", shown.finish());
}
