//! The fake bridge's credential store: the one-time codes minted and the
//! tokens it takes, each named for its device. A fake daemon the bridge
//! was set up for ([`super::FakeBridge::set_up`]) mints, lists and revokes
//! in it, as rho's daemon does in the store its bridge reads. Each token
//! keeps the client id its device sent, and a code a linked machine
//! vouched for pairs only the client it was minted for, as rho 3.19's do.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use rho_protocol::{
    CodePairing, DaemonId, DeviceClientId, DevicePairResponse, PairRequest, PairResponse,
    PAIRING_CODE_TTL_SECS,
};

/// The longest token name, as rho keeps it.
const NAME_MAX: usize = 64;

/// The name a device gets whose own name keeps no character a token name
/// may hold, as rho names it.
const FALLBACK_NAME: &str = "device";

/// The longest platform a device's token keeps, as rho keeps it.
const PLATFORM_MAX: usize = 32;

/// How many tokens every bridge of this process made, so none makes another's.
static MADE: AtomicU64 = AtomicU64::new(1);

/// A store shared by a bridge and the daemon it was set up for.
pub(crate) type SharedTokens = Arc<Mutex<Tokens>>;

#[derive(Debug)]
pub(crate) struct Tokens {
    /// Each code not yet redeemed.
    codes: HashMap<String, Code>,
    /// How many codes were minted.
    minted: u64,
    /// How many of the next codes minted are expired already.
    expiring: u32,
    /// Every token it takes.
    held: Vec<Token>,
    /// Each device that redeemed a code, in order: the name and platform
    /// it gave.
    redeemed: Vec<(String, Option<String>)>,
}

/// A code minted and not yet redeemed.
#[derive(Debug)]
struct Code {
    /// The Unix second after which it is no longer good.
    expires_at: u64,
    /// The linked machine that vouched for the client it pairs, which
    /// alone may redeem it, and that client.
    vouched: Option<(DaemonId, DeviceClientId)>,
}

/// One token, and the device it stands for.
#[derive(Debug)]
pub(crate) struct Token {
    secret: String,
    pub(crate) name: String,
    pub(crate) platform: Option<String>,
    /// Unix seconds when it got its secret.
    pub(crate) paired_at: u64,
    /// The id its client sent as it redeemed its code.
    pub(crate) client_id: Option<DeviceClientId>,
    /// The linked machine that vouched for it here.
    pub(crate) vouched_by: Option<DaemonId>,
}

/// Why a code got no token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unredeemed {
    /// Never minted, or redeemed already.
    Unknown,
    Expired,
}

impl Tokens {
    /// A store holding `secret`, the token setup made, named `name`.
    pub(crate) fn new(secret: &str, name: &str) -> Self {
        Self {
            codes: HashMap::new(),
            minted: 0,
            expiring: 0,
            held: vec![Token {
                secret: secret.to_owned(),
                name: name.to_owned(),
                platform: None,
                paired_at: unix_now(),
                client_id: None,
                vouched_by: None,
            }],
            redeemed: Vec::new(),
        }
    }

    /// Mints a one-time code, for a device that names itself, and its
    /// version-2 pairing string for the bridge at `address` on the machine
    /// `machine`.
    pub(crate) fn mint(&mut self, address: &str, machine: &str) -> DevicePairResponse {
        self.mint_code(address, machine, None)
    }

    /// Mints a one-time code, as [`Self::mint`] does, that pairs only
    /// `client`, which the linked machine `by` vouches for.
    pub(crate) fn mint_vouched(
        &mut self,
        address: &str,
        machine: &str,
        (by, client): (DaemonId, DeviceClientId),
    ) -> DevicePairResponse {
        self.mint_code(address, machine, Some((by, client)))
    }

    fn mint_code(
        &mut self,
        address: &str,
        machine: &str,
        vouched: Option<(DaemonId, DeviceClientId)>,
    ) -> DevicePairResponse {
        self.minted += 1;
        let code = format!("rho_code_{:032x}", self.minted);
        let pairing = CodePairing::new(
            address.parse().expect("a bridge's address"),
            code.parse().expect("a pairing code"),
            machine,
        );
        let expires_at = if self.expiring > 0 {
            self.expiring -= 1;
            0
        } else {
            unix_now() + PAIRING_CODE_TTL_SECS
        };
        self.codes.insert(
            code,
            Code {
                expires_at,
                vouched,
            },
        );
        DevicePairResponse::new(pairing.to_string(), expires_at)
    }

    /// Has the next `codes` minted be expired already, as if they waited
    /// past their time.
    pub(crate) fn expire_next(&mut self, codes: u32) {
        self.expiring = codes;
    }

    /// Lets every code minted so far and not yet redeemed expire.
    pub(crate) fn expire_codes(&mut self) {
        for code in self.codes.values_mut() {
            code.expires_at = 0;
        }
    }

    /// Redeems `request`'s code, spending it whatever the answer, for a new
    /// token, as rho's bridge does: named for the device's own name, made
    /// fit for a token and kept off one another device holds.
    pub(crate) fn redeem(&mut self, request: &PairRequest) -> Result<PairResponse, Unredeemed> {
        let code = self
            .codes
            .remove(&request.code)
            .ok_or(Unredeemed::Unknown)?;
        let now = unix_now();
        if now > code.expires_at {
            return Err(Unredeemed::Expired);
        }
        // A vouched code pairs only the client it was minted for.
        let vouched_by = match code.vouched {
            Some((by, client)) if request.client_id.as_ref() == Some(&client) => Some(by),
            Some(_) => return Err(Unredeemed::Unknown),
            None => None,
        };
        let name = self.unclaimed(&token_name(&request.device_name));
        self.redeemed
            .push((request.device_name.clone(), request.platform.clone()));
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let secret = format!("rho_daemon_{made:064x}");
        self.held.push(Token {
            secret: secret.clone(),
            name: name.clone(),
            platform: platform(request.platform.as_deref()),
            paired_at: now,
            client_id: request.client_id.clone(),
            vouched_by,
        });
        Ok(PairResponse::new(secret, name))
    }

    /// The name of the token an upgrade's `Authorization` value presents.
    pub(crate) fn device_of(&self, authorization: &str) -> Option<&str> {
        let secret = authorization.strip_prefix("Bearer ")?;
        self.held
            .iter()
            .find(|token| token.secret == secret)
            .map(|token| token.name.as_str())
    }

    /// Whether a device a person paired here directly redeemed its code
    /// as `client`: one a linked machine may vouch for.
    pub(crate) fn paired_directly(&self, client: &DeviceClientId) -> bool {
        self.held
            .iter()
            .any(|token| token.client_id.as_ref() == Some(client) && token.vouched_by.is_none())
    }

    /// Deletes every token client `client` holds: their names.
    pub(crate) fn revoke_client(&mut self, client: &DeviceClientId) -> Vec<String> {
        let (gone, kept) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|token| token.client_id.as_ref() == Some(client));
        self.held = kept;
        gone.into_iter().map(|token: Token| token.name).collect()
    }

    /// Deletes the token `name`: whether it held one.
    pub(crate) fn revoke(&mut self, name: &str) -> bool {
        let before = self.held.len();
        self.held.retain(|token| token.name != name);
        self.held.len() < before
    }

    /// Every token, sorted by name, as rho lists them.
    pub(crate) fn devices(&self) -> Vec<&Token> {
        let mut devices: Vec<&Token> = self.held.iter().collect();
        devices.sort_by(|a, b| a.name.cmp(&b.name));
        devices
    }

    /// [`super::FakeBridge::paired`].
    pub(crate) fn redeemed(&self) -> Vec<(String, Option<String>)> {
        self.redeemed.clone()
    }

    /// `base`, or, when a token holds it, the first of `base-2`, `base-3`,
    /// … none holds, kept within [`NAME_MAX`], as rho names it.
    fn unclaimed(&self, base: &str) -> String {
        let taken = |name: &str| self.held.iter().any(|token| token.name == name);
        if !taken(base) {
            return base.to_owned();
        }
        (2..=u32::MAX)
            .map(|number| {
                let suffix = format!("-{number}");
                let stem = &base[..base.len().min(NAME_MAX - suffix.len())];
                format!("{stem}{suffix}")
            })
            .find(|name| !taken(name))
            .expect("some suffix is free")
    }
}

/// The token name for a device that calls itself `device_name`, as rho
/// makes it: its ASCII letters, digits and `_`, words parted by `-`, at
/// most [`NAME_MAX`] long.
fn token_name(device_name: &str) -> String {
    let mut name = String::new();
    let mut gap = false;
    for character in device_name.chars() {
        if character.is_ascii_alphanumeric() || character == '_' {
            if gap && !name.is_empty() {
                name.push('-');
            }
            gap = false;
            name.push(character);
        } else if character == '-' || character.is_whitespace() || character == '.' {
            gap = true;
        }
    }
    name.truncate(NAME_MAX);
    let name = name.trim_end_matches('-');
    if name.is_empty() {
        FALLBACK_NAME.to_owned()
    } else {
        name.to_owned()
    }
}

/// What a device says it runs, as rho keeps it: its ASCII letters,
/// digits, `-`, `_` and `.`, at most [`PLATFORM_MAX`]; `None` when nothing
/// is left.
fn platform(raw: Option<&str>) -> Option<String> {
    let platform: String = raw?
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
        .take(PLATFORM_MAX)
        .collect();
    (!platform.is_empty()).then_some(platform)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is past 1970")
        .as_secs()
}
